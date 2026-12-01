//! Where a long wait for the card goes (`VICTORY_CARD_STALL_TIME=1`, read in
//! [`on`]; diagnostics builds only, off by default).
//!
//! In long frames two waits of ours that should take a few milliseconds
//! stood tens or hundreds: the relay's fetch of card copies' pieces on its
//! own copy queue (about 41 ms in 25 long frames, 3.3 ms a frame on average)
//! and the card-awake thread's wait for a dispatch of one group of 64
//! threads (402 ms in 8 frames, stutter60e-1128-0154). Neither has a wait of
//! the card in front of it. So either the card did not start them (the
//! system starts a queue's work only once every mapping asked for so far is
//! done, which new memory and residency feed), or it ran them slowly, or it
//! ran them on time and the thread heard late. A pair of timestamps around
//! the work tells the three apart: the wait is cut, by the PC's counter,
//! into the time before the work began on the card, the time it ran, the
//! time after its end the thread was still busy with work of its own beside
//! the wait (the relay looks through copies between the sending and the
//! wait), and the time from then until the waiting thread woke. Only the
//! last is a late wake-up; the one before it is our own CPU.
//!
//! With the switch on, also counted: the calls of `UpdateTileMappings` and
//! their CPU time (`memory.rs` `flush_tile_maps`, `tiles.rs`). Every one of
//! them goes on the drawing queue the frame's lists use, so a frame with many
//! of them is where a later step would move them to a queue of their own.
//! With the current launchers (`VICTORY_BVH_ONE_ARENA` and
//! `VICTORY_LEVELS_ON_DEMAND` off) they read 0.
//!
//! With it off nothing is made, recorded or counted: the lists and waits are
//! the ones they were.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// `VICTORY_CARD_STALL_TIME=1`, in a diagnostics build: the timing above.
/// It joins `VICTORY_AB`, so what it needs is made the first time it is on,
/// not when its owner is made.
pub(crate) fn on() -> bool {
    cfg!(feature = "diagnostics") && crate::asked_for!("VICTORY_CARD_STALL_TIME")
}

/// The PC's counter now.
pub(crate) fn now() -> u64 {
    let mut count = 0;
    // SAFETY: a valid out pointer.
    unsafe { windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut count) };
    count as u64
}

pub(crate) fn ticks_per_us() -> f64 {
    static RATE: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *RATE.get_or_init(|| {
        let mut ticks = 0;
        // SAFETY: a valid out pointer.
        unsafe { windows_sys::Win32::System::Performance::QueryPerformanceFrequency(&mut ticks) };
        (ticks.max(1) as f64) / 1e6
    })
}

/// Which wait: the relay's fetch, the card-awake thread's.
pub(crate) const FETCH: usize = 0;
pub(crate) const AWAKE: usize = 1;

/// Since the last frame-rate line, by wait ([`FETCH`], [`AWAKE`]): waits,
/// then PC ticks before the work began on the card, while it ran, after its
/// end while the thread was still busy beside the wait, and from then until
/// the thread woke.
static SUMS: [[AtomicU64; 5]; 2] = [const { [const { AtomicU64::new(0) }; 5] }; 2];

/// Since the last frame-rate line, by wait: the longest, as its four parts
/// in PC ticks (they add up to it).
static LONGEST: Mutex<[[u64; 4]; 2]> = Mutex::new([[0; 4]; 2]);

/// Since the last frame-rate line: calls of `UpdateTileMappings` (all go on
/// the drawing queue), their microseconds, the longest.
static TILE_MAPS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A call of `UpdateTileMappings` took `us` microseconds of the caller's.
pub(crate) fn tile_mapped(us: u64) {
    TILE_MAPS[0].fetch_add(1, Ordering::Relaxed);
    TILE_MAPS[1].fetch_add(us, Ordering::Relaxed);
    TILE_MAPS[2].fetch_max(us, Ordering::Relaxed);
}

/// A wait of kind `wait` from `from` to `woke` (PC ticks) for work that ran
/// on the card from `began` to `ended` (PC ticks, `None` when the stamps were
/// not there). Until `free` the thread did work of its own beside the wait
/// (`from` when it did none), so it could not hear the card before then. The
/// wait is cut in four at the stamps and at `free`, all held inside it: what
/// of the thread's own work fell after the card's end is not booked as a
/// late wake-up.
pub(crate) fn waited(wait: usize, from: u64, free: u64, woke: u64, ran: Option<(u64, u64)>) {
    let woke = woke.max(from);
    let Some((began, ended)) = ran else {
        return;
    };
    let free = free.clamp(from, woke);
    let began = began.clamp(from, woke);
    let ended = ended.clamp(began, woke);
    let told_from = ended.max(free);
    let parts = [began - from, ended - began, told_from - ended, woke - told_from];
    let sums = &SUMS[wait];
    sums[0].fetch_add(1, Ordering::Relaxed);
    for (sum, part) in sums[1..].iter().zip(parts) {
        sum.fetch_add(part, Ordering::Relaxed);
    }
    let mut longest = LONGEST.lock().unwrap_or_else(|e| e.into_inner());
    if parts.iter().sum::<u64>() > longest[wait].iter().sum::<u64>() {
        longest[wait] = parts;
    }
}

/// The line of the frame-rate report, with `frames` frames in the window;
/// the counts start again.
pub(crate) fn report(frames: f64) {
    if !on() {
        return;
    }
    let ms = |ticks: u64| ticks as f64 / ticks_per_us() / 1000.0;
    let longest = std::mem::take(&mut *LONGEST.lock().unwrap_or_else(|e| e.into_inner()));
    let part = |wait: usize| {
        let s: Vec<u64> = SUMS[wait].iter().map(|s| s.swap(0, Ordering::Relaxed)).collect();
        let l = longest[wait];
        format!(
            "{:.1} waits, {:.2} ms: {:.2} before the work began on the card, {:.2} running, \
             {:.2} after it while the thread was busy beside the wait, {:.2} until we were told; \
             longest {:.1} ms ({:.1}/{:.1}/{:.1}/{:.1})",
            s[0] as f64 / frames,
            ms(s[1] + s[2] + s[3] + s[4]) / frames,
            ms(s[1]) / frames,
            ms(s[2]) / frames,
            ms(s[3]) / frames,
            ms(s[4]) / frames,
            ms(l.iter().sum()),
            ms(l[0]),
            ms(l[1]),
            ms(l[2]),
            ms(l[3]),
        )
    };
    let t: Vec<u64> = TILE_MAPS.iter().map(|t| t.swap(0, Ordering::Relaxed)).collect();
    tracing::info!(
        "card stall per frame (VICTORY_CARD_STALL_TIME=1): the relay's fetches {}; the card-awake dispatches {}; \
         {:.1} calls of UpdateTileMappings in {:.2} ms of the caller's, on the drawing queue the frame uses, longest {} us",
        part(FETCH),
        part(AWAKE),
        t[0] as f64 / frames,
        t[1] as f64 / 1000.0 / frames,
        t[2],
    );
}

/// A pair of timestamps a slot, written by lists of one queue into memory
/// the CPU reads, and the queue's clock to place them by.
#[derive(Clone)]
pub(crate) struct Stamps {
    heap: ID3D12QueryHeap,
    buffer: ID3D12Resource,
    /// The mapping of `buffer`: two tick counts a slot.
    back: usize,
    slots: u32,
    queue: ID3D12CommandQueue,
    /// The queue's ticks a second.
    frequency: u64,
}

// SAFETY: free-threaded D3D12 objects; `back` is a mapping that lives as long
// as `buffer` and is only read, after the card has written it.
unsafe impl Send for Stamps {}
// SAFETY: as above; nothing in it is changed after it is made.
unsafe impl Sync for Stamps {}

impl Stamps {
    /// For lists of type `kind` on `queue`, `slots` pairs. `None` when the
    /// queue reports no timestamps (a copy queue of a card without them, or
    /// a frequency it does not give); the waits are then left uncounted.
    pub(crate) fn make(device: &ID3D12Device, queue: &ID3D12CommandQueue, kind: D3D12_COMMAND_LIST_TYPE, slots: u32) -> Option<Self> {
        let made = Self::made(device, queue, kind, slots);
        if let Err(e) = &made {
            tracing::warn!(error = %e, kind = kind.0, id = "E-GPU-HOST-STALL-TIMESTAMPS-QUEUE-WAITS-CUT", "no timestamps on this queue: its waits are not cut (VICTORY_CARD_STALL_TIME)");
        }
        made.ok().flatten()
    }

    fn made(
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        kind: D3D12_COMMAND_LIST_TYPE,
        slots: u32,
    ) -> windows::core::Result<Option<Self>> {
        // SAFETY: plain queries and object creation; the mapping is of a
        // fresh buffer of `16 * slots` bytes, kept mapped while it lives.
        unsafe {
            let heap_type = if kind == D3D12_COMMAND_LIST_TYPE_COPY {
                let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS3::default();
                device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS3, (&raw mut options).cast(), size_of_val(&options) as u32)?;
                if !options.CopyQueueTimestampQueriesSupported.as_bool() {
                    tracing::info!("the copy queue reports no timestamps: the relay's fetches are not cut (VICTORY_CARD_STALL_TIME)");
                    return Ok(None);
                }
                D3D12_QUERY_HEAP_TYPE_COPY_QUEUE_TIMESTAMP
            } else {
                D3D12_QUERY_HEAP_TYPE_TIMESTAMP
            };
            let frequency = queue.GetTimestampFrequency()?;
            if frequency == 0 {
                return Ok(None);
            }
            let mut heap: Option<ID3D12QueryHeap> = None;
            device.CreateQueryHeap(
                &D3D12_QUERY_HEAP_DESC {
                    Type: heap_type,
                    Count: 2 * slots,
                    NodeMask: 0,
                },
                &mut heap,
            )?;
            let heap = heap.ok_or_else(windows::core::Error::empty)?;
            let mut buffer: Option<ID3D12Resource> = None;
            device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_READBACK,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                    Width: 16 * u64::from(slots),
                    Height: 1,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut buffer,
            )?;
            let buffer = buffer.ok_or_else(windows::core::Error::empty)?;
            let mut back = std::ptr::null_mut();
            buffer.Map(0, None, Some(&mut back))?;
            std::ptr::write_bytes(back.cast::<u8>(), 0, 16 * slots as usize);
            Ok(Some(Self {
                heap,
                buffer,
                back: back as usize,
                slots,
                queue: queue.clone(),
                frequency,
            }))
        }
    }

    /// Records the first stamp of `slot` into the open `list`, ahead of the
    /// work.
    pub(crate) fn begin(&self, list: &ID3D12GraphicsCommandList, slot: u32) {
        debug_assert!(slot < self.slots);
        // SAFETY: an open list of the queue's type; the slot is in the heap.
        unsafe { list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * slot) };
    }

    /// Records the second stamp of `slot` into the open `list`, behind the
    /// work, and has both written where [`Stamps::ran`] reads them.
    pub(crate) fn end(&self, list: &ID3D12GraphicsCommandList, slot: u32) {
        debug_assert!(slot < self.slots);
        // SAFETY: as in `begin`; the buffer holds two counts a slot.
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * slot + 1);
            list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 2 * slot, 2, &self.buffer, 16 * u64::from(slot));
        }
    }

    /// From when to when the work of `slot` ran, by the PC's counter. Once
    /// the card has run the list that recorded them, and before it is sent
    /// again. `None` when they are not there.
    pub(crate) fn ran(&self, slot: u32) -> Option<(u64, u64)> {
        if slot >= self.slots {
            return None;
        }
        // SAFETY: the mapping holds two counts a slot; the card wrote these
        // before the fence the caller waited for, and writes them again only
        // when the list is sent again. They are cleared, so a pair a later
        // list did not write is not read twice.
        let (began, ended) = unsafe {
            let at = (self.back as *mut u64).add(2 * slot as usize);
            let pair = (at.read_volatile(), at.add(1).read_volatile());
            at.write_volatile(0);
            at.add(1).write_volatile(0);
            pair
        };
        if began == 0 || ended < began {
            return None;
        }
        let (mut card, mut pc) = (0, 0);
        // SAFETY: plain query of a live queue.
        unsafe { self.queue.GetClockCalibration(&mut card, &mut pc) }.ok()?;
        let rate = ticks_per_us() * 1e6 / self.frequency as f64;
        let place = |ticks: u64| (pc as f64 + (ticks as f64 - card as f64) * rate).max(0.0) as u64;
        Some((place(began), place(ended)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
    use windows::core::Interface;

    /// Stamps around a list's work on a copy and a compute queue come back
    /// placed on the PC's counter, inside the time the list was on its way.
    #[test]
    fn stamps_come_back_on_the_pcs_counter() {
        let Some(host) = crate::host::host() else {
            return;
        };
        let device = &host.device;
        for kind in [D3D12_COMMAND_LIST_TYPE_COPY, D3D12_COMMAND_LIST_TYPE_COMPUTE] {
            // SAFETY: a queue, list, fence and event of the test's own; the
            // stamps are read after the fence says the list ran.
            unsafe {
                let queue: ID3D12CommandQueue = device
                    .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                        Type: kind,
                        ..Default::default()
                    })
                    .unwrap();
                let Some(stamps) = Stamps::make(device, &queue, kind, 1) else {
                    // A copy queue may have none; a compute queue always has.
                    assert_eq!(kind, D3D12_COMMAND_LIST_TYPE_COPY);
                    continue;
                };
                let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(kind).unwrap();
                let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, kind, &allocator, None).unwrap();
                stamps.begin(&list, 0);
                stamps.end(&list, 0);
                list.Close().unwrap();
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
                let event = CreateEventW(None, false, false, None).unwrap();
                let sent = now();
                queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
                queue.Signal(&fence, 1).unwrap();
                fence.SetEventOnCompletion(1, event).unwrap();
                WaitForSingleObject(event, INFINITE);
                let woke = now();
                let (began, ended) = stamps.ran(0).expect("stamps written");
                // A millisecond of slack for the calibration's rounding.
                let slack = (ticks_per_us() * 1000.0) as u64;
                assert!(began <= ended, "{kind:?}");
                assert!(began + slack >= sent && ended <= woke + slack, "{kind:?}: {sent} {began} {ended} {woke}");
                // Read once: a second read finds nothing.
                assert!(stamps.ran(0).is_none());
                let _ = windows::Win32::Foundation::CloseHandle(event);
            }
        }
    }

    /// A wait is cut at the stamps and where the thread's own work beside
    /// it ended, held inside it, and the parts add up to it; a wait without
    /// stamps is not counted.
    #[test]
    fn a_wait_is_cut_at_the_stamps() {
        let read = || -> Vec<u64> { SUMS[FETCH][1..].iter().map(|s| s.load(Ordering::Relaxed)).collect() };
        let before = SUMS[FETCH][0].load(Ordering::Relaxed);
        waited(FETCH, 100, 100, 200, None);
        assert_eq!(SUMS[FETCH][0].load(Ordering::Relaxed), before);
        let sums = read();
        // Began before the wait (a list the card ran early): no time before.
        waited(FETCH, 100, 100, 200, Some((90, 150)));
        let after = read();
        assert_eq!(after[0] - sums[0], 0);
        assert_eq!(after[1] - sums[1], 50);
        assert_eq!(after[2] - sums[2], 0);
        assert_eq!(after[3] - sums[3], 50);
        // Placed past the wake by the clock's rounding: held at the wake.
        waited(FETCH, 100, 100, 200, Some((160, 230)));
        let last = read();
        assert_eq!(last[0] - after[0], 60);
        assert_eq!(last[1] - after[1], 40);
        assert_eq!(last[2] - after[2], 0);
        assert_eq!(last[3] - after[3], 0);
        // The thread was busy beside the wait until 180, past the card's end
        // at 150: 30 of it is ours, only the 20 after is a late wake-up.
        waited(FETCH, 100, 180, 200, Some((110, 150)));
        let busy = read();
        assert_eq!(busy[0] - last[0], 10);
        assert_eq!(busy[1] - last[1], 40);
        assert_eq!(busy[2] - last[2], 30);
        assert_eq!(busy[3] - last[3], 20);
        // Its own work ended before the card's: none of it is booked.
        waited(FETCH, 100, 120, 200, Some((110, 150)));
        let early = read();
        assert_eq!(early[2] - busy[2], 0);
        assert_eq!(early[3] - busy[3], 50);
    }
}
