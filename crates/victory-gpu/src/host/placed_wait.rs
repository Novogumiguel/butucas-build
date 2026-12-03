//! The wait for the copies put in lists, made to the point
//! (`VICTORY_PLACED_PRECISE=1`, off by default; read at each wait, so
//! `VICTORY_AB=<s>,VICTORY_PLACED_PRECISE` flips it live).
//!
//! What it is for: a submission whose lists hold copies at their place
//! ([`super::place`]) hands their bytes to the send thread, which puts them in
//! the references of the destinations (`Shadow::placed_copy`) once its tail has
//! taken what it takes of the CPU sides ([`super::send_thread::PlacedBehind`]).
//! The next submission waited for that, and for the takes of every tail handed
//! over, before it looked at the title's bytes under flights' writes and
//! refreshed its copies (`wait_placed`): the send thread was then still busy
//! with the jobs in front of it, and the submitting thread stood about 2.1 ms a
//! frame there in 2.2 waits (the look under flights, `stack5-1203-1202-2349`;
//! 4 to 6 % of its samples in `us1-1203-1203-0229`), with the thread that
//! prepares the frame being the frame's critical path.
//!
//! What it does: the wait is made only where the put and this submission can
//! meet, and then only for the tail that holds the put, not for all of them.
//!
//! Where the bytes are: nothing moves differently. The same bytes go to the
//! same references in the same order; only the moment the submitting thread
//! stops to wait for them changes. No hop is added or repeated.
//!
//! Why it keeps the picture: a put writes one range of one copy's CPU side
//! (the destination of a title copy done in a list, whose bytes title memory
//! got at the submission too). It can meet what this submission does after the
//! wait in three ways, and each is looked at:
//!
//! - the refresh of the same bytes, and the look under flights: both go by the
//!   per-copy spans of this submission ([`Batch::spans`](super::refresh::Batch)),
//!   which hold every refresh of its lists. A put whose bytes lie outside all of
//!   them is a write to bytes nothing of this submission reads or compares.
//! - what shaders write: the snapshots and the compare of a copy shaders may
//!   write are made from its CPU side, and a range of it may be declared by
//!   this submission without being refreshed. So a put into a copy that
//!   shaders can write ([`Shadow::shaders_cannot_write`] is false: an
//!   unordered access flag, or placed in place) is always waited for.
//! - the same pages seen at another address (`crate::watch::elsewhere_of`):
//!   a put into such a range is always waited for.
//!
//! The take of the next tail and its puts come later on the one send thread,
//! in order, so they never pass the put waited for or skipped here. A tail is
//! waited for by its number: the tails run in order, so the takes of that one
//! are done when it has counted itself (`TAKEN`), and the puts of the ones
//! before it too.
//!
//! The registry is kept whether the switch is on or not, so that flipping it
//! live never finds a put it does not know.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// The puts handed over and not done: per tail (its number as
/// `send_thread::TAILS` counts it), where each lies in title memory and whether
/// shaders can write the copy it goes to.
static PENDING: Mutex<Vec<(u64, Vec<(usize, usize, bool)>)>> = Mutex::new(Vec::new());

/// Waits made, nanoseconds of them, waits left out, puts looked at.
static COUNT: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

pub(super) fn on() -> bool {
    crate::toggled_off!("VICTORY_PLACED_PRECISE")
}

/// The puts of the tail numbered `tail` are handed over.
pub(super) fn add(tail: u64, placed: &[(std::sync::Arc<crate::shadow::Shadow>, usize, Vec<u8>)]) {
    let ranges: Vec<(usize, usize, bool)> =
        placed.iter().map(|(shadow, at, bytes)| (*at, *at + bytes.len(), !shadow.shaders_cannot_write())).collect();
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).push((tail, ranges));
}

/// The puts of `tail` are done, or given up.
pub(super) fn remove(tail: u64) {
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).retain(|p| p.0 != tail);
}

/// Whether a put not yet done lies in `[from, to)` of title memory
/// ([`super::front_ahead::warm_on`]: a copy is not refreshed there ahead).
pub(super) fn pending_meets(from: usize, to: usize) -> bool {
    PENDING.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p.1.iter().any(|r| r.0 < to && from < r.1))
}

/// Whether a put into `[from, to)` of title memory, into a copy that shaders
/// `can` write or not, can meet what a submission with these `spans` does.
fn meets(spans: &[(std::sync::Arc<crate::shadow::Shadow>, usize, usize)], from: usize, to: usize, can: bool) -> bool {
    can || spans.iter().any(|s| s.1 < to && from < s.2) || !crate::watch::elsewhere_of(from, to.saturating_sub(from)).is_empty()
}

/// [`super::send_thread::wait_placed`] for the submission whose copies' spans
/// are `spans`: returns once no put that can meet them is left to do.
pub(super) fn wait_for(spans: &[(std::sync::Arc<crate::shadow::Shadow>, usize, usize)]) {
    if !on() {
        super::send_thread::wait_placed();
        return;
    }
    if !super::send_thread::placed_pending() {
        return;
    }
    let need = {
        let pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
        COUNT[3].fetch_add(pending.iter().map(|p| p.1.len() as u64).sum(), Ordering::Relaxed);
        pending.iter().filter(|p| p.1.iter().any(|&(from, to, can)| meets(spans, from, to, can))).map(|p| p.0).max()
    };
    match need {
        None => {
            COUNT[2].fetch_add(1, Ordering::Relaxed);
        }
        Some(tail) => {
            let began = std::time::Instant::now();
            super::send_thread::wait_taken_upto(tail, 1);
            COUNT[0].fetch_add(1, Ordering::Relaxed);
            COUNT[1].fetch_add(began.elapsed().as_nanos() as u64, Ordering::Relaxed);
        }
    }
}

/// The counters per frame, for the frame line (from `send_thread::line`);
/// nothing when the switch has not been on.
pub(super) fn line(frames: f64) {
    let n: [f64; 4] = std::array::from_fn(|i| COUNT[i].swap(0, Ordering::Relaxed) as f64);
    if n[0] + n[2] <= 0.0 {
        return;
    }
    tracing::info!(
        "waits for the copies put in lists, made to the point per frame (VICTORY_PLACED_PRECISE): waited {:.1} times, {:.2} ms; \
         left out {:.1} (no put could meet the submission's copies); {:.1} puts looked at",
        n[0] / frames,
        n[1] / 1e6 / frames,
        n[2] / frames,
        n[3] / frames
    );
}
