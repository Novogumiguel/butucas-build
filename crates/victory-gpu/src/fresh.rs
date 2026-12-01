//! Refreshes of host copies that need not be made again (`VICTORY_MARKS=1`,
//! off by default, live with `VICTORY_AB`).
//!
//! What a submission's lists are to see of title memory was written before the
//! title gave it to the queue (or before the CPU met a wait in front of it).
//! The submitting thread prepares it some 20 ms later (with
//! `VICTORY_EARLY_SIGNAL` the title is a whole frame ahead), in some ten groups
//! a frame, and each group asked about, looked through and refreshed all its
//! copies anew: the title's 182 MB heap 18 times a frame, 4.75 ms of one
//! thread, most of it the guards put back on (dg1-1129-2140). A refresh that
//! began after the title's call has all the call's bytes; what the title wrote
//! since is of later submissions.
//!
//! So every entry of the line has a stamp, taken when the title made the call
//! ([`stamp`]; raised to the moment a wait of its queue that the CPU may have
//! met went by), every pass of refreshes has one taken before it asks, and a
//! copy keeps the stamp and the span of the last pass that took it. A group
//! leaves out (the asking, the bytes under flights' writes, the refresh) the
//! copies whose last pass is younger than its own stamp.
//! A wait already met in memory raises the stamp even when a queue once wrote
//! the same value: the CPU may have published newer bytes with that value since.
//!
//! What we write into title memory ourselves (landings of what shaders wrote,
//! copies done on the CPU at submission, read-backs, bottom-of-pipe values) is
//! not the title's and may come after the stamp: [`own`] notes it by 64 KiB of
//! address, with the copy it came through, and a copy that overlaps one younger
//! than its pass, other than its own, is taken again. The notes come after the
//! bytes are in and before anyone is told that they are (the flight's ranges
//! leave the line of what is in the air, which holds readers up until then).
//!
//! Where the bytes are: nothing moves that did not; a hop that was made again
//! for the same bytes is not made again.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock, RwLockReadGuard};

/// Whether passes leave fresh copies out.
pub(crate) fn on() -> bool {
    crate::toggled_off!("VICTORY_MARKS")
}

/// Whether the switch may come on (the notes are kept even while an A/B has it
/// off).
pub(crate) fn armed() -> bool {
    static ARMED: OnceLock<bool> = OnceLock::new();
    *ARMED.get_or_init(|| {
        #[cfg(feature = "ab")]
        if crate::ab::bit("VICTORY_MARKS").is_some() {
            return true;
        }
        crate::switch::on("VICTORY_MARKS")
    })
}

/// Of a submission that may see what is written any moment now.
pub(crate) const NOW: u64 = u64::MAX;

static STAMP: AtomicU64 = AtomicU64::new(1);

/// A number above all given before. (Sequentially consistent: the title's
/// writes before its call come before the reads of a pass with a higher one.)
pub(crate) fn stamp() -> u64 {
    STAMP.fetch_add(1, Ordering::SeqCst) + 1
}

thread_local! {
    static MARK: std::cell::Cell<u64> = const { std::cell::Cell::new(NOW) };
}

/// The submitting thread is about to do what has stamp `mark`; [`NOW`] after.
pub(crate) fn set_mark(mark: u64) {
    MARK.set(mark);
}

/// The stamp of the submission this thread prepares; [`NOW`] if not known.
pub(crate) fn mark() -> u64 {
    if on() { MARK.get() } else { NOW }
}

/// Passes up to this one do not count (the flights were settled in one).
static VOID: AtomicU64 = AtomicU64::new(0);

pub(crate) fn void(stamp: u64) {
    VOID.fetch_max(stamp, Ordering::AcqRel);
}

/// The last pass that took a copy: its stamp, and the span it took. Written and
/// read with the submission lock held.
#[derive(Default)]
pub(crate) struct Taken([AtomicU64; 3]);

impl Taken {
    pub(crate) fn set(&self, stamp: u64, from: usize, to: usize) {
        self.0[1].store(from as u64, Ordering::Relaxed);
        self.0[2].store(to as u64, Ordering::Relaxed);
        self.0[0].store(stamp, Ordering::Relaxed);
    }

    /// The span of the last pass.
    pub(crate) fn span(&self) -> Option<(usize, usize)> {
        let (from, to) = (self.0[1].load(Ordering::Relaxed) as usize, self.0[2].load(Ordering::Relaxed) as usize);
        (self.0[0].load(Ordering::Relaxed) != 0 && from < to).then_some((from, to))
    }

    /// The stamp of the pass, if it took all of `[from, to)`.
    fn of(&self, from: usize, to: usize) -> Option<u64> {
        let stamp = self.0[0].load(Ordering::Relaxed);
        (stamp > VOID.load(Ordering::Acquire)
            && self.0[1].load(Ordering::Relaxed) <= from as u64
            && to as u64 <= self.0[2].load(Ordering::Relaxed))
        .then_some(stamp)
    }
}

const GRAIN: u32 = 16;
// (128 GiB of address, in pages of the table that are made when touched.)
const PLACES: usize = 1 << 21;

/// What we wrote in 64 KiB of address (those that share a place count for each
/// other): through the copy `by` last (its id; 0: none) at `last`, and through
/// any other, or before another, at `others`.
#[derive(Clone, Copy, Default)]
struct Place {
    by: u64,
    last: u64,
    others: u64,
}

static OWN: OnceLock<RwLock<Vec<Place>>> = OnceLock::new();

fn places() -> &'static RwLock<Vec<Place>> {
    OWN.get_or_init(|| RwLock::new(vec![Place::default(); PLACES]))
}

fn grains(from: usize, to: usize) -> impl Iterator<Item = usize> {
    ((from >> GRAIN)..=((to.max(from + 1) - 1) >> GRAIN)).take(PLACES).map(|g| g & (PLACES - 1))
}

/// We wrote `ranges` of title memory (address, end), through the copy `by` (0:
/// none), and it is in. On any thread.
pub(crate) fn own(ranges: &[(usize, usize)], by: u64) {
    if !armed() || ranges.is_empty() {
        return;
    }
    let elsewhere: Vec<usize> = ranges
        .iter()
        .flat_map(|&(from, to)| crate::watch::elsewhere_of(from, to.saturating_sub(from)))
        .flat_map(|(_, others)| others)
        .collect();
    let mut places = places().write().unwrap_or_else(|e| e.into_inner());
    let at = stamp();
    let mut note = |grain: usize, by: u64| {
        let p = &mut places[grain];
        if p.by == by {
            p.last = at;
        } else {
            *p = Place { by, last: at, others: p.last.max(p.others) };
        }
    };
    for &(from, to) in ranges.iter().filter(|r| r.0 < r.1) {
        grains(from, to).for_each(|g| note(g, by));
    }
    // (The same pages at another address: news for the copy `by` there too.)
    for at in elsewhere {
        note((at >> GRAIN) & (PLACES - 1), 0);
    }
}

/// The notes held still for a group's looks.
pub(crate) struct Look(RwLockReadGuard<'static, Vec<Place>>);

pub(crate) fn look() -> Look {
    Look(places().read().unwrap_or_else(|e| e.into_inner()))
}

impl Look {
    /// The stamp of a pass after `mark` that took `[from, to)` of the copy `id`
    /// (its last pass is `taken`), if nothing of ours was put there since but by
    /// the copy itself.
    pub(crate) fn fresh(&self, taken: &Taken, id: u64, mark: u64, from: usize, to: usize) -> Option<u64> {
        let big = to.saturating_sub(from) >= 16 << 20;
        let Some(stamp) = taken.of(from, to).filter(|&s| s > mark) else {
            if big {
                count(if taken.of(from, to).is_some() { BIG_OLD } else { BIG_SPAN }, 1);
            }
            return None;
        };
        let clean = grains(from, to).all(|g| {
            let p = &self.0[g];
            (if p.by == id { p.others } else { p.last.max(p.others) }) < stamp
        });
        if !clean {
            count(if big { BIG_OURS } else { OURS }, 1);
        } else if big {
            count(BIG_LEFT, 1);
        }
        clean.then_some(stamp)
    }
}

// Since the last line: groups with a stamp and without, spans left out and
// taken, spans not left out for a write of ours, spans of the look under
// flights left out and looked at, waits that raised by kind (fence, value),
// refreshes of the steps left out, groups older than the pass before them.
pub(crate) const GROUPS: usize = 0;
pub(crate) const NO_MARK: usize = 1;
pub(crate) const LEFT: usize = 2;
pub(crate) const TOOK: usize = 3;
pub(crate) const OURS: usize = 4;
pub(crate) const UNDER_LEFT: usize = 5;
pub(crate) const UNDER: usize = 6;
pub(crate) const RAISED_FENCE: usize = 7;
pub(crate) const RAISED_VALUE: usize = 8;
pub(crate) const LATE_LEFT: usize = 9;
pub(crate) const COVERED: usize = 10;
// Of spans of 16 MiB and more: left out; their last pass older; another span;
// a write of ours.
const BIG_LEFT: usize = 11;
const BIG_OLD: usize = 12;
const BIG_SPAN: usize = 13;
const BIG_OURS: usize = 14;
static COUNT: [AtomicU64; 15] = [const { AtomicU64::new(0) }; 15];

pub(crate) fn count(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Ordering::Relaxed);
}

static LAST_PASS: AtomicU64 = AtomicU64::new(0);

/// A group's pass begins, with its stamp.
pub(crate) fn pass(mark: u64, stamp: u64) {
    count(if mark == NOW { NO_MARK } else { GROUPS }, 1);
    if LAST_PASS.swap(stamp, Ordering::Relaxed) > mark {
        count(COVERED, 1);
    }
}

/// Says the counters (`ab` builds), since the last line.
#[cfg(feature = "ab")]
pub(crate) fn line() {
    if !armed() {
        return;
    }
    let c: Vec<u64> = COUNT.iter().map(|n| n.swap(0, Ordering::Relaxed)).collect();
    tracing::info!(
        target: "victory_gpu::frames",
        "marks: groups {} (older than the pass before them {}), without a mark {}; spans left out {} taken {}, {} not for a write of ours; \
         under flights left out {} looked at {}; late refreshes left out {}; raised by fences {} values {}; of 16 MiB and more: left out {}, older {}, another span {}, ours {}",
        c[GROUPS], c[COVERED], c[NO_MARK], c[LEFT], c[TOOK], c[OURS], c[UNDER_LEFT], c[UNDER], c[LATE_LEFT], c[RAISED_FENCE], c[RAISED_VALUE],
        c[BIG_LEFT], c[BIG_OLD], c[BIG_SPAN], c[BIG_OURS]
    );
}
