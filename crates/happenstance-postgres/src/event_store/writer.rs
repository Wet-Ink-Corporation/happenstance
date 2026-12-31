//! The write path: one append in one server call (#586, ADR-0121).
//!
//! # What runs where
//!
//! Migration 5 holds the order a writer has to keep: locks, then the condition,
//! then the transaction id, then the positions, then the rows in a
//! subtransaction. This module turns a batch and its condition into that
//! function's arguments and reads its answer. Nothing here decides an order, so
//! nothing here can get one wrong.
//!
//! [`WRITE_SQL`] is the one `INSERT` into `event`, and `event_append` calls the
//! same function, so an appended row and an ingested one are written by one
//! statement (VT-10).
//!
//! # Why there is no retry
//!
//! A conditional append used to run `SERIALIZABLE` and re-run a `40001`. It now
//! waits for the writers its condition could see instead, and the server
//! answers once. The one wait that can be cut short is the server's own
//! `lock_timeout`, which is off unless a deployment sets it, and it is reported
//! as [`AppendOutcome::Busy`].

use happenstance_core::{AppendCondition, Event, Query, RecordedAt, SequencePosition, Tag};
#[cfg(feature = "sync")]
use sqlx::Transaction;
use sqlx::{Executor, PgPool, Postgres, Row as _};

use super::{as_i64, identity_from_row, position_from_row, schema};
use crate::error::PostgresEventStoreError;
use crate::query_sql;

/// `lock_not_available`: the session's `lock_timeout` ran out.
const LOCK_NOT_AVAILABLE: &str = "55P03";

/// What `event_append` raises at any isolation level above `READ COMMITTED`.
const WRONG_ISOLATION: &str = "HS003";

/// `BEGIN`, at the one level the write functions are right at, whatever the
/// database's `default_transaction_isolation` says.
pub(super) const BEGIN_READ_COMMITTED: &str = "BEGIN ISOLATION LEVEL READ COMMITTED";

/// One append, whole.
const APPEND_SQL: &str = "SELECT version, identity, violated, last \
     FROM event_append($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)";

/// The rows of one ingested group, or of its compensation.
#[cfg(feature = "sync")]
pub(super) const WRITE_SQL: &str =
    "SELECT event_write($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)";

/// An append's outcome, before it is mapped onto the port's error type.
pub(super) enum AppendOutcome {
    /// Every event landed; the value is the last position assigned.
    Committed(SequencePosition),
    /// A guard matched, at this position. Nothing was drawn or written.
    Violated(SequencePosition),
    /// `lock_timeout` ran out while the append waited. The server aborted it
    /// whole, so nothing was written.
    Busy(PostgresEventStoreError),
}

/// A batch as the parallel arrays the write functions take, one element per
/// event, borrowed from it.
///
/// Arrays rather than a `VALUES` list, so one prepared statement serves every
/// batch size. `tags` holds every event's tags end to end, because a Postgres
/// array of arrays cannot hold rows of different lengths; an event's own are
/// those from `tag_from` to `tag_to`, counted from one and both inclusive, as
/// an array slice counts. An event with none has `tag_to` one below `tag_from`.
#[derive(Debug, Default)]
pub(super) struct Columns<'e> {
    types: Vec<&'e str>,
    data: Vec<&'e [u8]>,
    metadata: Vec<Option<&'e [u8]>>,
    tags: Vec<&'e str>,
    tag_from: Vec<i32>,
    tag_to: Vec<i32>,
}

impl<'e> FromIterator<&'e Event> for Columns<'e> {
    fn from_iter<I: IntoIterator<Item = &'e Event>>(events: I) -> Self {
        let mut columns = Self::default();
        for event in events {
            columns.types.push(event.event_type().as_str());
            columns.data.push(event.data());
            columns.metadata.push(event.metadata().map(AsRef::as_ref));
            columns.tag_from.push(one_past(columns.tags.len()));
            columns.tags.extend(event.tags().iter().map(Tag::as_str));
            columns.tag_to.push(as_i32(columns.tags.len()));
        }
        columns
    }
}

impl<'e> Columns<'e> {
    /// The types and tags of these events, which are what a write locks.
    #[cfg(feature = "sync")]
    pub(super) fn into_names(self) -> (Vec<&'e str>, Vec<&'e str>) {
        (self.types, self.tags)
    }
}

/// A count as the `integer` an array index is. The ceilings keep every count
/// here five orders of magnitude below the limit it saturates at.
fn as_i32(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}

/// The array index of the element after `count` others.
fn one_past(count: usize) -> i32 {
    as_i32(count.saturating_add(1))
}

/// A condition as `event_append` takes it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Guard {
    /// What the guard locks exclusively: see [`locked_names`].
    locked: Vec<String>,
    /// A query for the highest position that violates the condition, `NULL` if
    /// none does. `None` when there is no condition.
    pub(super) sql: Option<String>,
    /// The values `sql` reads, as elements of its one parameter.
    pub(super) values: Vec<String>,
}

/// How many of the newest events a guard looks through before it asks an index.
///
/// A page of the log in position order. A tag still in use is usually found
/// here, and reading the page costs well under a millisecond.
pub(super) const NEWEST: u32 = 1024;

/// The highest position after `after` that `predicate` matches, or `NULL`.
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
fn highest_match(predicate: &str, after: i64) -> String {
    format!(
        "coalesce(\
         (SELECT max(position) FROM (SELECT position, event_type, tags FROM event \
         WHERE position > {after} ORDER BY position DESC LIMIT {NEWEST}) AS newest \
         WHERE {predicate}), \
         (SELECT max(position) FROM (SELECT position FROM event \
         WHERE {predicate} AND position > {after} OFFSET 0) AS held))"
    )
}

impl Guard {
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
    pub(super) fn of(condition: &AppendCondition) -> Self {
        let mut guard = Self::default();
        let mut arms = Vec::new();
        for one in condition.guards() {
            locked_names(&one.query, &mut guard.locked);
            let predicate = query_sql::packed(&one.query, &mut guard.values);
            let after = one.after.map_or(0, as_i64);
            arms.push(highest_match(&predicate, after));
        }
        guard.sql = Some(format!("SELECT greatest({})", arms.join(", ")));
        guard
    }
}

/// Names what a guard on `query` has to lock so that no event it matches can be
/// written while it holds.
///
/// A writer locks its events' types and tags, as `event_take_keys` spells them.
/// An event an item matches carries **every** tag the item names, so one tag is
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

/// Runs one append: one statement, and so one transaction.
///
/// The identity it stamps is the row as the server reads it inside the call, so
/// a re-mint is seen by the next append of every handle (ADR-0086 §7.1), and a
/// store with none writes nothing. A re-mint racing an append is harmless where
/// no restore happened, because it does not rewind the sequence. After one, the
/// procedure stops every writer first, which no lock here could enforce.
///
/// # A database whose default isolation is higher
///
/// `event_append` refuses one, because its guard would then be read on a
/// snapshot older than its locks. The level of a statement sent on its own is
/// the session's default, so a refusal is sent again inside a transaction that
/// names its level. Such a database pays two round trips more per append, and
/// every other one pays none.
pub(super) async fn append(
    pool: &PgPool,
    events: &[Event],
    condition: Option<&AppendCondition>,
    recorded_at: RecordedAt,
) -> Result<AppendOutcome, PostgresEventStoreError> {
    let columns: Columns<'_> = events.iter().collect();
    let guard = condition.map(Guard::of).unwrap_or_default();

    let answer = match call(pool, &columns, &guard, recorded_at).await {
        Err(error) if raised(&error, WRONG_ISOLATION) => {
            let mut transaction = pool.begin_with(BEGIN_READ_COMMITTED).await?;
            let answer = call(&mut *transaction, &columns, &guard, recorded_at).await;
            if answer.is_ok() {
                transaction.commit().await?;
            }
            answer
        }
        answer => answer,
    };
    match answer {
        Ok(answer) => answer.outcome(),
        Err(error) if is_lock_timeout(&error) => {
            Ok(AppendOutcome::Busy(PostgresEventStoreError::Driver(error)))
        }
        Err(error) => Err(schema::explain(pool, error).await),
    }
}

/// `event_append`'s row, undecoded.
struct Answer {
    version: Option<Vec<u8>>,
    identity: Option<Vec<u8>>,
    violated: Option<i64>,
    last: Option<i64>,
}

impl Answer {
    /// Reads the answer in the order the function gave up in.
    fn outcome(self) -> Result<AppendOutcome, PostgresEventStoreError> {
        schema::require(self.version)?;
        identity_from_row(self.identity)?;
        match (self.violated, self.last) {
            (Some(at), _) => position_from_row(at).map(AppendOutcome::Violated),
            (None, Some(last)) => position_from_row(last).map(AppendOutcome::Committed),
            (None, None) => Err(PostgresEventStoreError::Driver(sqlx::Error::RowNotFound)),
        }
    }
}

/// Sends one append on `executor`.
async fn call<'c>(
    executor: impl Executor<'c, Database = Postgres>,
    columns: &Columns<'_>,
    guard: &Guard,
    recorded_at: RecordedAt,
) -> Result<Answer, sqlx::Error> {
    let row = sqlx::query(APPEND_SQL)
        .bind(schema::REQUIRED)
        .bind(&guard.locked)
        .bind(&guard.sql)
        .bind(&guard.values)
        .bind(&columns.types)
        .bind(&columns.data)
        .bind(&columns.metadata)
        .bind(&columns.tags)
        .bind(&columns.tag_from)
        .bind(&columns.tag_to)
        .bind(recorded_at.as_millis())
        .fetch_one(executor)
        .await?;
    Ok(Answer {
        version: row.try_get("version")?,
        identity: row.try_get("identity")?,
        violated: row.try_get("violated")?,
        last: row.try_get("last")?,
    })
}

/// Where each row of an ingest came from: three more parallel arrays.
#[cfg(feature = "sync")]
#[derive(Debug, Default)]
pub(super) struct Origins {
    pub(super) stores: Vec<[u8; 16]>,
    pub(super) positions: Vec<i64>,
    pub(super) recorded_at: Vec<i64>,
}

/// What group the rows of one [`write()`] belong to.
#[cfg(feature = "sync")]
pub(super) enum Group {
    /// The one whose first position this is.
    Named(i64),
    /// A new one, named by the first row that lands, which keeps this guard in
    /// its stored form.
    Landing(Option<Vec<u8>>),
}

/// Writes rows at `drawn`, and returns the positions that landed, in order.
///
/// # The subtransaction
///
/// `savepoint` is the nested transaction the rows' order rests on, and it must
/// have begun after every position in `drawn` was drawn. Migration 5 says why.
/// It is `sqlx`'s own type for one, but a plain [`Transaction`] has that type
/// too, so the compiler cannot hold a caller to it; `ingest`'s live tests do.
#[cfg(feature = "sync")]
pub(super) async fn write(
    savepoint: &mut Transaction<'_, Postgres>,
    drawn: &[i64],
    columns: &Columns<'_>,
    origins: &Origins,
    group: Group,
) -> Result<Vec<i64>, PostgresEventStoreError> {
    let (named, guard) = match group {
        Group::Named(first) => (Some(first), None),
        Group::Landing(guard) => (None, guard),
    };
    let stores: Vec<&[u8]> = origins.stores.iter().map(<[u8; 16]>::as_slice).collect();
    let landed = sqlx::query_scalar(WRITE_SQL)
        .bind(drawn)
        .bind(&columns.types)
        .bind(&columns.data)
        .bind(&columns.metadata)
        .bind(&columns.tags)
        .bind(&columns.tag_from)
        .bind(&columns.tag_to)
        .bind(stores)
        .bind(&origins.positions)
        .bind(&origins.recorded_at)
        .bind(named)
        .bind(guard)
        .fetch_one(&mut **savepoint)
        .await?;
    Ok(landed)
}

/// Whether the server answered with `code`.
///
/// Matched on the `SQLSTATE` rather than on the message, and not turned into an
/// error variant: `sqlx` already exposes the code.
fn raised(error: &sqlx::Error, code: &str) -> bool {
    error
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .is_some_and(|raised| raised == code)
}

/// Whether `error` is `lock_timeout` running out, which aborts a transaction
/// before it has committed anything. The one failure either write path reports
/// as busy.
pub(super) fn is_lock_timeout(error: &sqlx::Error) -> bool {
    raised(error, LOCK_NOT_AVAILABLE)
}

#[cfg(test)]
mod tests {
    use happenstance_core::{AppendCondition, Event, Query, QueryItem, SequencePosition, Tags};

    use super::{Answer, AppendOutcome, Columns, Guard};
    use crate::error::PostgresEventStoreError;
    use crate::migration::SCHEMA_VERSION;

    fn tags(pairs: &[(&str, &str)]) -> Tags {
        Tags::from_pairs(pairs.iter().copied()).expect("valid tags")
    }

    fn guarding(items: impl IntoIterator<Item = QueryItem>) -> Guard {
        let query = Query::from_items(items).expect("at least one item");
        Guard::of(&AppendCondition::new(query))
    }

    /// Each event's slice of the one tag array holds its own tags and no
    /// neighbour's, and an event with none has an empty slice rather than a
    /// missing one.
    #[test]
    fn each_events_tags_are_its_own_slice() {
        let events = [
            Event::new("A", b"a".to_vec())
                .expect("valid")
                .with_tags(tags(&[("a", "1"), ("b", "2")])),
            Event::new("B", b"b".to_vec()).expect("valid"),
            Event::new("C", b"c".to_vec())
                .expect("valid")
                .with_tags(tags(&[("c", "3")])),
        ];

        let columns: Columns<'_> = events.iter().collect();

        assert_eq!(columns.tags, ["a:1", "b:2", "c:3"]);
        assert_eq!(columns.tag_from, [1, 3, 3]);
        assert_eq!(columns.tag_to, [2, 2, 3]);
    }

    /// `None` and `Some(empty)` metadata are different values, and stay so.
    #[test]
    fn absent_metadata_is_not_empty_metadata() {
        let events = [
            Event::new("A", b"a".to_vec()).expect("valid"),
            Event::new("A", b"a".to_vec())
                .expect("valid")
                .with_metadata(Vec::new()),
        ];
        let columns: Columns<'_> = events.iter().collect();
        assert_eq!(columns.metadata, [None, Some(&[][..])]);
    }

    /// One tag of each item that names any, and every type of one that names
    /// none.
    ///
    /// Rejects locking one type of several: an event of another type matches
    /// the item, and its writer would hold no lock in common with the guard.
    #[test]
    fn a_guard_locks_one_tag_or_every_type_of_each_item() {
        let both = QueryItem::new(["A", "B"], tags(&[("a", "1"), ("b", "2")])).expect("valid");
        let types = QueryItem::of_types(["C", "D"]).expect("valid");
        assert_eq!(
            guarding([both, types]).locked,
            ["tag:a:1", "type:C", "type:D"]
        );
    }

    /// Rejects a guard on the whole log that locks nothing.
    #[test]
    fn a_guard_on_every_event_locks_every_event() {
        assert_eq!(Guard::of(&AppendCondition::new(Query::all())).locked, ["*"]);
    }

    /// Each guard keeps its own boundary, and the second reads its own values.
    #[test]
    fn every_guard_is_a_subquery_with_its_own_boundary() {
        let first =
            AppendCondition::new(Query::from_item(QueryItem::of_types(["A"]).expect("valid")))
                .after_every_guard(SequencePosition::new(7).expect("non-zero"));
        let guard = Guard::of(&first);
        assert_eq!(
            guard.sql.as_deref(),
            Some(
                "SELECT greatest(coalesce(\
                 (SELECT max(position) FROM (SELECT position, event_type, tags FROM event \
                 WHERE position > 7 ORDER BY position DESC LIMIT 1024) AS newest \
                 WHERE ((event_type IN ($1[1])))), \
                 (SELECT max(position) FROM (SELECT position FROM event \
                 WHERE ((event_type IN ($1[1]))) AND position > 7 OFFSET 0) AS held)))"
            )
        );
        assert_eq!(guard.values, ["A"]);
    }

    fn answer(version: u32, violated: Option<i64>, last: Option<i64>) -> Answer {
        Answer {
            version: Some(version.to_be_bytes().to_vec()),
            identity: Some(vec![7; 16]),
            violated,
            last,
        }
    }

    /// The answer's columns are read in the order the function fills them.
    #[test]
    fn an_answer_is_read_in_order() {
        assert!(matches!(
            answer(SCHEMA_VERSION, None, Some(4)).outcome(),
            Ok(AppendOutcome::Committed(at)) if at.get() == 4
        ));
        assert!(matches!(
            answer(SCHEMA_VERSION, Some(3), None).outcome(),
            Ok(AppendOutcome::Violated(at)) if at.get() == 3
        ));
        assert!(matches!(
            answer(SCHEMA_VERSION + 1, None, None).outcome(),
            Err(PostgresEventStoreError::UnsupportedSchemaVersion { .. })
        ));
        let unminted = Answer {
            identity: None,
            ..answer(SCHEMA_VERSION, None, None)
        };
        assert!(matches!(
            unminted.outcome(),
            Err(PostgresEventStoreError::MissingIdentity)
        ));
    }
}
