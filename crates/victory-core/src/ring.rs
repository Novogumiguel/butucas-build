//! The allocator oracle for the title's constant chunks (`VICTORY_NATIVE_RING`; off without it).
//!
//! The title carves per-thread constants out of 128 KiB chunks of its R2 region with a bump allocator
//! whose top moves down (allocator object: +0x88 current chunk record, +0x90 top, +0x98 bytes left;
//! chunk record: +0x10 base, +0x20 reference count). Two hooks in the title's code (installed by the
//! loader, facts in the title folder) tell this module when an allocator takes a new chunk and when a
//! chunk goes back to the pool (reference count zero). From them it knows, for every chunk, which bytes
//! the title has allocated (`[top, end)`) and which of those a copy to the card has already covered.
//!
//! Stage 2 uses it as a detector only: [`check`] is given the pages the write watch found rewritten
//! and says whether the oracle would have covered each one; the counts say how complete the oracle is.
//! Nothing here changes what the layer copies.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

const PAGE: usize = 4096;

/// Image offsets of the chunk size global (`[1475df1cc]`) and, in the allocator, of its fields.
const CHUNK_SIZE_RVA: usize = 0x75d_f1cc;
const A_RECORD: usize = 0x88;
const A_TOP: usize = 0x90;
const R_BASE: usize = 0x10;

struct Chunk {
    /// The title's record of the chunk (its reference count is at +0x20).
    record: usize,
    end: usize,
    top: usize,
    /// The allocator that carves it now; 0 once it moved on.
    owner: usize,
    free: bool,
    /// It was given back while an allocator still carved from it.
    recycled_current: bool,
    /// The title thread that took it (a thread records into one context).
    thread: u32,
    /// Host lists that referenced it since it was taken (diagnostics).
    lists: Vec<usize>,
    /// Stage 2: what the closes of lists have told the watch is written so far reaches down to here
    /// (the chunk's bytes from here to its end, less the tail node, were noted; starts at the end).
    noted_top: usize,
    /// Ranges a copy has covered since the chunk was taken (sorted, apart).
    sent: Vec<(usize, usize)>,
}

#[derive(Default)]
struct State {
    image: usize,
    chunks: BTreeMap<usize, Chunk>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// `[start, end)` of every chunk seen, for a cheap test without the lock.
static AREA: (AtomicUsize, AtomicUsize) = (AtomicUsize::new(usize::MAX), AtomicUsize::new(0));

/// Counts of [`check`]: calls, pages looked at, covered as new bump bytes, inside what a copy
/// covered already (a miss), below the top (not allocated), in a free chunk, in no chunk, torn tops.
static COUNTS: [AtomicU64; 33] = [const { AtomicU64::new(0) }; 33];
/// Stage 2 counters: closes that noted something, ranges noted, bytes noted, chunks compared when taken again,
/// bytes compared, compared chunks with a difference beyond node-sized runs.
const S_CLOSES: usize = 27;
const S_RANGES: usize = 28;
const S_BYTES: usize = 29;
const S_CHECKS: usize = 30;
const S_CHECK_BYTES: usize = 31;
const S_HITS: usize = 32;

/// Stage 2 (`VICTORY_NATIVE_RING=2`): the watch is told what the oracle knows, and does not guard the chunk area.
static ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The oracle's word is the watch's for the chunk area (stage 2 armed and not given up).
pub fn active() -> bool {
    ACTIVE.load(Relaxed)
}

/// Stage 2 on: called by the loader when every hook applied.
pub fn arm() {
    ACTIVE.store(true, Relaxed);
}

/// Stage 2 off for good (a check found a change the oracle did not copy). True for the first call.
pub fn trip() -> bool {
    ACTIVE.swap(false, Relaxed)
}

/// The judge: whether the host copy holds what title memory holds in `[from, to)`; set by the layer.
static CHECK: std::sync::OnceLock<fn(usize, usize) -> bool> = std::sync::OnceLock::new();

pub fn set_check(f: fn(usize, usize) -> bool) {
    let _ = CHECK.set(f);
}

/// One chunk in this many is compared when it is taken again (`VICTORY_RING_CHECK_EVERY`, default 4).
fn check_every() -> u64 {
    static N: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("VICTORY_RING_CHECK_EVERY").ok().and_then(|v| v.parse().ok()).unwrap_or(4).max(1))
}

/// Count of chunks compared that differed (for the layer's judge).
pub fn note_hit() {
    COUNTS[S_HITS].fetch_add(1, Relaxed);
}

/// The title thread closes a list: the ranges of its chunks (the bytes allocated since the last close, and the
/// tail node of a chunk not yet noted) that the watch is to count as written now. Bump goes down, so the range of a
/// chunk is `[top now, noted top)`. Called on the thread that recorded.
pub fn closed() -> Vec<(usize, usize)> {
    let me = current_thread();
    let mut out = Vec::new();
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = g.as_mut() else { return out };
    for (&base, c) in s.chunks.iter_mut() {
        if c.thread != me {
            continue;
        }
        let top = if c.owner != 0 {
            let record = read::<usize>(c.owner + A_RECORD);
            let top = read::<usize>(c.owner + A_TOP);
            if record == c.record && top >= base && top <= c.end { top } else { base }
        } else {
            c.top
        };
        let top = top.min(c.end - 24);
        if top < c.noted_top {
            out.push((top, c.noted_top));
            COUNTS[S_BYTES].fetch_add((c.noted_top - top) as u64, Relaxed);
            c.noted_top = top;
        }
    }
    if !out.is_empty() {
        COUNTS[S_CLOSES].fetch_add(1, Relaxed);
        COUNTS[S_RANGES].fetch_add(out.len() as u64, Relaxed);
    }
    out
}
/// Chunks by how many host lists referenced them (0, 1, 2, 3 or more): indices 15..19.
const BY_LISTS: usize = 15;
/// Host lists with references into the chunk area by how many threads' chunks they reference (0, 1, 2, 3 or more): 19..23.
const BY_THREADS: usize = 19;
/// Bytes referenced in the list's main thread's chunks, and in others'; reference calls.
const REF_OWN: usize = 23;
const REF_OTHER: usize = 24;
const REF_CALLS: usize = 25;
/// Reference calls over 1 MiB (whole copies refreshed, not references): left out.
const REF_WHOLE: usize = 26;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

// The title thread that closed the list the calling translating thread is working on (0: not known).
thread_local! {
    static CLOSER: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The calling thread translates a list that `closer` closed (0: it is done).
pub fn translating(closer: u32) {
    CLOSER.set(closer);
}

/// The calling thread's id.
pub fn thread_id() -> u32 {
    current_thread()
}

/// References into chunks of a thread other than the one that closed the list: bytes, calls, and the first few
/// (address, chunk's thread, closing thread).
static CROSS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
static CROSS_FIRST: Mutex<Vec<(usize, u32, u32)>> = Mutex::new(Vec::new());

fn current_thread() -> u32 {
    // SAFETY: a plain query of the calling thread.
    unsafe { GetCurrentThreadId() }
}

/// A host list asks for `[from, to)` of title memory to be brought up to date (diagnostics): notes whose
/// chunks it reaches. Visible references only: shaders that read by raw address are not seen here.
pub fn referenced(list: usize, from: usize, to: usize) {
    if area().is_none_or(|(lo, hi)| to <= lo || from >= hi) {
        return;
    }
    if to - from > 1 << 20 {
        COUNTS[REF_WHOLE].fetch_add(1, Relaxed);
        return;
    }
    {
        let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(s) = g.as_mut() else { return };
        let first = s.chunks.range(..=from).next_back().map_or(from, |(&b, _)| b);
        for (&base, c) in s.chunks.range_mut(first..to) {
            if c.end <= from || base >= to {
                continue;
            }
            let bytes = (c.end.min(to) - base.max(from)) as u64;
            if !c.lists.contains(&list) {
                c.lists.push(list);
            }
            let closer = CLOSER.get();
            if closer != 0 {
                CROSS[2].fetch_add(bytes, Relaxed);
            }
            if closer != 0 && c.thread != closer {
                CROSS[0].fetch_add(bytes, Relaxed);
                CROSS[1].fetch_add(1, Relaxed);
                let mut f = CROSS_FIRST.lock().unwrap_or_else(|e| e.into_inner());
                if f.len() < 8 {
                    f.push((base.max(from), c.thread, closer));
                }
            }
        }
    }
    COUNTS[REF_CALLS].fetch_add(1, Relaxed);
}

const FIRST_NONE: usize = 11;
const FIRST_FREE: usize = 12;
const FIRST_BELOW: usize = 13;
const FIRST_LIVE: usize = 14;
const REFILLS: usize = 8;
const RECYCLES: usize = 9;
/// Pages in a chunk we hold as free whose record has a reference count above zero (a missed taking).
const FREE_HELD: usize = 10;

const CALLS: usize = 0;
const PAGES: usize = 1;
const NEW: usize = 2;
const REWRITE: usize = 3;
const BELOW: usize = 4;
const FREE: usize = 5;
const NONE: usize = 6;
const TORN: usize = 7;

/// Where the title's image is mapped; called by the loader when it installs the hooks.
pub fn set_image(base: usize) {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(State::default).image = base;
}

fn read<T: Copy>(at: usize) -> T {
    // SAFETY: the title's own live objects and globals (the hooks and the check run while the
    // title does); unaligned, as the title's layouts are not ours.
    unsafe { (at as *const T).read_unaligned() }
}

/// `[start, end)` of the chunks seen, if any.
pub fn area() -> Option<(usize, usize)> {
    let (lo, hi) = (AREA.0.load(Relaxed), AREA.1.load(Relaxed));
    (lo < hi).then_some((lo, hi))
}

/// Hook at the refill of an allocator: `alloc` takes chunk record `new` and leaves `old` (0 if none).
/// Called on the title's thread with its registers saved.
pub extern "win64" fn refill(alloc: usize, old: usize, new: usize) {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = g.as_mut() else { return };
    if s.image == 0 || alloc == 0 || new == 0 {
        return;
    }
    let size = read::<u32>(s.image + CHUNK_SIZE_RVA) as usize;
    if size == 0 || size > (16 << 20) {
        return;
    }
    if old != 0 {
        let base = read::<usize>(old + R_BASE);
        let top = read::<usize>(alloc + A_TOP);
        if let Some(c) = s.chunks.get_mut(&base) {
            c.top = top.clamp(base, c.end);
            c.owner = 0;
        }
    }
    let base = read::<usize>(new + R_BASE);
    COUNTS[REFILLS].fetch_add(1, Relaxed);
    // The chunk it replaces (the same base, taken before): by how many lists it was referenced, given back or not.
    let mut judge = None;
    if let Some(prev) = s.chunks.get(&base) {
        COUNTS[BY_LISTS + prev.lists.len().min(3)].fetch_add(1, Relaxed);
        // Stage 2: what the closes noted of it, as the host copy holds it, is to be what title memory holds now.
        if active() && prev.noted_top < prev.end - 24 && COUNTS[REFILLS].load(Relaxed).is_multiple_of(check_every()) {
            judge = Some((prev.noted_top, prev.end - 24));
        }
    }
    s.chunks.insert(base, Chunk { record: new, end: base + size, top: base + size, owner: alloc, free: false, recycled_current: false, thread: current_thread(), lists: Vec::new(), noted_top: base + size, sent: Vec::new() });
    AREA.0.fetch_min(base, Relaxed);
    AREA.1.fetch_max(base + size, Relaxed);
    drop(g);
    if let (Some((lo, hi)), Some(check)) = (judge, CHECK.get()) {
        COUNTS[S_CHECKS].fetch_add(1, Relaxed);
        COUNTS[S_CHECK_BYTES].fetch_add((hi - lo) as u64, Relaxed);
        check(lo, hi);
    }
}

/// Hook at the recycle of a chunk (its reference count reached zero).
pub extern "win64" fn recycle(record: usize, _alloc: usize) {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = g.as_mut() else { return };
    if record == 0 {
        return;
    }
    let base = read::<usize>(record + R_BASE);
    COUNTS[RECYCLES].fetch_add(1, Relaxed);
    if let Some(c) = s.chunks.get_mut(&base) {
        c.free = true;
        // (Kept: whether an allocator was still carving it when it was given back is a question.)
        c.recycled_current = c.owner != 0;
        c.owner = 0;
        c.sent.clear();
    }
}

fn covered(sent: &[(usize, usize)], from: usize, to: usize) -> bool {
    let mut at = from;
    for &(a, b) in sent {
        if b <= at {
            continue;
        }
        if a > at {
            return false;
        }
        at = b;
        if at >= to {
            return true;
        }
    }
    at >= to
}

fn add(sent: &mut Vec<(usize, usize)>, from: usize, to: usize) {
    if from >= to {
        return;
    }
    sent.push((from, to));
    sent.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(sent.len());
    for &(a, b) in sent.iter() {
        match out.last_mut() {
            Some(l) if a <= l.1 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    *sent = out;
}

/// The write watch found `again` (page addresses, in `[from, to)`) rewritten since a copy took them.
/// Says, in the counts, what the oracle would have done with each, then notes as covered the allocated
/// part of every chunk inside `[from, to)` (what a copy of the range takes).
pub fn check(from: usize, to: usize, again: &[usize], first: &[usize]) {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = g.as_mut() else { return };
    COUNTS[CALLS].fetch_add(1, Relaxed);
    // Tops of the chunks being carved now, read as a pair (the refill stores the record, then the top).
    for (&base, c) in s.chunks.iter_mut() {
        if c.free || c.owner == 0 || c.end <= from || base >= to {
            continue;
        }
        let mut ok = false;
        for _ in 0..3 {
            let record = read::<usize>(c.owner + A_RECORD);
            let top = read::<usize>(c.owner + A_TOP);
            if record != 0 && read::<usize>(c.owner + A_RECORD) == record && read::<usize>(record + R_BASE) == base && top >= base && top <= c.end {
                c.top = top;
                ok = true;
                break;
            }
        }
        if !ok {
            COUNTS[TORN].fetch_add(1, Relaxed);
            c.top = base;
        }
    }
    // Pages copied for the first time (never taken before): which state their chunk is in.
    for &a in first {
        let k = match s.chunks.range(..=a).next_back().filter(|(_, c)| a < c.end) {
            None => FIRST_NONE,
            Some((_, c)) if c.free => FIRST_FREE,
            Some((_, c)) if (a + PAGE).min(c.end) <= c.top => FIRST_BELOW,
            Some(_) => FIRST_LIVE,
        };
        COUNTS[k].fetch_add(1, Relaxed);
    }
    for &a in again {
        COUNTS[PAGES].fetch_add(1, Relaxed);
        let Some((&base, c)) = s.chunks.range(..=a).next_back().filter(|(_, c)| a < c.end) else {
            COUNTS[NONE].fetch_add(1, Relaxed);
            continue;
        };
        let _ = base;
        if c.free {
            COUNTS[FREE].fetch_add(1, Relaxed);
            if read::<u32>(c.record + 0x20) > 0 {
                COUNTS[FREE_HELD].fetch_add(1, Relaxed);
            }
            continue;
        }
        let (lo, hi) = (a.max(c.top), (a + PAGE).min(c.end));
        if lo >= hi {
            COUNTS[BELOW].fetch_add(1, Relaxed);
        } else if covered(&c.sent, lo, hi) {
            COUNTS[REWRITE].fetch_add(1, Relaxed);
        } else {
            COUNTS[NEW].fetch_add(1, Relaxed);
        }
    }
    for (&base, c) in s.chunks.iter_mut() {
        if !c.free && c.end > from && base < to {
            let (lo, hi) = (c.top.max(from), c.end.min(to));
            add(&mut c.sent, lo, hi);
        }
    }
}

/// What the oracle holds of the chunk at `a`: 0 in none, 1 free, 2 taken and `a` below its top (not allocated),
/// 3 taken and allocated, 255 if the lock was busy. Never waits (it may be asked in a fault handler).
pub fn state(a: usize) -> u8 {
    let Ok(g) = STATE.try_lock() else { return 255 };
    let Some(s) = g.as_ref() else { return 0 };
    match s.chunks.range(..=a).next_back().filter(|(_, c)| a < c.end) {
        None => 0,
        // Free, and the last 24 bytes: the tail node the pop writes before our hook runs.
        Some((_, c)) if c.free && a + 24 >= c.end => 5,
        // Free, and given back while an allocator carved from it.
        Some((_, c)) if c.free && c.recycled_current => 4,
        // Free, and its record counts references again (taken in a way no refill saw).
        Some((_, c)) if c.free && read::<u32>(c.record + 0x20) > 0 => 6,
        Some((_, c)) if c.free => 1,
        Some((_, c)) if a < c.top && c.owner == 0 => 2,
        Some(_) => 3,
    }
}

/// The counts of [`check`] since the last call, per frame, as one line.
pub fn line(frames: f64) -> String {
    let n: Vec<f64> = COUNTS.iter().map(|c| c.swap(0, Relaxed) as f64).collect();
    let refs = format!(
        "; references of host lists into chunks (refresh asks only, per frame): {:.1} calls ({:.1} over 1 MiB, left out); chunks referenced by 0/1/2/3+ lists by the time they are taken again {:.1}/{:.1}/{:.1}/{:.1}; lists by threads whose chunks they reach 0/1/2/3+: {:.1}/{:.1}/{:.1}/{:.1}; bytes in the main thread's chunks {:.2} MB, in other threads' {:.2} MB",
        n[REF_CALLS] / frames,
        n[REF_WHOLE] / frames,
        n[BY_LISTS] / frames,
        n[BY_LISTS + 1] / frames,
        n[BY_LISTS + 2] / frames,
        n[BY_LISTS + 3] / frames,
        n[BY_THREADS] / frames,
        n[BY_THREADS + 1] / frames,
        n[BY_THREADS + 2] / frames,
        n[BY_THREADS + 3] / frames,
        n[REF_OWN] / frames / 1048576.0,
        n[REF_OTHER] / frames / 1048576.0,
    ) + &format!(
        "; against the thread that closed the list: {:.3} MB a frame in other threads' chunks ({:.1} refresh asks) of {:.3} MB with the closer known, first {:?}",
        CROSS[0].swap(0, Relaxed) as f64 / frames / 1048576.0,
        CROSS[1].swap(0, Relaxed) as f64 / frames,
        CROSS[2].swap(0, Relaxed) as f64 / frames / 1048576.0,
        CROSS_FIRST.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|&(a, t, c)| format!("{a:#x}/{t}/{c}")).collect::<Vec<_>>()
    ) + &format!(
        "; stage 2 per frame: {:.1} closes that noted, {:.1} ranges, {:.2} MB noted; judge: {:.1} chunks compared when taken again ({:.2} MB), {:.2} with changes beyond node-sized runs",
        n[S_CLOSES] / frames,
        n[S_RANGES] / frames,
        n[S_BYTES] / frames / 1048576.0,
        n[S_CHECKS] / frames,
        n[S_CHECK_BYTES] / frames / 1048576.0,
        n[S_HITS] / frames,
    );
    format!(
        "oracle check per frame: {:.1} calls, {:.1} rewritten pages seen by the watch in chunks: {:.1} new bump bytes (covered), {:.1} inside what a copy covered already (MISS), {:.1} below the top, {:.1} in a free chunk, {:.1} in no chunk, {:.1} torn top reads; refills {:.1}, recycles {:.1} a frame, free-chunk pages whose record still counts references {:.1}; pages copied for the first time: {:.1} in a live chunk's allocated part, {:.1} below the top, {:.1} in a free chunk, {:.1} in no chunk",
        n[CALLS] / frames,
        n[PAGES] / frames,
        n[NEW] / frames,
        n[REWRITE] / frames,
        n[BELOW] / frames,
        n[FREE] / frames,
        n[NONE] / frames,
        n[TORN] / frames,
        n[REFILLS] / frames,
        n[RECYCLES] / frames,
        n[FREE_HELD] / frames,
        n[FIRST_LIVE] / frames,
        n[FIRST_BELOW] / frames,
        n[FIRST_FREE] / frames,
        n[FIRST_NONE] / frames,
    ) + &refs
}
