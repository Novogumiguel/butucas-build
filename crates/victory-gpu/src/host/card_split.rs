//! What the card was doing, split three ways (`VICTORY_GPU_TIMING_LISTS=1`,
//! the same switch as [`super::card_time`]; diagnostics builds only).
//!
//! The frame line's "the card about N % busy" counts the card as busy while
//! it stands in a `Wait` on a fence the CPU signals later: the heaps'
//! records under `HEAPS_ON_CARD`, the up queue's copies, and the memory
//! that is still being made resident. Those are the card waiting for us,
//! and they are not work. This module puts one timestamp on the queue before
//! each such `Wait` and one after it, so the time the card stood in it is
//! the difference. Next to the lists' own time (`card_time`), the line says
//! per frame how much of the card's span was our lists, how much was
//! standing in a Wait of ours, and how much was left (idle, or lists no one
//! stamps: card steps, handoffs, the timeline's own).
//!
//! Where the bytes are: a query heap of timestamps and a read-back buffer
//! kept mapped, both made at the first stamped wait; the card writes eight
//! bytes a stamp, the PC reads them when the line is made. Nothing goes back
//! to the card. The stamps are tiny closed lists made ahead (one per slot,
//! the first time the slot is used), sent on the queue just ahead of and
//! behind the `Wait`, on the thread that makes the wait, in the same lock
//! the wait was in. No wait, flush or submission is added: the card runs
//! two one-query lists more per wait.
//!
//! The same ring also times our own passes (`begin` and `end`, in the list
//! that records them): the hash and compare passes over copies in the card's
//! memory, and the ambient stand-in's passes. Those two stamps sit inside
//! one list, so they need no ordering against other lists; the line names
//! them apart from the waits.
//!
//! Only one wait is stamped: the heaps' wait. It is sent by the submit
//! thread right after `send_thread::wait_idle`, so no other thread has lists
//! of its own going to the queue between the first stamp, the `Wait` and the
//! second. The up queue's and the paged residency's waits are sent from the
//! preparing and the send threads while the send thread may be executing
//! another job's lists on the same queue; a stamp pair there would count
//! those lists as standing in a wait, so they are left unstamped.
//!
//! The stamp lists are made ahead on their own thread (`prepare`, started by
//! the first host list's stamp); a wait before they are all made goes as it
//! did, and nothing in the wait path makes an object or takes a lock of
//! ours. The figures include the cost of the stamps themselves (two more
//! executions a wait), so keep `VICTORY_GPU_TIMING_LISTS` the same in every
//! phase of an A/B.
//!
//! Only waits on the host's own direct queue are stamped (the timestamp
//! lists are direct lists, and the queues' clocks differ); a wait on
//! another queue goes as it did.
//!
//! The ring holds [`PAIRS`] pairs and is read every five seconds. A window
//! with more waits than that loses the oldest and says how many.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::Interface;

use super::{WaitSite, host};

/// Pairs of stamps in the ring (two query slots each). A frame has some
/// tens of waits and the line comes every five seconds: a few thousand.
const PAIRS: usize = 4096;

/// Pairs left for the next window when the line reads: the card may not
/// have run the newest yet.
const FRESH: u64 = 128;

/// The sites, for the line: the waits ([`WAITS`] of them, `WaitSite`'s
/// order), then our own passes ([`PassSite`]'s order).
const SITES: [&str; 12] = [
    "heaps",
    "hash passes",
    "compare passes",
    "ambient keep",
    "ambient mean",
    "ambient place",
    "ambient gather",
    "ambient smooth",
    "ambient typical",
    "ambient raise",
    "ambient air",
    "ambient reflect",
];

/// Sites that are waits; the passes come after them.
const WAITS: usize = 1;

/// A pass of ours the card's time is told for (`begin` and `end` around it
/// in its own list).
#[derive(Clone, Copy)]
pub(crate) enum PassSite {
    /// The hash passes after ranges were sent up, all of a submission's.
    Hash,
    /// The compare passes after the lists, all of a submission's.
    Compare,
    AmbientKeep,
    AmbientMean,
    AmbientPlace,
    AmbientGather,
    AmbientSmooth,
    AmbientTypical,
    AmbientRaise,
    AmbientAir,
    AmbientReflect,
}

/// The pair a [`begin`] stamped, for [`end`].
pub(crate) struct Mark(usize);

/// The card's clock, written into `list` now: the start of a pass of ours.
/// The pair is told apart by its site in the same ring as the waits' and read
/// every five seconds; nothing is waited for and nothing but two stamps and
/// a resolve goes to the list. The time between the two includes whatever
/// the card still had to finish before the first (a stamp is written when
/// the commands before it are done) and, for passes that overlap, the
/// others'; it is a bound on the pass, not its own time to the microsecond.
///
/// None (nothing recorded) with the switch off, before the ring is warm, or
/// for a list that does not run on the host's direct queue, whose clock
/// may differ (`direct`: the caller says it does).
///
/// Thread: the caller's, in the list it is recording.
///
/// # Safety
///
/// `list` is open.
pub(crate) unsafe fn begin(list: &ID3D12GraphicsCommandList, site: PassSite, direct: bool) -> Option<Mark> {
    // The switch first.
    if !direct || !super::card_time::on() {
        return None;
    }
    let ring = ready()?;
    let at = CLAIMED.fetch_add(1, Ordering::AcqRel) as usize % PAIRS;
    SITE[at].store((WAITS + site as usize + 1) as u8, Ordering::Release);
    // SAFETY: the caller's open list, our heap and a slot inside it.
    unsafe { list.EndQuery(&ring.heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * at as u32) };
    Some(Mark(at))
}

/// The end of the pass [`begin`] stamped: the second stamp, and both
/// resolved into the read-back buffer.
///
/// # Safety
///
/// `list` is the open list `begin` was called on.
pub(crate) unsafe fn end(list: &ID3D12GraphicsCommandList, mark: Option<Mark>) {
    let (Some(Mark(at)), Some(ring)) = (mark, ready()) else { return };
    // SAFETY: the caller's open list, our heap and buffer: two slots inside
    // each, at the offsets the wait stamps use for the same slots.
    unsafe {
        list.EndQuery(&ring.heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * at as u32 + 1);
        list.ResolveQueryData(&ring.heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * at as u32, 2, &ring.back, 16 * at as u64);
    }
}

struct Ring {
    heap: ID3D12QueryHeap,
    back: ID3D12Resource,
    /// The read-back buffer's mapping (kept for good), the card's ticks.
    mapped: usize,
    allocator: ID3D12CommandAllocator,
    /// The stamp list of each query slot, made the first time it is used.
    lists: Vec<OnceLock<ID3D12CommandList>>,
    /// Making a list uses the one allocator, one at a time.
    making: Mutex<()>,
    /// Ticks a second of the direct queue.
    rate: u64,
    /// Every stamp list is made: the wait path may use the ring.
    warm: AtomicBool,
}

// SAFETY: free-threaded objects, and a mapping only read.
unsafe impl Send for Ring {}
// SAFETY: as above.
unsafe impl Sync for Ring {}

static RING: OnceLock<Option<Ring>> = OnceLock::new();

/// Pairs claimed since the start, and the site of each (0: none yet).
static CLAIMED: AtomicU64 = AtomicU64::new(0);
static SITE: [AtomicU8; PAIRS] = [const { AtomicU8::new(0) }; PAIRS];

/// Per site since the last line: waits read, ticks stood, the longest.
#[derive(Default, Clone, Copy)]
struct Sum {
    count: u64,
    ticks: u64,
    longest: u64,
}

struct Window {
    /// The pairs before this one are read.
    read: u64,
    sums: [Sum; SITES.len()],
    /// Pairs the card had not written when read, or the ring wrapped over.
    lost: u64,
}

static WINDOW: Mutex<Window> = Mutex::new(Window { read: 0, sums: [Sum { count: 0, ticks: 0, longest: 0 }; SITES.len()], lost: 0 });

/// The ring, only once it exists and every stamp list is made.
fn ready() -> Option<&'static Ring> {
    RING.get()?.as_ref().filter(|r| r.warm.load(Ordering::Acquire))
}

static STARTED: AtomicBool = AtomicBool::new(false);

/// Starts making the ring and all its stamp lists on a thread of their own
/// (once). Called from a host list's start stamp, so only with the switch on.
pub(super) fn prepare() {
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new().name("victory-card-split".into()).spawn(|| {
        let ring = RING.get_or_init(make).as_ref();
        if let Some(ring) = ring {
            // A list that cannot be made leaves the ring cold: no stamps.
            if (0..ring.lists.len()).all(|slot| ring.list(slot).is_some()) {
                ring.warm.store(true, Ordering::Release);
            }
        }
    });
}

fn make() -> Option<Ring> {
    let host = host()?;
    let slots = 2 * PAIRS as u32;
    let mut heap: Option<ID3D12QueryHeap> = None;
    let mut back: Option<ID3D12Resource> = None;
    let readback = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: u64::from(slots) * 8,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    // SAFETY: plain object creation and queries on our device and queue; a
    // mapping of a read-back buffer made here, kept as long as the buffer.
    unsafe {
        host.device
            .CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: slots, NodeMask: 0 }, &mut heap)
            .ok()?;
        host.device
            .CreateCommittedResource(&readback, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back)
            .ok()?;
        let (heap, back) = (heap?, back?);
        let mut data = std::ptr::null_mut();
        back.Map(0, None, Some(&mut data)).ok()?;
        let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).ok()?;
        let rate = host.queue.GetTimestampFrequency().ok().filter(|&f| f > 0)?;
        Some(Ring {
            heap,
            back,
            mapped: data as usize,
            allocator,
            lists: (0..slots).map(|_| OnceLock::new()).collect(),
            making: Mutex::new(()),
            rate,
            warm: AtomicBool::new(false),
        })
    }
}

impl Ring {
    /// The closed list that stamps `slot` and resolves it to the buffer.
    fn list(&self, slot: usize) -> Option<&ID3D12CommandList> {
        if let Some(list) = self.lists[slot].get() {
            return Some(list);
        }
        let _one = self.making.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(list) = self.lists[slot].get() {
            return Some(list);
        }
        let device = &host()?.device;
        // SAFETY: a list made on our allocator under `making`, closed before
        // the next is made; our heap and buffer, slots inside both.
        let made = unsafe {
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &self.allocator, None).ok()?;
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, slot as u32);
            list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, slot as u32, 1, &self.back, slot as u64 * 8);
            list.Close().ok()?;
            list.cast::<ID3D12CommandList>().ok()?
        };
        Some(self.lists[slot].get_or_init(|| made))
    }

    /// What the card wrote to `slot` (0 if it has not).
    fn ticks(&self, slot: usize) -> u64 {
        // SAFETY: the mapping holds `2 * PAIRS` aligned eight-byte slots; the
        // card writes them, a torn read of a stamp in flight reads as not
        // yet written or as a value that fails the checks in `read`.
        unsafe { std::ptr::read_volatile((self.mapped as *const u64).add(slot)) }
    }
}

/// `queue.Wait(fence, value)`, with the card's own stamp before it and after
/// it when the switch is on and the queue is the host's direct queue.
///
/// Thread: the caller's, in the locks it already holds for the wait.
///
/// # Safety
///
/// As `ID3D12CommandQueue::Wait`: live objects of one device.
pub(super) unsafe fn wait(queue: &ID3D12CommandQueue, site: WaitSite, fence: &ID3D12Fence, value: u64) -> windows::core::Result<()> {
    // The switch first: nothing else is touched with it off.
    if !super::card_time::on() {
        // SAFETY: the caller's.
        return unsafe { queue.Wait(fence, value) };
    }
    let stamped = (|| {
        let host = host()?;
        if queue.as_raw() != host.queue.as_raw() {
            return None;
        }
        // Warm: every list exists, so none is made here and the claim below
        // cannot fail half way.
        let ring = ready()?;
        let pair = CLAIMED.fetch_add(1, Ordering::AcqRel);
        let at = pair as usize % PAIRS;
        let (before, after) = (ring.lists[2 * at].get()?, ring.lists[2 * at + 1].get()?);
        SITE[at].store(site as u8 + 1, Ordering::Release);
        Some((before, after))
    })();
    let Some((before, after)) = stamped else {
        // SAFETY: the caller's.
        return unsafe { queue.Wait(fence, value) };
    };
    // SAFETY: closed lists of ours, sent on the queue the wait goes to, in
    // order: the first runs when the queue reaches this point, the second
    // when the wait has been released.
    unsafe {
        queue.ExecuteCommandLists(&[Some(before.clone())]);
        let waited = queue.Wait(fence, value);
        queue.ExecuteCommandLists(&[Some(after.clone())]);
        waited
    }
}

/// Reads the pairs the card has run since the last line into the window.
fn drain(window: &mut Window) {
    let Some(ring) = RING.get().and_then(Option::as_ref) else { return };
    drain_with(window, CLAIMED.load(Ordering::Acquire), &SITE, |slot| ring.ticks(slot));
}

/// `drain` over `claimed` pairs, the ticks of a slot read by `ticks`.
fn drain_with(window: &mut Window, claimed: u64, sites: &[AtomicU8], ticks: impl Fn(usize) -> u64) {
    let upto = claimed.saturating_sub(FRESH);
    // A ring that wrapped over what was not read.
    let first = window.read.max(claimed.saturating_sub(PAIRS as u64 - FRESH));
    window.lost += first - window.read;
    for pair in first..upto {
        let at = pair as usize % PAIRS;
        let (from, to) = (ticks(2 * at), ticks(2 * at + 1));
        let site = sites[at].load(Ordering::Acquire);
        // A stamp the card never wrote reads 0; a stale one of an earlier
        // lap reads before the other; neither is a wait of this pair.
        if site == 0 || from == 0 || to < from {
            window.lost += 1;
            continue;
        }
        let sum = &mut window.sums[usize::from(site - 1)];
        sum.count += 1;
        sum.ticks += to - from;
        sum.longest = sum.longest.max(to - from);
        // Zero the site so a lap that finds the slot unwritten is lost, not
        // counted twice.
        sites[at].store(0, Ordering::Release);
    }
    window.read = upto.max(window.read);
}

/// The periodic line, with what `card_time` saw of the direct queue in the
/// same five seconds: `busy_ms` its lists' union and `span_ms` from the first
/// start to the last end (both over the window, not a frame). Nothing is
/// printed with no wait read.
pub(crate) fn line(frames: f64, direct: Option<(f64, f64)>) {
    let Some(ring) = RING.get().and_then(Option::as_ref) else { return };
    let taken = {
        let mut window = WINDOW.lock().unwrap_or_else(|e| e.into_inner());
        drain(&mut window);
        let sums = std::mem::take(&mut window.sums);
        let lost = std::mem::take(&mut window.lost);
        (sums, lost)
    };
    let (sums, lost) = taken;
    if sums.iter().all(|s| s.count == 0) && lost == 0 {
        return;
    }
    let frames = frames.max(1.0);
    let ms = |ticks: u64| ticks as f64 * 1e3 / ring.rate as f64;
    let stood: f64 = sums[..WAITS].iter().map(|s| ms(s.ticks)).sum();
    let by_site = |range: std::ops::Range<usize>| -> Vec<String> {
        range
            .filter(|&i| sums[i].count > 0 || i < WAITS)
            .map(|i| {
                let s = &sums[i];
                format!(
                    "{} {:.2} ms in {:.1} runs (the longest {:.2} ms)",
                    SITES[i],
                    ms(s.ticks) / frames,
                    s.count as f64 / frames,
                    ms(s.longest)
                )
            })
            .collect()
    };
    let split = match direct {
        Some((busy, span)) if span > 0.0 => format!(
            "of {:.1} ms between the first list start and the last end: our lists {:.1} ms, standing in our CPU-fence waits {:.1} ms, \
             the rest {:.1} ms (idle, or lists nobody stamps: card steps, handoffs)",
            span / frames,
            busy / frames,
            stood / frames,
            (span - busy - stood).max(0.0) / frames
        ) + &if stood + busy > span {
            format!(
                "; the lists and the waits overshoot the span by {:.1} ms (a wait outside the lists' first start to last end)",
                (busy + stood - span) / frames
            )
        } else {
            String::new()
        },
        _ => format!("standing in our CPU-fence waits {:.1} ms (no host list time in this window)", stood / frames),
    };
    let lost_note = if lost > 0 { format!("; {lost} stamps not read (ring wrapped or stamp not written)") } else { String::new() };
    tracing::info!(
        "the card's time split, direct queue, per frame (VICTORY_GPU_TIMING_LISTS): {split}; the waits: {}{lost_note}",
        by_site(0..WAITS).join(", ")
    );
    let passes = by_site(WAITS..SITES.len());
    if !passes.is_empty() {
        tracing::info!(
            "our own passes on the direct queue, per frame, each between its own two stamps in its list (a bound: it includes what the card still had to finish before the first stamp, and passes that overlap; the compute queue's are not stamped) (VICTORY_GPU_TIMING_LISTS): {}",
            passes.join(", ")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sites() -> Vec<AtomicU8> {
        (0..PAIRS).map(|_| AtomicU8::new(0)).collect()
    }

    fn fresh() -> Window {
        Window { read: 0, sums: [Sum::default(); SITES.len()], lost: 0 }
    }

    #[test]
    fn one_lap_counts_the_pairs_before_the_fresh_ones() {
        let sites = sites();
        for s in sites.iter().take(300) {
            s.store(1, Ordering::Relaxed);
        }
        let mut w = fresh();
        // every pair stood 10 ticks
        drain_with(&mut w, 300, &sites, |slot| if slot % 2 == 0 { 100 } else { 110 });
        assert_eq!(w.sums[0].count, 300 - FRESH);
        assert_eq!(w.sums[0].ticks, 10 * (300 - FRESH));
        assert_eq!(w.sums[0].longest, 10);
        assert_eq!(w.lost, 0);
        assert_eq!(w.read, 300 - FRESH);
    }

    #[test]
    fn a_wrapped_ring_loses_what_was_overwritten() {
        let sites = sites();
        for s in &sites {
            s.store(1, Ordering::Relaxed);
        }
        let mut w = fresh();
        let claimed = PAIRS as u64 + 1000;
        drain_with(&mut w, claimed, &sites, |slot| if slot % 2 == 0 { 5 } else { 9 });
        let first = claimed - (PAIRS as u64 - FRESH);
        assert_eq!(w.lost, first);
        assert_eq!(w.sums[0].count, (claimed - FRESH) - first);
    }

    #[test]
    fn a_stale_or_unwritten_slot_is_lost_not_counted() {
        let sites = sites();
        for s in sites.iter().take(200) {
            s.store(1, Ordering::Relaxed);
        }
        let mut w = fresh();
        // pair 0: never written; pair 1: after before before; the rest fine
        drain_with(&mut w, 200, &sites, |slot| match slot {
            0 | 1 => 0,
            2 => 50,
            3 => 40,
            s if s % 2 == 0 => 10,
            _ => 20,
        });
        assert_eq!(w.lost, 2);
        assert_eq!(w.sums[0].count, (200 - FRESH) - 2);
        // a lost pair's site stays set; a counted one is zeroed
        assert_eq!(sites[1].load(Ordering::Relaxed), 1);
        assert_eq!(sites[2].load(Ordering::Relaxed), 0);
    }
}
