use super::*;

fn query(slot: u32, group: usize, ordinal: u64, pso_ordinal: u64, ended: bool) -> Query {
    Query {
        slot,
        group,
        ended,
        physical_ordinal: ordinal,
        pso_ordinal,
        record_frame: 300,
        operation: Operation::Indirect {
            records: 1,
            counted: false,
            merged: false,
        },
    }
}

#[test]
fn operation_rows_keep_physical_order_and_every_counter() {
    let mut queries = vec![
        query(7, 0, 1, 1, true),
        query(3, 1, 2, 1, true),
        query(9, 0, 3, 2, false),
        query(1, 0, 5, 4, true),
    ];
    queries[0].operation = Operation::Direct(5);
    queries[1].operation = Operation::Indirect {
        records: 7,
        counted: false,
        merged: true,
    };
    queries[3].operation = Operation::Indirect {
        records: 12,
        counted: true,
        merged: false,
    };
    let mut totals = vec![Totals::default(), Totals::default()];
    let mut observed = Vec::new();
    let mut slots_read = Vec::new();
    read_queries(
        &queries,
        &mut totals,
        |slot| {
            slots_read.push(slot);
            std::array::from_fn(|i| u64::from(slot) * 100 + i as u64)
        },
        |query, words| {
            observed.push((
                query.physical_ordinal,
                query.pso_ordinal,
                query.record_frame,
                query.operation,
                *words,
            ));
        },
    );
    assert_eq!(slots_read, [7, 3, 1], "an unfinished slot must not be read");
    assert_eq!(
        observed.iter().map(|r| (r.0, r.1, r.2)).collect::<Vec<_>>(),
        [(1, 1, 300), (2, 1, 300), (5, 4, 300)],
        "failed or unfinished calls must not renumber later operations"
    );
    assert!(matches!(observed[0].3, Operation::Direct(5)));
    assert!(matches!(
        observed[1].3,
        Operation::Indirect {
            records: 7,
            counted: false,
            merged: true
        }
    ));
    assert!(matches!(
        observed[2].3,
        Operation::Indirect {
            records: 12,
            counted: true,
            merged: false
        }
    ));
    assert_eq!(observed[0].4, std::array::from_fn(|i| 700 + i as u64));
    assert_eq!(observed[1].4, std::array::from_fn(|i| 300 + i as u64));
    assert_eq!(observed[2].4, std::array::from_fn(|i| 100 + i as u64));
    assert_eq!(totals[0].words, std::array::from_fn(|i| 800 + 2 * i as u64));
    assert_eq!(totals[1].words, std::array::from_fn(|i| 300 + i as u64));
    assert_eq!([totals[0].queries, totals[1].queries], [2, 1]);
}

#[test]
fn operation_quota_omits_rows_without_changing_aggregate_values() {
    let queries = [
        query(0, 0, 1, 1, true),
        query(1, 0, 2, 2, true),
        query(2, 0, 3, 3, true),
    ];
    let budget = Budget::new(2);
    let mut totals = vec![Totals::default()];
    let mut rows = Vec::new();
    read_queries(
        &queries,
        &mut totals,
        |slot| [u64::from(slot) * 7; 14],
        |query, words| {
            if budget.take() {
                rows.push((query.physical_ordinal, *words));
            }
        },
    );
    assert_eq!(rows, [(1, [0; 14]), (2, [7; 14])]);
    assert_eq!(totals[0].words, [21; 14]);
    assert_eq!(totals[0].queries, 3);
    assert_eq!(totals[0].queries - rows.len() as u64, 1);
    assert!(
        !budget.take(),
        "the report quota is cumulative, not released per frame"
    );
    assert!(
        std::mem::size_of::<Query>() <= 80,
        "per-query metadata stays fixed-size"
    );
    assert_eq!(OPERATION_REPORTS, 65_536);
}

#[test]
fn operation_replay_observes_only_the_latest_buffer_once() {
    let queries = [query(4, 0, 1, 1, true)];
    let mut progress = Progress::default();
    progress.submit(7, 40);
    progress.submit(7, 41);
    assert_eq!(progress.landing(7, 40), Landing::Waiting);
    let Landing::Read(receipt) = progress.landing(7, 41) else {
        panic!("latest fence must retire before reading");
    };
    let mut totals = vec![Totals::default()];
    let mut observed = Vec::new();
    read_queries(
        &queries,
        &mut totals,
        |_| [13; 14],
        |query, words| observed.push((query.physical_ordinal, receipt, *words)),
    );
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0].0, 1);
    assert_eq!(observed[0].1.execution, 2);
    assert_eq!(observed[0].1.missing_executions, 1);
    assert!(observed[0].1.reused);
    assert_eq!(observed[0].2, [13; 14]);
    assert_eq!(
        totals[0].words, [13; 14],
        "never multiply for unobserved execution 1"
    );
    progress.acknowledge();
    assert_eq!(progress.landing(7, 41), Landing::Nothing);
}
