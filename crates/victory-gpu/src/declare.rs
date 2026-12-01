//! Which of the bytes of a copy that "shaders may write" shaders can write
//! at all (`VICTORY_DECLARE_BOUND`), and a census of what the declared
//! ranges hold (`VICTORY_DECLARE_CENSUS`, diagnostics builds).
//!
//! Where the bytes are: a copy of the title's 174 MB graphics heap lives on
//! the card, with its CPU side in PC memory. The world declares views of the
//! whole heap as written by shaders, dozens of times a frame, so every page
//! of it counts as "under writes in flight" while a flight is in the air:
//! the title's constant rings in the same buffer are then merged page by
//! page under the flights (`Shadow::merge_under_writes_with`) and compared
//! after them (`card_back`), though no shader ever writes them. The bytes
//! that move are the same ones as before; the cost is in the looking.
//!
//! What this adds: the title says how each of its allocations may be reached
//! (the console's protection bits: 0x1000, 0x4000 and 0x8000 are the GPU's
//! read, execute and execute-read access, 0x2000 and 0x10000 its read-write
//! access; 0x400 and 0x200 are the CPU's write-combined and uncached bits). An
//! allocation the GPU can only read cannot hold what a shader wrote, so its
//! bytes are left out of the ranges "under writes": the refresh takes them as
//! it takes any copy's bytes. That the bits are those was worked out from
//! two classes the runs name (0x2404 is written by shaders, 0x8404 is not), a
//! reading of the console's documented bit names that the headers on this
//! machine do not repeat: a guess, which the miss counter below tests.
//!
//! What stays as it was: the compare after a flight still covers the whole
//! declared range. It is the miss detector: a byte a flight changed in a
//! class we said shaders do not write is counted ([`miss`]) and merged into
//! title memory as before.
//!
//! Threads: the registry is written by the title's threads when they
//! allocate and free, read by the submitting and landing threads; the
//! census is written by all of them under one short lock.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, RwLock};

/// The protection bits by which the GPU can write (the console's "graphics"
/// read-write and execute-read-write).
const GPU_WRITE: u32 = 0x2000 | 0x1_0000;
/// The bits by which it can only read (read, execute, execute-read).
const GPU_READ: u32 = 0x1000 | 0x4000 | 0x8000;

/// Whether the ranges under flights' writes are cut to the bytes the title's
/// protections let shaders write (`VICTORY_DECLARE_BOUND=1`; off by default;
/// A/B-able with `VICTORY_AB=<s>,VICTORY_DECLARE_BOUND` in a diagnostics
/// build). For copies in the card's memory only. With it off every caller
/// takes its old path: the switch is the first thing each looks at.
///
/// The registry is fed whatever the switch says (xmem allocs and frees take
/// its write lock, a free looks at it), because `VICTORY_AB` flips the switch
/// live and the classes must be there when it does: that cost is small and
/// not behind the switch. With the switch on, the refresh holds a copy's CPU
/// side lock across its gaps (counted in the stats line) and the miss counter
/// does a compare pass under the landing's lock; both slow the B phase a bit.
///
/// Risk to the run (plausible, not verified): a title that reads or writes
/// through a class we call read-only (a protection changed after the
/// allocation, which is not followed here) would have its flights' writes
/// there overwritten by a refresh. The miss counter says how often the
/// compare after a flight found such a byte changed.
pub(crate) fn bound() -> bool {
    crate::asked_for!("VICTORY_DECLARE_BOUND")
}

/// Whether the census runs (`VICTORY_DECLARE_CENSUS=1`, diagnostics builds
/// only; read once). The counters below are all behind it.
pub(crate) fn census() -> bool {
    #[cfg(feature = "diagnostics")]
    {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("VICTORY_DECLARE_CENSUS").is_some_and(|v| v == "1"))
    }
    #[cfg(not(feature = "diagnostics"))]
    false
}

/// Whether the miss counter looks at what flights changed: with the census,
/// or with the switch.
pub(crate) fn counting() -> bool {
    census() || bound()
}

/// What the title asked of its allocations: start to (end, protection),
/// apart from one another, the later ask over the earlier.
static CLASSES: RwLock<BTreeMap<usize, (usize, u32)>> = RwLock::new(BTreeMap::new());

/// Bumped under the write lock of [`CLASSES`] whenever it changes. The hot
/// readers (a refresh asks about every range it takes, about 10k a frame
/// from every thread) look at this counter and at a per-thread snapshot of
/// the read-only parts, and take the lock only after a change: one shared
/// lock word that all threads read would be a cache line they fight over.
static GENERATION: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// This thread's snapshot of the read-only parts, apart, sorted and
    /// merged where they touch, with the generation it was made at.
    static SNAPSHOT: std::cell::RefCell<(u64, std::sync::Arc<Vec<(usize, usize)>>)> =
        std::cell::RefCell::new((u64::MAX, std::sync::Arc::new(Vec::new())));
}

/// The parts of memory noted as read-only for the GPU, from this thread's
/// snapshot (made again if the registry changed since).
fn read_only_ranges() -> std::sync::Arc<Vec<(usize, usize)>> {
    let now = GENERATION.load(std::sync::atomic::Ordering::Acquire);
    SNAPSHOT.with(|cell| {
        let mut cell = cell.borrow_mut();
        if cell.0 != now {
            let all = CLASSES.read().unwrap_or_else(|e| e.into_inner());
            // The generation is bumped under the write lock, so under this
            // read lock it is the one the map below belongs to.
            let at = GENERATION.load(std::sync::atomic::Ordering::Acquire);
            let mut out: Vec<(usize, usize)> = Vec::new();
            for (&k, &(end, protect)) in all.iter() {
                if !read_only(protect) {
                    continue;
                }
                match out.last_mut() {
                    Some(last) if last.1 == k => last.1 = end,
                    _ => out.push((k, end)),
                }
            }
            *cell = (at, std::sync::Arc::new(out));
        }
        cell.1.clone()
    })
}

fn read_only(protect: u32) -> bool {
    protect & GPU_READ != 0 && protect & GPU_WRITE == 0
}

/// The title asked for `[at, at + len)` with console protection `protect`
/// (0: nothing said, which counts as writable).
pub fn title_memory_protection(at: usize, len: usize, protect: u32) {
    if len == 0 || protect == 0 {
        return;
    }
    let end = at.saturating_add(len);
    let mut all = CLASSES.write().unwrap_or_else(|e| e.into_inner());
    cut(&mut all, at, end);
    all.insert(at, (end, protect));
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
}

/// The title gave up `[at, end)`: what was noted of it is no more.
pub(crate) fn protection_freed(at: usize, end: usize) {
    if end <= at {
        return;
    }
    let mut all = CLASSES.write().unwrap_or_else(|e| e.into_inner());
    if all.is_empty() {
        return;
    }
    cut(&mut all, at, end);
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
}

/// Whether anything is noted (for the caller to skip a look at the
/// allocation's end).
pub(crate) fn any() -> bool {
    !CLASSES.read().unwrap_or_else(|e| e.into_inner()).is_empty()
}

/// Takes `[at, end)` out of the entries, keeping what is left of those that
/// reach out of it.
fn cut(all: &mut BTreeMap<usize, (usize, u32)>, at: usize, end: usize) {
    let hit: Vec<(usize, (usize, u32))> = all
        .range(..end)
        .rev()
        .take_while(|(_, v)| v.0 > at)
        .map(|(&k, &v)| (k, v))
        .collect();
    for (start, (to, protect)) in hit {
        all.remove(&start);
        if start < at {
            all.insert(start, (at, protect));
        }
        if to > end {
            all.insert(end, (to, protect));
        }
    }
}

/// The protection noted at `address`, 0 if none.
pub(crate) fn class_at(address: usize) -> u32 {
    let all = CLASSES.read().unwrap_or_else(|e| e.into_inner());
    all.range(..=address).next_back().filter(|(_, v)| v.0 > address).map_or(0, |(_, v)| v.1)
}

/// The parts of `[from, to)` that lie in memory the GPU can only read.
fn read_only_in(from: usize, to: usize) -> Vec<(usize, usize)> {
    let ranges = read_only_ranges();
    let first = ranges.partition_point(|r| r.1 <= from);
    ranges[first..]
        .iter()
        .take_while(|r| r.0 < to)
        .map(|&(a, b)| (a.max(from), b.min(to)))
        .filter(|r| r.0 < r.1)
        .collect()
}

/// Whether all of `[from, to)` lies in memory the GPU can only read (no
/// allocation: for the questions asked ten thousand times a frame).
pub(crate) fn all_read_only(from: usize, to: usize) -> bool {
    let ranges = read_only_ranges();
    let first = ranges.partition_point(|r| r.1 <= from);
    ranges.get(first).is_some_and(|r| r.0 <= from && r.1 >= to)
}

/// `ranges` less the parts that lie in memory the GPU can only read: what
/// shaders may write of them. Ranges nothing is noted of stay whole.
pub(crate) fn shader_writable(ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    // Nothing noted read-only (or no range): the ranges as they are.
    if ranges.is_empty() || read_only_ranges().is_empty() {
        return ranges;
    }
    let mut out = Vec::with_capacity(ranges.len());
    for (from, to) in ranges {
        let mut at = from;
        for (a, b) in read_only_in(from, to) {
            if a > at {
                out.push((at, a));
            }
            at = at.max(b);
        }
        if at < to {
            out.push((at, to));
        }
    }
    out
}

// The census. All of it per window of the frame-rate line, taken by `line`.

/// 0 pages looked at under flights (a), 1 of them with a shader write landed
/// in the last 600 frames, 2 fill sources seen by the card steps' plan (b),
/// 3 of them landed lately, 4 pieces fetched (c's total), 5 of those changed
/// outside the 64 KiB granules already changed (after the warm-up), 6 pieces
/// fetched in granules that no shader write landed in lately, 7 bytes the
/// compare found changed in memory called read-only (the misses), 8 such
/// compares, 9 bytes of the compare's changes in all, 10 pages under flights
/// in memory called read-only (what the switch leaves out), 11 nanoseconds
/// the refresh held the CPU side's lock (`Shadow::update`, the landing
/// thread's lock), 12 refreshes that held it.
static COUNT: [AtomicU64; 13] = [const { AtomicU64::new(0) }; 13];

/// Of `Shadow::update` with the switch on: a refresh held the CPU side's lock
/// for `nanos` (the landing waits that long when it wants the same lock).
pub(crate) fn held_side(nanos: u64) {
    COUNT[11].fetch_add(nanos, Relaxed);
    COUNT[12].fetch_add(1, Relaxed);
}

/// How far back a shader write counts as landed lately, in frames.
const LATELY: u64 = 600;

/// The granules (64 KiB) a flight changed so far, and the frame the census
/// began at (for the warm-up).
static CHANGED: Mutex<Option<(u64, std::collections::HashSet<usize>)>> = Mutex::new(None);

/// A big copy's census by 64 KiB block of title memory: bytes sent up, bytes
/// and pieces fetched, constant buffer reads, whether the block was in a
/// range under flights.
#[derive(Default, Clone, Copy)]
struct Block {
    sent: u64,
    fetched: u64,
    fetches: u32,
    cbv: u32,
}

static BLOCKS: Mutex<BTreeMap<usize, Block>> = Mutex::new(BTreeMap::new());

/// Copies this big or bigger are the heap the census is about.
const BIG: u64 = 64 << 20;

fn block(address: usize, f: impl FnOnce(&mut Block)) {
    let mut all = BLOCKS.lock().unwrap_or_else(|e| e.into_inner());
    f(all.entry(address / 65536).or_default());
}

/// Of a pass over the pages of `[at, at + len)` that flights' declared
/// writes cover: `pages` of them looked at (a).
pub(crate) fn under_pages(pages: impl Iterator<Item = usize>) {
    if !census() {
        return;
    }
    let (mut n, mut landed, mut ro) = (0u64, 0u64, 0u64);
    for page in pages {
        n += 1;
        landed += u64::from(crate::watch::landed_lately(page * 4096, 4096, LATELY));
        ro += u64::from(read_only(class_at(page * 4096)));
    }
    COUNT[0].fetch_add(n, Relaxed);
    COUNT[1].fetch_add(landed, Relaxed);
    COUNT[10].fetch_add(ro, Relaxed);
}

/// Of the card steps' plan: a fill's source `[src, src + len)` (b).
pub(crate) fn fill_source(src: usize, len: usize) {
    if !census() {
        return;
    }
    COUNT[2].fetch_add(1, Relaxed);
    COUNT[3].fetch_add(u64::from(crate::watch::landed_lately(src, len, LATELY)), Relaxed);
}

/// Of `card_back`: a piece `[at, at + len)` of title memory the compare
/// flagged and the card gave back (c).
pub(crate) fn fetched(shadow_len: u64, at: usize, len: usize) {
    if !census() {
        return;
    }
    COUNT[4].fetch_add(1, Relaxed);
    let frame = crate::frame::current();
    let new = {
        let mut seen = CHANGED.lock().unwrap_or_else(|e| e.into_inner());
        let (first, set) = seen.get_or_insert_with(|| (frame, Default::default()));
        let warm = frame >= *first + LATELY;
        let new = (at / 65536..=(at + len.max(1) - 1) / 65536).fold(false, |all, g| set.insert(g) | all);
        new && warm
    };
    COUNT[5].fetch_add(u64::from(new), Relaxed);
    if !crate::watch::landed_lately(at, len, LATELY) {
        COUNT[6].fetch_add(1, Relaxed);
    }
    if shadow_len >= BIG {
        block(at, |b| {
            b.fetched += len as u64;
            b.fetches += 1;
        });
    }
}

/// Of a big copy: `bytes` at title address `at` were noted to go up to the
/// card.
pub(crate) fn sent(shadow_len: u64, at: usize, bytes: usize) {
    if shadow_len >= BIG && census() {
        block(at, |b| b.sent += bytes as u64);
    }
}

/// A draw's constant buffer at `at` is read in a host copy on the
/// card.
pub(crate) fn constants_read(at: usize) {
    if census() {
        block(at, |b| b.cbv += 1);
    }
}

/// Of the merge of a fetched piece: the card's bytes `gpu` against the CPU
/// side's `held`, both at title address `at`, in a stretch no send explains
/// (not dirty, not sent after the fetch). A byte that differs there in
/// memory called read-only is a miss: shaders wrote what was said they do
/// not.
pub(crate) fn miss(at: usize, gpu: &[u8], held: &[u8]) {
    let n = gpu.len().min(held.len());
    COUNT[8].fetch_add(1, Relaxed);
    let differ = |a: usize, b: usize| gpu[a..b].iter().zip(&held[a..b]).filter(|(g, h)| g != h).count() as u64;
    COUNT[9].fetch_add(differ(0, n), Relaxed);
    let mut missed = 0;
    for (a, b) in read_only_in(at, at + n) {
        missed += differ(a - at, b - at);
    }
    if missed > 0 {
        COUNT[7].fetch_add(missed, Relaxed);
        static SAID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if SAID.fetch_add(1, Relaxed) < 8 {
            tracing::warn!(
                at = format_args!("{at:#x}"),
                bytes = missed,
                protection = format_args!("{:#x}", class_at(at)),
                id = "E-GPU-DECLARE-FLIGHT-CHANGED-BYTES-MEMORY",
                "a flight changed bytes of memory the title's protection says shaders cannot write (VICTORY_DECLARE_BOUND)"
            );
        }
    }
}

/// For the frame-rate line (diagnostics builds' only; the miss warning above
/// also runs in a player build with the switch).
#[cfg_attr(not(feature = "diagnostics"), allow(dead_code))]
pub(crate) fn line(frames: f64) {
    if !census() && !bound() {
        return;
    }
    let c: Vec<u64> = COUNT.iter().map(|c| c.swap(0, Relaxed)).collect();
    let f = frames.max(1.0);
    let pct = |a: u64, b: u64| if b == 0 { 0.0 } else { 100.0 * a as f64 / b as f64 };
    tracing::info!(
        "declared writes (VICTORY_DECLARE_BOUND={}, census {}), per frame: (a) {:.0} title-written pages under flights, {:.1} % with a shader write landed in 600 frames, {:.0} of them in read-only classes; \
         (b) {:.1} fill sources, {:.1} % landed lately; (c) {:.1} pieces fetched, {:.2} in granules not changed before (after warm-up), {:.1} in granules nothing landed in lately; \
         misses: {:.0} bytes in read-only classes of {:.0} changed, in {:.0} compares;          refreshes holding the CPU side's lock: {:.1} a frame, {:.3} ms a frame held",
        u8::from(bound()),
        u8::from(census()),
        c[0] as f64 / f,
        pct(c[1], c[0]),
        c[10] as f64 / f,
        c[2] as f64 / f,
        pct(c[3], c[2]),
        c[4] as f64 / f,
        c[5] as f64 / f,
        c[6] as f64 / f,
        c[7] as f64 / f,
        c[9] as f64 / f,
        c[8] as f64 / f,
        c[12] as f64 / f,
        c[11] as f64 / f / 1e6,
    );
    if !census() {
        return;
    }
    // By class of the big copy: blocks, MB sent up, MB and pieces fetched,
    // constant buffer reads, blocks with both a send and a fetch.
    let blocks = std::mem::take(&mut *BLOCKS.lock().unwrap_or_else(|e| e.into_inner()));
    let mut by_class: BTreeMap<u32, (u64, u64, u64, u64, u64, u64)> = BTreeMap::new();
    let mut both: Vec<(usize, Block)> = Vec::new();
    for (&b, v) in &blocks {
        let e = by_class.entry(class_at(b * 65536)).or_default();
        e.0 += 1;
        e.1 += v.sent;
        e.2 += v.fetched;
        e.3 += u64::from(v.fetches);
        e.4 += u64::from(v.cbv);
        if v.sent > 0 && v.fetches > 0 {
            e.5 += 1;
            both.push((b, *v));
        }
    }
    let mb = |n: u64| n as f64 / f / (1 << 20) as f64;
    for (class, e) in &by_class {
        tracing::info!(
            "declared writes census, big copy by 64 KiB block, protection {class:#x}: {:.0} blocks, {:.2} MB sent, {:.2} MB in {:.1} fetches, {:.0} constant buffer reads, {:.1} blocks both sent and fetched, per frame",
            e.0 as f64 / f,
            mb(e.1),
            mb(e.2),
            e.3 as f64 / f,
            e.4 as f64 / f,
            e.5 as f64 / f,
        );
    }
    both.sort_by_key(|(_, v)| std::cmp::Reverse(v.sent.min(v.fetched)));
    for (b, v) in both.iter().take(3) {
        tracing::info!(
            "declared writes census, a block both sent and fetched over the window: {:#x}, protection {:#x}, {} KB sent, {} KB in {} fetches, {} constant buffer reads",
            b * 65536,
            class_at(b * 65536),
            v.sent >> 10,
            v.fetched >> 10,
            v.fetches,
            v.cbv
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_is_the_gpu_reading_alone() {
        assert!(read_only(0x8404));
        assert!(!read_only(0x2404));
        assert!(!read_only(0x4));
        assert!(!read_only(0x1_2000 | 0x8000));
    }

    #[test]
    fn snapshot_follows_the_registry() {
        // addresses far from anything else a test in this binary notes
        let base = 0x7f00_0000_0000usize;
        title_memory_protection(base, 0x4000, 0x2404);
        title_memory_protection(base + 0x4000, 0x4000, 0x8404);
        title_memory_protection(base + 0x8000, 0x4000, 0x8404);
        // the two read-only entries touch and merge
        assert!(all_read_only(base + 0x4000, base + 0xc000));
        assert!(!all_read_only(base + 0x3000, base + 0x5000));
        assert_eq!(read_only_in(base, base + 0xc000), vec![(base + 0x4000, base + 0xc000)]);
        let out = shader_writable(vec![(base + 0x2000, base + 0xe000)]);
        assert_eq!(out, vec![(base + 0x2000, base + 0x4000), (base + 0xc000, base + 0xe000)]);
        protection_freed(base, base + 0x10000);
        assert!(!all_read_only(base + 0x4000, base + 0x8000));
        assert_eq!(shader_writable(vec![(base, base + 0x1000)]), vec![(base, base + 0x1000)]);
    }

    #[test]
    fn later_asks_cut_earlier_ones() {
        let mut all = BTreeMap::new();
        all.insert(0x1000usize, (0x9000usize, 0x2404u32));
        cut(&mut all, 0x3000, 0x5000);
        all.insert(0x3000, (0x5000, 0x8404));
        assert_eq!(all.get(&0x1000), Some(&(0x3000, 0x2404)));
        assert_eq!(all.get(&0x5000), Some(&(0x9000, 0x2404)));
        assert_eq!(all.len(), 3);
    }
}
