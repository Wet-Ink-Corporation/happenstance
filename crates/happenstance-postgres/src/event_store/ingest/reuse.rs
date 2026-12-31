//! SY-42 on Postgres (#572, ADR-0124): whether each event an ingest skipped is
//! the event the store holds under that identity.
//!
//! The insert decides a skip by identity alone, on the origin pair's unique
//! index (VT-8). An identity can name two events, when a store goes back past
//! events it has synced and then appends. So a call that skipped anything reads
//! the rows it met, once for the whole call, and compares them with what the
//! peer sent. A call that skipped nothing sends no statement.
//!
//! # Why a statement after the insert, and why that is not a race
//!
//! `ON CONFLICT DO NOTHING` returns nothing for a row it skips, so the insert
//! cannot report the held content itself. The read runs in the insert's own
//! transaction at `READ COMMITTED`, so its snapshot is later than the insert
//! and sees every row the insert met, whoever committed it, and every row this
//! call wrote. Nothing changes an event's content, and the removal record's
//! `SHARE` lock, held since the transaction's first statement, keeps out every
//! deletion. So what is read is what was skipped against.
//!
//! # Why the comparison is in Rust
//!
//! The held rows come back and are compared as the contract's own types, by the
//! decoder a read uses. Comparing in SQL would send every skipped payload a
//! second time instead, which costs the same bytes, and would need the tags in
//! a second encoding, because Postgres arrays cannot be ragged.

use std::collections::{BTreeSet, HashMap, HashSet};

use happenstance_core::EventId;
use sqlx::{Postgres, Transaction};

use super::ForeignEvent;
use crate::error::PostgresEventStoreError;
use crate::read_stream::{SELECTED_COLUMNS, decode_row};

/// The skipped events of one group: each one whose identity did not land, and
/// each repeat of an identity the group itself carries earlier.
///
/// The first of a repeated pair is the one that landed, because the rows of one
/// `INSERT ... VALUES` go in in order.
pub(super) fn skipped<'g>(
    events: &'g [ForeignEvent],
    landed: &HashSet<EventId>,
) -> impl Iterator<Item = &'g ForeignEvent> {
    let mut met = HashSet::with_capacity(events.len());
    events
        .iter()
        .filter(move |foreign| !met.insert(foreign.id) || !landed.contains(&foreign.id))
}

/// The rows held under the origin pairs in `$1` and `$2`, in a read's columns.
///
/// Both `IS NOT NULL`s repeat the partial index's predicate, so the planner can
/// seek `event_origin_idx`. The arrays keep the text independent of the batch's
/// size, as the removal probe's do.
pub(super) fn held_sql() -> String {
    format!(
        "SELECT {SELECTED_COLUMNS} FROM event \
         WHERE origin_store IS NOT NULL AND origin_position IS NOT NULL \
         AND (origin_store, origin_position) IN \
         (SELECT * FROM unnest($1::bytea[], $2::bigint[]))"
    )
}

/// The identities among `skipped` that the store holds with different content
/// or a different recorded time.
///
/// An identity with no row is not compared; nothing in a skip can produce one.
///
/// # Errors
///
/// `Driver` if the read fails, and the decoding variants if a held row no
/// longer satisfies the contract's types.
pub(super) async fn diverged(
    transaction: &mut Transaction<'static, Postgres>,
    skipped: &[&ForeignEvent],
) -> Result<BTreeSet<EventId>, PostgresEventStoreError> {
    if skipped.is_empty() {
        return Ok(BTreeSet::new());
    }
    let (stores, positions): (Vec<Vec<u8>>, Vec<i64>) = skipped
        .iter()
        .map(|foreign| {
            (
                foreign.origin.store.to_bytes().to_vec(),
                foreign.origin.position,
            )
        })
        .unzip();
    let held = sqlx::query(&held_sql())
        .bind(stores)
        .bind(positions)
        .fetch_all(&mut **transaction)
        .await?
        .iter()
        .map(|row| decode_row(row).map(|event| (event.id, event)))
        .collect::<Result<HashMap<_, _>, PostgresEventStoreError>>()?;
    Ok(skipped
        .iter()
        .filter(|foreign| {
            held.get(&foreign.id).is_some_and(|held| {
                held.recorded_at != foreign.recorded_at || held.event != foreign.event
            })
        })
        .map(|foreign| foreign.id)
        .collect())
}
