//! The text of the one `INSERT` into the event table, and of what feeds it.
//!
//! An append runs in a function migration 5 installs, and an ingest is a
//! statement this crate sends. Neither can call the other, so what they share is
//! this text (VT-10). Free functions over a [`NeonConfig`] rather than methods
//! on the store, because the migration has a configuration and no store.

use crate::config::NeonConfig;

/// **The one `INSERT INTO event` this adapter writes**, for an append and an
/// ingest alike: the SQL counterpart of `happenstance-sqlite`'s shared row
/// writer, and what keeps the ingest from being a second write path.
///
/// `rows` is a subquery yielding `ord` and the four event columns, bound as
/// `b`; `positions` is one yielding `ord` and `position`, bound as `a`.
/// [`unpacked`] and [`numbered`] build them for every caller. `origin` is what
/// differs between a row minted here and one carried from a peer: the four
/// expressions that fill `origin_store`, `origin_position`, `recorded_at` and
/// `write_group` (#420), of which [`local_origin`] spells the first three for a
/// local row. `tail` is whatever follows the join.
///
/// `xact_id` is named, because migration 5 took its default away: that is what
/// makes an `INSERT` from a build before `0.9.0` fail (#579).
///
/// **It has to run in a subtransaction begun after `positions` was drawn.**
/// `migration/writing.rs` says why.
pub(crate) fn insert(
    config: &NeonConfig,
    rows: &str,
    positions: &str,
    origin: &str,
    tail: &str,
) -> String {
    format!(
        "INSERT INTO {event_table} (position, xact_id, event_type, data, metadata, tags, \
         origin_store, origin_position, recorded_at, write_group) \
         SELECT a.position, pg_current_xact_id(), b.event_type, decode(b.data, 'base64'), \
         decode(b.metadata, 'base64'), b.tags, {origin} \
         FROM ({rows}) b \
         JOIN ({positions}) a \
         USING (ord){tail}",
        event_table = config.qualified_event(),
    )
}

/// The origin a row minted **here** carries: this store's identity from the
/// meta row, the position the row was just given, and the statement's time.
///
/// Spelled once so that an append and an ingest's compensation cannot stamp
/// differently: the compensation is a local event, and must be
/// indistinguishable from one an append wrote.
pub(crate) fn local_origin(config: &NeonConfig) -> String {
    format!(
        "(SELECT v FROM {meta} WHERE k = 'store_id'), a.position, \
         (extract(epoch FROM statement_timestamp()) * 1000)::bigint",
        meta = config.qualified_meta(),
    )
}

/// `positions`, an expression for a `bigint[]` of drawn positions, as rows
/// numbered from 1 in the order they were drawn, leaving out the first `after`,
/// which is an expression too.
///
/// The numbering is what pairs them with [`unpacked`]'s `ord`. Pairing by
/// number on both sides is what makes `batch_positions_follow_slice_order` and
/// `positions_are_strictly_monotonic` hold by construction rather than by
/// whatever order the planner emits rows in.
pub(crate) fn numbered(positions: &str, after: &str) -> String {
    format!(
        "SELECT p.n - {after} AS ord, p.position \
         FROM unnest({positions}) WITH ORDINALITY AS p(position, n) WHERE p.n > {after}"
    )
}

/// The subquery that unpacks `batch`, an expression for a `jsonb` array of
/// events, into rows: `ord`, the four event columns, and whatever `extra`
/// selects from the same element `e`.
///
/// The read side of the store's `event_fields`, shared for the same reason:
/// [`insert`] names these columns, so every batch it writes is unpacked here.
pub(crate) fn unpacked(batch: &str, extra: &str) -> String {
    format!(
        "SELECT ord, e->>'t' AS event_type, e->>'d' AS data, e->>'m' AS metadata, \
         ARRAY(SELECT jsonb_array_elements_text(e->'g')) AS tags{extra} \
         FROM jsonb_array_elements({batch}) WITH ORDINALITY AS t(e, ord)"
    )
}
