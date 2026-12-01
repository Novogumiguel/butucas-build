//! One pass of work for a group of submissions (`VICTORY_GROUP_PASS=1`, off
//! by default, live with `VICTORY_AB=<s>,VICTORY_GROUP_PASS`).
//!
//! The submitting thread did a group's CPU work as a string of fork-joins:
//! the stale test (`stale_of`), the spans in front, the textures, the fills,
//! the spans at the end, each waking up to eight helpers of `victory-wide`
//! (or of the landing pool) for tens of microseconds of work (ETW: 517 wakes
//! a frame, 2.4 ms a frame in wide's join alone). What this does:
//!
//! 1. The fills of the group's upload memory go into the job list of the
//!    spans at the end of the group (`Batch::flush_with_fills`): one wake and
//!    one join for the textures, the spans and the fills. Dependencies found:
//!    a fill reads title memory and writes memory of the list's own (a
//!    constants slot or an upload buffer); a refresh reads title memory and
//!    writes a host copy. Neither reads what the other writes, and both must
//!    be done before the group's lists are sent, which `flush` still ends
//!    with. The fills that must stay ahead of a step that writes title memory
//!    (`Step::Copy`, `Placed`, `Run`) are still done at that step, as before.
//! 2. The order the work has to keep is kept: the ask of the write watch
//!    comes before every refresh; the stale pass (settle) before the spans in
//!    front; the textures that a prelude upload reads are brought up to date
//!    where it is made. So a group is at most four phases: stale, front,
//!    steps, end.
//! 3. A phase whose work is known to be small runs on the submitting thread
//!    alone, no helper woken ([`each`]): per site, the cost of a job as the
//!    last groups saw it (a moving average), and a phase of less than
//!    [`TINY_NS`] of estimated work goes inline. The thread goes on to the
//!    helpers for what is left if it is still at it after [`BAIL_NS`].
//! 4. The stale pass runs on `victory-wide` and not the landing pool, so one
//!    kept pool serves the group (not on the send thread, which has its own).
//!
//! Not measured in a run.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Whether the group pass is on.
pub(super) fn on() -> bool {
    crate::toggled_off!("VICTORY_GROUP_PASS")
}

/// Work below this (estimated) runs on the calling thread alone: a wake and
/// a join cost 10-50 us of the waker's time and as much of the sleeper's.
const TINY_NS: u64 = 60_000;

/// An inline phase that is still going after this hands what is left to the
/// helpers.
const BAIL_NS: u64 = 120_000;

/// Where a phase is, for its own cost per job.
#[derive(Clone, Copy)]
pub(super) enum Site {
    Spans = 0,
    Stale = 1,
    Ahead = 2,
    Fills = 3,
    Textures = 4,
}

/// Nanoseconds a job took (moving average of the last groups'), per site; 0
/// until the first is seen (then the phase goes to the helpers).
static COST: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

fn learn(site: Site, ns_per_job: u64) {
    let cell = &COST[site as usize];
    let old = cell.load(Ordering::Relaxed);
    cell.store(if old == 0 { ns_per_job.max(1) } else { (old * 3 + ns_per_job) / 4 }.max(1), Ordering::Relaxed);
}

/// `shadow::wide_each_solo`, inline when the phase is small. `work` is called
/// once for every number below `n`, on any thread. Runs on the calling thread.
pub(super) fn each(site: Site, n: usize, solo: usize, work: impl Fn(usize) + Send + Sync + 'static) {
    if n < 2 || !on() {
        return crate::shadow::wide_each_solo(n, solo, work);
    }
    let cost = COST[site as usize].load(Ordering::Relaxed);
    if cost != 0 && (n as u64).saturating_mul(cost) < TINY_NS {
        let began = std::time::Instant::now();
        for i in 0..n {
            work(i);
            if i + 1 < n - 1 && began.elapsed().as_nanos() as u64 >= BAIL_NS {
                let work = Arc::new(work);
                learn(site, began.elapsed().as_nanos() as u64 / (i as u64 + 1));
                let rest = n - (i + 1);
                crate::shadow::wide_each_solo(rest, solo.saturating_sub(i + 1), move |k| work(i + 1 + k));
                return;
            }
        }
        learn(site, began.elapsed().as_nanos() as u64 / n as u64);
        return;
    }
    // The jobs time themselves: what a phase costs is the sum of its jobs,
    // not the wall time of the join.
    let spent = Arc::new(AtomicU64::new(0));
    let counted = spent.clone();
    crate::shadow::wide_each_solo(n, solo, move |i| {
        let began = std::time::Instant::now();
        work(i);
        counted.fetch_add(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
    });
    learn(site, spent.load(Ordering::Relaxed) / n as u64);
}

/// [`each`] for a borrowed `work`, on the one kept pool: the stale pass in
/// place of the landing pool (`land::each_under_soon`). The send thread keeps
/// its own pool.
pub(super) fn each_borrowed(site: Site, n: usize, work: &(dyn Fn(usize) + Sync)) {
    if n < 2 || !on() || super::on_send_thread() {
        return crate::land::each_under_soon(n, work);
    }
    let cost = COST[site as usize].load(Ordering::Relaxed);
    if cost != 0 && (n as u64).saturating_mul(cost) < TINY_NS {
        let began = std::time::Instant::now();
        let mut done = 0;
        while done < n {
            work(done);
            done += 1;
            if n - done >= 2 && began.elapsed().as_nanos() as u64 >= BAIL_NS {
                break;
            }
        }
        if done > 0 {
            learn(site, began.elapsed().as_nanos() as u64 / done as u64);
        }
        if done < n {
            crate::shadow::wide_each_borrowed(n - done, &|k| work(done + k));
        }
        return;
    }
    let spent = AtomicU64::new(0);
    crate::shadow::wide_each_borrowed(n, &|i| {
        let began = std::time::Instant::now();
        work(i);
        spent.fetch_add(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
    });
    learn(site, spent.load(Ordering::Relaxed) / n as u64);
}
