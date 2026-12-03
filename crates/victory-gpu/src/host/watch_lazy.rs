//! Refreshes by the pieces the submission reads, not by the span of them
//! (`VICTORY_WATCH_LAZY=1`, off by default; live with `VICTORY_AB=2,VICTORY_WATCH_LAZY`).
//!
//! Where the bytes are, and what is not done: a submission's refreshes of one
//! copy are planned as one span, from its lowest read to its highest. The
//! write watch is asked about the whole span (the kernel walks every page of
//! it) and the refresh takes every page of it the title wrote. Where the
//! lists read a few places far apart (a 16 GiB reserve, the 174 MB heap), most
//! of the span is not read by any list of the submission: its walk and the
//! bytes of its written pages are work for nobody.
//!
//! With the switch, `Batch::copy_spans` also keeps, per copy, the ranges the
//! lists read, joined when closer than `GAP`; a copy whose span has `MIN_GAP`
//! or more of holes in it, and at most `MOST_PIECES` pieces, is split: the one
//! asking (`gather_ranges`) names the pieces, and the refreshes of the span are
//! done piece by piece (`refresh_one`). The holes are left as they are.
//!
//! Rule 1 (the title may write what the card reads until it submits the list):
//! the pieces hold every range a list of the submission refreshes (they are
//! made from the same steps as the span, and `Batch::add` adds any range that
//! comes later which they do not hold, and then takes its copy out of `ahead`,
//! so that it is refreshed by the flush). What no list of the submission reads
//! needs no refresh now. Rule 3: the holes are not asked, so the kernel's bits
//! of their pages are not reset and the journal has no note of them as taken;
//! the next submission whose lists read them asks once and finds every write
//! since (a page written and not copied has an asking number above the copy's
//! note for it, as for any range left out around a shader's writes). No byte
//! moves twice for it. Rule 2 is not touched: nothing here moves a byte
//! after the title is told.
//!
//! Left as before, as the stamps of `VICTORY_MARKS` and the early refreshes
//! are by span (a copy "taken" in a pass would claim its holes): the pieces are
//! not made when either is on, nor with `VICTORY_ASK_LINE`.
//!
//! Counters, per frame, on the line "refreshes by pieces": submissions that
//! split copies, copies split, MB of their spans, MB asked and refreshed
//! instead (the holes left out), pieces refreshed, spans taken whole because
//! an end of the span lay in no piece, ranges added late, and, of the pieces
//! that met a hole of the copy's last split, how many copied something and
//! how many MB (an upper bound of what a hole held that was written and is
//! read now: the cost of leaving it out is only moved to its first reader).

use super::ByCopy;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// Whether copies are refreshed by pieces (off by default, read once).
pub(super) fn on() -> bool {
    crate::toggled_off!("VICTORY_WATCH_LAZY")
}

/// Reads closer than this are one piece: the kernel walks 4 KiB in a few ns,
/// a piece costs a job, a lookup and an asking's setup.
const GAP: usize = 512 << 10;
/// A copy is split when its holes add up to this much or more.
const MIN_GAP: usize = 1 << 20;
/// More pieces than this and the copy is taken whole.
const MOST_PIECES: usize = 256;

/// Per copy (by address) the sorted, apart pieces its lists read.
pub(super) type Pieces = ByCopy<Vec<(usize, usize)>>;

const SUBS: usize = 0;
const SPLIT: usize = 1;
const HULL: usize = 2;
const ASKED: usize = 3;
const PIECES: usize = 4;
const WHOLE: usize = 5;
const ADDED: usize = 6;
const LATE_PIECES: usize = 7;
const LATE_BYTES: usize = 8;
const COPIED: usize = 9;
const N: usize = 10;

static STATS: [AtomicU64; N] = [const { AtomicU64::new(0) }; N];

fn count(what: usize, n: u64) {
    STATS[what].fetch_add(n, Relaxed);
}

/// The holes of the last split of each copy, for the late counters.
fn holes() -> &'static Mutex<ByCopy<Vec<(usize, usize)>>> {
    static HOLES: OnceLock<Mutex<ByCopy<Vec<(usize, usize)>>>> = OnceLock::new();
    HOLES.get_or_init(Default::default)
}

/// Sorts `v` and joins what lies within `gap` of each other.
pub(super) fn merge(v: &mut Vec<(usize, usize)>, gap: usize) {
    v.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(v.len());
    for &(a, b) in v.iter() {
        if a >= b {
            continue;
        }
        match out.last_mut() {
            Some(last) if a <= last.1.saturating_add(gap) => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    *v = out;
}

/// Whether `[a, b)` lies in one of `pieces` (sorted, apart).
pub(super) fn covers(pieces: &[(usize, usize)], a: usize, b: usize) -> bool {
    let i = pieces.partition_point(|p| p.0 <= a);
    i > 0 && pieces[i - 1].1 >= b
}

/// Makes `pieces` hold `[a, b)`; whether it had to add it.
pub(super) fn add_cover(pieces: &mut Vec<(usize, usize)>, a: usize, b: usize) -> bool {
    if a >= b || covers(pieces, a, b) {
        return false;
    }
    pieces.push((a, b));
    merge(pieces, 0);
    count(ADDED, 1);
    true
}

/// The parts of `pieces` inside `[from, to)`.
pub(super) fn clip(pieces: &[(usize, usize)], from: usize, to: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
    let first = pieces.partition_point(|p| p.1 <= from);
    pieces[first..].iter().take_while(move |p| p.0 < to).map(move |&(a, b)| (a.max(from), b.min(to)))
}

/// What the raw reads of a copy (`raw`) come to against its span `[from, to)`:
/// the pieces, if the copy is to be split.
pub(super) fn plan(mut raw: Vec<(usize, usize)>, from: usize, to: usize) -> Option<Vec<(usize, usize)>> {
    merge(&mut raw, GAP);
    let held: usize = raw.iter().map(|p| p.1.min(to).saturating_sub(p.0.max(from))).sum();
    let holes = (to - from).saturating_sub(held);
    (raw.len() <= MOST_PIECES && holes >= MIN_GAP && !raw.is_empty()).then_some(raw)
}

/// The submission asks about `pieces` of a copy whose span is `[from, to)`.
pub(super) fn asked(key: usize, pieces: &[(usize, usize)], from: usize, to: usize) {
    let kept: usize = clip(pieces, from, to).map(|p| p.1 - p.0).sum();
    count(SPLIT, 1);
    count(HULL, (to - from) as u64);
    count(ASKED, kept as u64);
    let mut gaps = Vec::new();
    let mut at = from;
    for (a, b) in clip(pieces, from, to) {
        if a > at {
            gaps.push((at, a));
        }
        at = b;
    }
    if at < to {
        gaps.push((at, to));
    }
    holes().lock().unwrap_or_else(|e| e.into_inner()).insert(key, gaps);
}

/// A submission that split copies.
pub(super) fn submission() {
    count(SUBS, 1);
}

/// The refresh of the span `[from, to)` of a copy, by its pieces:
/// `update(a, b)` for each, giving the bytes it copied. Whole (one call) if
/// an end of the span lies in no piece.
pub(super) fn refresh(
    key: usize,
    pieces: &[(usize, usize)],
    from: usize,
    to: usize,
    mut update: impl FnMut(usize, usize) -> usize,
) {
    if from >= to || !covers(pieces, from, from + 1) || !covers(pieces, to - 1, to) {
        count(WHOLE, 1);
        update(from, to);
        return;
    }
    let gaps = holes().lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned().unwrap_or_default();
    for (a, b) in clip(pieces, from, to) {
        let copied = update(a, b);
        count(PIECES, 1);
        count(COPIED, copied as u64);
        if copied > 0 && gaps.iter().any(|g| g.0 < b && a < g.1) {
            count(LATE_PIECES, 1);
            count(LATE_BYTES, copied as u64);
        }
    }
}

/// The counters, per frame.
pub(super) fn line(frames: f64) {
    let s: Vec<f64> = STATS.iter().map(|n| n.swap(0, Relaxed) as f64 / frames).collect();
    if s[SUBS] == 0.0 && s[WHOLE] == 0.0 {
        return;
    }
    tracing::info!(
        "refreshes by pieces, per frame (VICTORY_WATCH_LAZY): {:.1} submissions split {:.1} copies of {:.1} MB in all, \
         asked about and refreshed {:.1} MB of them ({:.1} MB of holes left out), {:.1} pieces refreshed ({:.2} MB copied), \
         {:.1} spans taken whole, {:.1} ranges added late; {:.1} pieces that met a hole of the copy's last split copied \
         something: {:.2} MB (an upper bound of what a hole held that was written)",
        s[SUBS],
        s[SPLIT],
        s[HULL] / 1e6,
        s[ASKED] / 1e6,
        (s[HULL] - s[ASKED]) / 1e6,
        s[PIECES],
        s[COPIED] / 1e6,
        s[WHOLE],
        s[ADDED],
        s[LATE_PIECES],
        s[LATE_BYTES] / 1e6,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_is_refreshed_by_the_pieces_inside_it_and_whole_when_an_end_is_in_none() {
        let mut reads = vec![(10 << 20, 11 << 20), (0, 1 << 20), (4 << 20, 5 << 20), (1 << 20, 1 << 20 | 4096)];
        merge(&mut reads, GAP);
        assert_eq!(reads, vec![(0, (1 << 20) | 4096), (4 << 20, 5 << 20), (10 << 20, 11 << 20)]);
        let pieces = plan(reads.clone(), 0, 11 << 20).expect("holes of 9 MiB");
        let mut done = Vec::new();
        refresh(1, &pieces, 0, 11 << 20, |a, b| {
            done.push((a, b));
            0
        });
        assert_eq!(done, pieces);
        // A span from the middle of one piece to the middle of another.
        done.clear();
        refresh(1, &pieces, 4 << 20 | 4096, 10 << 20 | 4096, |a, b| {
            done.push((a, b));
            0
        });
        assert_eq!(done, vec![(4 << 20 | 4096, 5 << 20), (10 << 20, 10 << 20 | 4096)]);
        // An end in a hole: taken whole, as without the switch.
        done.clear();
        refresh(1, &pieces, 2 << 20, 5 << 20, |a, b| {
            done.push((a, b));
            0
        });
        assert_eq!(done, vec![(2 << 20, 5 << 20)]);
        // A range the pieces did not hold is held after.
        let mut more = pieces.clone();
        assert!(add_cover(&mut more, 6 << 20, 7 << 20));
        assert!(!add_cover(&mut more, 6 << 20, 7 << 20));
        assert!(covers(&more, 6 << 20, 7 << 20) && !covers(&pieces, 6 << 20, 7 << 20));
        // Few holes: not split.
        assert!(plan(vec![(0, 4 << 20), (4 << 20 | 4096, 5 << 20)], 0, 5 << 20).is_none());
    }
}
