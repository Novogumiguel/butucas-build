//! The title's bytes under flights' shader writes, beside the lane's refreshes
//! (`VICTORY_STALE_BESIDE=1`, off by default, live with `VICTORY_AB`).
//!
//! `Host::submit_cut` did, one after the other on the submitting thread (the
//! lane), the write-watch asking, the stale pass (`stale_of`: ETW p10-1129-2144,
//! 10 % of the lane's CPU and 1.05 ms a frame standing at the join of the
//! landing pool) and the refreshes in front (19 % and 1.66 ms standing at the
//! join of `shadow::wide`). With the switch the stale pass of a group goes to a
//! kept thread of its own right after the asking, the lane goes straight to the
//! refreshes, and takes the pass's answer before the steps ([`Started::join`]),
//! which declare ranges and so change what is pending. Only with the spans
//! made in the submission (`VICTORY_STALE_FROM_SPANS`), a late-exact
//! submission, a lane that has no prep tickets (`VICTORY_PREP_WORKERS` 1) and
//! the refreshes in front; else the pass is done where it was.
//!
//! Why the two passes may run together. Both work on a copy `S`:
//! - The stale pass works on the parts of `S` that are pending (declared, in
//!   flights): it puts title bytes into the copy's CPU side (the snapshot, or
//!   the copy itself in the card's memory) and stamps the pages that range holds
//!   whole in `copied`. The refresh leaves exactly those parts alone
//!   (`pending_in`) and takes the gaps. So the bytes they write are apart. A
//!   page that a pending range cuts is stamped by neither (a page is stamped
//!   only if the range holds it whole), and both look at its stamp and at the
//!   journal under the locks they already take for it; the asking of a page
//!   goes through `watch::writes`, which holds the range, so the second asker
//!   gets the first one's answer from the journal.
//! - The locks: the stale pass takes `merging` (write) and then `before` of one
//!   copy at a time; the refresh takes `before` alone (`SideHold`) and no
//!   `merging`; the relay's landing takes `merging` (read) then `before`. One
//!   order, and nobody holds one copy's locks while waiting for another's, so
//!   no cycle. The stale pass's pages go to the pool of `land::each_under`, whose
//!   jobs take no lock; the lane takes that pool only for a take of a few MB
//!   (`VICTORY_TAKE_COPY_POOL`), in turn.
//! - `pending` of a copy only shrinks while this runs (the lane declares
//!   nothing before the join; the relay's landing removes ranges). A range busy
//!   when the refresh looked and free when the pass looked would be left out
//!   by both; for that every copy's pending ranges are noted when the pass
//!   starts, and at the join the ranges that went are brought up to date
//!   with `Shadow::update`, as the refresh after the pass would have. (A range
//!   free for the refresh and busy for the pass cannot be: the pass looks first
//!   or the range was gone by then.)
//! - What the pass answers (copies that still need their flights landed) is
//!   handled as before the steps: the settle lands the copy-back into title
//!   memory, the asking is made again, and those copies' spans, which the refresh
//!   left out as pending, are updated after it.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::shadow::Shadow;

type Spans = Vec<(Arc<Shadow>, usize, usize)>;

/// Whether the switch is on (live with `VICTORY_AB`).
pub(super) fn on() -> bool {
    crate::toggled_off!("VICTORY_STALE_BESIDE")
}

/// Whether the stale pass of this group may run beside the refreshes: the
/// switch, the refreshes in front, no tickets of a prepare pipeline, and not
/// the send thread. Runs on the submitting thread.
pub(super) fn possible(front: bool, no_tickets: bool) -> bool {
    on() && front && no_tickets && super::late_exact() && !super::on_send_thread()
}

/// Per frame line: groups in which the pass ran beside, microseconds the lane
/// stood waiting for it, and ranges brought up to date again at the join.
static GROUPS: AtomicU64 = AtomicU64::new(0);
static WAITED_US: AtomicU64 = AtomicU64::new(0);
static REDONE: AtomicU64 = AtomicU64::new(0);

/// The frame line's part of this module.
pub(super) fn log(frames: f64) {
    let n = |c: &AtomicU64| c.swap(0, Ordering::Relaxed) as f64 / frames;
    tracing::info!(
        "stale pass beside the lane per frame (VICTORY_STALE_BESIDE={}): {:.1} groups, the lane stood {:.0} us waiting for it, {:.2} ranges updated again at the join",
        u8::from(on()),
        n(&GROUPS),
        n(&WAITED_US),
        n(&REDONE),
    );
}

/// How long the lane spins for the pass before it parks.
const SPIN_NS: u64 = 30_000;

struct State {
    job: Option<Spans>,
    result: Option<Spans>,
}

struct Shared {
    state: Mutex<State>,
    /// The coordinator waits here for a job.
    wake: Condvar,
    /// The lane waits here for the result.
    done: Condvar,
    /// Set (release) once `result` is in, for the lane's spin.
    finished: AtomicBool,
    /// A job is out and not taken back: one at a time.
    busy: AtomicBool,
}

fn shared() -> Option<&'static Shared> {
    static SHARED: OnceLock<Option<&'static Shared>> = OnceLock::new();
    *SHARED.get_or_init(|| {
        let shared: &'static Shared = Box::leak(Box::new(Shared {
            state: Mutex::new(State { job: None, result: None }),
            wake: Condvar::new(),
            done: Condvar::new(),
            finished: AtomicBool::new(false),
            busy: AtomicBool::new(false),
        }));
        std::thread::Builder::new()
            .name("victory-stale".into())
            .spawn(move || {
                crate::cores::keep_many_on_fast_cores("victory-stale");
                coordinate(shared)
            })
            .ok()
            .map(|_| shared)
    })
}

/// The kept thread: takes a group's spans, does the pass, hands the stale ones
/// back. It is not the lane, and works on the pages with the threads of
/// `land::each_under`.
fn coordinate(shared: &'static Shared) {
    let mut priority = crate::cores::Priority::new();
    loop {
        let job = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(job) = state.job.take() {
                    break job;
                }
                state = shared.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
        };
        priority.keep();
        // A panic leaves every copy stale: the lane settles for them.
        let flags = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pass(&job))).unwrap_or_else(|_| vec![true; job.len()]);
        let mut flags = flags.into_iter();
        let mut stale = job;
        stale.retain(|_| flags.next().unwrap_or(true));
        let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.result = Some(stale);
        shared.finished.store(true, Ordering::Release);
        drop(state);
        shared.done.notify_all();
    }
}

/// `stale_of` of `spans`, one copy after another: per copy whether the flights
/// still have to land. The copies' pages are compared on the threads of
/// `land::each_under` (so the copy of most of the stale pages is no
/// straggler), this thread being one of them; none of this runs on the lane.
fn pass(spans: &Spans) -> Vec<bool> {
    if !super::late_exact() {
        return spans.iter().map(|(shadow, from, to)| shadow.stale_under_writes(*from, *to - *from)).collect();
    }
    let runs_left = if super::card_steps::stage() > 0 { 4096 } else { 512 };
    let left = AtomicI64::new(runs_left);
    spans.iter().map(|(shadow, from, to)| shadow.merge_under_writes_with(*from, *to - *from, &left, true)).collect()
}

/// A pass out on the kept thread.
pub(super) struct Started {
    shared: &'static Shared,
    /// The copies handed over, and what was pending of each in its span then.
    seen: Vec<(Arc<Shadow>, usize, usize, Vec<(usize, usize)>)>,
    taken: bool,
}

/// Hands `spans` to the kept thread: one wake of it. Gives them back if there
/// is nothing to do or the thread is not there or busy (the pass is then done
/// as before). Runs on the submitting thread, right after the asking.
pub(super) fn start(spans: Spans) -> Result<Started, Spans> {
    if spans.is_empty() {
        return Err(spans);
    }
    let Some(shared) = shared() else {
        return Err(spans);
    };
    if shared.busy.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        return Err(spans);
    }
    let seen = spans.iter().map(|(shadow, from, to)| (shadow.clone(), *from, *to, shadow.pending_cut(*from, *to))).collect();
    shared.finished.store(false, Ordering::Relaxed);
    {
        let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.result = None;
        state.job = Some(spans);
    }
    shared.wake.notify_one();
    GROUPS.fetch_add(1, Ordering::Relaxed);
    Ok(Started { shared, seen, taken: false })
}

impl Started {
    /// The pass's answer, waiting for it (spinning a little, then parked):
    /// the copies that need their flights landed, and the ranges that were
    /// pending when the pass began and are not now, which the refreshes in
    /// front may have left out and the pass may have found free. The lane
    /// updates both (`Shadow::update`) after the settle.
    pub(super) fn join(mut self) -> (Spans, Spans) {
        let waiting = std::time::Instant::now();
        let stale = self.wait();
        WAITED_US.fetch_add(waiting.elapsed().as_micros() as u64, Ordering::Relaxed);
        let mut gone: Spans = Vec::new();
        for (shadow, from, to, before) in &self.seen {
            let now = shadow.pending_cut(*from, *to);
            if now == *before {
                continue;
            }
            gone.extend(before.iter().filter(|r| !now.contains(r)).map(|&(a, e)| (shadow.clone(), a, e)));
        }
        REDONE.fetch_add(gone.len() as u64, Ordering::Relaxed);
        (stale, gone)
    }

    fn wait(&mut self) -> Spans {
        let shared = self.shared;
        let began = std::time::Instant::now();
        let mut spins = 0u32;
        while !shared.finished.load(Ordering::Acquire) {
            std::hint::spin_loop();
            spins += 1;
            if spins.is_multiple_of(32) && began.elapsed().as_nanos() as u64 >= SPIN_NS {
                break;
            }
        }
        let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let stale = loop {
            if let Some(stale) = state.result.take() {
                break stale;
            }
            state = shared.done.wait_timeout(state, std::time::Duration::from_millis(1)).unwrap_or_else(|e| e.into_inner()).0;
        };
        drop(state);
        self.taken = true;
        shared.busy.store(false, Ordering::Release);
        stale
    }
}

impl Drop for Started {
    /// A lane that gives up before the join (a failed submission) still lets
    /// the pass end, so the next group finds the thread free.
    fn drop(&mut self) {
        if !self.taken {
            self.wait();
        }
    }
}
