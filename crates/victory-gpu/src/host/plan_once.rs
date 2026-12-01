//! What the lane decided again for each candidate and each half of a group,
//! worked out once (`VICTORY_PLAN_ONCE`, off by default; live with
//! `VICTORY_AB`).
//!
//! Where the bytes are: nothing here reads or moves title bytes. These are
//! answers about address ranges: what a list reads (its summary, made when it
//! closed on a list thread, `summary.rs`) against what flights in the air may
//! write (`line().written`), and what the lists of a group before a candidate
//! write. Same answers as the walks they stand for, so the order of every
//! byte (title memory, host copy, send memory, card) is as before.
//!
//! Threads: the submitting thread (the lane, `queue/behind.rs`) and the
//! threads that submit under the submission lock; the memo is per thread.
//!
//! `VICTORY_PLAN_CHECK=1` (off) does the old walk beside the new answer and
//! says once, at info level, when they differ.

use super::*;
use std::sync::{Arc, Weak};

/// Whether the lane's repeated decisions are made once.
pub(super) fn on() -> bool {
    crate::toggled_off!("VICTORY_PLAN_ONCE")
}

/// Whether the old walk is done beside the new answer to compare them.
pub(super) fn check() -> bool {
    crate::asked_for!("VICTORY_PLAN_CHECK")
}

/// Says once that the new answer and the old walk differ.
pub(super) fn differs(what: &str) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| tracing::info!("VICTORY_PLAN_ONCE: the new answer differs from the old walk ({what})"));
}

/// Whether no read of a list with `bounds` (the span of all its reads,
/// [`summary::Summary::bounds`]) can meet `written` (sorted, joined): one
/// compare for the list instead of one search for each of its steps.
pub(super) fn apart(written: &[(usize, usize)], bounds: Option<(usize, usize)>) -> bool {
    let (Some((lo, hi)), Some(first), Some(last)) = (bounds, written.first(), written.last()) else {
        return false;
    };
    hi <= first.0 || lo >= last.1
}

/// What the lists before a candidate write, joined, kept from the call
/// before: lists are only ever added behind it while a group grows.
#[derive(Default)]
struct Kept {
    /// Each list's summary as it was joined. A `Weak` holds the allocation,
    /// so an address that is the same is the same summary, and holds none of
    /// what the summary names.
    lists: Vec<Weak<summary::Summary>>,
    joined: Vec<(usize, usize)>,
}

thread_local! {
    static KEPT: std::cell::RefCell<Kept> = std::cell::RefCell::new(Kept::default());
}

/// What `ahead` write, joined (as `join_ranges` over each list's
/// [`HostList::written_ranges`]); `None` if a list has no summary, which the
/// caller then walks as before. The lists joined for the call before are
/// not joined again if `ahead` begins with them, summary for summary.
pub(super) fn written_by(ahead: &[&HostList]) -> Option<Vec<(usize, usize)>> {
    let sums: Vec<Arc<summary::Summary>> = ahead.iter().map(|l| l.summary()).collect::<Option<_>>()?;
    let out = KEPT.with_borrow_mut(|kept| {
        let same = kept.lists.len() <= sums.len() && kept.lists.iter().zip(&sums).all(|(w, s)| std::ptr::eq(w.as_ptr(), Arc::as_ptr(s)));
        if !same {
            kept.lists.clear();
            kept.joined.clear();
        }
        let from = kept.lists.len();
        let Kept { lists, joined } = kept;
        join_ranges(joined, sums[from..].iter().flat_map(|s| s.written.iter().copied()));
        lists.extend(sums[from..].iter().map(Arc::downgrade));
        joined.clone()
    });
    if check() {
        let mut old = Vec::new();
        join_ranges(&mut old, ahead.iter().flat_map(|l| l.written_ranges()));
        if old != out {
            differs("what the lists before a candidate write");
        }
    }
    Some(out)
}
