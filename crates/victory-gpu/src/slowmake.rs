//! Diagnostics: what the slow makes of host slots in the heap-view pass
//! wait for. A make that takes [`SLOW_US`] or more is split by the parts
//! that said how long they took ([`timed`]); the frame line prints the
//! totals per frame. Nothing in builds without diagnostics.

#[cfg(feature = "diagnostics")]
mod on {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    /// A make this slow is looked at (microseconds).
    const SLOW_US: u64 = 100;
    /// Parts: where a make's time went (the later ones lie inside the earlier ones).
    pub const NAMES: [&str; 13] = [
        "slot's lock",
        "note_buffer",
        "make_twinned",
        "copy made (under the lock of all copies)",
        "lock of all copies taken",
        "copy_buffer",
        "card_for",
        "own-bytes copy",
        "card slot copy",
        "block of a pool made",
        "pool's lock taken",
        "note_buffer: lock of the placed spans taken",
        "note_buffer: lock of the texture queue taken",
    ];
    pub const HOLDERS: [&str; 9] = [
        "the pass's make",
        "a write's make (heap records)",
        "texture_slot_made_from",
        "remade slots",
        "texture_slot_gone",
        "show_later",
        "publish_uploaded_slot",
        "flips",
        "unmake_stale",
    ];
    const N: usize = NAMES.len();
    thread_local! {
        static NOW: [Cell<u64>; N] = const { [const { Cell::new(0) }; N] };
    }
    /// Makes, slow makes, their nanoseconds, and each part's within slow makes.
    static TOTAL: [AtomicU64; 3 + N] = [const { AtomicU64::new(0) }; 3 + N];

    pub fn timed<T>(part: usize, f: impl FnOnce() -> T) -> T {
        let started = std::time::Instant::now();
        let out = f();
        let ns = started.elapsed().as_nanos() as u64;
        NOW.with(|n| n[part].set(n[part].get() + ns));
        out
    }

    /// Time from here to the end of the scope goes to `part`.
    pub struct Span(usize, std::time::Instant);

    pub fn span(part: usize) -> Span {
        Span(part, std::time::Instant::now())
    }

    impl Drop for Span {
        fn drop(&mut self) {
            let ns = self.1.elapsed().as_nanos() as u64;
            NOW.with(|n| n[self.0].set(n[self.0].get() + ns));
        }
    }

    /// Who held the lock of a slot's shard last (a site of `HOLDERS`).
    static HOLDER: [std::sync::atomic::AtomicU8; 512] = [const { std::sync::atomic::AtomicU8::new(0) }; 512];
    /// Waits (count, ns) of the slow makes of the pass at a shard's lock, by the site that held it.
    static BY_HOLDER: [AtomicU64; 2 * HOLDERS.len()] = [const { AtomicU64::new(0) }; 2 * HOLDERS.len()];

    pub fn holder(shard: usize) -> usize {
        usize::from(HOLDER[shard].load(Relaxed))
    }

    /// The lock of `shard` was taken at `site` after `waited`; `before` held it when the ask began.
    pub fn held_by(shard: usize, site: usize, before: usize, waited: std::time::Duration) {
        HOLDER[shard].store(site as u8, Relaxed);
        if site == 0 && waited.as_micros() >= 20 {
            BY_HOLDER[2 * before].fetch_add(1, Relaxed);
            BY_HOLDER[2 * before + 1].fetch_add(waited.as_nanos() as u64, Relaxed);
        }
    }

    pub fn mirror<T>(f: impl FnOnce() -> T) -> T {
        NOW.with(|n| n.iter().for_each(|c| c.set(0)));
        let started = std::time::Instant::now();
        let out = f();
        let ns = started.elapsed().as_nanos() as u64;
        TOTAL[0].fetch_add(1, Relaxed);
        if ns >= SLOW_US * 1000 {
            TOTAL[1].fetch_add(1, Relaxed);
            TOTAL[2].fetch_add(ns, Relaxed);
            NOW.with(|n| {
                n.iter().enumerate().for_each(|(i, c)| {
                    TOTAL[3 + i].fetch_add(c.get(), Relaxed);
                })
            });
        }
        out
    }

    pub fn line(frames: f64) {
        let t: Vec<f64> = TOTAL.iter().map(|n| n.swap(0, Relaxed) as f64).collect();
        if t[0] == 0.0 {
            return;
        }
        let parts: Vec<String> = NAMES.iter().enumerate().map(|(i, n)| format!("{:.2} {n}", t[3 + i] / 1e6 / frames)).collect();
        let by: Vec<String> = HOLDERS
            .iter()
            .enumerate()
            .map(|(i, n)| (n, BY_HOLDER[2 * i].swap(0, Relaxed) as f64, BY_HOLDER[2 * i + 1].swap(0, Relaxed) as f64))
            .filter(|(_, c, _)| *c > 0.0)
            .map(|(n, c, ns)| format!("{n} {:.1} waits {:.2} ms", c / frames, ns / 1e6 / frames))
            .collect();
        tracing::info!("the pass waited 20 us or more for a slot's lock, per frame, held by: {}", by.join(", "));
        tracing::info!(
            "heap pass makes per frame: {:.0} made, {:.1} of them {SLOW_US} us or more, {:.2} ms in those; in them (ms, nested ones inside the others): {}",
            t[0] / frames,
            t[1] / frames,
            t[2] / 1e6 / frames,
            parts.join(", ")
        );
    }
}

#[cfg(feature = "diagnostics")]
pub(crate) use on::{held_by, holder, line, mirror, span, timed};

/// What the freeze watchdog names a thread inside each part by, in builds without the
/// diagnostics: a pass of the heap's views that stands for 100 ms or more says which lock
/// or allocation it stood at (the parts of `on::NAMES`). Two relaxed stores and a clock
/// read at a make that is not the quick one.
#[cfg(not(feature = "diagnostics"))]
const PHASES: [&str; 13] = [
    "heap views: waiting for a slot's lock",
    "heap views: note_buffer",
    "heap views: make_twinned (a descriptor made)",
    "heap views: a host copy made (under the lock of all copies)",
    "heap views: waiting for the lock of all copies",
    "heap views: copy_buffer",
    "heap views: card_for (card memory for a copy)",
    "heap views: the title's bytes copied",
    "heap views: a card slot copied",
    "heap views: a block of a pool made (card memory)",
    "heap views: waiting for a pool's lock",
    "heap views: waiting for the lock of the placed spans",
    "heap views: waiting for the lock of the texture queue",
];

#[cfg(not(feature = "diagnostics"))]
#[inline(always)]
pub(crate) fn timed<T>(part: usize, f: impl FnOnce() -> T) -> T {
    let _phase = phase(part);
    f()
}

#[cfg(not(feature = "diagnostics"))]
pub(crate) struct Span(#[allow(dead_code)] crate::freeze::Held);

#[cfg(not(feature = "diagnostics"))]
#[inline(always)]
pub(crate) fn span(part: usize) -> Span {
    Span(phase(part))
}

/// The phase `part` names. With `VICTORY_REST_LEAN` (off, live) without the
/// clock read (`freeze::enter_light`): 6,000 makes a frame each read it
/// twice (p10-1129-2144: 4 % of the CPU of the thread of the asides). The
/// watchdog then times a stall from the phase outside this one.
#[cfg(not(feature = "diagnostics"))]
#[inline(always)]
fn phase(part: usize) -> crate::freeze::Held {
    if crate::toggled_off!("VICTORY_REST_LEAN") {
        return crate::freeze::enter_light(PHASES[part]);
    }
    crate::freeze::enter(PHASES[part])
}

#[cfg(not(feature = "diagnostics"))]
#[inline(always)]
pub(crate) fn mirror<T>(f: impl FnOnce() -> T) -> T {
    f()
}

pub(crate) const MADE_LOCK: usize = 0;
pub(crate) const NOTE: usize = 1;
pub(crate) const MAKE: usize = 2;
pub(crate) const COPY_MADE: usize = 3;
pub(crate) const LOCK_ALL: usize = 4;
pub(crate) const COPY_BUFFER: usize = 5;
pub(crate) const CARD_FOR: usize = 6;
pub(crate) const OWN_BYTES: usize = 7;
pub(crate) const PUT: usize = 8;
pub(crate) const BLOCK_MADE: usize = 9;
pub(crate) const POOL_LOCK: usize = 10;
pub(crate) const PLACED_LOCK: usize = 11;
pub(crate) const TEXTURES_LOCK: usize = 12;
