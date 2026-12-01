use super::model::{Calls, Landing, Progress, Slots, Totals, resolve_ranges};
use super::*;

#[test]
fn query_slots_are_exclusive_and_recycle_only_after_discard() {
    let mut slots = Slots::new();
    let a = slots.take(3).unwrap();
    let b = slots.take(3).unwrap();
    let c = slots.take(3).unwrap();
    assert_eq!([a, b, c], [0, 1, 2]);
    assert_eq!(slots.take(3), None);
    let mut progress = Progress::default();
    progress.submit(1, 10);
    assert!(matches!(progress.landing(1, 10), Landing::Read(_)));
    progress.acknowledge();
    assert_eq!(
        slots.take(3),
        None,
        "a report must not free a replayable slot"
    );
    assert!(progress.releasable(10));
    slots.release([b]);
    assert_eq!(slots.take(3), Some(b));
    assert_eq!(slots.take(3), None);
    assert_eq!(slots.live, 3);
    assert_eq!(slots.peak, 3);
}

#[test]
fn replay_before_landing_waits_for_b_and_discard_quarantines_the_slots() {
    let mut slots = Slots::new();
    let owned = vec![slots.take(2).unwrap(), slots.take(2).unwrap()];
    let mut progress = Progress::default();
    progress.submit(7, 40); // A
    progress.submit(7, 41); // B overwrites the same queries/readback
    assert_eq!(progress.landing(7, 40), Landing::Waiting);
    assert_eq!(progress.reported, 0);
    // Reset/discard before B: ownership leaves the recording but not the pool.
    assert!(!progress.releasable(40));
    assert_eq!(slots.take(2), None);
    assert!(progress.releasable(41));
    slots.release(owned);
    let a = slots.take(2).unwrap();
    let b = slots.take(2).unwrap();
    assert_ne!(a, b);
    assert_eq!(slots.take(2), None);
}

#[test]
fn latest_result_is_never_multiplied_for_missing_executions() {
    let mut progress = Progress::default();
    progress.submit(11, 5);
    progress.submit(11, 6);
    let Landing::Read(receipt) = progress.landing(11, 6) else {
        panic!("latest fence retired")
    };
    assert_eq!(receipt.execution, 2);
    assert_eq!(receipt.missing_executions, 1);
    assert!(receipt.reused);
    let mut sum = Totals::default();
    sum.add([7; 14]);
    assert_eq!(
        sum.words, [7; 14],
        "one observed buffer, not two executions"
    );
    assert_eq!(sum.queries, 1);
    progress.acknowledge();
    assert_eq!(progress.landing(11, 6), Landing::Nothing);
    progress.submit(11, 7);
    let Landing::Read(receipt) = progress.landing(11, 7) else {
        panic!("third fence retired")
    };
    assert_eq!(receipt.missing_executions, 0);
    assert!(
        receipt.reused,
        "even an individually observed replay remains identified"
    );
}

#[test]
fn removed_device_and_changed_domain_are_explicit_gaps() {
    let mut removed = Progress::default();
    removed.submit(1, 4);
    assert_eq!(removed.landing(1, u64::MAX), Landing::Gap("device_removed"));
    assert!(!removed.releasable(u64::MAX));
    assert!(
        !removed.releasable(10),
        "an invalid recording remains quarantined"
    );
    let mut changed = Progress::default();
    changed.submit(1, 4);
    changed.submit(2, 9);
    assert_eq!(
        changed.landing(2, 9),
        Landing::Gap("retirement_domain_changed")
    );
    assert!(!changed.releasable(9));
    let never_submitted = Progress::default();
    assert!(never_submitted.releasable(0));
}

#[test]
fn only_complete_queries_are_resolved_in_contiguous_ranges() {
    assert_eq!(
        resolve_ranges([
            (8, true),
            (4, true),
            (5, false),
            (6, true),
            (7, true),
            (2, false)
        ]),
        vec![(4, 1), (6, 3)]
    );
    assert!(resolve_ranges([(0, false), (1, false)]).is_empty());
}

#[test]
fn merged_runs_count_one_physical_call_with_all_requested_records() {
    let mut calls = Calls::default();
    calls.add(Operation::Direct(5));
    calls.add(Operation::Indirect {
        records: 7,
        counted: false,
        merged: true,
    });
    calls.add(Operation::Indirect {
        records: 12,
        counted: true,
        merged: false,
    });
    assert_eq!(calls.physical, 3);
    assert_eq!(calls.direct, 1);
    assert_eq!(calls.indirect, 2);
    assert_eq!(calls.merged, 1);
    assert_eq!(calls.counted, 1);
    assert_eq!(calls.requested_records, 19);
    assert_eq!(calls.direct_groups, 5);
    let measured = 2;
    assert_eq!(
        calls.physical - measured,
        1,
        "capacity failure is a missing call, not a zero result"
    );
}

#[test]
fn all_statistics_words_are_summed_and_overflow_is_explicit() {
    let mut totals = Totals::default();
    totals.add(std::array::from_fn(|i| i as u64));
    totals.add(std::array::from_fn(|i| 100 + i as u64));
    assert_eq!(totals.words, std::array::from_fn(|i| 100 + 2 * i as u64));
    assert_eq!(totals.queries, 2);
    assert!(!totals.overflow);
    totals.add([u64::MAX; 14]);
    assert!(totals.overflow);
    assert_eq!(totals.words, [u64::MAX; 14]);
}

#[test]
fn metadata_capacity_and_utf8_storage_are_bounded() {
    let budget = Budget::new(2);
    assert!(budget.take());
    assert!(budget.take());
    assert!(!budget.take());
    budget.release();
    assert!(budget.take());
    assert!(!budget.take());
    assert_eq!(prefix("aéz", 2), "a");
    assert_eq!(prefix("aéz", 3), "aé");
    assert_eq!(prefix("aéz", 0), "");
    assert_eq!(READBACK_BYTES, 3_670_016);
    assert!(READBACK_BYTES.is_multiple_of(65_536));
    assert_ne!(NO_SLOT, NO_BACKING);
    assert_ne!(NO_GROUP, NO_SLOT);
}
