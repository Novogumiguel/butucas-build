//! The passes of ours over copies in the card's memory in fewer dispatches
//! (`VICTORY_CARD_PASS_JOIN=1`): the compare shader that takes a table of
//! runs, and the code that batches a copy's spans into it. The shader's text
//! is [`super::CARD_COMPARE`]'s, so the hash is one.

use std::sync::atomic::Ordering;

use windows::Win32::Graphics::Direct3D12::*;

use super::card_pass;

/// Runs of [`CARD_COMPARE_RUNS`] a dispatch takes: root constants are 64
/// dwords with the three root views, 4 of them are the pass's and 4 a run's.
pub(super) const RUNS_PER_PASS: usize = 12;

/// [`CARD_COMPARE`] with the span in a table of runs instead of in the
/// constants, the same hash of the same pieces (`VICTORY_CARD_PASS_JOIN=1`).
/// A group finds its run by walking the table (each run takes as many groups
/// as it has pieces), so one dispatch does what one dispatch a run did: the
/// runs of one copy and one mode, each its first piece, its piece count and
/// the byte its first result goes to in `differs`. The hash and what is
/// stored are the text the other shader has (`card_hash_body!`).
pub(super) const CARD_COMPARE_RUNS: &str = concat!(
    r#"
#define RS "RootConstants(num32BitConstants=52, b0), SRV(t0), UAV(u0), UAV(u1)"
cbuffer Runs : register(b0) {
    uint skew;     // where the copy starts in its piece 0
    uint size;     // the copy's buffer, in bytes (a multiple of 64 KiB)
    uint compare;  // 0: the hashes are stored; else compared with those stored (2: and then stored)
    uint count;    // runs in the table
    uint4 run[12]; // x: the first piece, y: how many pieces, z: the first result's dword in `differs`, in bytes
};
"#,
    card_hash_decls!(),
    r#"void main(uint3 group : SV_GroupID, uint thread : SV_GroupIndex) {
    uint here = group.x;
    uint at_run = 0u;
    [loop]
    while (at_run + 1u < count && here >= run[at_run].y) {
        here -= run[at_run].y;
        at_run++;
    }
    uint first = run[at_run].x;
    uint out_at = run[at_run].z;
    uint3 id = uint3(here, 0u, 0u);
"#,
    card_hash_body!()
);

/// Whether the passes of ours over copies in the card's memory (the hashes
/// after ranges were sent up, the compare after the lists) take the runs of
/// one copy in as few dispatches as the runs' table holds
/// (`VICTORY_CARD_PASS_JOIN=0` turns it off; on by default). Diagnostics
/// builds can alternate it with `VICTORY_AB` when both pipelines were made
/// at initialization. The whole submission uses one snapshot of this switch.
///
/// A pass a range was 417 dispatches and 226 hash passes a frame (`our
/// passes over copies` line), each a root-constants call, a dispatch and, on
/// the card, the floor a dispatch of 64 threads costs; the submitting thread
/// records every one. The same pieces are hashed and compared by the same
/// code ([`CARD_COMPARE_RUNS`]), the results land in the same dwords, and only
/// the dispatches are fewer. A batch never holds a piece twice when the pass
/// stores hashes as it compares (mode 2), so a later range of the copy still
/// finds what an earlier one stored, as it did when they were dispatches.
pub(super) fn pass_join() -> bool {
    crate::toggled!("VICTORY_CARD_PASS_JOIN")
}

/// Dispatches of those passes since the last frame line: hash, compare.
pub(super) static CARD_DISPATCHES: [std::sync::atomic::AtomicU64; 2] = [const { std::sync::atomic::AtomicU64::new(0) }; 2];

/// A submission with at most one dispatch of runs can record its root
/// constants directly. `VICTORY_CARD_JOIN_STACK=1` enables this path;
/// default off until an in-game comparison shows a benefit.
fn stack_join() -> bool {
    crate::asked_for!("VICTORY_CARD_JOIN_STACK")
}

fn one_dispatch(spans: &[(crate::shadow::CardSpan, u32)], mode: u32) -> Option<u32> {
    if spans.is_empty() || spans.len() > RUNS_PER_PASS {
        return None;
    }
    let mut groups = 0u32;
    for (i, (span, _)) in spans.iter().enumerate() {
        groups = groups.checked_add(span.pieces)?;
        if groups > D3D12_CS_DISPATCH_MAX_THREAD_GROUPS_PER_DIMENSION {
            return None;
        }
        // Mode 2 stores the new hash as it compares. Two overlapping spans
        // need separate dispatches so the second sees the first's writes.
        if mode == 2 && spans[..i].iter().any(|(previous, _)| {
            previous.first < span.first.saturating_add(span.pieces)
                && span.first < previous.first.saturating_add(previous.pieces)
        }) {
            return None;
        }
    }
    Some(groups)
}

/// The passes over the pieces of `spans` (each with its first result's
/// dword in `differs`, `at`), one copy's, in `mode`, with the copy's view
/// and hashes set on the list: one dispatch a span without [`pass_join`],
/// and with it one for as many spans as the runs' table holds.
///
/// # Safety
///
/// As [`card_pass`]; with the join, the list has [`CARD_COMPARE_RUNS`]'s
/// root signature and pipeline set.
pub(super) unsafe fn card_passes(
    list: &ID3D12GraphicsCommandList,
    spans: &[(crate::shadow::CardSpan, u32)],
    size: u32,
    mode: u32,
    joined: bool,
) {
    if spans.is_empty() {
        return;
    }
    let which = usize::from(mode != 0);
    if !joined {
        for (span, at) in spans {
            // SAFETY: the caller's.
            unsafe { card_pass(list, span, size, *at, mode) };
            let n = span.pieces.div_ceil(D3D12_CS_DISPATCH_MAX_THREAD_GROUPS_PER_DIMENSION);
            CARD_DISPATCHES[which].fetch_add(u64::from(n), Ordering::Relaxed);
        }
        return;
    }
    const MOST: u32 = D3D12_CS_DISPATCH_MAX_THREAD_GROUPS_PER_DIMENSION;
    let skew = spans[0].0.skew;
    if stack_join() && let Some(groups) = one_dispatch(spans, mode) {
        let mut words = [0u32; 4 + 4 * RUNS_PER_PASS];
        words[..4].copy_from_slice(&[skew, size, mode, spans.len() as u32]);
        for (i, (span, at)) in spans.iter().enumerate() {
            words[4 + 4 * i..7 + 4 * i].copy_from_slice(&[span.first, span.pieces, at * 4]);
        }
        // SAFETY: same root layout, dispatch group count and run order as
        // the normal joined path; all inputs remain alive for the caller.
        unsafe {
            list.SetComputeRoot32BitConstants(0, 4 + 4 * spans.len() as u32, words.as_ptr().cast(), 0);
            list.Dispatch(groups, 1, 1);
        }
        CARD_DISPATCHES[which].fetch_add(1, Ordering::Relaxed);
        return;
    }
    // The runs of the table (first piece, pieces, result byte), each no more
    // than a dispatch holds, in the order given.
    let mut runs: Vec<[u32; 3]> = Vec::with_capacity(spans.len());
    for (span, at) in spans {
        let mut done = 0;
        while done < span.pieces {
            let n = (span.pieces - done).min(MOST);
            runs.push([span.first + done, n, (at + done) * 4]);
            done += n;
        }
    }
    let mut from = 0;
    while from < runs.len() {
        let mut to = from;
        let mut groups = 0u32;
        while to < runs.len() && to - from < RUNS_PER_PASS && groups + runs[to][1] <= MOST {
            // A piece the pass stores the hash of is not in two runs of one
            // dispatch: the second would race the first's store.
            let again = mode == 2 && runs[from..to].iter().any(|r| r[0] < runs[to][0] + runs[to][1] && runs[to][0] < r[0] + r[1]);
            if again && to > from {
                break;
            }
            groups += runs[to][1];
            to += 1;
        }
        // (A run is never more than MOST pieces, so one always fits.)
        let batch = &runs[from..to];
        let mut words = [0u32; 4 + 4 * RUNS_PER_PASS];
        words[..4].copy_from_slice(&[skew, size, mode, batch.len() as u32]);
        for (i, r) in batch.iter().enumerate() {
            words[4 + 4 * i..7 + 4 * i].copy_from_slice(r);
        }
        // SAFETY: the caller's; the table fits the 52 constants.
        unsafe {
            list.SetComputeRoot32BitConstants(0, 4 + 4 * batch.len() as u32, words.as_ptr().cast(), 0);
            list.Dispatch(groups, 1, 1);
        }
        CARD_DISPATCHES[which].fetch_add(1, Ordering::Relaxed);
        from = to;
    }
}

#[cfg(test)]
mod stack_tests {
    use super::*;

    fn span(first: u32, pieces: u32) -> (crate::shadow::CardSpan, u32) {
        (crate::shadow::CardSpan { from: 0, to: 0, first, pieces, skew: 0 }, first)
    }

    #[test]
    fn one_dispatch_matches_the_join_limits_and_preserves_overlap_order() {
        assert_eq!(one_dispatch(&[span(0, 2), span(2, 3)], 2), Some(5));
        assert_eq!(one_dispatch(&[span(0, 2), span(1, 3)], 2), None);
        assert_eq!(one_dispatch(&[span(0, 2), span(1, 3)], 1), Some(5));
        assert_eq!(one_dispatch(&[span(0, 65535), span(65535, 1)], 1), None);
        assert_eq!(one_dispatch(&vec![span(1, 1); RUNS_PER_PASS + 1], 1), None);
        assert_eq!(one_dispatch(&[], 1), None);
    }
}
