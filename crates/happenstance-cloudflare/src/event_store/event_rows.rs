//! The `event` rows of a batch after its first, several to a statement (#563).
//!
//! The first row takes its position from `AUTOINCREMENT`, as every row once
//! did. The rest are **given** the positions after it. That is not the `+ 1`
//! nothing here may assume: `AUTOINCREMENT` hands out a number above every one
//! the table has ever held, so the numbers after it are free, and no other
//! statement can take one, because nothing is awaited between here and the
//! stamp. An explicit position raises the counter as an assigned one does, so a
//! discarded batch still leaves a gap and never a position to be reused.
//!
//! Naming the positions is also what keeps them in slice order. SQLite leaves
//! the order of a multi-row `RETURNING` undefined, and no row is asked for one.

use happenstance_core::bytes::Bytes;
use happenstance_core::{Event, RecordedAt, SequencePosition};

use super::{CloudflareEventStore, CloudflareEventStoreError, decode_position, encode_tags};
use super::{SqlValue, position_as_i64};
use crate::namespace::Tables;

/// The most rows one statement carries: 24.
///
/// `workerd` binds at most 100 parameters to a statement
/// (`experiments/durable-object-limits/`). A row binds [`ROW_PARAMETERS`], and
/// the first position and the recorded time are bound once for all of them.
const ROWS: usize = 24;

/// The parameters one row binds: its type, data, metadata and tags.
const ROW_PARAMETERS: usize = 4;

/// The payload, in bytes, past which a statement takes no further row: 1 MiB.
///
/// A binding is a copy, and a statement holds all of its copies at once. An
/// event at every ceiling is about 1.8 MB, so a statement holds under 3 MB
/// where 24 such rows would hold 44, in an object that has 128 for everything.
const PAYLOAD_LEN: usize = 1024 * 1024;

// The wall itself, held by the compiler: 24 rows of four and the two shared.
const _: () = assert!(ROWS * ROW_PARAMETERS + 2 <= 100);

impl CloudflareEventStore {
    /// Inserts `events` at the positions following the last of `positions`, and
    /// records each there, in order.
    ///
    /// Does nothing if `positions` is empty: there is no position to follow.
    ///
    /// # Errors
    ///
    /// The statement's own failure, or
    /// [`StoredPosition`](CloudflareEventStoreError::StoredPosition) for a
    /// position past the 2^53 − 1 this runtime carries exactly. `positions`
    /// then ends at the last row that was written.
    pub(super) fn insert_following(
        &self,
        events: &[Event],
        recorded_at: RecordedAt,
        positions: &mut Vec<SequencePosition>,
    ) -> Result<(), CloudflareEventStoreError> {
        let mut rest = events;
        while let Some(last) = positions.last().copied()
            && !rest.is_empty()
        {
            let (rows, after) = split(rest);
            let last = position_as_i64(last);
            let assigned = (1_i64..)
                .zip(rows)
                .map(|(offset, _)| {
                    let position = SqlValue::Integer(last.saturating_add(offset));
                    decode_position(&position, "position")
                })
                .collect::<Result<Vec<_>, _>>()?;
            self.sql.exec(
                &insert_sql(&self.tables, rows.len()),
                &bindings(rows, last, recorded_at),
            )?;
            positions.extend(assigned);
            rest = after;
        }
        Ok(())
    }
}

/// Splits off the rows of the next statement: at least one, at most [`ROWS`],
/// and none past the one that reaches [`PAYLOAD_LEN`].
fn split(events: &[Event]) -> (&[Event], &[Event]) {
    let mut payload = 0_usize;
    let rows = events
        .iter()
        .take(ROWS)
        .take_while(|event| {
            let fits = payload < PAYLOAD_LEN;
            let metadata = event.metadata().map_or(0, Bytes::len);
            let tags: usize = event.tags().iter().map(|tag| tag.as_str().len() + 1).sum();
            payload = payload
                .saturating_add(event.data().len())
                .saturating_add(metadata)
                .saturating_add(tags);
            fits
        })
        .count();
    events.split_at_checked(rows).unwrap_or((events, &[]))
}

/// The statement for `rows` rows. `?1` is the position before the first of
/// them and `?2` the recorded time, so the text depends on nothing else and the
/// runtime can reuse the prepared statement from one append to the next.
fn insert_sql(tables: &Tables, rows: usize) -> String {
    // A bare `?` takes the number after the highest so far, which `?2` makes the
    // third.
    let values: Vec<String> = (1..=rows)
        .map(|row| format!("(?1 + {row}, ?2, ?, ?, ?, ?)"))
        .collect();
    format!(
        "INSERT INTO {} (position, recorded_at, event_type, data, metadata, tags) VALUES {}",
        tables.event,
        values.join(", ")
    )
}

/// [`insert_sql`]'s parameters. Owned copies, because `worker`'s binding type
/// owns what it binds.
fn bindings(events: &[Event], last: i64, recorded_at: RecordedAt) -> Vec<SqlValue> {
    let mut out = Vec::with_capacity(events.len().saturating_mul(ROW_PARAMETERS) + 2);
    out.push(SqlValue::Integer(last));
    out.push(SqlValue::Integer(recorded_at.as_millis()));
    for event in events {
        out.push(SqlValue::Text(event.event_type().as_str().to_owned()));
        out.push(SqlValue::Blob(event.data().to_vec()));
        out.push(
            event
                .metadata()
                .map_or(SqlValue::Null, |bytes| SqlValue::Blob(bytes.to_vec())),
        );
        out.push(SqlValue::Blob(encode_tags(event.tags())));
    }
    out
}

#[cfg(test)]
mod tests {
    use happenstance_core::{Event, Tag, Tags};

    use super::{PAYLOAD_LEN, ROWS, split};

    fn events(count: usize, len: usize) -> Vec<Event> {
        (0..count)
            .map(|_| Event::new("T", vec![0; len]).expect("a valid type"))
            .collect()
    }

    #[test]
    fn a_statement_takes_no_more_rows_than_the_wall_allows() {
        let batch = events(ROWS + 5, 1);
        let (rows, after) = split(&batch);
        assert_eq!((rows.len(), after.len()), (ROWS, 5));
        assert_eq!(split(after).0.len(), 5);
    }

    #[test]
    fn a_statement_stops_after_the_row_that_fills_it() {
        let batch = events(5, PAYLOAD_LEN / 2);
        assert_eq!(split(&batch).0.len(), 2);
    }

    #[test]
    fn an_events_tags_count_towards_the_statement() {
        let tags: Tags = (0..1_024_u32)
            .map(|tag| Tag::new(format!("{tag:0>255}")).expect("a valid tag"))
            .collect();
        let batch: Vec<Event> = events(ROWS, 1)
            .into_iter()
            .map(|event| event.with_tags(tags.clone()))
            .collect();
        // 256 KiB of tags each, so the fourth row passes 1 MiB.
        assert_eq!(split(&batch).0.len(), 4);
    }

    #[test]
    fn an_event_larger_than_a_statement_goes_alone() {
        let batch = events(2, PAYLOAD_LEN + 1);
        assert_eq!(split(&batch).0.len(), 1);
    }
}
