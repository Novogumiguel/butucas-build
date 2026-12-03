//! `VICTORY_FILLS_AT_CLOSE=1` (off by default; live with `VICTORY_AB=<s>,VICTORY_FILLS_AT_CLOSE`
//! in an `ab` or diagnostics build): the fills of a list are made when it
//! closes, and looked at again by the write watch's journal at the submission.
//!
//! A fill is one draw's constants: `Step::Fill(dst, src, len)` copies `len`
//! bytes of title memory (a constant allocator's chunk) to the list's own
//! upload memory when the list is submitted, because the title may write the
//! source until then. 11.9 thousand a frame, 85 bytes on average, 1 MB: 1.4 to
//! 1.7 ms of the submitting thread (`fill_now` and the wakes of the helpers),
//! the cost being the count of them, not the bytes.
//!
//! Where the bytes are. Title memory (T) to the list's upload memory (U),
//! once, as before; only the thread and the time change: the list's translator
//! thread at the close, not the lane at the submission. A fill that has to be
//! made again at the submission moves twice.
//!
//! Rule 1 (the title may write what the card reads until it submits): the copy
//! at the close is a guess. It follows the protocol the host copies keep: the
//! write watch is asked about the source pages before the bytes are read
//! (`watch::writes`, which resets the kernel's bits and notes what it found
//! under a number `stamp`), and at the submission asked again. A page the
//! journal notes above `stamp` was written after the bytes were read (or was
//! found by an asking that began after), and the fills in its run are made
//! afresh; the others stand. Nothing is trusted that the second asking did
//! not answer for. Memory the watch cannot answer for is not read early.
//! Rule 2 does not change. Rule 3: a byte written after the close moves twice.
//!
//! Which lists: those with no step that writes title memory (a copy, a
//! placed copy, a step of ours), so that no step before a fill changes what
//! it reads or the memory it fills; and whose fills do not overlap in their
//! destination, so that doing some of them earlier cannot change which of two
//! fills to the same bytes comes last.
//!
//! Cost to watch: one asking of the kernel for each run of source pages a list
//! has at the close (`WARM_AT_CLOSE` found that kind of asking dear, 3/12);
//! the line says how many.

use super::*;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Whether fills are made at the close (`VICTORY_FILLS_AT_CLOSE=1`).
pub(super) fn on() -> bool {
    crate::toggled_off!("VICTORY_FILLS_AT_CLOSE")
}

/// Source ranges this near (bytes) are one run, one asking.
const GAP: usize = 512 << 10;

/// What a list made early: the runs of source memory with the number each was
/// asked under, the fills (step, run) done, and the steps' epoch they were
/// made for.
pub(super) struct Early {
    epoch: u64,
    runs: Vec<(usize, usize, u64)>,
    fills: Vec<(usize, usize)>,
}

/// Per frame: [0] lists looked at, [1] lists that made fills early, [2]
/// fills made, [3] bytes, [4] runs asked at the close, [5] ns at the close, [6]
/// lists checked at the submission, [7] fills that stood, [8] fills left to
/// the submission, [9] ns checking, [10] lists left out for a step that
/// writes title memory or overlapping fills.
static COUNT: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];

fn count(i: usize, n: u64) {
    COUNT[i].fetch_add(n, Relaxed);
}

/// Makes the fills `(step, dst, src, len)` early. None if there is none to
/// make or they may not be made early.
pub(super) fn make(fills: &[(usize, usize, usize, usize)], epoch: u64) -> Option<Early> {
    if fills.is_empty() {
        return None;
    }
    let mut by_dst: Vec<(usize, usize)> = fills.iter().map(|f| (f.1, f.1 + f.3)).collect();
    by_dst.sort_unstable();
    if by_dst.windows(2).any(|w| w[1].0 < w[0].1) {
        count(10, 1);
        return None;
    }
    let mut order: Vec<usize> = (0..fills.len()).collect();
    order.sort_unstable_by_key(|&i| fills[i].2);
    let mut early = Early { epoch, runs: Vec::new(), fills: Vec::new() };
    let mut i = 0;
    while i < order.len() {
        let lo = fills[order[i]].2;
        let mut hi = lo + fills[order[i]].3;
        let mut k = i + 1;
        while k < order.len() && fills[order[k]].2 <= hi + GAP {
            hi = hi.max(fills[order[k]].2 + fills[order[k]].3);
            k += 1;
        }
        count(4, 1);
        // Asked before the bytes are read: what is noted at or below the
        // number is in them.
        if let Some((stamp, _)) = crate::watch::writes(lo, hi, true) {
            let run = early.runs.len();
            early.runs.push((lo, hi, stamp));
            for &j in &order[i..k] {
                let (step, dst, src, len) = fills[j];
                copy_mapped(dst as *mut u8, src as *const u8, len, false);
                early.fills.push((step, run));
                count(2, 1);
                count(3, len as u64);
            }
        }
        i = k;
    }
    (!early.fills.is_empty()).then_some(early)
}

/// The steps of `early` whose fills stand, sorted: asked again, the journal
/// notes nothing above the number of the run's asking.
pub(super) fn standing(early: &Early, epoch: u64) -> Vec<usize> {
    if early.epoch != epoch {
        return Vec::new();
    }
    let began = std::time::Instant::now();
    let good: Vec<bool> = early
        .runs
        .iter()
        .map(|&(lo, hi, stamp)| crate::watch::writes(lo, hi, true).is_some_and(|(_, pages)| pages.iter().all(|p| p.1 <= stamp)))
        .collect();
    let mut steps: Vec<usize> = early.fills.iter().filter(|f| good[f.1]).map(|f| f.0).collect();
    steps.sort_unstable();
    count(6, 1);
    count(7, steps.len() as u64);
    count(8, (early.fills.len() - steps.len()) as u64);
    count(9, began.elapsed().as_nanos() as u64);
    steps
}

impl HostList {
    /// At the close, on the translator thread: the fills made early.
    pub(super) fn fills_at_close(&self) {
        count(0, 1);
        let d = self.deferred();
        let mut fills = Vec::new();
        for (i, step) in d.copies.iter().enumerate() {
            match step {
                Step::Copy(..) | Step::Run(_) | Step::Placed(_) => {
                    count(10, 1);
                    return;
                }
                &Step::Fill(dst, src, len, ref to) if len > 0 && matches!(to, None | Some(card_steps::FillTo::Slot(..))) => {
                    fills.push((i, dst, src, len));
                }
                _ => {}
            }
        }
        let epoch = d.copies.epoch;
        drop(d);
        let began = std::time::Instant::now();
        let early = make(&fills, epoch);
        count(5, began.elapsed().as_nanos() as u64);
        if let Some(early) = early {
            count(1, 1);
            self.deferred().early = Some(early);
        }
    }

    /// At the submission: the steps whose fills were made early and stand.
    pub(super) fn fills_standing(&self) -> Vec<usize> {
        let (early, epoch) = {
            let mut d = self.deferred();
            (d.early.take(), d.copies.epoch)
        };
        early.map_or_else(Vec::new, |early| standing(&early, epoch))
    }
}

/// The frame line.
pub(super) fn line(frames: f64) {
    let n: Vec<f64> = COUNT.iter().map(|n| n.swap(0, Relaxed) as f64 / frames).collect();
    if n[0] > 0.0 {
        tracing::info!(
            "fills made when a list closes (VICTORY_FILLS_AT_CLOSE) per frame: {:.0} lists looked at, {:.0} made some ({:.0} left out for a step that writes title memory or fills that overlap), {:.0} fills, {:.2} MB, {:.0} askings of the write watch, {:.2} ms at the close; at the submission {:.0} lists, {:.0} fills stood, {:.0} left to the submission, {:.2} ms checking",
            n[0], n[1], n[10], n[2], n[3] / 1048576.0, n[4], n[5] / 1e6, n[6], n[7], n[8], n[9] / 1e6,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
    const MEM_WRITE_WATCH: u32 = 0x20_0000;

    fn heap(bytes: usize) -> usize {
        // SAFETY: a fresh write-watched allocation, freed by the caller.
        let p = unsafe { VirtualAlloc(std::ptr::null(), bytes, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) } as usize;
        assert_ne!(p, 0);
        p
    }

    /// A fill made at the close stands if nothing wrote its source pages
    /// since, and is made again if the title wrote them after.
    #[test]
    fn a_fill_made_early_stands_only_while_its_source_is_unwritten() {
        let _guard = crate::watch::ask_once_test_lock();
        let src = heap(4 << 20);
        let mut dst = vec![0u8; 4096];
        let (a, b) = (src + (1 << 20), src + (3 << 20));
        // SAFETY: committed memory of ours.
        unsafe {
            (a as *mut u8).write_volatile(7);
            (b as *mut u8).write_volatile(9);
        }
        let d = dst.as_mut_ptr() as usize;
        let fills = [(0, d, a, 16), (1, d + 64, b, 16)];
        let early = make(&fills, 5).expect("made");
        assert_eq!((dst[0], dst[64]), (7, 9));
        assert_eq!(standing(&early, 5), vec![0, 1]);
        // Another epoch of the steps: nothing stands.
        assert!(standing(&early, 6).is_empty());
        // The title writes the second source after the close.
        // SAFETY: committed memory of ours.
        unsafe { (b as *mut u8).write_volatile(11) };
        assert_eq!(standing(&early, 5), vec![0]);
        // SAFETY: our allocation.
        unsafe { VirtualFree(src as *mut _, 0, MEM_RELEASE) };
    }

    /// What the early fills cost against what the lane does now: 243 lists of
    /// 49 fills of 85 bytes a frame in 256 KiB chunks of a 64 MiB write-watched
    /// heap, the title's writes before the close. Run by hand: `cargo test
    /// --profile quick -p victory-gpu --lib fills_early_microbench -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn fills_early_microbench() {
        let _guard = crate::watch::ask_once_test_lock();
        const LISTS: usize = 243;
        const FILLS: usize = 49;
        let heap_base = heap(64 << 20);
        let mut seed = 99u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let mut upload = vec![0u8; LISTS * FILLS * 256];
        let up = upload.as_mut_ptr() as usize;
        let (mut lane, mut close, mut check, mut redo) = (0.0, 0.0, 0.0, 0.0);
        let frames = 30;
        for frame in 0..frames {
            let lists: Vec<Vec<(usize, usize, usize, usize)>> = (0..LISTS)
                .map(|l| {
                    let chunk = heap_base + next(256) * (256 << 10);
                    (0..FILLS).map(|f| (f, up + (l * FILLS + f) * 256, chunk + f * 256, 85)).collect()
                })
                .collect();
            // The title writes the constants.
            for l in &lists {
                for f in l {
                    // SAFETY: committed memory of ours.
                    unsafe { (f.2 as *mut u8).write_volatile(frame as u8) };
                }
            }
            // As now: all the fills on the lane, one thread.
            let began = std::time::Instant::now();
            for l in &lists {
                for f in l {
                    copy_mapped(f.1 as *mut u8, f.2 as *const u8, f.3, false);
                }
            }
            lane += began.elapsed().as_secs_f64() * 1e3;
            // At the close, then the check at the submission.
            let began = std::time::Instant::now();
            let made: Vec<_> = lists.iter().map(|l| make(l, 1)).collect();
            close += began.elapsed().as_secs_f64() * 1e3;
            // A tenth of the lists get a late write.
            for l in lists.iter().step_by(10) {
                // SAFETY: committed memory of ours.
                unsafe { (l[0].2 as *mut u8).write_volatile(0xee) };
            }
            let began = std::time::Instant::now();
            let stood: Vec<Vec<usize>> = made.iter().map(|e| e.as_ref().map_or_else(Vec::new, |e| standing(e, 1))).collect();
            check += began.elapsed().as_secs_f64() * 1e3;
            let began = std::time::Instant::now();
            for (l, ok) in lists.iter().zip(&stood) {
                for f in l.iter().filter(|f| ok.binary_search(&f.0).is_err()) {
                    copy_mapped(f.1 as *mut u8, f.2 as *const u8, f.3, false);
                }
            }
            redo += began.elapsed().as_secs_f64() * 1e3;
        }
        let n = frames as f64;
        eprintln!(
            "a frame: fills on the lane now {:.2} ms; early: {:.2} ms at the close (list threads), {:.2} ms checking and {:.2} ms redoing the 10 % written late on the lane",
            lane / n, close / n, check / n, redo / n
        );
        // SAFETY: our allocation.
        unsafe { VirtualFree(heap_base as *mut _, 0, MEM_RELEASE) };
    }
}
