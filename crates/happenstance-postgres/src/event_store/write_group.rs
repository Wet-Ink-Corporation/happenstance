//! Write groups (#420): which rows one `append`, or one ingested group with its
//! compensation, wrote together, and the log read back in them (SY-39).
//!
//! # What is recorded
//!
//! Migration 3's two columns. `write_group` holds the lowest position the
//! write put in, the same value on every row of it (I-2); `group_guard` holds
//! the guard an ingested group arrived under, in `happenstance-sync`'s stored
//! form, on that first row only. Migration 5's `event_write` records both. An
//! append names its group in the one `INSERT` that writes it. An ingested
//! group's foreign rows are written with `NULL` and stamped in the same call,
//! once the conflict clause has said which landed, because the group is named
//! by the first row it **wrote**, and a re-delivered row burns its position
//! without writing one. Its compensation names the group directly: its
//! positions are the slots above the foreign rows', so they are higher.
//!
//! A row written before migration 3 has `NULL` in both and reads as a group of
//! its own, named by its position, with no guard.
//!
//! # Why the read orders by group and not by position
//!
//! This store does not serialise its writers. Until `0.9.0` two concurrent
//! appends could interleave the positions they drew, G = {5, 7} and H = {6, 8},
//! and such rows stay as they are. A scan by position meets G's rows on both
//! sides of H's first and would tear it.
//! [`GROUPS_SQL`] finds the groups by a scan by position, which meets each
//! group's lowest row first and so finds them in group order, and then reads
//! their rows ordered by group. One statement, so one snapshot, under the same
//! frontier every read here carries. Since `0.9.0` a group's rows are written
//! under one transaction id at positions no other writer drew between, so the
//! frontier passes all of them or none: if its name is visible all its rows are.
//! Older rows that did interleave can still be passed in part, until every
//! transaction that was open when they were written has ended. The upgrade steps
//! wait for that.
//!
//! Behind `sync`, through its declaration in `event_store.rs`, as the ingest
//! module is.

use core::future::poll_fn;
use core::num::NonZeroUsize;

use happenstance_core::{AppendCondition, SequencePosition};
use happenstance_sync::write_group::{GroupPageBuilder, decode_guard};
use happenstance_sync::{GroupPage, ReplicatedEvent, SendWriteGroupStore, Waiting};
use sqlx::postgres::{PgArguments, PgRow};
use sqlx::query::Query;
use sqlx::{PgPool, Postgres, Row as _};

use super::{PostgresEventStore, Visibility, as_i64, position_from_row};
use crate::error::PostgresEventStoreError;

/// The group read, before the frontier predicate is spliced in at `{frontier}`.
///
/// `$1` is `after`, or 0 for the start of the log; `$2` is the page's event
/// budget and `$3` one more.
///
/// * `scan` takes the first `$3` rows above `after` in position order, each
///   with its group. A group's lowest row is its name and sits below the rest
///   of it, so every group named here has its name in the scan, and the
///   groups it names are the lowest above `after`: a prefix of the groups in
///   order. `position > $1` lets the planner seek on the primary key; the
///   `coalesce` then drops the tail of the group `after` names.
/// * `ids` keeps the groups named by the first `$2` of those rows only. The
///   groups those rows belong to hold at least `$2` events between them, so a
///   group named first by the probe row could never fit the page, and leaving
///   it out changes no page; it bounds what the read returns to the rows of
///   `$2` groups.
/// * The two arms read every row of those groups by key, each a join the
///   planner runs as an index lookup per group: by `write_group` through
///   `event_write_group_idx`, and, for a row from before migration 3, whose
///   `write_group` is `NULL`, by its own position through the primary key. One
///   `IN (…) OR …` over both would be a filter over every row of the table.
///   No row is in both arms: a row with a group is not `NULL`, and a legacy
///   row's position names no group but its own.
/// * `sized` gives every row the bytes its group ends at, `through`, counting
///   from the first group in the answer, `opening`. The window's frame ends at
///   the last row with the same `g`, so all of a group's rows carry one total
///   and a group is kept or left out whole. `octet_length` of a `bytea` reads
///   the length out of its TOAST pointer, so no payload is read to be left out.
/// * A group that ends past `{page_bytes}` is left out, unless it is `opening`:
///   that one is answered whole whatever its size (SY-39). Totals only grow, so
///   what is kept is a prefix of the groups in order.
/// * `scanned` is how many rows `scan` found, or `$3` if a group was left out.
///   Fewer than `$3` means the answer reaches the end of the log, which is the
///   only case the page may say [`Waiting::Nothing`]; `ids`' cap cannot change
///   that, because a scan that short has no probe row to leave out.
///
/// `scan` and `sized` are each referenced twice, so Postgres materialises each
/// once and both uses agree.
const GROUPS_SQL: &str = "WITH scan AS (\
     SELECT position AS p, coalesce(write_group, position) AS g FROM event \
     WHERE position > $1 AND coalesce(write_group, position) > $1 AND {frontier} \
     ORDER BY position LIMIT $3), \
     ids AS (SELECT DISTINCT g FROM (SELECT g FROM scan ORDER BY p LIMIT $2) AS head), \
     member AS (\
     SELECT ids.g, e.* FROM ids JOIN event AS e ON e.write_group = ids.g \
     WHERE {frontier} \
     UNION ALL \
     SELECT ids.g, e.* FROM ids JOIN event AS e ON e.position = ids.g \
     WHERE e.write_group IS NULL AND {frontier}), \
     sized AS (SELECT *, min(g) OVER () AS opening, \
     sum(octet_length(data) + coalesce(octet_length(metadata), 0) \
     + octet_length(array_to_string(tags, '')) + coalesce(octet_length(group_guard), 0)) \
     OVER (ORDER BY g) AS through FROM member), \
     counted AS (SELECT CASE \
     WHEN EXISTS (SELECT 1 FROM sized WHERE g > opening AND through > {page_bytes}) \
     THEN $3 ELSE (SELECT count(*) FROM scan) END AS n) \
     SELECT position, event_type, data, metadata, tags, origin_store, \
     origin_position, recorded_at, g AS write_group_first, group_guard, \
     (SELECT n FROM counted) AS scanned \
     FROM sized WHERE NOT (g > opening AND through > {page_bytes}) \
     ORDER BY write_group_first, position";

/// The bytes one page holds, in payload, metadata, tags and guards, unless its
/// first group alone is larger: 8 MiB, as the Durable Object's is (#566, #665).
///
/// A caller asks for events and only then counts their bytes, so without this
/// it would hold every one it asked for. A page may always be short: SY-39 says
/// *at most* `max_events`, and [`Waiting::Unknown`] tells the caller to come
/// back.
const PAGE_BYTES: usize = 8 * 1024 * 1024;

/// [`GROUPS_SQL`] with its binds: `after` (0 for the start of the log), the
/// page's budget, and the probe.
pub(super) fn groups_query(
    sql: &str,
    after: i64,
    max_events: NonZeroUsize,
) -> Query<'_, Postgres, PgArguments> {
    sqlx::query(sql)
        .bind(after)
        .bind(budget(max_events))
        .bind(probe(max_events))
}

/// The budget as the `bigint` a `LIMIT` takes. A budget past `i64::MAX`
/// saturates, which no log can tell apart: it holds fewer positions than that.
fn budget(max_events: NonZeroUsize) -> i64 {
    i64::try_from(max_events.get()).unwrap_or(i64::MAX)
}

/// One more than the budget, so a scan that fills it is told apart from one
/// that reached the end of the log.
fn probe(max_events: NonZeroUsize) -> i64 {
    budget(max_events).saturating_add(1)
}

/// [`GROUPS_SQL`] under `visibility`'s predicate and [`PAGE_BYTES`].
pub(super) fn groups_sql(visibility: Visibility) -> String {
    GROUPS_SQL
        .replace("{frontier}", visibility.predicate())
        .replace("{page_bytes}", &PAGE_BYTES.to_string())
}

impl PostgresEventStore {
    /// Up to `max_events` events of whole write groups above `after`, and up
    /// to [`PAGE_BYTES`] of them, in one statement on the store's runtime.
    ///
    /// The rows are streamed into the page builder and the stream dropped as
    /// soon as it breaks, so only the page's own rows are held, never the
    /// whole answer (H-13).
    async fn read_write_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, PostgresEventStoreError> {
        self.require_schema().await?;
        // A refcounted handle, moved into the `'static` work as every method
        // here moves one.
        let pool = self.pool.clone();
        let sql = groups_sql(self.visibility);
        let after = after.map_or(0, as_i64);
        self.on_runtime(async move { page_of_groups(&pool, &sql, after, max_events).await })
            .await
    }
}

/// Streams [`GROUPS_SQL`]'s rows into a page of at most `max_events` events.
///
/// # Errors
///
/// The driver's error, what [`decode_group_row`] refuses, and
/// [`GroupOrder`](PostgresEventStoreError::GroupOrder) for rows out of group
/// order.
async fn page_of_groups(
    pool: &PgPool,
    sql: &str,
    after: i64,
    max_events: NonZeroUsize,
) -> Result<GroupPage, PostgresEventStoreError> {
    let mut rows = groups_query(sql, after, max_events).fetch(pool);
    let mut page = GroupPageBuilder::new(max_events);
    let mut scanned = 0;
    while let Some(row) = poll_fn(|cx| rows.as_mut().poll_next(cx)).await {
        let row = row?;
        // Every row carries the same count; the first is as good as any.
        scanned = row.try_get::<i64, _>("scanned")?;
        let (first, guard, event) = decode_group_row(&row)?;
        if page.offer(first, guard, event).is_break() {
            return Ok(page.finish(Waiting::Unknown)?);
        }
    }
    let past = if scanned < probe(max_events) {
        Waiting::Nothing
    } else {
        Waiting::Unknown
    };
    Ok(page.finish(past)?)
}

/// One row of [`GROUPS_SQL`]: its group, the group's guard if this is the
/// group's first row, and the event.
///
/// # Errors
///
/// What [`decode_row`](crate::read_stream::decode_row) refuses, a group name
/// that is not a position, and [`StoredGuard`](PostgresEventStoreError::StoredGuard)
/// for a guard the codec cannot read.
fn decode_group_row(
    row: &PgRow,
) -> Result<(SequencePosition, Option<AppendCondition>, ReplicatedEvent), PostgresEventStoreError> {
    let stored = crate::read_stream::decode_row(row)?;
    let first = position_from_row(row.try_get::<i64, _>("write_group_first")?)?;
    let guard = match row.try_get::<Option<Vec<u8>>, _>("group_guard")? {
        Some(bytes) if stored.position == first => Some(
            decode_guard(&bytes)
                .map_err(|source| PostgresEventStoreError::StoredGuard { first, source })?,
        ),
        _ => None,
    };
    let event = ReplicatedEvent::new(stored.id, stored.recorded_at, stored.event);
    Ok((first, guard, event))
}

/// The log in the writes that made it (SY-39): what a runner pushes from and a
/// `StoreSyncPeer` serves a pull from. The `Send` flavour, as this store's
/// `SendIngestStore` is; `trait_variant` derives the bare one.
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
impl SendWriteGroupStore for PostgresEventStore {
    type Error = PostgresEventStoreError;

    async fn read_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, Self::Error> {
        self.read_write_groups(after, max_events).await
    }
}

#[cfg(test)]
mod tests {
    use super::{GROUPS_SQL, groups_sql};
    use crate::event_store::Visibility;
    use crate::migration::MIGRATION_5;

    /// The read carries the frontier in all three of its reads of the table:
    /// the scan that names the groups and both arms that read their rows.
    /// Without it in the scan, a group above the frontier is named and its rows
    /// filtered out, and the page says it read a group it did not; without it
    /// in an arm, a row above the frontier is read beside groups that are not.
    #[test]
    fn the_group_read_carries_the_frontier_in_every_read_of_the_table() {
        let sql = groups_sql(Visibility::Frontier);
        assert_eq!(
            sql.matches(Visibility::Frontier.predicate()).count(),
            3,
            "{sql}"
        );
        assert!(!sql.contains("{frontier}"), "a placeholder survived: {sql}");
    }

    /// The rows are ordered by group, then position; a scan by position is the
    /// read that tears interleaved groups, and the page builder refuses it.
    /// The rows are read by key in two arms, never by a filter over the table.
    #[test]
    fn the_group_read_joins_by_key_and_orders_by_group_first() {
        assert!(
            GROUPS_SQL.ends_with("ORDER BY write_group_first, position"),
            "{GROUPS_SQL}"
        );
        assert!(
            GROUPS_SQL.contains("JOIN event AS e ON e.write_group = ids.g")
                && GROUPS_SQL.contains("JOIN event AS e ON e.position = ids.g")
                && GROUPS_SQL.contains(" UNION ALL "),
            "{GROUPS_SQL}"
        );
        assert!(!GROUPS_SQL.contains(" OR "), "{GROUPS_SQL}");
    }

    /// The stamp names the landed rows by key, never a range: another
    /// transaction may hold any position between two of this group's.
    #[test]
    fn the_stamp_touches_only_the_landed_rows() {
        // A Windows checkout may give the file CRLF line ends.
        let sql = MIGRATION_5.replace("\r\n", "\n");
        let (_, stamp) = sql
            .split_once("UPDATE event\n")
            .expect("the write function stamps an ingested group");
        let (stamp, _) = stamp.split_once(';').expect("the stamp ends");
        assert!(stamp.ends_with("WHERE position = ANY (landed)"), "{stamp}");
        assert!(!stamp.contains(">="), "{stamp}");
    }
}
