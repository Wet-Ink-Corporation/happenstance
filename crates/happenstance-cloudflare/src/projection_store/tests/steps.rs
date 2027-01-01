//! Steps: how a projection reads its own earlier writes.

use core::fmt;

use wasm_bindgen_test::wasm_bindgen_test;

use super::{
    Authority, CloudflareBatch, CloudflareProjectionStoreError, CommitError, SqlValue, at, balance,
    credit, id, live, open,
};

/// Queues a step that reads account `a`'s balance and writes it back with
/// `amount` added: the read-modify-write a single statement makes unnecessary
/// here, which is why its answer is easy to check.
fn credit_by_reading(batch: &mut CloudflareBatch, amount: i64) {
    batch.push_step(move |sql| {
        let mut rows = sql.exec("SELECT amount FROM balance WHERE account = 'a'", &[])?;
        let held = match rows.next_row().transpose()? {
            Some(row) => match row.values() {
                [SqlValue::Integer(held)] => *held,
                other => panic!("not a balance: {other:?}"),
            },
            None => 0,
        };
        sql.exec(
            "INSERT OR REPLACE INTO balance (account, amount) VALUES ('a', ?1)",
            &[SqlValue::Integer(held + amount)],
        )?;
        Ok(())
    });
}

/// The same events give the same rows whether each has its own batch or all
/// share one.
///
/// PS-12's point, for a store whose batch declares no port-level read. Rejects a
/// step that reads committed state: with every event in one batch it would lose
/// all but the last.
#[wasm_bindgen_test]
fn a_running_total_does_not_depend_on_the_batch_size() {
    const AMOUNTS: [i64; 5] = [7, 11, 13, 17, 19];
    let total: i64 = AMOUNTS.iter().sum();
    for size in 1..=AMOUNTS.len() {
        let (_host, sql, store) = open();
        let mut position = 0;
        for chunk in AMOUNTS.chunks(size) {
            let mut batch = store.batch();
            for amount in chunk {
                credit_by_reading(&mut batch, *amount);
                position += 1;
            }
            store
                .commit_sync(batch, &id(), at(position), Authority::Live)
                .expect("the chunk commits");
        }
        assert_eq!(balance(&sql), Some(total), "batches of {size}");
        assert_eq!(
            store.checkpoint_sync(&id()).expect("it reads"),
            live(position)
        );
    }
}

/// Statements and steps run in the order they were queued.
///
/// Rejects a batch that keeps two lists and runs one before the other.
#[wasm_bindgen_test]
fn statements_and_steps_run_in_the_order_they_were_queued() {
    let (_host, sql, store) = open();
    let mut batch = store.batch();
    assert!(batch.is_empty());
    credit(&mut batch, 7);
    // Doubles what the statement before it wrote, and not what follows.
    batch.push_step(|sql| {
        sql.exec("UPDATE balance SET amount = amount * 2", &[])?;
        Ok(())
    });
    credit(&mut batch, 1);
    assert_eq!(batch.len(), 3);
    assert_eq!(balance(&sql), None, "nothing runs before the commit");

    store
        .commit_sync(batch, &id(), at(1), Authority::Live)
        .expect("the batch commits");

    assert_eq!(balance(&sql), Some(15));
}

/// Why a step refused.
#[derive(Debug, PartialEq)]
struct Overdrawn;

impl fmt::Display for Overdrawn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the balance went negative")
    }
}

impl core::error::Error for Overdrawn {}

/// A step's own error comes back as the type it was, and takes the rows and the
/// checkpoint with it.
#[wasm_bindgen_test]
fn a_failing_step_rolls_the_batch_back_and_keeps_its_error() {
    let (_host, sql, store) = open();
    let mut batch = store.batch();
    credit(&mut batch, 7);
    store
        .commit_sync(batch, &id(), at(1), Authority::Live)
        .expect("the control commits");

    let mut batch = store.batch();
    credit(&mut batch, 100);
    batch.push_step(|_sql| Err(CloudflareProjectionStoreError::step(Overdrawn)));
    let failed = store.commit_sync(batch, &id(), at(2), Authority::Live);

    let Err(CommitError::Store(CloudflareProjectionStoreError::AtStep { index, source })) = failed
    else {
        panic!("the step's error is the commit's: {failed:?}");
    };
    assert_eq!(index, 1, "the credit was step 0");
    let CloudflareProjectionStoreError::Step(refusal) = *source else {
        panic!("the closure's own refusal: {source:?}");
    };
    assert_eq!(refusal.downcast_ref::<Overdrawn>(), Some(&Overdrawn));
    assert_eq!(balance(&sql), Some(7));
    assert_eq!(store.checkpoint_sync(&id()).expect("it reads"), live(1));
}

/// A statement the runtime refuses is named by its place in the batch, with the
/// runtime's own error under it.
///
/// Rejects a batch that reports the bare SQL error: a runner's batch holds
/// hundreds of statements that read alike.
#[wasm_bindgen_test]
fn a_failing_statement_is_named_by_its_index() {
    let (_host, sql, store) = open();
    let mut batch = store.batch();
    credit(&mut batch, 7);
    credit(&mut batch, 7);
    batch.push("INSERT INTO no_such_table VALUES (1)", []);

    let failed = store.commit_sync(batch, &id(), at(1), Authority::Live);

    assert!(
        matches!(
            &failed,
            Err(CommitError::Store(CloudflareProjectionStoreError::AtStep { index: 2, source }))
                if matches!(**source, CloudflareProjectionStoreError::Sql(_))
        ),
        "{failed:?}"
    );
    assert_eq!(balance(&sql), None);
}

/// The batch's `Debug` shows how much it holds and none of the bound values.
#[wasm_bindgen_test]
fn debug_shows_no_bound_value() {
    let (_host, _sql, store) = open();
    let mut batch = store.batch();
    batch.push(
        "DELETE FROM balance WHERE account = ?1",
        [SqlValue::Text("someone's account".to_owned())],
    );
    let shown = format!("{batch:?}");
    assert!(shown.contains("steps: 1"), "{shown}");
    assert!(!shown.contains("someone"), "{shown}");
}
