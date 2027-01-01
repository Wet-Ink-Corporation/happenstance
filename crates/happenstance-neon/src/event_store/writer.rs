//! The write path: one append in one server call (#587, ADR-0121).
//!
//! # What runs where
//!
//! Migration 5 holds the order a writer has to keep: locks, then the condition,
//! then the transaction id, then the positions, then the rows in a
//! subtransaction. This module turns a batch and its condition into that
//! function's arguments. Nothing here decides an order, so nothing here can get
//! one wrong.
//!
//! # Why one statement is right now, and was wrong before
//!
//! The endpoint ignores `Neon-Batch-Isolation-Level` on a request of one
//! statement, which then runs at `READ COMMITTED`. A conditional append used to
//! rest on `SERIALIZABLE`, so it had to be a batch of two. It now rests on
//! locks, and is right at `READ COMMITTED` and nowhere else: a condition has to
//! be read on a snapshot newer than the locks it waited for.
//!
//! # Why there is no retry
//!
//! An append waits for the writers its condition could see, and the server
//! answers once. The one wait that can be cut short is the server's own
//! `lock_timeout`, which is off unless a deployment sets it.

use happenstance_core::{AppendCondition, Event, Query};

use super::{AppendOutcome, NeonEventStore, as_i64, decode_append_response, encode_batch};
use crate::error::{NeonError, NeonSqlError};
use crate::migration::{SCHEMA_VERSION, WRONG_ISOLATION_SQLSTATE, qualified_append};
use crate::query_sql;
use crate::transport::{IsolationLevel, SqlRequest, SqlStatement, SqlTransport};

/// `lock_not_available`: the session's `lock_timeout` ran out.
pub(super) const LOCK_NOT_AVAILABLE: &str = "55P03";

/// Whether `sql` is an abort another writer caused, which the same call can
/// succeed after.
///
/// The endpoint answered, so it ran the append's transaction and aborted it
/// whole: nothing was written. `40001` is in the list although nothing here
/// raises it at `READ COMMITTED`, because it means the same if a server does.
pub(super) fn is_busy(sql: &NeonSqlError) -> bool {
    sql.is_serialization_failure() || sql.code.as_deref() == Some(LOCK_NOT_AVAILABLE)
}

/// A condition as the append function takes it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Guard {
    /// What the guard locks exclusively: see [`locked_names`].
    pub(super) locked: Vec<String>,
    /// A query for the highest position that violates the condition, `NULL` if
    /// none does. `None` when there is no condition.
    pub(super) sql: Option<String>,
    /// The values `sql` reads, as elements of its one parameter.
    pub(super) values: Vec<String>,
}

/// Names what a guard on `query` has to lock so that no event it matches can be
/// written while it holds.
///
/// A writer locks its events' types and tags, as the migration spells them. An
/// event an item matches carries **every** tag the item names, so one tag is
/// enough, and the item takes its first. An item with no tag matches an event
/// of **any** of its types, so it takes them all. `*` is every event.
fn locked_names(query: &Query, names: &mut Vec<String>) {
    const EVERY_EVENT: &str = "*";
    let Some(items) = query.items() else {
        names.push(EVERY_EVENT.to_owned());
        return;
    };
    for item in items {
        if let Some(tag) = item.tags().iter().next() {
            names.push(format!("tag:{}", tag.as_str()));
        } else if item.types().is_empty() {
            // `QueryItem` refuses an item that constrains nothing. Kept because
            // the type is `#[non_exhaustive]`, and in the safe direction: a
            // guard that locked nothing would hold nothing.
            names.push(EVERY_EVENT.to_owned());
        } else {
            names.extend(item.types().iter().map(|t| format!("type:{}", t.as_str())));
        }
    }
}

/// How many of the newest events a guard looks through before it asks an index.
///
/// A page of the log in position order. A tag still in use is usually found
/// here, and reading the page costs well under a millisecond.
pub(super) const NEWEST: u32 = 1024;

/// The highest position after `after` that `predicate` matches in `event`, or
/// `NULL`.
///
/// # Why not one `max(position)`
///
/// Postgres answers that by walking the primary key backwards to the first row
/// that matches, because it assumes matches are spread evenly. When nothing
/// matches it reads every event: a quarter of a second on a million
/// (`experiments/guard-on-a-long-log`). A guard that matches nothing is the
/// usual one, since it is what lets an append through.
///
/// So the newest events are read first, and only when none of them matches is
/// the rest found by an index. `OFFSET 0` keeps that second half a query of its
/// own, which Postgres would otherwise turn back into the walk. `coalesce` does
/// not run it when the first half has answered.
fn highest_match(event: &str, predicate: &str, after: i64) -> String {
    format!(
        "coalesce(\
         (SELECT max(position) FROM (SELECT position, event_type, tags FROM {event} \
         WHERE position > {after} ORDER BY position DESC LIMIT {NEWEST}) AS newest \
         WHERE {predicate}), \
         (SELECT max(position) FROM (SELECT position FROM {event} \
         WHERE {predicate} AND position > {after} OFFSET 0) AS held))"
    )
}

impl<T> NeonEventStore<T> {
    /// Renders every guard of `condition` as one query.
    ///
    /// Each guard is its own subquery with its own boundary, so no `AND` can
    /// bind to a neighbour's `OR`. `greatest` ignores `NULL`, which is what a
    /// guard that matched nothing answers.
    ///
    /// # No frontier here, deliberately
    ///
    /// `head` and `read` stop at the visibility frontier; this does not. The
    /// frontier exists so that a *reader* never sees a position appear beneath
    /// one it has already observed. A condition asks whether the store holds a
    /// conflicting event at all, and a committed row above the frontier is
    /// held. Leaving it out would admit an append the condition forbids.
    pub(super) fn guard(&self, condition: &AppendCondition) -> Guard {
        let event = self.config.qualified_event();
        let mut guard = Guard::default();
        let mut arms = Vec::new();
        for one in condition.guards() {
            locked_names(&one.query, &mut guard.locked);
            let predicate = query_sql::packed(&one.query, &mut guard.values);
            // No boundary is position 0 and not a literal `NULL`: `position >
            // NULL` is `NULL` for every row, so the guard would match nothing.
            let after = one.after.map_or(0, as_i64);
            arms.push(highest_match(&event, &predicate, after));
        }
        guard.sql = Some(format!("SELECT greatest({})", arms.join(", ")));
        guard
    }

    /// One append, whole, as the one statement that carries it.
    pub(super) fn append_statement(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> SqlStatement {
        let guard = condition.map(|c| self.guard(c)).unwrap_or_default();
        SqlStatement::with_params(
            format!(
                "SELECT identified::text AS identified, violated::text AS violated, \
                 last::text AS last \
                 FROM {}({SCHEMA_VERSION}, $1::text[], $2, $3::text[], $4::jsonb)",
                qualified_append(&self.config)
            ),
            vec![
                guard.locked.into(),
                guard.sql.into(),
                guard.values.into(),
                encode_batch(events).into(),
            ],
        )
    }
}

impl<T: SqlTransport> NeonEventStore<T> {
    /// Sends one append and reads its answer.
    ///
    /// # A database whose default isolation is higher
    ///
    /// The append function refuses one, because its guard would be read on a
    /// snapshot older than its locks. A single statement runs at the session's
    /// default, so the append is sent again as a batch that names its level,
    /// and a batch needs a second statement for the endpoint to honour that.
    /// Such a database pays one round trip more per append, and every other one
    /// pays none.
    pub(super) async fn append_once(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<AppendOutcome, NeonError<T::Error>> {
        let request = SqlRequest::single(self.append_statement(events, condition));
        match self.append_answer(request).await {
            Err(NeonError::Sql(sql)) if sql.code.as_deref() == Some(WRONG_ISOLATION_SQLSTATE) => {
                let statements = vec![
                    SqlStatement::new("SELECT 1"),
                    self.append_statement(events, condition),
                ];
                self.append_answer(SqlRequest::batch(statements, IsolationLevel::ReadCommitted))
                    .await
            }
            answer => answer,
        }
    }

    /// Through `send`, because a schema of another version has to be reported
    /// as that and not as a missing function.
    async fn append_answer(
        &self,
        request: SqlRequest,
    ) -> Result<AppendOutcome, NeonError<T::Error>> {
        let response = self.send(request).await?;
        decode_append_response::<T::Error>(&response, self.config.max_response_bytes)
    }
}

#[cfg(test)]
mod tests {
    use happenstance_core::{AppendCondition, Query, QueryItem, SequencePosition, Tags};

    use super::{Guard, NeonEventStore};
    use crate::config::NeonConfig;
    use crate::transport::NullTransport;

    fn guard(condition: &AppendCondition) -> Guard {
        NeonEventStore::new(
            NullTransport::new(),
            NeonConfig::default().with_schema("app"),
        )
        .guard(condition)
    }

    /// One tag of each item that names any, and every type of one that names
    /// none.
    ///
    /// Rejects locking one type of several: an event of another type matches
    /// the item, and its writer would hold no lock in common with the guard.
    #[test]
    fn a_guard_locks_one_tag_or_every_type_of_each_item() {
        let tags = Tags::from_pairs([("a", "1"), ("b", "2")]).expect("valid tags");
        let both = QueryItem::new(["A", "B"], tags).expect("valid");
        let types = QueryItem::of_types(["C", "D"]).expect("valid");
        let query = Query::from_items([both, types]).expect("two items");
        assert_eq!(
            guard(&AppendCondition::new(query)).locked,
            ["tag:a:1", "type:C", "type:D"]
        );
    }

    /// Rejects a guard on the whole log that locks nothing.
    #[test]
    fn a_guard_on_every_event_locks_every_event() {
        assert_eq!(guard(&AppendCondition::new(Query::all())).locked, ["*"]);
    }

    /// The guard names the table in its schema, keeps its own boundary, and
    /// reads its values out of its one parameter.
    #[test]
    fn a_guard_is_a_subquery_with_its_own_boundary() {
        let condition =
            AppendCondition::new(Query::from_item(QueryItem::of_types(["A"]).expect("valid")))
                .after_every_guard(SequencePosition::new(7).expect("non-zero"));
        let guard = guard(&condition);
        assert_eq!(
            guard.sql.as_deref(),
            Some(
                "SELECT greatest(coalesce(\
                 (SELECT max(position) FROM (SELECT position, event_type, tags \
                 FROM \"app\".\"event\" \
                 WHERE position > 7 ORDER BY position DESC LIMIT 1024) AS newest \
                 WHERE ((event_type IN ($1[1])))), \
                 (SELECT max(position) FROM (SELECT position FROM \"app\".\"event\" \
                 WHERE ((event_type IN ($1[1]))) AND position > 7 OFFSET 0) AS held)))"
            )
        );
        assert_eq!(guard.values, ["A"]);
    }
}
