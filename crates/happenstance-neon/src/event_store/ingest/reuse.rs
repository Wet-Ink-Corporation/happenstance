//! Which skipped events are not the events that hold their identities (SY-42,
//! ADR-0124, #572).
//!
//! The ingest statement's `ON CONFLICT` decides a skip by identity alone
//! (VT-8). An identity can name two events, when a file goes back past events it
//! has synced and then appends, so the same statement also compares each skipped
//! row with the event it met. It is the same statement because a second one
//! would have to carry the whole batch over the wire again.
//!
//! The read decides nothing. No other CTE reads it, so it is not the lookup
//! ahead of the write that VT-8 and ADR-0098 item 2 rule out.

use std::collections::BTreeSet;

use happenstance_core::EventId;
use happenstance_sync::IngestGroup;

use super::sent;

/// The `diverged` CTE's body: the 1-based index in `$1` of every skipped row
/// whose content or recorded time differs from the event that holds its
/// identity.
///
/// Two halves, because a statement does not see its own inserts:
///
/// - a row whose identity `event_table` held before the call, joined on the
///   origin pair, which seeks the origin index;
/// - a row whose identity landed earlier in the same call, joined to the landed
///   row `ins` returned.
///
/// An event another transaction commits during the call is in neither, and needs
/// no half: at `REPEATABLE READ` the server refuses that conflict with `40001`,
/// and the retry sees it. A removed identity (SY-40) is in neither, because the
/// log no longer holds the event to compare.
///
/// `IS DISTINCT FROM`, because `metadata` is nullable and an absent value is not
/// an empty one.
pub(in crate::event_store) fn diverged_rows(event_table: &str) -> String {
    let content = |row: &str| {
        format!(
            "({row}.event_type, decode({row}.data, 'base64'), \
             decode({row}.metadata, 'base64'), {row}.tags, {row}.recorded_at)"
        )
    };
    format!(
        "SELECT f.ord FROM f JOIN {event_table} AS h \
         ON h.origin_store = f.origin_store AND h.origin_position = f.origin_position \
         WHERE (h.event_type, h.data, h.metadata, h.tags, h.recorded_at) \
         IS DISTINCT FROM {f} \
         UNION ALL \
         SELECT again.ord FROM ins JOIN fp USING (position) JOIN f AS landed USING (ord) \
         JOIN f AS again ON again.origin_store = landed.origin_store \
         AND again.origin_position = landed.origin_position AND again.ord <> landed.ord \
         WHERE {again} IS DISTINCT FROM {landed}",
        f = content("f"),
        again = content("again"),
        landed = content("landed"),
    )
}

/// The identities at the comma-separated 1-based `indexes`, or `None` if one is
/// not an index into the call.
pub(super) fn diverged(indexes: &str, groups: &[IngestGroup<'_>]) -> Option<BTreeSet<EventId>> {
    indexes
        .split(',')
        .filter(|index| !index.is_empty())
        .map(|index| sent(index, groups))
        .collect()
}
