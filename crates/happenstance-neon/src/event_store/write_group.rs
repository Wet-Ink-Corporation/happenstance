//! Write groups (#420): which rows one `append`, or one ingested group with its
//! compensation, wrote together, and the log read back in them (SY-39).
//!
//! # What is recorded
//!
//! Migration 3's two columns. `write_group` holds the lowest position the
//! write put in, the same value on every row of it (I-2); `group_guard` holds
//! the guard an ingested group arrived under, in `happenstance-sync`'s stored
//! form, on that first row only. A row written before migration 3 has `NULL`
//! in both and reads as a group of its own, named by its position.
//!
//! An append knows its group before it writes: the first position it drew. An
//! ingest cannot: which of a group's rows land is decided
//! by the conflict clause inside the statement's `ins` CTE, and the rows a
//! data-modifying CTE writes are invisible to the rest of its statement. So
//! the ingest writes every row with [`PROVISIONAL_GROUP`], a negative tag
//! naming its group's index in the call, and `stamp_statement`'s `UPDATE`,
//! the last statement of the same request and so the same transaction,
//! replaces each tag with the lowest position its group landed and puts the
//! group's guard on that row. A position is never negative, so a tag cannot be
//! mistaken for a name, and none outlives the commit.
//!
//! # Why the read orders by group and not by position
//!
//! This store does not serialise its writers. Until `0.9.0` two concurrent
//! appends could interleave the positions they drew, G = {5, 7} and H = {6, 8},
//! and such rows stay as they are: a scan by position would tear G. The read names the groups with a scan by position,
//! which meets each group's lowest row first and so finds them in order, and
//! then reads their rows ordered by group. One statement, so one snapshot,
//! under the frontier every read here carries. A group's rows are written under
//! one transaction id at positions no other writer drew between, so if its name
//! is visible all its rows are. No cursor is needed: one round trip answers one
//! page.
//!
//! Behind `sync`, through its declaration in `event_store.rs`, as the ingest
//! module is.

use core::num::NonZeroUsize;

use base64::Engine as _;
use happenstance_core::{AppendCondition, SequencePosition};
use happenstance_sync::write_group::{GroupPageBuilder, decode_guard, encode_guard};
use happenstance_sync::{GroupPage, IngestGroup, ReplicatedEvent, Waiting, WriteGroupStore};

use super::{
    BASE64, NeonEventStore, SELECTED_COLUMNS, as_i64, decode_base64, decode_body, decode_row,
    first_result_set, position_from_text,
};
use crate::error::NeonError;
use crate::insert_sql;
use crate::transport::{SqlRequest, SqlStatement, SqlTransport};
use crate::wire::ResultSet;

/// An ingested row's provisional `write_group`: its group's index in the call,
/// `grp`, as `-(grp + 1)`, so the first group is `-1` and no tag is zero or a
/// position. Read off `b`, the rows subquery `insert_sql::insert` joins.
pub(super) const PROVISIONAL_GROUP: &str = "-(b.grp + 1)";

/// The bytes one page of groups holds, before
/// [`page_bytes`](NeonEventStore::page_bytes) fits it to the response ceiling:
/// 8 MiB, as the Durable Object's is (#566, #665).
///
/// A caller asks for events and only then counts their bytes. The default
/// pull asks for 129, and as many at 1 MiB are a 185 MB answer, over a ceiling
/// of 64 MiB: the pull failed as [`NeonError::ResponseTooLarge`], and so did
/// every retry.
const PAGE_BYTES: usize = 8 * 1024 * 1024;

/// What one row adds to an answer whatever it holds: the names of its thirteen
/// columns, its identity, its numbers and the JSON around them, about 300
/// bytes. Counted because a page of many small events is mostly this, and
/// would pass a lowered response ceiling on it alone.
const ROW_BYTES: usize = 512;

/// What fills a foreign row's last four columns: the origin the peer sent,
/// and [`PROVISIONAL_GROUP`], spelled out because `concat!` takes literals
/// only. `the_foreign_origin_ends_with_the_provisional_group` keeps the two
/// spellings one.
pub(super) const FOREIGN_ORIGIN: &str =
    "b.origin_store, b.origin_position, b.recorded_at, -(b.grp + 1)";

impl<T: SqlTransport> NeonEventStore<T> {
    /// What fills a compensation's last four columns: the origin an append
    /// stamps, [`insert_sql::local_origin`]'s, and its group's
    /// [`PROVISIONAL_GROUP`], so the stamp names it with its losing event.
    pub(super) fn compensation_origin(&self) -> String {
        format!(
            "{}, {PROVISIONAL_GROUP}",
            insert_sql::local_origin(&self.config)
        )
    }
}

impl<T> NeonEventStore<T> {
    /// The ingest request's last statement: each provisional tag this
    /// transaction wrote replaced by the lowest position its group landed, and
    /// that row given the group's guard.
    ///
    /// `$1` is a `jsonb` array of every group's stored guard, base64, or
    /// `null` for none, indexed by the group's index in the call, which is
    /// `-tag - 1`. `->>` of a JSON `null` is SQL `NULL`, and `decode` of
    /// `NULL` is `NULL`, so a group with no guard stores none.
    ///
    /// Both reads of the table are bounded by `xact_id =
    /// pg_current_xact_id()`, served by the index on that column: only this
    /// call's rows can carry a tag, and the filter says so to the planner. A
    /// group that landed nothing has no row, so nothing to stamp; its
    /// compensation was not written either.
    ///
    /// It has to run inside the request's `SAVEPOINT`, as the write does: an
    /// `UPDATE` puts its own transaction id on the row, and the frontier is
    /// found from that id (migration 5).
    ///
    /// # Errors
    ///
    /// [`NeonError::UnstorableGuard`] for a guard the codec refuses, before
    /// anything is sent.
    pub(super) fn stamp_statement<E>(
        &self,
        groups: &[IngestGroup<'_>],
    ) -> Result<SqlStatement, NeonError<E>> {
        let guards = groups
            .iter()
            .enumerate()
            // `kept_guard`: a guard carrying `after` is refused, not kept (SY-6).
            .map(|(group, ingested)| match ingested.kept_guard() {
                Some(guard) => encode_guard(guard)
                    .map(|stored| serde_json::Value::String(BASE64.encode(stored)))
                    .map_err(|source| NeonError::UnstorableGuard { group, source }),
                None => Ok(serde_json::Value::Null),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let event = self.config.qualified_event();
        let sql = format!(
            "UPDATE {event} AS e SET write_group = g.first, \
             group_guard = CASE WHEN e.position = g.first \
             THEN decode(($1::jsonb) ->> ((-g.tag - 1)::int), 'base64') END \
             FROM (SELECT write_group AS tag, min(position) AS first FROM {event} \
             WHERE xact_id = pg_current_xact_id() AND write_group < 0 \
             GROUP BY write_group) AS g \
             WHERE e.xact_id = pg_current_xact_id() AND e.write_group = g.tag"
        );
        Ok(SqlStatement::with_params(
            sql,
            vec![serde_json::Value::String(
                serde_json::Value::Array(guards).to_string(),
            )],
        ))
    }

    /// The group read: every row of the lowest groups above `after`, ordered
    /// by group, as one read-only statement.
    ///
    /// * `scan` takes the first `max + 1` rows above `after` in position order,
    ///   each with its group. A group's lowest row is its name and sits below
    ///   the rest of it, so the groups `scan` names are the lowest above
    ///   `after`, a prefix in order.
    /// * `ids` keeps the groups named by the first `max` of those rows only.
    ///   Those rows' groups hold at least `max` events between them, so a group
    ///   named first by the probe row could never fit the page, and leaving it
    ///   out changes no page while bounding the answer to `max` groups' rows.
    /// * Two arms read those groups' rows by key: by `write_group` through the
    ///   partial index, and, for a row from before migration 3, by position
    ///   through the primary key. One `IN (…) OR …` over both would be a filter
    ///   over every row of the table. No row is in both arms.
    /// * `sized` gives every row the bytes its group ends at, `through`, counting
    ///   from the first group in the answer, `opening`. The window's frame ends
    ///   at the last row with the same `g`, so all of a group's rows carry one
    ///   total and a group is kept or left out whole. A group that ends past
    ///   [`page_bytes`](Self::page_bytes) is left out, unless it is `opening`,
    ///   which is answered whole whatever its size (SY-39). It is decided here
    ///   and not by the page builder because this store has no cursor to stop:
    ///   what the statement returns has crossed the wire and is held whole.
    /// * `scanned` is how many rows `scan` found, or its whole `LIMIT` if a
    ///   group was left out: fewer than it asked for means the answer reaches
    ///   the end of the log, the only case a page may say
    ///   [`Waiting::Nothing`].
    ///
    /// The schema version is checked in the first arm's own `WHERE` and not in
    /// `scan` (#579): on an empty log the join reads the table first, finds
    /// nothing, and never runs `scan` at all. Both arms of `member` run, so one
    /// check is enough.
    ///
    /// The bounds are interpolated `i64`s, as `read_request`'s are, so no
    /// caller string reaches the SQL. The order is by two `bigint` columns of
    /// its own, `sort_group` and `sort_position`, because a `UNION`'s `ORDER BY`
    /// names output columns and `position` is a text alias here.
    fn groups_request(&self, after: i64, max: i64) -> SqlRequest {
        SqlRequest::single(self.groups_statement(after, max)).read_only()
    }

    /// [`groups_request`](Self::groups_request)'s one statement, which
    /// `NeonSyncPeer`'s pull sends beside the identity read (#131).
    pub(super) fn groups_statement(&self, after: i64, max: i64) -> SqlStatement {
        let event = self.config.qualified_event();
        let probe = max.saturating_add(1);
        let past_the_page = format!("g > opening AND through > {}", self.page_bytes());
        let sql = format!(
            "WITH scan AS (SELECT position AS p, coalesce(write_group, position) AS g \
             FROM {event} \
             WHERE position > {after} AND coalesce(write_group, position) > {after} \
             AND {frontier} ORDER BY position LIMIT {probe}), \
             ids AS (SELECT DISTINCT g FROM (SELECT g FROM scan ORDER BY p LIMIT {max}) AS head), \
             member AS (\
             SELECT ids.g, e.* FROM ids JOIN {event} AS e ON e.write_group = ids.g \
             WHERE {frontier} AND {version} \
             UNION ALL \
             SELECT ids.g, e.* FROM ids JOIN {event} AS e ON e.position = ids.g \
             WHERE e.write_group IS NULL AND {frontier}), \
             sized AS (SELECT *, min(g) OVER () AS opening, \
             sum({ROW_BYTES} + octet_length(data) + coalesce(octet_length(metadata), 0) \
             + octet_length(to_jsonb(event_type)::text) + octet_length(to_jsonb(tags)::text) \
             + coalesce(octet_length(group_guard), 0)) \
             OVER (ORDER BY g) AS through FROM member), \
             counted AS (SELECT (CASE \
             WHEN EXISTS (SELECT 1 FROM sized WHERE {past_the_page}) \
             THEN {probe} ELSE (SELECT count(*) FROM scan) END)::text AS n) \
             SELECT {SELECTED_COLUMNS}, g::text AS write_group_first, \
             encode(group_guard, 'base64') AS group_guard, \
             (SELECT n FROM counted) AS scanned, \
             g AS sort_group, sized.position AS sort_position \
             FROM sized WHERE NOT ({past_the_page}) \
             ORDER BY sort_group, sort_position",
            frontier = self.frontier(),
            version = self.at_this_version()
        );
        SqlStatement::new(sql)
    }

    /// The bytes one group read may answer, unless its first group alone is
    /// larger: [`PAGE_BYTES`], or half of a lower
    /// [`max_response_bytes`](crate::NeonConfig::max_response_bytes).
    ///
    /// A row counts as [`ROW_BYTES`], its payload, metadata and guard as
    /// stored, and its type and tags as the JSON they are answered in, whose
    /// escapes can outweigh them. Half, because the stored bytes are answered
    /// as base64 with escaped line breaks, 1.4 bytes for one.
    fn page_bytes(&self) -> usize {
        PAGE_BYTES.min(self.config.max_response_bytes.div_ceil(2))
    }
}

impl<T: SqlTransport> NeonEventStore<T> {
    /// Up to `max_events` events of whole write groups above `after`, in one
    /// round trip.
    ///
    /// The answer holds whole groups up to [`page_bytes`](Self::page_bytes),
    /// or one larger group alone, and the page builder keeps what `max_events`
    /// allows. A single group whose answer passes `max_response_bytes` is the
    /// one thing that can still fail as [`NeonError::ResponseTooLarge`].
    async fn read_write_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, NeonError<T::Error>> {
        let request = self.groups_request(after.map_or(0, as_i64), group_budget(max_events));
        let response = self.send(request).await?;
        let body = decode_body::<T::Error>(&response, self.config.max_response_bytes)?;
        decode_group_page(first_result_set::<T::Error>(&body)?, max_events)
    }
}

/// `max_events` as the group read's `max` bound.
///
/// A budget past `i64::MAX` saturates, which no log can tell apart: it holds
/// fewer positions than that.
pub(super) fn group_budget(max_events: NonZeroUsize) -> i64 {
    i64::try_from(max_events.get()).unwrap_or(i64::MAX)
}

/// The page one answer of [`groups_statement`](NeonEventStore::groups_statement)
/// holds, read with a budget of `max_events`: whole groups, and whether the
/// scan reached the end of the log.
///
/// # Errors
///
/// What [`decode_group_row`] refuses, a `scanned` column that is not a
/// number, and [`NeonError::GroupOrder`] for rows the page builder refuses.
pub(super) fn decode_group_page<E>(
    set: &ResultSet,
    max_events: NonZeroUsize,
) -> Result<GroupPage, NeonError<E>> {
    // One more than the budget, so a scan that fills it is told apart from
    // one that reached the end of the log.
    let probe = group_budget(max_events).saturating_add(1);
    let rows = &set.rows;
    let scanned = match rows.first() {
        Some(row) => text::<E>(row, "scanned")?
            .parse::<i64>()
            .map_err(|_| NeonError::MissingColumn { column: "scanned" })?,
        None => 0,
    };
    let mut page = GroupPageBuilder::new(max_events);
    for row in rows {
        let (first, guard, event) = decode_group_row::<E>(row)?;
        if page.offer(first, guard, event).is_break() {
            return Ok(page.finish(Waiting::Unknown)?);
        }
    }
    let past = if scanned < probe {
        Waiting::Nothing
    } else {
        Waiting::Unknown
    };
    Ok(page.finish(past)?)
}

/// One column of one row, as text, or the shape complaint.
fn text<'r, E>(row: &'r serde_json::Value, column: &'static str) -> Result<&'r str, NeonError<E>> {
    row.get(column)
        .and_then(serde_json::Value::as_str)
        .ok_or(NeonError::MissingColumn { column })
}

/// One row of the group read: its group, the group's guard if this is the
/// group's first row, and the event.
///
/// # Errors
///
/// What `decode_row` refuses, a group name that is not a position, a guard
/// column that is not base64, and [`NeonError::StoredGuard`] for a guard the
/// codec cannot read.
fn decode_group_row<E>(
    row: &serde_json::Value,
) -> Result<(SequencePosition, Option<AppendCondition>, ReplicatedEvent), NeonError<E>> {
    let stored = decode_row::<E>(row)?;
    let first = position_from_text::<E>(text::<E>(row, "write_group_first")?)?;
    let guard = match row.get("group_guard").and_then(serde_json::Value::as_str) {
        Some(encoded) if stored.position == first => Some(
            decode_guard(&decode_base64::<E>(encoded)?)
                .map_err(|source| NeonError::StoredGuard { first, source })?,
        ),
        _ => None,
    };
    let event = ReplicatedEvent::new(stored.id, stored.recorded_at, stored.event);
    Ok((first, guard, event))
}

/// The log in the writes that made it (SY-39): what a runner pushes from and a
/// `StoreSyncPeer` serves a pull from. The bare flavour, the only one this
/// store has, as its `IngestStore` is; only that name is in scope here
/// (constraint 4).
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
impl<T: SqlTransport> WriteGroupStore for NeonEventStore<T> {
    type Error = NeonError<T::Error>;

    async fn read_groups(
        &self,
        after: Option<SequencePosition>,
        max_events: NonZeroUsize,
    ) -> Result<GroupPage, Self::Error> {
        self.read_write_groups(after, max_events).await
    }
}

#[cfg(test)]
mod tests;
