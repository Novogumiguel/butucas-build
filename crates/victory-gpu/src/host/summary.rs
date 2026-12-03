//! What the submitting thread used to recompute from a list's steps at every
//! submission, worked out once when the list closes (`VICTORY_LIST_SUMMARY=1`).
//!
//! Where the bytes are: nothing here moves bytes. A [`Summary`] is a fold of
//! the list's own steps (which hold `Arc`s of host copies and the title
//! addresses they name), kept beside them in [`Deferred`]. Who reads it: the
//! submitting thread, in `refresh_front`, `copy_spans`, `stale_under_flights`,
//! `joinable`, `blocked_by` and the census of `run_deferred`, each of which
//! walked the same steps again for every submission.
//!
//! Threads: [`HostList::summarize`] runs where the list is closed, which is
//! one of the list-translating threads (`list/thin.rs`) or, without
//! `VICTORY_THIN`, the title's. [`HostList::summary`] runs on the submitting
//! thread and the line's thread; it only computes when no summary is held
//! (the switch was flipped on after the list closed) or the steps changed
//! since (see [`Sig`]), which is the old cost once.

use super::*;
use std::sync::Arc;

/// What a summary was made from: the steps' mutation epoch ([`Steps`]: it
/// moves on every push, splice and `last_mut`, so a copy that grew in place
/// shows too), their number, and the numbers of bottom-of-pipe writes and
/// read-backs (which are only ever pushed).
///
/// The invariant: nothing records into a closed list. After the close only
/// [`HostList::take_coming`] changes the steps, and that moves the epoch, so a
/// summary whose signature still matches is of the list as it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Sig {
    epoch: u64,
    steps: usize,
    writes: usize,
    backs: usize,
}

impl Sig {
    pub(super) fn of(d: &Deferred) -> Sig {
        Sig { epoch: d.copies.epoch, steps: d.copies.len(), writes: d.writes.len(), backs: d.backs.len() }
    }
}

/// Since the last frame line: summaries made at a list's close, made on use
/// (none held, or the signature moved), and used.
static MADE: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

/// [`MADE`], for the frame-rate line.
pub(super) fn line(frames: f64) {
    let [close, late, used] = [0, 1, 2].map(|i| MADE[i].swap(0, std::sync::atomic::Ordering::Relaxed) as f64 / frames);
    if close + late + used > 0.0 {
        tracing::info!(
            "list summaries per frame (VICTORY_LIST_SUMMARY): {close:.1} made at the close, {late:.1} made on use on the submitting thread \
             (a late one is the old walk's cost, once), {used:.1} used"
        );
    }
}

/// A step whose read of title memory can hold a submission behind flights
/// that write it ([`blocked_by`]), in the order of the steps.
pub(super) enum Read {
    /// A title buffer copy: destination, source, bytes.
    Copy(usize, usize, usize),
    /// A fill of upload memory: source, bytes (one that a constant buffer's
    /// view may do without is not summarized, see [`Summary::reads_exact`]).
    Fill(usize, usize),
    /// A texture's staging memory, asked for its place when it is looked at.
    Texture(Arc<crate::texture::Staging>),
    /// A movie plane: address, bytes.
    Plane(usize, usize),
    /// A step of ours that reads title memory on the CPU: address, end
    /// (`Step::Host` with a range). Waited for only with
    /// `VICTORY_HOST_READ_WAIT`, which the consumer looks at.
    Host(usize, usize),
    /// A step of ours that may write anywhere.
    Run,
}

/// The facts of one closed list. Lists with refreshes still to come are not
/// summarized ([`HostList::summary`]).
pub(super) struct Summary {
    pub(super) sig: Sig,
    /// Steps of each kind ([`lean::census`]).
    pub(super) kinds: [u64; lean::KINDS],
    /// Some step is a title buffer copy or a step that may write title
    /// memory ([`joinable`]).
    pub(super) copy_or_run: bool,
    /// The list's steps folded per copy, as the wide refresh plan does
    /// (`refresh::list_front`; textures always kept, the caller decides).
    pub(super) front: refresh::ListFront,
    /// Which of `front`'s copies were brought up to date ahead of the list's
    /// submission ([`front_ahead`]).
    pub(super) early: front_ahead::Early,
    /// Per copy the list refreshes, in the order they first come, the span
    /// of its refreshes: [`Batch::copy_spans`] and [`stale_under_flights`]
    /// take the union of these over the submission's lists.
    pub(super) spans: Vec<(Arc<crate::shadow::Shadow>, usize, usize)>,
    /// What the list's own shaders and bottom-of-pipe writes and read-backs
    /// write of title memory (declared GpuWrite ranges, `writes`, `backs`),
    /// in order and joined where they touch ([`joinable`]).
    pub(super) written: Vec<(usize, usize)>,
    /// The reads that can be blocked, in step order; only used if
    /// `reads_exact`.
    pub(super) reads: Vec<Read>,
    /// The span of the title memory all `reads` name (lowest address, end of
    /// the highest), `(MAX, 0)` with none; `None` if one is not an address
    /// range (a texture's place is asked when looked at, a step of ours may
    /// write anywhere). A list whose span lies clear of what flights write
    /// is stopped by none of its reads (`VICTORY_PLAN_ONCE`).
    pub(super) bounds: Option<(usize, usize)>,
    /// False for a list with a step at its place (`Step::Placed`: its wait
    /// depends on what is written) or a fill that a view may do without
    /// (`FillTo::View`, which changes during a submission's start): those
    /// lists are walked as before.
    pub(super) reads_exact: bool,
}

impl Summary {
    /// Whether `other` says the same (the debug check of [`held`]).
    #[cfg(debug_assertions)]
    fn same_as(&self, other: &Summary) -> bool {
        let same_read = |a: &Read, b: &Read| match (a, b) {
            (Read::Copy(a, b, c), Read::Copy(d, e, f)) => (a, b, c) == (d, e, f),
            (Read::Fill(a, b), Read::Fill(c, d)) | (Read::Plane(a, b), Read::Plane(c, d)) => (a, b) == (c, d),
            (Read::Texture(a), Read::Texture(b)) => Arc::ptr_eq(a, b),
            (Read::Host(a, b), Read::Host(c, d)) => (a, b) == (c, d),
            (Read::Run, Read::Run) => true,
            _ => false,
        };
        self.sig == other.sig
            && self.kinds == other.kinds
            && self.copy_or_run == other.copy_or_run
            && self.reads_exact == other.reads_exact
            && self.bounds == other.bounds
            && self.written == other.written
            && self.spans.len() == other.spans.len()
            && self.spans.iter().zip(&other.spans).all(|(a, b)| Arc::ptr_eq(&a.0, &b.0) && (a.1, a.2) == (b.1, b.2))
            && self.reads.len() == other.reads.len()
            && self.reads.iter().zip(&other.reads).all(|(a, b)| same_read(a, b))
            && self.front.same_as(&other.front)
    }

    /// The facts of `d`, which is closed and has nothing coming.
    pub(super) fn of(d: &Deferred) -> Summary {
        let steps: &[Step] = &d.copies;
        let mut kinds = [0u64; lean::KINDS];
        let mut copy_or_run = false;
        let mut reads_exact = true;
        let mut reads = Vec::new();
        // Dispatches declare the same ranges thousands of times a frame.
        let mut seen = std::collections::HashSet::<(usize, usize, usize), std::hash::BuildHasherDefault<AddressHash>>::default();
        let mut written: Vec<(usize, usize)> = Vec::new();
        for step in steps {
            kinds[step.kind() as usize] += 1;
            match step {
                &Step::Copy(dst, src, len) => {
                    copy_or_run = true;
                    reads.push(Read::Copy(dst, src, len));
                }
                Step::Run(_) => {
                    copy_or_run = true;
                    reads.push(Read::Run);
                }
                &Step::Fill(_, src, len, ref to) => {
                    if matches!(to, Some(card_steps::FillTo::View(_))) {
                        reads_exact = false;
                    } else {
                        reads.push(Read::Fill(src, len));
                    }
                }
                Step::Texture(staging) => reads.push(Read::Texture(staging.clone())),
                &Step::Plane((at, len), _) => reads.push(Read::Plane(at, len)),
                Step::Placed(_) => reads_exact = false,
                Step::GpuWrite(shadow, address, len) => {
                    if seen.insert((Arc::as_ptr(shadow) as usize, *address, *len)) {
                        hot::may_write(shadow, *address, *address + *len, &mut written);
                    }
                }
                &Step::Host(_, (from, to)) => {
                    if from < to {
                        reads.push(Read::Host(from, to));
                    }
                }
                Step::Refresh(..) | Step::RefreshSet(_) => {}
            }
        }
        written.extend(d.writes.iter().map(|&(at, _, bytes)| (at, at + bytes)));
        written.extend(d.backs.iter().map(|&(_, at, [row, rows, pitch])| (at, at + rows.saturating_sub(1) * pitch + row)));
        let mut joined = Vec::new();
        join_ranges(&mut joined, written);
        let front = refresh::list_front(steps, true);
        let bounds = reads_span(&reads);
        Summary {
            sig: Sig::of(d),
            kinds,
            copy_or_run,
            early: front_ahead::Early::new(front.copies().len()),
            front,
            spans: refresh_spans(steps),
            written: joined,
            reads,
            bounds,
            reads_exact,
        }
    }
}

/// [`Summary::bounds`] of `reads`.
fn reads_span(reads: &[Read]) -> Option<(usize, usize)> {
    let mut span = (usize::MAX, 0usize);
    let mut add = |from: usize, to: usize| {
        if from < to {
            span = (span.0.min(from), span.1.max(to));
        }
    };
    for read in reads {
        match *read {
            Read::Copy(dst, src, len) => {
                add(dst, dst.saturating_add(len));
                add(src, src.saturating_add(len));
            }
            Read::Fill(src, len) | Read::Plane(src, len) => add(src, src.saturating_add(len)),
            Read::Host(from, to) => add(from, to),
            Read::Texture(_) | Read::Run => return None,
        }
    }
    Some(span)
}

/// Per copy that `steps` refresh, the span of all its refreshes, in the order
/// the copies first come: what [`Batch::copy_spans`] walks for each list.
pub(super) fn refresh_spans(steps: &[Step]) -> Vec<(Arc<crate::shadow::Shadow>, usize, usize)> {
    let mut once = sets::Once::default();
    let mut spans: Vec<(Arc<crate::shadow::Shadow>, usize, usize)> = Vec::new();
    let mut at: ByCopy<usize> = ByCopy::default();
    let mut last = (0, 0);
    for step in steps {
        for (shadow, address, len) in sets::refreshes(step, &mut once) {
            let (from, to) = (address, address + len);
            let key = Arc::as_ptr(shadow) as usize;
            let i = if last.0 == key && key != 0 {
                last.1
            } else {
                *at.entry(key).or_insert_with(|| {
                    spans.push((shadow.clone(), from, to));
                    spans.len() - 1
                })
            };
            last = (key, i);
            let span = &mut spans[i];
            (span.1, span.2) = (span.1.min(from), span.2.max(to));
        }
    }
    spans
}

impl HostList {
    /// Worked out when the list closes, off the submitting thread, if
    /// `VICTORY_LIST_SUMMARY` is on then (a list closed while it was off
    /// gets its summary on first use, [`HostList::summary`]). Not with
    /// refreshes still to come: those lists are looked at as before.
    pub(super) fn summarize(&self) {
        // Only where the close is on a thread of ours: without
        // `VICTORY_THIN` it is the title's thread, which must not pay for
        // this; the summary is then made on first use.
        if list_summary() && crate::list::thin::wanted() && !self.has_coming() {
            let mut d = self.deferred();
            let made = Arc::new(Summary::of(&d));
            d.summary = Some(made.clone());
            drop(d);
            MADE[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            front_ahead::warm_post(made);
            if super::fills_early::on() {
                self.fills_at_close();
            }
        }
    }

    /// The list's summary: none with the switch off, with refreshes still to
    /// come, or (the caller walks the steps as before) never; one made at the
    /// close or, if there is none or the steps changed since, made now.
    pub(super) fn summary(&self) -> Option<Arc<Summary>> {
        if !wanted(list_summary(), self.has_coming()) {
            return None;
        }
        Some(held(&mut self.deferred()))
    }

    /// Whether some step is a title buffer copy or a step of ours that may
    /// write title memory.
    pub(super) fn copy_or_run(&self) -> bool {
        match self.summary() {
            Some(s) => s.copy_or_run,
            None => self.deferred().copies.iter().any(|s| matches!(s, Step::Copy(..) | Step::Run(_))),
        }
    }

    /// The title memory the list's own work writes, joined ([`Summary::written`]),
    /// as the walk over its steps, writes and read-backs makes it.
    pub(super) fn written_ranges(&self) -> Vec<(usize, usize)> {
        if let Some(s) = self.summary() {
            return s.written.clone();
        }
        let mut written: Vec<(usize, usize)> = hot::hazards(&declared_writes(&[self]));
        let d = self.deferred();
        written.extend(d.writes.iter().map(|&(at, _, bytes)| (at, at + bytes)));
        written.extend(d.backs.iter().map(|&(_, at, [row, rows, pitch])| (at, at + rows.saturating_sub(1) * pitch + row)));
        let mut joined = Vec::new();
        join_ranges(&mut joined, written);
        joined
    }
}

/// Whether a list's summary is used: the switch is on and no refreshes are
/// still to come (their steps are not among its steps yet).
fn wanted(on: bool, coming: bool) -> bool {
    on && !coming
}

/// The summary held in `d` if it is of `d` as it is, else a new one, held.
fn held(d: &mut Deferred) -> Arc<Summary> {
    let sig = Sig::of(d);
    if let Some(s) = &d.summary
        && s.sig == sig
    {
        // In debug builds the held one is checked against a fresh one: a
        // way of changing a closed list that does not move the signature
        // would show here.
        #[cfg(debug_assertions)]
        assert!(s.same_as(&Summary::of(d)), "a list's summary is not of the list as it is");
        MADE[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return s.clone();
    }
    let s = Arc::new(Summary::of(d));
    d.summary = Some(s.clone());
    MADE[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    MADE[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    s
}

/// Whether the facts of a list are worked out once, when it closes
/// (`VICTORY_LIST_SUMMARY=0` disables it; in diagnostics builds it can be
/// flipped while the title runs with `VICTORY_AB=2,VICTORY_LIST_SUMMARY`).
/// Made at the close only with `VICTORY_THIN=1` (the close is then on a
/// translator thread); without it the close is on the title's thread and the
/// summary is made on first use, on the submitting thread, which costs what
/// the old walk did, once per list.
///
/// Each submission walked the steps of its lists again for the touch fold of
/// the front refresh, the spans of its refreshes (the asking, the stale pass
/// behind flights), the join test (what the earlier lists write, what the
/// next reads) and the census: some 28 submissions a frame, a few ms on the
/// submitting thread (design: submit-thread-design.md, step 1). All of those
/// are functions of the closed list alone, so they are made where the list
/// closes, on the threads that translate lists. Off, every one of those walks
/// is the old one; flipping is safe because a list without a summary (closed
/// while the switch was off) gets one on first use.
pub(super) fn list_summary() -> bool {
    crate::toggled!("VICTORY_LIST_SUMMARY")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shadow::Shadow;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc};

    const BLOCK: usize = 4096;

    fn copy(n: usize) -> Arc<Shadow> {
        // SAFETY: a plain allocation of test memory, never given back.
        let data: *mut u8 = unsafe { VirtualAlloc(std::ptr::null(), BLOCK, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE).cast() };
        Shadow::unbacked((0x1000_0000 + n * BLOCK) as u64, data, BLOCK as u64, false)
    }

    fn refresh(s: &Arc<Shadow>, at: usize, len: usize) -> Step {
        Step::Refresh(s.clone(), at, len)
    }

    // (`Deferred` has a `Drop`, so no `..Default::default()`.)
    #[allow(clippy::field_reassign_with_default)]
    fn deferred(steps: Vec<Step>) -> Deferred {
        let mut d = Deferred::default();
        d.copies = Steps { steps, epoch: 0 };
        d
    }

    /// The spans a submission's walk makes over `lists`, as `Batch::copy_spans`
    /// makes them (kept here as the reference for the merge of summaries).
    fn old_spans(lists: &[&[Step]]) -> Vec<(usize, usize, usize)> {
        let mut once = sets::Once::default();
        let mut spans: Vec<(usize, usize, usize)> = Vec::new();
        for steps in lists {
            for step in *steps {
                for (shadow, address, len) in sets::refreshes(step, &mut once) {
                    let key = Arc::as_ptr(shadow) as usize;
                    match spans.iter_mut().find(|s| s.0 == key) {
                        Some(s) => (s.1, s.2) = (s.1.min(address), s.2.max(address + len)),
                        None => spans.push((key, address, address + len)),
                    }
                }
            }
        }
        spans
    }

    /// The same from the lists' summaries, merged as the consumers do.
    fn merged_spans(sums: &[Summary]) -> Vec<(usize, usize, usize)> {
        let mut spans: Vec<(usize, usize, usize)> = Vec::new();
        for s in sums {
            for (shadow, from, to) in &s.spans {
                let key = Arc::as_ptr(shadow) as usize;
                match spans.iter_mut().find(|s| s.0 == key) {
                    Some(s) => (s.1, s.2) = (s.1.min(*from), s.2.max(*to)),
                    None => spans.push((key, *from, *to)),
                }
            }
        }
        spans
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as usize % n
        }
    }

    /// Constructed lists of refreshes and shader writes over a few copies.
    fn lists(random: &mut Random, copies: &[Arc<Shadow>]) -> Vec<Vec<Step>> {
        (0..1 + random.below(5))
            .map(|_| {
                (0..random.below(30))
                    .map(|_| {
                        let s = &copies[random.below(copies.len())];
                        let at = 0x1000_0000 + random.below(BLOCK / 2);
                        match random.below(4) {
                            0 => Step::GpuWrite(s.clone(), at, 1 + random.below(64)),
                            _ => refresh(s, at, 1 + random.below(512)),
                        }
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn spans_of_summaries_equal_the_walk_over_the_steps() {
        let copies: Vec<_> = (0..4).map(copy).collect();
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        for _ in 0..200 {
            let lists = lists(&mut random, &copies);
            let sums: Vec<_> = lists.iter().map(|steps| Summary::of(&deferred(steps.clone_steps()))).collect();
            let steps: Vec<&[Step]> = lists.iter().map(Vec::as_slice).collect();
            assert_eq!(merged_spans(&sums), old_spans(&steps));
        }
    }

    #[test]
    fn fronts_of_summaries_equal_the_serial_touch_walk() {
        let copies: Vec<_> = (0..4).map(copy).collect();
        let mut random = Random(0x1234_5678_9abc_def1);
        for _ in 0..200 {
            let lists = lists(&mut random, &copies);
            let parts: Vec<usize> = (1..lists.len()).filter(|_| random.below(2) == 0).collect();
            let sums: Vec<_> = lists.iter().map(|steps| Summary::of(&deferred(steps.clone_steps()))).collect();
            let fronts: Vec<&refresh::ListFront> = sums.iter().map(|s| &s.front).collect();
            let got: Vec<(usize, usize, usize)> =
                refresh::join_fronts(&fronts, &parts).into_iter().map(|(s, a, b)| (Arc::as_ptr(&s) as usize, a, b)).collect();
            // The serial walk of `Batch::refresh_front`.
            let mut touches = Vec::new();
            for (n, steps) in lists.iter().enumerate() {
                if parts.contains(&n) {
                    touches.push(refresh::Touch::Part);
                }
                for step in steps {
                    match step {
                        Step::Refresh(s, at, len) => touches.push(refresh::Touch::Refresh(Arc::as_ptr(s) as usize, *at, *at + *len)),
                        Step::GpuWrite(s, ..) => touches.push(refresh::Touch::Write(Arc::as_ptr(s) as usize)),
                        _ => {}
                    }
                }
            }
            assert_eq!(got, refresh::front_spans(touches.into_iter()));
        }
    }

    #[test]
    fn written_ranges_and_flags_equal_the_walk() {
        let copies: Vec<_> = (0..3).map(copy).collect();
        let mut random = Random(0xdead_beef_cafe_f00d);
        for _ in 0..100 {
            let lists = lists(&mut random, &copies);
            for steps in &lists {
                let mut d = deferred(steps.clone_steps());
                d.writes.push((0x1000_0100, crate::queue::Written::Value(1), 8));
                let s = Summary::of(&d);
                let mut by_hand: Vec<(usize, usize)> = steps
                    .iter()
                    .filter_map(|st| match st {
                        Step::GpuWrite(_, at, len) => Some((*at, *at + *len)),
                        _ => None,
                    })
                    .collect();
                by_hand.push((0x1000_0100, 0x1000_0108));
                let mut joined = Vec::new();
                join_ranges(&mut joined, by_hand);
                assert_eq!(s.written, joined);
                assert!(!s.copy_or_run);
                assert!(s.reads_exact && s.reads.is_empty());
                assert_eq!(s.kinds.iter().sum::<u64>() as usize, steps.len());
            }
        }
        // A copy and a run are flagged, and read in step order.
        let d = deferred(vec![Step::Copy(8, 16, 4), Step::Run(Box::new(|| {}))]);
        let s = Summary::of(&d);
        assert!(s.copy_or_run && s.reads_exact);
        assert!(matches!(s.reads[..], [Read::Copy(8, 16, 4), Read::Run]));
    }

    /// A host read with a range is a read of the summary; one without is not.
    #[test]
    fn a_host_read_with_a_range_is_summarized() {
        let d = deferred(vec![Step::Host(Box::new(|| {}), (0x100, 0x180)), Step::Host(Box::new(|| {}), (0, 0))]);
        let s = Summary::of(&d);
        assert!(s.reads_exact && !s.copy_or_run);
        assert!(matches!(s.reads[..], [Read::Host(0x100, 0x180)]));
    }

    /// Lists of every step `blocked_by` looks at, and refresh sets.
    fn mixed_lists(random: &mut Random, copies: &[Arc<Shadow>], set: &Arc<sets::CopySet>) -> Vec<Vec<Step>> {
        (0..1 + random.below(4))
            .map(|_| {
                (0..random.below(12))
                    .map(|_| {
                        let s = &copies[random.below(copies.len())];
                        let at = 0x1000_0000 + random.below(BLOCK);
                        let len = 1 + random.below(256);
                        let other = 0x1000_0000 + random.below(BLOCK);
                        match random.below(7) {
                            0 => Step::Copy(at, other, len),
                            1 => Step::Fill(at, other, len, None),
                            2 => Step::Plane((at, len), Box::new(|| {})),
                            3 => Step::Run(Box::new(|| {})),
                            4 => Step::RefreshSet(set.clone()),
                            5 => Step::GpuWrite(s.clone(), at, len),
                            _ => refresh(s, at, len),
                        }
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn blocked_by_of_summaries_equals_the_walk_over_the_steps() {
        let copies: Vec<_> = (0..3).map(copy).collect();
        let members = copies.iter().map(|c| sets::Member { shadow: c.clone(), at: 0x1000_0000, len: 64 }).collect();
        let set = Arc::new(sets::CopySet::new(copies.len(), members));
        let mut random = Random(0x0bad_cafe_1234_5678);
        let (mut blocked, mut free) = (0, 0);
        for _ in 0..400 {
            let lists = mixed_lists(&mut random, &copies, &set);
            let mut written = Vec::new();
            join_ranges(
                &mut written,
                (0..random.below(4)).map(|_| {
                    let at = 0x1000_0000 + random.below(BLOCK);
                    (at, at + 1 + random.below(64))
                }),
            );
            for steps in &lists {
                let old = steps_stop(&written, steps, false, &mut Vec::new());
                let sum = Summary::of(&deferred(steps.clone_steps()));
                assert!(sum.reads_exact);
                assert_eq!(reads_stop(&written, &sum.reads, false), old);
                if old.is_some() { blocked += 1 } else { free += 1 }
            }
        }
        // Both answers were met.
        assert!(blocked > 20 && free > 20, "{blocked} {free}");
    }

    #[test]
    fn lists_with_refreshes_coming_are_walked_as_before() {
        assert!(wanted(true, false));
        assert!(!wanted(true, true));
        assert!(!wanted(false, false));
    }

    #[test]
    fn a_held_summary_is_kept_until_the_steps_change() {
        let c = copy(0);
        let mut d = deferred(vec![refresh(&c, 0x1000_0000, 16)]);
        let a = held(&mut d);
        assert!(Arc::ptr_eq(&a, &held(&mut d)));
        d.copies.push(refresh(&c, 0x1000_0020, 16));
        let b = held(&mut d);
        assert!(!Arc::ptr_eq(&a, &b));
        assert_eq!((b.spans[0].1, b.spans[0].2), (0x1000_0000, 0x1000_0030));
    }

    #[test]
    fn a_copy_that_grew_in_place_is_not_the_one_summarized() {
        let mut d = deferred(vec![Step::Copy(8, 16, 4)]);
        let a = held(&mut d);
        if let Some(Step::Copy(_, _, n)) = d.copies.last_mut() {
            *n += 4;
        }
        assert!(!Arc::ptr_eq(&a, &held(&mut d)));
        assert!(matches!(held(&mut d).reads[..], [Read::Copy(8, 16, 8)]));
    }

    #[test]
    fn a_changed_list_is_not_the_one_summarized() {
        let c = copy(0);
        let mut d = deferred(vec![refresh(&c, 0x1000_0000, 16)]);
        let s = Summary::of(&d);
        assert_eq!(s.sig, Sig::of(&d));
        // The heap pass's refreshes spliced in later change the steps.
        d.copies.push(refresh(&c, 0x1000_0020, 16));
        assert_ne!(s.sig, Sig::of(&d));
        d.writes.push((0, crate::queue::Written::Value(0), 4));
        assert_eq!(Sig::of(&d).writes, 1);
    }

    /// A trait to copy test steps (steps are not `Clone`: only the kinds the
    /// tests make).
    trait CloneSteps {
        fn clone_steps(&self) -> Vec<Step>;
    }

    impl CloneSteps for Vec<Step> {
        fn clone_steps(&self) -> Vec<Step> {
            self.iter()
                .map(|s| match s {
                    Step::Refresh(c, at, len) => Step::Refresh(c.clone(), *at, *len),
                    Step::GpuWrite(c, at, len) => Step::GpuWrite(c.clone(), *at, *len),
                    Step::Copy(d, s, n) => Step::Copy(*d, *s, *n),
                    Step::Fill(d, s, n, _) => Step::Fill(*d, *s, *n, None),
                    Step::Plane(r, _) => Step::Plane(*r, Box::new(|| {})),
                    Step::Run(_) => Step::Run(Box::new(|| {})),
                    Step::RefreshSet(set) => Step::RefreshSet(set.clone()),
                    _ => unreachable!("the tests make only the steps above"),
                })
                .collect()
        }
    }
}
