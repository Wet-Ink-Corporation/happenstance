//! A Durable Object-backed [`EventStore`], in the bare `!Send` flavour.
//!
//! # Status
//!
//! Complete. `migrate`, `append`, `head`, `contains_event_id` and `read` all
//! execute SQL against a Durable Object's own storage, and no body in this
//! crate is unimplemented any more.
//!
//! # Schema
//!
//! Applied by [`CloudflareEventStore::migrate`], which is `CREATE … IF NOT
//! EXISTS` throughout and safe to call on every open. These are the names
//! [`CloudflareEventStore::new`] uses; a store built by
//! [`CloudflareEventStore::namespaced`] prefixes every table and index name with
//! `{namespace}_` (see [`TableNamespace`]) and is migrated per namespace.
//!
//! ```sql
//! CREATE TABLE event (
//!     position        INTEGER PRIMARY KEY AUTOINCREMENT, -- monotonic, gaps allowed
//!     event_type      TEXT    NOT NULL,
//!     data            BLOB    NOT NULL,
//!     metadata        BLOB,                              -- nullable on purpose
//!     tags            BLOB    NOT NULL,                  -- canonical sorted encoding
//!     origin_store    BLOB,
//!     origin_position INTEGER,
//!     recorded_at     INTEGER NOT NULL,
//!     UNIQUE (origin_store, origin_position)
//! );
//!
//! CREATE INDEX event_type_idx ON event(event_type, position);
//!
//! CREATE TABLE event_tag (
//!     tag        TEXT    NOT NULL,
//!     position   INTEGER NOT NULL REFERENCES event(position),
//!     event_type TEXT    NOT NULL,  -- covering column, deliberately not in the key
//!     PRIMARY KEY (tag, position)
//! ) WITHOUT ROWID;
//!
//! CREATE TABLE store_meta (
//!     k TEXT PRIMARY KEY,
//!     v BLOB NOT NULL
//! ) WITHOUT ROWID;
//! ```
//!
//! The storage engine *is* SQLite, so the shape follows `happenstance-sqlite`'s
//! rather than inventing a second one — copied, never depended on
//! (`CLAUDE.md`, dependency rule). Five lines are decisions:
//!
//! * **`AUTOINCREMENT` is deliberate.** It guarantees positions are never reused
//!   after a delete, which a plain `rowid` does not, and the specification
//!   requires uniqueness across the store's whole lifetime. It also *permits
//!   gaps*, which is why nothing here and no rule may assume `+ 1`.
//! * **`metadata` is nullable.** `None` and `Some(<empty>)` are two values the
//!   contract keeps apart, and a store that folds them has lost one.
//! * **The [`EventId`] origin pair is `UNIQUE` together**, not separately: one
//!   constraint serving two jobs — the index [`contains_event_id`] probes, and
//!   the guard that stops a future ingest storing one event twice.
//! * **`event_type` on `event_tag` is a covering column and not part of the
//!   key.** In the key it would break the position ordering that makes a tag's
//!   range already sorted; absent, it forces every item constraining both type
//!   and tags to join back to `event`, which on a metered runtime is rows read
//!   and billed for nothing.
//! * **`store_meta` carries this object's own [`StoreId`]**, minted once at the
//!   first `migrate`, read back by every `append`, and replaced only by
//!   [`CloudflareEventStore::remint_identity`] after a point-in-time restore.
//!   Through `exec` like everything else, so the store's only injected seam
//!   stays [`SqlStorage`] — reaching the Durable Object's KV would be a second
//!   handle every fixture and every host then has to supply.
//!
//! **Two more columns record write groups** (#420, SY-39), added after the
//! block above by `ALTER TABLE`, each only if the table lacks it:
//!
//! ```sql
//! ALTER TABLE event ADD COLUMN write_group INTEGER;  -- first position of the write
//! ALTER TABLE event ADD COLUMN group_guard BLOB;     -- on that first row only
//! ```
//!
//! Every row one `append` or one ingested group wrote carries the position of
//! the write's first row in `write_group`, and that first row carries an
//! ingested group's guard in `group_guard`. A row written before them has
//! `NULL` in both and reads back as a group of its own; there is no backfill,
//! because nothing recorded which rows one call wrote. There is no schema
//! marker either, so an older build keeps opening the object and writes rows
//! that read as groups of one. Deploy this build to every writer and peer of
//! an object before it serves replication.
//!
//! **A table and a trigger record removals** (#483, #484, SY-40):
//! `event_removed` holds the origin identity of every event deleted from
//! `event`, written by `event_record_removal`, an `AFTER DELETE` trigger, and
//! ingest skips an identity recorded there. Both are created `IF NOT EXISTS`
//! after the columns above, with no marker either; the `removal` module
//! carries their statements and says why.
//!
//! [`contains_event_id`]: EventStore::contains_event_id
//!
//! # Why the whole object is one consistency boundary
//!
//! A Durable Object is single-threaded and has exclusive ownership of its
//! storage, so there is no second writer to lose a race to, and
//! [`SqlStorage::exec`] is synchronous. `append` therefore evaluates its
//! condition and inserts its rows with **nothing awaited in between** — the body
//! contains no `.await` at all — so the object cannot yield to its event loop
//! part way through. That is a *stronger* isolation guarantee than any other
//! adapter in the workspace gets, and it is why this adapter is a poor
//! instrument for the position-allocation axis and a good one for the flavour
//! axis.
//!
//! **Isolation is not atomicity, and this crate once conflated them.** The turn's
//! implicit transaction commits when the handler returns *normally*, and an
//! adapter that catches a thrown statement and reports it as `Err(…)` returns
//! normally — so the rows written before the throw would commit with the rest of
//! the turn. Nothing rolls them back, because from the runtime's point of view
//! nothing went wrong. All-or-none is therefore something
//! [`CloudflareEventStore`]'s write path does explicitly, and
//! `a_batch_that_throws_after_its_first_row_leaves_nothing_behind` is what fails
//! if that is removed or believed rather than done.
//!
//! There is still no `BEGIN`/`COMMIT` here, and none is available: a Durable
//! Object rejects transaction-control statements — `SAVEPOINT` among them —
//! through `sql.exec()`, and offers a callback form instead, which would put a
//! second seam in the constructor.
//!
//! **What all-or-none rests on is a single statement, not the discard.** SQLite
//! backs a failed statement out whole, and the batch's last statement covers the
//! whole batch: the `UPDATE` that stamps every row with this incarnation's
//! `origin_store` and its own `origin_position`. A row with no stamp carries no
//! `EventId`, so it is not an event, and every path that answers a question
//! about events filters it out. A batch that reaches the stamp lands; one that
//! does not leaves refuse. The compensating discard sweeps that refuse — exactly
//! rather than approximately, because with nothing awaited mid-batch no row
//! outside the batch can be in the range it deletes — and when the discard
//! itself fails the caller is told, but the clause is met either way.
//!
//! **This crate once made the discard load-bearing**, and
//! [`CloudflareEventStoreError::PartialBatch`] is what it reported when the
//! `DELETE` threw: an object still holding what its own documentation called
//! part of a batch that never succeeded. **ES-18 `[FROZEN]`** admits no exception,
//! no adapter-declared escape, and nothing in the specification or the ADRs
//! recorded one — so that was a state the reference `!Send` adapter documented,
//! tested and named, in contradiction of a frozen clause.
//! `a_batch_whose_index_cleanup_fails_leaves_the_store_holding_none_of_it` and
//! `a_batch_whose_row_removal_fails_leaves_the_store_holding_none_of_it` are what
//! fail against that adapter, and they ask the question through the port rather
//! than through raw SQL, because "what the store holds" is what the clause is
//! about.
//!
//! # Cancellation
//!
//! **What a dropped `append` future does here: nothing, because there is nothing
//! to drop.** `append` refuses an empty batch, checks the declared ceilings,
//! reads this object's [`StoreId`], evaluates the condition and writes the
//! batch — all through
//! [`SqlStorage::exec`](crate::sql_storage::SqlStorage::exec), which is
//! **synchronous**. There is no `.await` anywhere in that body, so a future
//! polled once has already run to completion by the time `poll` returns.
//! **A dropped `append` future cannot be cancelled by this adapter.**
//!
//! This is the statement **ES-23** obliges every adapter to make. The clause is
//! `[FROZEN]`, its two outcomes are *the append committed* and *it did not*, and
//! the port refuses to choose between them on a caller's behalf
//! ([`EventStore::append`]'s own `# Cancellation` section) precisely so that
//! each adapter has to answer.
//!
//! **It does not license the opposite reading either.** A caller MUST NOT treat a
//! dropped future as evidence about *any* store, this one included: generic code
//! binds the port rather than this crate, and the next store in the same program
//! may answer differently. Where an outcome genuinely has to be resolved, ES-24
//! is the mechanism — a conditional append is at-most-once under verbatim
//! reissue, so reissuing the identical batch settles it with no identity and no
//! idempotency key.
//!
//! **The absence of a suspension point is load-bearing three times over here**,
//! which is why it is checked rather than asserted. It is this section's answer;
//! it is why the object cannot yield to its event loop part way through a batch,
//! which is what makes the compensating discard's range exact; and it is the
//! premise `MAX_EVENTS_PER_BATCH`'s derivation is written against. The body says
//! so of itself in a comment, and a comment is not an instrument —
//! `tests/cancellation_statement.rs` fails if this section goes missing, and
//! fails again if `append` acquires an `.await` and the section stops being true.
//! That second half is what ADR-0012 recorded a heading-check alone could not
//! have.
//!
//! What would *not* change the answer is a caller's runtime evicting the object
//! mid-turn: the future is not cancelled, the turn is discarded, and what
//! survives is decided by the Durable Object's own commit rules rather than by
//! anything the caller dropped.
//!

use std::collections::VecDeque;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

use futures_core::Stream;
use happenstance_core::{
    AppendCondition, AppendError, ConditionViolated, Event, EventId, EventStore, InvalidEventType,
    InvalidTag, Query, ReadOptions, RecordedAt, SequencePosition, SequencedEvent, StoreId,
    StoreLimit, Tag, Tags,
};

use crate::namespace::{TableNamespace, Tables};
use crate::query_sql::{self, Strides, Window};
use crate::sql_storage::{SqlError, SqlRow, SqlStorage, SqlValue};

/// The schema, one statement per [`SqlStorage::exec`] call.
///
/// Separate statements rather than one blob: a Durable Object's `exec` does
/// accept several at once, but a prepared statement does not, and issuing them
/// one at a time is the spelling that works on every host this crate is
/// exercised against.
///
/// Rendered from [`Tables`] rather than written as literals, so a
/// [`TableNamespace`]'s log gets the same schema under its own names. The
/// unprefixed rendering is byte-for-byte the statements this crate has always
/// issued.
fn migration(tables: &Tables) -> [String; 4] {
    let Tables {
        event,
        event_tag,
        store_meta,
        event_type_idx,
        ..
    } = tables;
    [
        format!(
            "CREATE TABLE IF NOT EXISTS {event} (\
                position        INTEGER PRIMARY KEY AUTOINCREMENT, \
                event_type      TEXT    NOT NULL, \
                data            BLOB    NOT NULL, \
                metadata        BLOB, \
                tags            BLOB    NOT NULL, \
                origin_store    BLOB, \
                origin_position INTEGER, \
                recorded_at     INTEGER NOT NULL, \
                UNIQUE (origin_store, origin_position))"
        ),
        format!("CREATE INDEX IF NOT EXISTS {event_type_idx} ON {event}(event_type, position)"),
        format!(
            "CREATE TABLE IF NOT EXISTS {event_tag} (\
                tag        TEXT    NOT NULL, \
                position   INTEGER NOT NULL REFERENCES {event}(position), \
                event_type TEXT    NOT NULL, \
                PRIMARY KEY (tag, position)) WITHOUT ROWID"
        ),
        format!(
            "CREATE TABLE IF NOT EXISTS {store_meta} (\
                k TEXT PRIMARY KEY, \
                v BLOB NOT NULL) WITHOUT ROWID"
        ),
    ]
}

/// The `store_meta` key holding this object's incarnation.
const STORE_ID_KEY: &str = "store_id";

/// The highest integer Workers SQL can hand back through a JS number.
///
/// `Number.MAX_SAFE_INTEGER`. A `SequencePosition` is a `NonZeroU64` and this is
/// 2^53 − 1, so the contract permits positions this runtime cannot round-trip.
/// That is a **declared store limit**, reported through
/// [`CloudflareEventStoreError::StoredPosition`], never narrowed away.
const MAX_SAFE_POSITION: i64 = 9_007_199_254_740_991;

/// The byte that separates one encoded tag from the next.
///
/// `0x1F`, the ASCII unit separator, and it is safe rather than merely
/// convenient: the contract's tag validator rejects every character in Unicode
/// general category `Cc`, and `0x1F` is one of them — so no tag can contain the
/// byte that separates tags. A delimiter a value can contain is how a canonical
/// encoding becomes a matching bug.
const UNIT: u8 = 0x1f;

/// The capacity ceilings this store refuses a batch against.
///
/// A seam rather than five literals, because the *channel* and the *numbers*
/// were settled one milestone apart: a ceiling of `usize::MAX` refuses nothing
/// and a measured one refuses through the same code path, which is what let the
/// refusal be proven in both directions before the values existed.
///
/// # The values are declarations this store keeps, not walls the runtime imposes
///
/// Stating a number is a promise checked at **both** ends: exactly that many
/// bytes accepted, one more refused as `AppendError::ExceedsStoreLimit` naming
/// the matching `StoreLimit`, with nothing of the refused value left in the log.
/// [`check_ceilings`](CloudflareEventStore::check_ceilings) is what keeps that
/// promise, and it runs **before any SQL** deliberately — a refusal classified
/// from a thrown storage error cannot say *which* ceiling was crossed, and a
/// refusal that arrives after some rows have landed is a partial batch.
///
/// So these are the adapter's own policy rather than a report of where the
/// platform happens to throw, and that is the honest reading of them.
/// `experiments/durable-object-limits/` records what was measured: on the
/// executing runtime no per-value refusal is observable at 8 MiB of payload,
/// 8,192 tags or a 4,096-event batch, and the boundary does not move when the
/// object is pre-loaded — so the *physical* wall was never located and the
/// declared numbers are deliberately conservative positions well inside it.
/// CF-40 requires only that the declared value is accepted and one more refused;
/// it does not require the declaration to be the physical maximum, and an
/// unstable exact maximum is how a green run becomes a flaky one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ceilings {
    /// The largest `data` payload one event may carry.
    pub(crate) event_data_len: usize,
    /// The most tags one event may carry.
    pub(crate) tags_per_event: usize,
    /// The most events one `append` may carry.
    pub(crate) events_per_batch: usize,
    /// The largest `metadata` one event may carry.
    pub(crate) metadata_len: usize,
    /// The most tags one call may carry, summed over all its events.
    pub(crate) tags_per_batch: usize,
}

impl Ceilings {
    /// What this store refuses a batch against, in production: this adapter's
    /// **declared refusal policy**, not a located physical wall.
    ///
    /// The name is the claim. Each number is a documented platform cap minus
    /// this adapter's own measured per-row overhead, confirmed *accepted* on the
    /// executing runtime and refused one byte, tag or event above — which is the
    /// whole of what CF-40 asks for. It is deliberately **not** the largest value
    /// this store could take: no per-value wall is observable on the runtime the
    /// gate runs against, so no search result exists to name here. The struct
    /// documentation above says so at length, and
    /// `experiments/durable-object-limits/README.md` records the failure to
    /// locate the wall as its central finding. The short forms are:
    ///
    /// * **`event_data_len` — 1 MiB.** A Durable Object's SQL storage documents
    ///   a 2 MiB maximum row size, and this adapter's `event` row carries more
    ///   than `data`: an `event_type` of up to 255 bytes, a nullable `metadata`
    ///   blob the contract does not bound at all, the canonical `tags` encoding
    ///   — up to 256 KiB at `tags_per_event` below — and ADR-0014's
    ///   `origin_store`, `origin_position` and `recorded_at`. Half the row cap
    ///   leaves a full megabyte for all of that. Measured: a 1 MiB payload is
    ///   accepted and reads back byte-for-byte, sixteen times the
    ///   `MIN_SUPPORTED_EVENT_DATA_LEN` floor.
    /// * **`tags_per_event` — 1,024.** One `event_tag` row per tag, measured:
    ///   1,024 tags produce exactly 1,024 rows and cost 135,168 bytes of
    ///   storage. At `MAX_TAG_LEN` the canonical `tags` blob is then 256 KiB,
    ///   an eighth of the row cap, which is what makes the payload figure above
    ///   safe. Sixteen times the `MIN_SUPPORTED_TAGS_PER_EVENT` floor.
    /// * **`events_per_batch` — 1,024.** The bound here is not SQL: a
    ///   batch is split over as many statements as its rows need (#563), so no
    ///   parameter cap is in play. What is in play is that the whole batch runs
    ///   inside one turn with **nothing awaited between rows** — which is what
    ///   makes the compensating discard exact — so the ceiling is a statement
    ///   count the object has to get through before it yields. Measured when
    ///   each row was a statement: 1,024 events of one tag issued 2,055 and
    ///   completed. Eight times the `MIN_SUPPORTED_EVENTS_PER_BATCH` floor.
    /// * **`metadata_len` — 512 KiB.** Carved from the same documented row
    ///   limit, read as the smaller 2,000,000 bytes (wi-f97418, ADR-0093), so
    ///   that one row at every ceiling at once still fits: 1,048,576 of `data`,
    ///   262,145 of `tags` (`1 + 1,024 × 256`), 255 of `event_type` and
    ///   524,288 of `metadata` is 1,835,264 bytes, leaving 164,736 for the
    ///   fixed-width columns and SQLite's record header. ADR-0043 sets no
    ///   metadata floor, so any number is legal; this one is the largest
    ///   power of two that fits beside the three above.
    /// * **`tags_per_batch` — 262,144.** Measured, not carved, and the one
    ///   number here placed against a wall a deployed object hit: one call
    ///   reset the object at 512 × 1,024 tags (the storage timeout, #371), at
    ///   757 × 1,024 (the CPU limit, both 2026-11-01) and 1,016 × 1,024 (2026-10-31).
    ///   256 events at `tags_per_event` is half the lowest of the three, and
    ///   32 times the `MIN_SUPPORTED_TAGS_PER_BATCH` floor
    ///   (ADR-0100). It is at least `tags_per_event`, so an event within its
    ///   own ceiling is never refused as a batch of one, and below
    ///   `events_per_batch × tags_per_event`, so it can be reached.
    pub(crate) const DECLARED: Self = Self {
        event_data_len: 1024 * 1024,
        tags_per_event: 1024,
        events_per_batch: 1024,
        metadata_len: 512 * 1024,
        tags_per_batch: 256 * 1024,
    };

    /// A store that refuses nothing, for the tests that supply their own.
    ///
    /// Kept after [`DECLARED`](Self::DECLARED) landed rather than deleted,
    /// because it is the base every `with_ceilings` test builds from: those
    /// tests state one small ceiling and inherit "no ceiling" for the others,
    /// and inheriting the *production* numbers there would make each of them
    /// quietly depend on a value it is not about.
    #[cfg(all(test, target_arch = "wasm32"))]
    pub(crate) const UNBOUNDED: Self = Self {
        event_data_len: usize::MAX,
        tags_per_event: usize::MAX,
        events_per_batch: usize::MAX,
        metadata_len: usize::MAX,
        tags_per_batch: usize::MAX,
    };
}

/// An event store backed by a Durable Object's SQL storage.
///
/// `!Send` and `!Sync`, because a Durable Object is a single-threaded actor and
/// its storage is reached through a JS handle. It therefore implements
/// [`EventStore`] directly rather than `SendEventStore`, and it is the only
/// adapter in the workspace that does.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct CloudflareEventStore {
    /// The object's SQL storage. Cloning aliases it rather than copying it.
    sql: SqlStorage,
    /// The names this store's statements are rendered with. `Rc` because a
    /// clone of the store and every read stream it opens carry the same names,
    /// and the store is `!Send` already.
    tables: Rc<Tables>,
    // There is deliberately no cached incarnation here. Every `append` reads
    // the `store_meta` row, one single-row `SELECT` and still synchronous, so
    // a handle built or cloned before `remint_identity` stamps the new
    // incarnation. A per-handle cache would go on stamping the retired one
    // onto positions a restore hands out again, which is the pair VT-6 forbids.
    /// What this store refuses a batch against.
    ceilings: Ceilings,
    /// How many rows one page of a read asks for.
    page_size: usize,
}

// There is deliberately no `impl Default`. It used to exist, and it could only
// exist while `SqlStorage::new()` minted empty storage out of nothing. A real
// Durable Object's storage comes off `State::storage().sql()` and cannot be
// conjured, so a `Default` that returned one would be a second construction
// path the fixture's "one instance, one object" invariant does not cover.

impl CloudflareEventStore {
    /// How many index arms one query statement carries before the query is
    /// split across several.
    ///
    /// SQLite compiles a `UNION` of *n* arms as one compound `SELECT`, and
    /// `workerd` sets `SQLITE_LIMIT_COMPOUND_SELECT` to **5** on every database
    /// it opens. This is that wall exactly, because a compound-term count is
    /// exact: measured through this adapter on two `workerd` releases and a
    /// deployed object (`experiments/durable-object-limits/`, ADR-0079). A
    /// `Query` bounds nothing by design — the specification requires every store
    /// to evaluate at least 128 items and puts no ceiling above that — so a wide
    /// query is **chunked and merged, never refused**: 128 items are 26
    /// statements. There is no query-item refusal anywhere in this crate and no
    /// `QueryItems` [`StoreLimit`] variant to report one through, because a
    /// query-item refusal is not an append outcome.
    ///
    /// This is not one of the four ceilings under *The capacity limits this
    /// store declares* on the crate's front page, and it is deliberately not a
    /// fifth row of that table: every row there is a value the store **refuses**
    /// and names a `StoreLimit` to refuse it with, and this is a value the store
    /// accepts and plans differently. It is published for the reason the sibling
    /// publishes its own — a test that has to guess the boundary is a test that
    /// stops crossing it — and so that a caller pairing this adapter with
    /// `happenstance-sqlite` can see before deploying that the two differ.
    ///
    /// It is **one of two** axes, and on every arm this crate renders today it
    /// is the one that binds first: see
    /// [`MAX_QUERY_PARAMETERS_PER_STATEMENT`](Self::MAX_QUERY_PARAMETERS_PER_STATEMENT).
    pub const MAX_QUERY_ARMS_PER_STATEMENT: usize = 5;

    /// How many bound parameters one query statement's arms carry before the
    /// query is split across several.
    ///
    /// `workerd` sets `SQLITE_LIMIT_VARIABLE_NUMBER` to **100**, and the statement
    /// around the arms binds one more: a read page's `LIMIT`, or a guard's
    /// boundary. So 90 sits below the wall with headroom, and a compile-time
    /// assertion beside the read plan holds this plus that share to the measured
    /// 100.
    ///
    /// An arm binds a **constant** number of parameters — at most 8, by the item's
    /// shape — because its tags and its types each travel as one JSON array.
    /// Five arms therefore bind at most 40, and this axis does not bind first
    /// today. It stays as the guard against a future arm shape that binds more,
    /// and it is **independent** of the arm axis rather than a second spelling
    /// of it.
    ///
    /// Both numbers are `workerd`'s, not the sibling adapter's:
    /// `happenstance-sqlite` runs on SQLite's compiled defaults and partitions at
    /// 400 arms and 30,000 parameters, and the two adapters need not agree
    /// (ADR-0079). The **merge** diverges as well, and `query_sql`'s module
    /// documentation says where and why.
    pub const MAX_QUERY_PARAMETERS_PER_STATEMENT: usize = 90;

    /// How many statements it takes to ask `query` once.
    ///
    /// Never zero: a `Query::all` is one chunk, straight to the `event` table.
    /// This is the seam a caller uses to size a decision model against this
    /// adapter before deploying it. An append guard asks once. A read page does
    /// too, unless one of several items must search for its rows: then it asks
    /// again, over twice as much of the log, until the page is full.
    #[must_use]
    pub fn planned_statement_count(query: &Query) -> usize {
        query_sql::chunks(
            &Tables::UNPREFIXED,
            query,
            Self::MAX_QUERY_ARMS_PER_STATEMENT,
            Self::MAX_QUERY_PARAMETERS_PER_STATEMENT,
            None,
        )
        .len()
    }

    /// Wraps a Durable Object's SQL storage.
    ///
    /// Injection, never construction: in production the handle comes off
    /// `State::storage().sql()` inside a `#[durable_object]` class, and in a
    /// test it comes off whatever the harness has. Production and tests call
    /// the same constructor, so there is one path for both.
    #[must_use]
    pub fn new(sql: SqlStorage) -> Self {
        Self::over(sql, Tables::UNPREFIXED)
    }

    /// Wraps a Durable Object's SQL storage, keeping this log in `namespace`'s
    /// own tables.
    ///
    /// One object, several logs: a store built here shares nothing with the
    /// store [`new`](Self::new) builds over the same storage, or with one built
    /// under a different namespace — not a row, not the position sequence, and
    /// not the incarnation, so an [`EventId`] minted in one is never a member of
    /// another. Two handles built under the *same* namespace are two handles onto
    /// one log, exactly as two [`new`](Self::new) handles are.
    ///
    /// [`migrate`](Self::migrate) applies per namespace; each log is migrated
    /// before its first use. See [`TableNamespace`] for how names are formed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use happenstance_cloudflare::{CloudflareEventStore, SqlStorage, TableNamespace};
    ///
    /// # fn tenant(sql: SqlStorage) -> Result<(), Box<dyn std::error::Error>> {
    /// let store = CloudflareEventStore::namespaced(sql, &TableNamespace::new("tenant_7")?);
    /// store.migrate()?;
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn namespaced(sql: SqlStorage, namespace: &TableNamespace) -> Self {
        Self::over(sql, Tables::namespaced(namespace))
    }

    /// The one construction path both constructors take.
    fn over(sql: SqlStorage, tables: Tables) -> Self {
        Self {
            sql,
            tables: Rc::new(tables),
            ceilings: Ceilings::DECLARED,
            page_size: PAGE_SIZE,
        }
    }

    /// The same store, refusing batches against `ceilings`.
    ///
    /// Crate-private, and it is the seam that lets the refusal path be proven in
    /// *both* directions before the real numbers exist. What a test drives
    /// through it is still observed through `append`'s public return type.
    #[cfg(all(test, target_arch = "wasm32"))]
    #[must_use]
    pub(crate) fn with_ceilings(mut self, ceilings: Ceilings) -> Self {
        self.ceilings = ceilings;
        self
    }

    /// The same store, paging its reads `page_size` rows at a time.
    ///
    /// Crate-private, and it exists so a test can make paging *happen* over a
    /// handful of events instead of over [`PAGE_SIZE`] of them. The mechanism
    /// under test is identical at any size — which is the property
    /// `read_pages_at_the_shipped_page_size` checks by not using this seam.
    ///
    /// # Panics
    ///
    /// If `page_size` is zero: a page that asks for no rows never terminates.
    #[cfg(all(test, target_arch = "wasm32"))]
    #[must_use]
    pub(crate) fn with_page_size(mut self, page_size: usize) -> Self {
        assert!(page_size > 0, "a page must ask for at least one row");
        self.page_size = page_size;
        self
    }

    /// Creates the schema if it is absent, and mints this object's incarnation
    /// if it has none.
    ///
    /// Idempotent, and called once per instance by a fixture and once at startup
    /// by a host. A log from before write groups (#420) gains `write_group` and
    /// `group_guard` here, each only when `PRAGMA table_info` lacks it, and with
    /// no schema marker (D-1): an older build ignores the columns and its rows
    /// read as groups of one, and a half-applied run is finished by the next.
    ///
    /// Stays a non-`async` inherent method, because [`SqlStorage::exec`] is
    /// synchronous and there is nothing to await.
    ///
    /// # Errors
    ///
    /// Returns [`CloudflareEventStoreError::Sql`] if any statement fails, and
    /// [`CloudflareEventStoreError::ColumnType`] if the column probe's answer is
    /// malformed. Reports rather than mints if the incarnation row cannot be read
    /// back — a store whose identity is guessed answers `contains_event_id` wrongly.
    pub fn migrate(&self) -> Result<(), CloudflareEventStoreError> {
        for statement in migration(&self.tables) {
            self.sql.exec(&statement, &[])?;
        }
        // The write-group columns (#420), added to a table that lacks them.
        write_group::add_columns(&self.sql, &self.tables)?;
        // The removal record and its trigger (SY-40), `IF NOT EXISTS`.
        removal::create(&self.sql, &self.tables)?;
        // `randomblob` is SQLite's own CSPRNG. Sixteen bytes of entropy from the
        // engine already under the object, weighed against adding a crate for
        // them: `happenstance-core` mints nothing because it is `no_std`-capable
        // and has no entropy source, so the adapter must.
        self.sql.exec(
            &format!(
                "INSERT OR IGNORE INTO {} (k, v) VALUES (?, randomblob(16))",
                self.tables.store_meta
            ),
            &[SqlValue::Text(STORE_ID_KEY.to_owned())],
        )?;

        // The read-back is the load-bearing half. `INSERT OR IGNORE` makes only
        // one mint land; reading the row back is what makes this call report a
        // row it cannot read rather than return as if the object had one.
        self.incarnation()?;
        Ok(())
    }

    /// Replaces this log's persisted incarnation with a freshly minted one.
    ///
    /// # When a deployment invokes this
    ///
    /// After a point-in-time restore: `onNextSessionRestoreBookmark(bookmark)`
    /// followed by a restart of the object (`ctx.abort()`). Call it **before
    /// the restored object accepts its first append**, and once **per log** —
    /// the store [`new`](Self::new) builds and each [`namespaced`](Self::namespaced)
    /// one — because a restore rolls back every table in the object.
    ///
    /// A restore rolls back the `AUTOINCREMENT` counter that hands out positions
    /// and the `store_meta` row that holds this log's [`StoreId`] together. So
    /// without this call the restored object hands out `(StoreId,
    /// SequencePosition)` pairs it already gave to events written after the
    /// bookmark, and a replication peer that saw those events drops the new
    /// ones as duplicates, with no error anywhere. This store mints its
    /// identity once and keeps it, and VT-6 permits that only because the
    /// deployment is documented to invoke this re-mint: the crate README's
    /// *After a point-in-time restore* section is that document.
    ///
    /// # Why the store cannot do this for you
    ///
    /// The platform tells a restarted object nothing about a restore: no event,
    /// no flag, no property. And a restore rolls back every row this store could
    /// have kept as a witness, `store_meta` included. The `worker` crate binds
    /// none of the three bookmark calls either. Minting on every open would need no
    /// signal, and it lost because an object is evicted and revived routinely:
    /// every wake would add an origin to every peer's watermark for ever.
    ///
    /// # What it does not change
    ///
    /// Events already in the object keep the origin they were stamped with. A
    /// re-mint when no restore happened breaks nothing; it only starts a new
    /// origin for later events.
    ///
    /// # Handles
    ///
    /// Every handle reads the identity on each append, so a handle built or
    /// cloned before this call stamps the new incarnation too.
    ///
    /// # Errors
    ///
    /// Returns [`CloudflareEventStoreError::Sql`] if a migration statement or
    /// the `UPDATE` fails, or if the identity row cannot be read back, and
    /// [`CloudflareEventStoreError::ColumnType`] or
    /// [`CloudflareEventStoreError::RowShape`] if what is read back is not a
    /// 16-byte blob.
    ///
    /// The `UPDATE` is not rolled back if the read-back fails after it, so the
    /// new incarnation stays. That is safe, because a re-mint never makes an
    /// identity collide, and calling again is the remedy.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use happenstance_cloudflare::{CloudflareEventStore, CloudflareEventStoreError, SqlStorage};
    ///
    /// # fn after_restore(sql: SqlStorage) -> Result<(), CloudflareEventStoreError> {
    /// let store = CloudflareEventStore::new(sql);
    /// let _new_incarnation = store.remint_identity()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn remint_identity(&self) -> Result<StoreId, CloudflareEventStoreError> {
        self.migrate()?;
        // An `UPDATE` rather than `INSERT OR REPLACE`: `migrate` has just made
        // sure the row exists, and an `UPDATE` cannot create a second key.
        self.sql.exec(
            &format!(
                "UPDATE {} SET v = randomblob(16) WHERE k = ?",
                self.tables.store_meta
            ),
            &[SqlValue::Text(STORE_ID_KEY.to_owned())],
        )?;
        self.incarnation()
    }

    /// This log's incarnation, read from `store_meta` every time it is asked
    /// for, so that no handle can go on believing one a re-mint has replaced.
    fn incarnation(&self) -> Result<StoreId, CloudflareEventStoreError> {
        let mut cursor = self.sql.exec(
            &format!(
                "SELECT v AS store_id FROM {} WHERE k = ?",
                self.tables.store_meta
            ),
            &[SqlValue::Text(STORE_ID_KEY.to_owned())],
        )?;
        let row = cursor.next_row().transpose()?.ok_or_else(|| {
            SqlError::internal("the object's store_meta table carries no incarnation row")
        })?;
        match row.values() {
            [SqlValue::Blob(bytes)] => <[u8; 16]>::try_from(bytes.as_slice())
                .map(StoreId::from_bytes)
                .map_err(|_| CloudflareEventStoreError::ColumnType {
                    column: "store_meta.store_id",
                }),
            [_] => Err(CloudflareEventStoreError::ColumnType {
                column: "store_meta.store_id",
            }),
            values => Err(CloudflareEventStoreError::RowShape {
                expected: 1,
                actual: values.len(),
            }),
        }
    }

    /// Refuses a batch that crosses a ceiling this store declares.
    ///
    /// Before any SQL, deliberately: a capacity refusal that arrives after some
    /// rows have landed is a partial batch, and a refusal classified from a
    /// thrown storage error cannot say *which* ceiling was crossed, which CF-40
    /// requires it to name.
    fn check_ceilings(
        &self,
        events: &[Event],
    ) -> Result<(), AppendError<CloudflareEventStoreError>> {
        self.ceilings
            .exceeded(events.len(), events)
            .map_or(Ok(()), |(limit, len)| {
                Err(AppendError::ExceedsStoreLimit { limit, len })
            })
    }

    /// The position violating a guard of `condition`, if one exists.
    ///
    /// One statement per guard, and it asks for the **highest** matching
    /// position above the guard's boundary rather than for existence: a guard is
    /// an inequality on the highest match, so one `max()` answers both halves at
    /// once — whether the condition is violated, and by which event. An
    /// `EXISTS` probe would need a second query on the rejection path, which is
    /// the path a DCB command loop takes every time it loses a race.
    ///
    /// `after: None` is a boundary of zero, because positions start at one.
    ///
    /// # Chunk and merge, on this path too
    ///
    /// A guard wider than either of SQLite's pushdown limits goes through
    /// [`query_sql::chunks`](crate::query_sql), cut where the read path cuts, with
    /// the boundary in every arm. The per-chunk maxima are merged by `max` — which is
    /// **exact** rather than approximate precisely because the guard is an
    /// inequality on the highest match, so `max(max(a), max(b))` is
    /// `max(a ∪ b)`. `Option`'s own ordering does the merging: `None` sorts
    /// below every `Some`, so a chunk that matched nothing contributes nothing
    /// and the fold needs no special case for "no match yet".
    ///
    /// The alternative was to leave this path on the unchunked translation, and
    /// it is not a smaller version of the same thing. This runs inside the
    /// append turn with the caller's decision already taken, so a guard above
    /// the pushdown limit would fail at `prepare` and arrive as
    /// `AppendError::Store` wrapping a raw driver string — a refusal at the
    /// pushdown limit, which is VT-23's named wrong implementation, on the path
    /// where `crates/happenstance-core/src/limits.rs` gives it no variant to be
    /// honestly reported through. The conformance suite reaches it:
    /// `MIN_SUPPORTED_QUERY_ITEMS` is 128 items, which is 26 statements here,
    /// all synchronous `exec`s with nothing awaited, so the turn stays whole.
    fn evaluate(
        &self,
        condition: &AppendCondition,
    ) -> Result<Option<SequencePosition>, CloudflareEventStoreError> {
        for guard in condition.guards() {
            let boundary = guard.after.map_or(0, position_as_i64);
            let mut highest: Option<SequencePosition> = None;

            for (matched, mut bindings) in query_sql::chunks(
                &self.tables,
                &guard.query,
                Self::MAX_QUERY_ARMS_PER_STATEMENT,
                Self::MAX_QUERY_PARAMETERS_PER_STATEMENT,
                guard.after.map(position_as_i64),
            ) {
                bindings.push(SqlValue::Integer(boundary));

                // `FROM event WHERE position IN (…)` rather than `FROM (…)`, and
                // the change of shape is what carries [`STAMPED`] onto this
                // path. A guard is an inequality on the highest *event*, and
                // refuse a failed batch left behind is not one: counting it would
                // report a conflict at a position holding nothing. The boundary is
                // repeated here so that correctness rests on one predicate and an
                // arm that lost its own would only be slower.
                let statement = format!(
                    "SELECT max(position) AS position FROM {} \
                     WHERE position IN ({matched}) AND {STAMPED} AND position > ?",
                    self.tables.event
                );
                let mut cursor = self.sql.exec(&statement, &bindings)?;
                let Some(row) = cursor.next_row().transpose()? else {
                    continue;
                };
                match row.values() {
                    [SqlValue::Null] => {}
                    [value] => highest = highest.max(Some(decode_position(value, "position")?)),
                    values => {
                        return Err(CloudflareEventStoreError::RowShape {
                            expected: 1,
                            actual: values.len(),
                        });
                    }
                }
            }

            if highest.is_some() {
                return Ok(highest);
            }
        }
        Ok(None)
    }

    /// Writes every row of the batch, or none of them, and returns the position
    /// of its last event.
    ///
    /// # The all-or-none half is this function, not the runtime
    ///
    /// A batch is several statements — `INSERT`s for the events, then for the tags,
    /// and the identity `UPDATE` at the end — and a throw at any of them leaves
    /// the ones before it written. The runtime does not undo them: a Durable
    /// Object commits the turn's writes when the handler **returns normally**,
    /// and this adapter converts every throw into `Err(…)` and returns normally,
    /// which is exactly what a caller branching on `AppendError` needs it to do.
    /// So the implicit transaction that covers the turn is not a rollback
    /// mechanism for a failure the adapter caught and reported, and reading it
    /// as one was this crate's own error — see
    /// `a_batch_that_throws_after_its_first_row_leaves_nothing_behind`, which
    /// fails against the version that believed it.
    ///
    /// `SAVEPOINT` is not the fix either: a Durable Object rejects transaction
    /// control through `sql.exec()` outright, which is the same reason there is
    /// no `BEGIN`/`COMMIT` here. What is left is the one atomicity primitive a
    /// Durable Object cannot take away — **a single statement is backed out
    /// whole** — pointed at the one statement that covers the batch: the
    /// identity `UPDATE`. See [`STAMPED`]. A batch that reaches it lands; a batch
    /// that does not leaves rows carrying no identity, which are not events.
    ///
    /// **The compensating discard is refuse collection, and used not to be.**
    /// It is still issued, and still exact rather than approximate — nothing is
    /// awaited between the first `INSERT` and the last statement, so no other
    /// writer can have interleaved a row into the range being discarded — but
    /// ES-18 no longer rests on it succeeding. It used to, and
    /// [`CloudflareEventStoreError::PartialBatch`] is the report of the day it
    /// did not: a `DELETE` that threw left the object holding what the adapter
    /// then called part of a batch, which is a state a `[FROZEN]` clause with no
    /// exception forbids outright.
    ///
    /// The first `event` row goes in alone, with `RETURNING position`, because
    /// `AUTOINCREMENT` permits gaps and nothing may assume `+ 1`. The rest are
    /// given the positions after it, several rows to a statement, which makes
    /// "positions follow slice order" a fact: SQLite leaves the row order of a
    /// multi-row `RETURNING` undefined. `event_rows` says why that is safe.
    fn write_batch(
        &self,
        store_id: StoreId,
        events: &[Event],
        recorded_at: RecordedAt,
    ) -> Result<SequencePosition, CloudflareEventStoreError> {
        // Owned out here rather than inside `write_rows`, because the discard
        // needs the positions of a batch that did **not** finish — which is the
        // one case a return value cannot carry.
        let mut positions = Vec::with_capacity(events.len());
        let outcome = self.write_rows(store_id, events, recorded_at, None, &mut positions);

        let Err(cause) = outcome else {
            return outcome;
        };
        let Some(from) = positions.first().copied() else {
            // The very first `INSERT` threw, so nothing was assigned and there
            // is nothing to discard. Distinguished rather than folded in: a
            // `DELETE` over an empty range is a statement issued for no reason,
            // and on a metered runtime that is billed rows read.
            return Err(cause);
        };

        match self.discard_from(from) {
            Ok(()) => Err(cause),
            Err(while_discarding) => Err(CloudflareEventStoreError::PartialBatch {
                from,
                cause: Box::new(cause),
                while_discarding: Box::new(while_discarding),
            }),
        }
    }

    /// Writes every row of the batch, leaving whatever it managed in place.
    ///
    /// Split out of `write_batch` so that the positions of a *failed* batch
    /// survive the failure: they are what the compensating discard is aimed at,
    /// and a function that returned them only on success could not report them.
    ///
    /// `group` is the write group the rows join (#420): `None` for an append,
    /// which is a group of its own named by its first row, and an ingested
    /// group's first landed row for its compensation.
    fn write_rows(
        &self,
        store_id: StoreId,
        events: &[Event],
        recorded_at: RecordedAt,
        group: Option<SequencePosition>,
        positions: &mut Vec<SequencePosition>,
    ) -> Result<SequencePosition, CloudflareEventStoreError> {
        if let Some((first, rest)) = events.split_first() {
            let insert = insert_statement(&self.tables);
            positions.push(self.insert_row(&insert, first, recorded_at)?);
            self.insert_following(rest, recorded_at, positions)?;
        }

        self.write_tag_rows(events, positions)?;

        // One statement at the end of the batch rather than a value bound per
        // row: a locally appended event's identity is *this object's incarnation
        // paired with the position it was just given*, and that position is not
        // known until the row exists. `origin_position IS NULL` is the marker,
        // and `UNIQUE (origin_store, origin_position)` tolerates it because
        // SQLite treats NULLs as distinct — which is what lets a multi-row batch
        // stamp itself without tripping the constraint.
        //
        // The marker stays beside the positional bound rather than being
        // replaced by it: a future replication ingest writes rows carrying
        // *another* store's origin, and one landing inside this range must not
        // be restamped under this incarnation.
        //
        // The write group rides in the same statement (#420), so the rows
        // become events and one group at once: a second `UPDATE` after this one
        // could throw with the batch already events, which is the shape ES-18
        // made this crate repent of, and would bill every row written twice.
        if let Some(first) = positions.first() {
            self.sql.exec(
                &format!(
                    "UPDATE {} SET origin_store = ?, origin_position = position, \
                     write_group = ? WHERE position >= ? AND origin_position IS NULL",
                    self.tables.event
                ),
                &[
                    SqlValue::Blob(store_id.to_bytes().to_vec()),
                    SqlValue::Integer(position_as_i64(group.unwrap_or(*first))),
                    SqlValue::Integer(position_as_i64(*first)),
                ],
            )?;
        }

        positions
            .last()
            .copied()
            .ok_or_else(|| SqlError::internal("an append of no events reached write_batch").into())
    }

    /// Inserts one row carrying no identity yet, and returns the position it
    /// was given.
    ///
    /// A function of its own so that ingest writes a foreign row with the same
    /// statement and the same bindings as `append` writes a batch's first
    /// (VT-10). `insert` is [`insert_statement`]'s text,
    /// rendered once per write rather than once per row.
    ///
    /// The bindings are owned copies of the event's bytes, because `worker`'s
    /// binding type owns what it binds.
    fn insert_row(
        &self,
        insert: &str,
        event: &Event,
        recorded_at: RecordedAt,
    ) -> Result<SequencePosition, CloudflareEventStoreError> {
        let metadata = event
            .metadata()
            .map_or(SqlValue::Null, |bytes| SqlValue::Blob(bytes.to_vec()));
        let mut cursor = self.sql.exec(
            insert,
            &[
                SqlValue::Text(event.event_type().as_str().to_owned()),
                SqlValue::Blob(event.data().to_vec()),
                metadata,
                SqlValue::Blob(encode_tags(event.tags())),
                SqlValue::Integer(recorded_at.as_millis()),
            ],
        )?;
        let row = cursor
            .next_row()
            .transpose()?
            .ok_or_else(|| SqlError::internal("INSERT … RETURNING position yielded no row"))?;
        match row.values() {
            [value] => decode_position(value, "position"),
            values => Err(CloudflareEventStoreError::RowShape {
                expected: 1,
                actual: values.len(),
            }),
        }
    }

    /// Discards every row at or above `from`, sweeping up a batch that failed
    /// part way through.
    ///
    /// **Refuse collection, not the atomicity mechanism.** The rows this removes
    /// were never stamped, so they were never events — see [`STAMPED`] — and a
    /// failure here therefore costs storage and a stretch of the position space
    /// rather than correctness. It is reported anyway, through
    /// [`CloudflareEventStoreError::PartialBatch`], because on a metered runtime
    /// unswept rows are billed.
    ///
    /// **The range is exact, not a guess.** `from` is the position the batch's
    /// first `INSERT … RETURNING` was given, every later row of the batch was
    /// given a higher one, and nothing is awaited between them — so on a
    /// single-threaded object no row outside this batch can sit in the range.
    ///
    /// Tag rows first, because `event_tag.position` references `event.position`
    /// and the reverse order asks SQLite to orphan them.
    ///
    /// What this deliberately does not do is reset the position counter. The
    /// schema's `AUTOINCREMENT` keeps its high-water mark across the delete, so
    /// a discarded batch leaves a **gap** rather than positions to be handed out
    /// twice — and it has to, because an `EventId` is `(store, position)` and a
    /// reused position is two different events wearing one identity. Gaps are
    /// permitted by the specification; reuse is not.
    fn discard_from(&self, from: SequencePosition) -> Result<(), CloudflareEventStoreError> {
        let from = position_as_i64(from);
        self.sql.exec(
            &format!("DELETE FROM {} WHERE position >= ?", self.tables.event_tag),
            &[SqlValue::Integer(from)],
        )?;
        self.sql.exec(
            &format!("DELETE FROM {} WHERE position >= ?", self.tables.event),
            &[SqlValue::Integer(from)],
        )?;
        Ok(())
    }

    /// Inserts every `(tag, position, event_type)` row, in one statement for
    /// each [`tag_rows::PARAMETER_LEN`] bytes of them (#563).
    ///
    /// A batch with no tags issues none. The statements after the first exist for
    /// the platform's wall on one bound string: about four thousand tags of the
    /// longest length reach it, or tens of thousands of short ones.
    ///
    /// A statement that throws is backed out whole and stops the batch. The rows
    /// of the statements before it are swept with the rest of the batch, because
    /// [`discard_from`](Self::discard_from) deletes by position and does not
    /// care how many statements wrote them.
    fn write_tag_rows(
        &self,
        events: &[Event],
        positions: &[SequencePosition],
    ) -> Result<(), CloudflareEventStoreError> {
        let mut statement = None;
        for rows in tag_rows::parameters(events, positions, tag_rows::PARAMETER_LEN) {
            let statement = statement.get_or_insert_with(|| tag_rows::insert_sql(&self.tables));
            self.sql.exec(statement, &[SqlValue::Text(rows)])?;
        }
        Ok(())
    }
}

// A second block rather than a method beside `DECLARED`, so that the lines the
// specification and the decision records cite above `check_ceilings` keep
// their numbers.
impl Ceilings {
    /// The first of these ceilings that a write of `len` events, these
    /// `events`, exceeds, with the magnitude that exceeds it.
    ///
    /// The batch length first, then each event's data, tags and metadata, in
    /// that order: the order `append` has always refused in. Then the call's
    /// total tags, saturating, last: a per-event refusal is `Park` and a total
    /// one `Split`, so a call over both is parked at once rather than halved
    /// down to the one event that was always going to be refused. `len` is
    /// passed apart from `events` because a caller whose events are not one
    /// slice (ingest, whose call is several groups of foreign events and
    /// compensation) knows the count without collecting them. For the same
    /// reason the total is summed in the same pass rather than a second one.
    fn exceeded<'e>(
        &self,
        len: usize,
        events: impl IntoIterator<Item = &'e Event>,
    ) -> Option<(StoreLimit, usize)> {
        if len > self.events_per_batch {
            return Some((StoreLimit::EventsPerBatch, len));
        }
        let mut tags = 0_usize;
        for event in events {
            if let Some(found) = self.per_event_exceeded(event) {
                return Some(found);
            }
            tags = tags.saturating_add(event.tags().len());
        }
        (tags > self.tags_per_batch).then_some((StoreLimit::TagsPerBatch, tags))
    }

    /// The first of the per-event ceilings `event` exceeds: its data, its tags,
    /// then its metadata.
    fn per_event_exceeded(&self, event: &Event) -> Option<(StoreLimit, usize)> {
        let metadata_len = event
            .metadata()
            .map_or(0, happenstance_core::bytes::Bytes::len);
        [
            (
                StoreLimit::EventDataLen,
                event.data().len(),
                self.event_data_len,
            ),
            (
                StoreLimit::TagsPerEvent,
                event.tags().len(),
                self.tags_per_event,
            ),
            (StoreLimit::MetadataLen, metadata_len, self.metadata_len),
        ]
        .into_iter()
        .find(|(_, actual, ceiling)| actual > ceiling)
        .map(|(limit, actual, _)| (limit, actual))
    }
}

/// The `INSERT INTO event` that lets the table assign the position: a batch's
/// first row and every ingested one. [`event_rows`] writes a batch's other rows.
///
/// It writes no origin: a row gets its identity afterwards, through the
/// `origin_position IS NULL` marker (see [`STAMPED`]).
fn insert_statement(tables: &Tables) -> String {
    format!(
        "INSERT INTO {} (event_type, data, metadata, tags, recorded_at) \
         VALUES (?, ?, ?, ?, ?) RETURNING position",
        tables.event
    )
}

/// How [`CloudflareEventStore`] fails for its own reasons.
///
/// # This type is the ES-6 instrument
///
/// It is `!Send` and `!Sync`, transitively, because [`SqlError::Thrown`] carries
/// a live `worker::Error` behind an `Rc`. It is the only error type in the
/// workspace that is: `MemoryStoreError` is uninhabited and
/// `SqliteEventStoreError`'s variants are all thread-safe, so neither could fail
/// a `Send + Sync` bound if that bound were wrong. See the crate documentation
/// for the compiled result of adding one.
///
/// Note what is *not* here: there is no `ConditionViolated` variant. The DCB
/// concurrency signal travels in
/// [`AppendError::ConditionViolated`], lifted out of the adapter's error type by
/// the contract itself, so this adapter classifies a constraint violation
/// *before* `Self::Error` is constructed. That is load bearing for ES-6 — see
/// the crate documentation's third finding — and adding a variant here would
/// look like the fix and be the defect.
///
/// # Why this store never reports `AppendError::Busy`
///
/// [`AppendError::Busy`] is the refusal a store makes when another writer holds
/// what it needs — a lock not acquired in time, a serialisation fight lost past
/// a retry budget. A Durable Object has no other writer to lose to: it is a
/// single-threaded actor with exclusive ownership of its storage, and `append`
/// awaits nothing between the probe and the insert, so no second append can
/// begin until this one has finished. There is nothing here to be busy *with*,
/// which is the case `Busy`'s own documentation names for `MemoryEventStore`.
///
/// So every append failure this type carries arrives as
/// [`AppendError::Store`], and none is ever reclassified. A thrown storage
/// error is not evidence of contention — the runtime serialises before storage
/// is reached — and `Busy` may be claimed only where the store knows nothing
/// was written, which a thrown `INSERT` does not tell this adapter. The one
/// case that is known is already its own variant:
/// [`PartialBatch`](Self::PartialBatch) is the opposite claim.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum CloudflareEventStoreError {
    /// The Workers SQL API failed.
    #[error(transparent)]
    Sql(#[from] SqlError),

    /// A row came back with the wrong number of columns, which means the schema
    /// on disk is not the schema this build expects.
    #[error("a stored row had {actual} columns, expected {expected}")]
    RowShape {
        /// Columns the adapter's `SELECT` asked for.
        expected: usize,
        /// Columns the row actually carried.
        actual: usize,
    },

    /// A column held a [`SqlValue`] variant the adapter cannot decode. Workers
    /// SQL has no boolean and no date, so every mismatch is a real one.
    #[error("column `{column}` held an unusable SQL type")]
    ColumnType {
        /// The column that could not be decoded.
        column: &'static str,
    },

    /// A stored `event_type` no longer satisfies the contract's validation.
    /// Reachable when a row predates a tightening of the rules.
    #[error("a stored event type failed validation on read-back")]
    StoredEventType(#[from] InvalidEventType),

    /// A stored tag no longer satisfies the contract's validation.
    #[error("a stored tag failed validation on read-back")]
    StoredTag(#[from] InvalidTag),

    /// A stored tag column is not UTF-8, so the canonical encoding cannot be
    /// read back at all.
    #[error("a stored tag column is not valid UTF-8")]
    CorruptTags,

    /// A stored row carries no origin identity, which means it was written by
    /// something other than this adapter's `append`.
    #[error("the event at position {position} carries no origin identity")]
    UnstampedEvent {
        /// Where the unstamped row sits.
        position: SequencePosition,
    },

    /// A stored position is not a valid [`SequencePosition`], which is anything
    /// below one or above 2^53 — the latter because Workers SQL widens integers
    /// through a JS number on the way out.
    #[error("the stored position {raw} is not a usable sequence position")]
    StoredPosition {
        /// The rejected value.
        raw: i64,
    },

    /// An append failed part way through **and** the rows it had already written
    /// could not be discarded, so this object is still carrying them as refuse.
    ///
    /// **The batch did not land, and a retry is safe.** That is the correction
    /// this variant's documentation used to get wrong, and it was wrong about
    /// the clause it mattered most for: it said the log now contained events the
    /// caller's own failed append had put there, which would make this a
    /// reachable, tested violation of **ES-18 `[FROZEN]`**. It is not, and never
    /// had to be. A batch becomes events at the single `UPDATE` that stamps
    /// identity over the whole of it — every row of an event carries
    /// `origin_position`, and the write path's last statement is what sets it —
    /// and every failure that reaches here happened before it, so what is left
    /// behind
    /// carries no [`EventId`] and no path that answers a question about events
    /// can see it. `head` does not move, a replay does not yield it, and an
    /// append guard does not count it.
    ///
    /// What the caller loses is storage and a stretch of the position space, not
    /// correctness — which is why both failures still travel. `cause` says why
    /// the append stopped and is the one to act on; `while_discarding` says why
    /// the refuse is still there, which on a metered runtime is billed and on a
    /// bounded one is a ceiling getting closer. Neither is a reason to reconcile
    /// the log by hand.
    ///
    /// It is reachable, not defensive — a storage ceiling reached mid-batch
    /// fails the `INSERT` and then fails the `DELETE` that would undo it. See
    /// `a_batch_whose_discard_also_fails_reports_both_failures`, and
    /// `a_batch_whose_row_removal_fails_leaves_the_store_holding_none_of_it`
    /// for the clause held over the same state.
    #[error(
        "an append failed and its rows from position {from} could not be discarded: {cause} (while discarding: {while_discarding})"
    )]
    PartialBatch {
        /// The first position this batch was given; every row at or above it was
        /// this batch's, and is what the discard was aimed at.
        from: SequencePosition,
        /// Why the append stopped — the primary, actionable failure, and the
        /// one `Error::source()` chains to.
        #[source]
        cause: Box<CloudflareEventStoreError>,
        /// Why the rows it had written could not be discarded.
        ///
        /// Carried beside `cause` rather than replacing it, the way
        /// `happenstance::ProjectionError::Read`'s `rollback` sits beside its own
        /// `source` (`crates/happenstance/src/runner.rs:394-405`): thiserror
        /// permits one `#[source]` per variant, `cause` is what a caller must
        /// act on, and this field stays out of the chain rather than hiding it.
        while_discarding: Box<CloudflareEventStoreError>,
    },

    /// An ingested event's origin position is past 2^53 − 1, the largest
    /// integer a Workers SQL binding carries exactly (a JS number), so it is
    /// refused before any statement rather than stored as a neighbour.
    ///
    /// Produced only by ingest, behind the `sync` feature (#108).
    #[cfg(feature = "sync")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
    #[error("origin position {position} is past the largest a Workers SQL binding carries exactly")]
    OriginPositionOutOfRange {
        /// The origin position the peer sent.
        position: SequencePosition,
    },

    /// An ingested event's recorded time is outside ±(2^53 − 1) ms, which a
    /// Workers SQL binding cannot carry exactly. Refused before any statement;
    /// produced only by ingest, behind the `sync` feature (#108).
    #[cfg(feature = "sync")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
    #[error("recorded time {recorded_at} is outside what a Workers SQL binding carries exactly")]
    RecordedAtOutOfRange {
        /// The recorded time the peer sent.
        recorded_at: RecordedAt,
    },

    /// A write group's guard could not be put into, or read back out of,
    /// `group_guard` in `happenstance-sync`'s stored form (#420).
    ///
    /// On a read it means the column holds bytes no build of that codec wrote,
    /// a format from a newer build or a damaged object, and the read stops
    /// rather than forward the group without the guard it arrived under.
    /// Behind `sync`, with the codec.
    #[cfg(feature = "sync")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
    #[error("the guard of write group {first} could not be stored or read back")]
    StoredGuard {
        /// The write group the guard belongs to; on a write, the first candidate's staged row, which may never land.
        first: SequencePosition,
        /// Why the codec refused it.
        #[source]
        source: happenstance_sync::write_group::GuardCodecError,
    },

    /// A row's `write_group` names a group the read had already passed, so the
    /// log cannot be paged in whole groups. This store writes every group's
    /// rows contiguously and names each by its first, so only a damaged or
    /// hand-edited object holds one. Behind `sync`, with the group read.
    #[cfg(feature = "sync")]
    #[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
    #[error("the stored write groups are out of order")]
    GroupOrder(#[from] happenstance_sync::write_group::GroupOrderError),
}

impl EventStore for CloudflareEventStore {
    type Error = CloudflareEventStoreError;

    fn read(
        &self,
        query: &Query,
        options: ReadOptions,
    ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> {
        // No `+ Send`, and no `async`. Both matter, and for once they are cheap
        // rather than merely required: `SqlStorage::exec` is synchronous, so
        // there is nothing to await before a cursor exists, and the object is
        // single-threaded, so there is nothing to send it to.
        //
        // Nothing is executed here. ES-11's promise is that the events a read
        // yields are the events that existed at **one moment no later than the
        // first poll** — laziness is permitted and never required — so the
        // sample point is where the ceiling is captured, which is the first
        // poll. A caller may not depend on whether an event appended between
        // this call and that poll appears.
        SqlRowStream {
            state: StreamState::Deferred {
                sql: self.sql.clone(),
                tables: Rc::clone(&self.tables),
                query: query.clone(),
                options,
                page_size: self.page_size,
            },
        }
    }

    async fn append(
        &self,
        events: &[Event],
        condition: Option<&AppendCondition>,
    ) -> Result<SequencePosition, AppendError<Self::Error>> {
        // The order of refusals is a conformance property, not an
        // implementation detail. An empty batch is refused **before** the
        // condition is evaluated, so a caller whose retry loop branches on
        // `is_condition_violated` terminates instead of retrying a batch that
        // will still be empty next time.
        if events.is_empty() {
            return Err(AppendError::NoEvents);
        }
        self.check_ceilings(events)?;

        let store_id = self.incarnation().map_err(AppendError::Store)?;

        // Nothing is awaited from here to the end of the function — this whole
        // body contains no `.await` — so the object cannot yield to its event
        // loop between the probe and the insert. That is what makes the pair
        // atomic on this runtime.
        if let Some(condition) = condition
            && let Some(conflict) = self.evaluate(condition).map_err(AppendError::Store)?
        {
            return Err(AppendError::ConditionViolated(ConditionViolated::at(
                conflict,
            )));
        }

        self.write_batch(store_id, events, now())
            .map_err(classify_write)
    }

    async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
        // One row out of `SqlStorage::exec`, and no `await` on the way: the
        // Workers SQL API is synchronous, so this adapter never holds the
        // storage handle across a suspension point and never needs the `Sync`
        // bound the provided body would have wanted.
        //
        // The same statement the read path captures its ceiling with, and the
        // same function: "the highest position this store holds" is one
        // question, and two spellings of it would be two answers.
        max_position(&self.sql, &self.tables)
    }

    async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
        // Over `origin_store` **and** `origin_position`, never over `position`
        // alone. An `EventId` is an identity, not a coordinate: a foreign
        // `StoreId` at a position this store did assign must read `false`, and
        // `WHERE position = ?` gets the easy half right and the hard half
        // exactly wrong.
        let mut cursor = self.sql.exec(
            &format!(
                "SELECT 1 AS present FROM {} \
                 WHERE origin_store = ? AND origin_position = ? LIMIT 1",
                self.tables.event
            ),
            &[
                SqlValue::Blob(id.store().to_bytes().to_vec()),
                SqlValue::Integer(position_as_i64(id.position())),
            ],
        )?;
        Ok(cursor.next_row().transpose()?.is_some())
    }
}

/// Which caller-visible channel a write failure travels in.
///
/// **One classifier, in one place, called from one site.** Two call sites is how
/// the arms drift apart, and the thrown value's `message` is the only signal
/// available — Workers exposes no numeric code — so the text match belongs
/// somewhere a future change to the Workers wording can be re-pointed at once.
///
/// Three channels, and the difference between them is what a caller branches on:
///
/// * **[`AppendError::ConditionViolated`]** for a constraint violation. The
///   ordinary rejection path never reaches here — the condition is probed and
///   decided before any row is written — but the `UNIQUE (origin_store,
///   origin_position)` index is a *second* expression of the same fact: an
///   event whose identity this object already holds is a conflict, not a
///   transport fault. `ConditionViolated::unspecified` rather than `at`,
///   because a thrown constraint names the index and not the position.
/// * **[`AppendError::ExceedsStoreLimit`]** is *not* produced here, and the
///   absence is the decision: a ceiling this store declares is refused before
///   any SQL runs, by [`CloudflareEventStore::check_ceilings`], because a
///   refusal classified after the fact cannot say which ceiling was crossed and
///   CF-40 requires it to name one.
/// * **[`AppendError::Store`]** for everything else, object-wide storage
///   exhaustion included. A full object is "the disk is full, retry"; it is a
///   different fact from "this will never fit here", and flattening the two is
///   what the `ExceedsStoreLimit`/`Store` split exists to prevent.
fn classify_write(error: CloudflareEventStoreError) -> AppendError<CloudflareEventStoreError> {
    if let CloudflareEventStoreError::Sql(SqlError::Thrown(throw)) = &error
        && throw.is_constraint_violation().unwrap_or(false)
    {
        return AppendError::ConditionViolated(ConditionViolated::unspecified());
    }
    AppendError::Store(error)
}

/// The time this store stamps an accepted event with.
///
/// `Date.now()` is the Durable Object's own clock, which the runtime pins to the
/// last I/O — so two events accepted in one turn carry the same millisecond,
/// which is exactly why [`RecordedAt`] is not an ordering key.
fn now() -> RecordedAt {
    RecordedAt::from_millis(truncate_millis(worker::js_sys::Date::now()))
}

/// `Date.now()` is integral milliseconds in an `f64`; this is the narrowing.
#[allow(clippy::cast_possible_truncation)]
fn truncate_millis(millis: f64) -> i64 {
    millis as i64
}

/// A position as the integer column holds it.
///
/// Total, and lossless in the direction that matters: `SequencePosition` is a
/// `NonZeroU64`, so a value above `i64::MAX` saturates — and such a value could
/// never have come out of this store, whose ceiling is 2^53 − 1.
fn position_as_i64(position: SequencePosition) -> i64 {
    i64::try_from(position.get()).unwrap_or(i64::MAX)
}

/// Decodes a stored integer column into a [`SequencePosition`].
///
/// The one decoder, shared by `head`, `contains_event_id`'s neighbours and the
/// read path, so the 2^53 rule is stated once. Two rejections, and neither
/// narrows:
///
/// * below one — not a `SequencePosition` at all;
/// * arriving as [`SqlValue::Real`] — which is what a stored integer above
///   `Number.MAX_SAFE_INTEGER` becomes on the way out of Workers SQL, because
///   the value is widened through a JS number. Reporting it is the difference
///   between a declared store limit and a silently wrong position.
///
/// # `u64::try_from` rather than `i64::unsigned_abs`
///
/// The two agree on every value the match guard admits, so this is a spelling
/// and not a behaviour — and it is the honest spelling of the two.
/// `unsigned_abs` maps `-3` onto `3`, and it reads as correct whether or not
/// anything in front of it excludes a negative, which is exactly how it survives
/// a reading: the guard is what makes it a no-op, and the guard is one edit
/// away. `try_from` cannot express that mistake. It *fails* on a negative, so it
/// stays right if the guard is ever narrowed, widened or moved.
///
/// That makes the arm's `ok_or` doubly unreachable rather than newly reachable,
/// and it is kept for the reason it was there before: `SequencePosition::new` is
/// the only thing that decides what a position is, and this is the total
/// spelling of asking it. What made the line safe to touch at all is the fence
/// beneath it — see
/// `write_path_tests::a_negative_position_is_reported_not_absolutised` and its
/// two read-path siblings.
///
/// One consequence of the swap is worth stating rather than leaving to be
/// discovered. Those three criteria were shown red against `unsigned_abs` under
/// a guard weakened to `*raw != 0`; with `try_from` here the same weakening
/// leaves them green, because the decoder is then correct without the guard.
/// That is the defence this buys, and it moves what the criteria fence: they now
/// reject a narrowing spelling returning to this line — which is the actual trap
/// — rather than a guard edit on its own.
fn decode_position(
    value: &SqlValue,
    column: &'static str,
) -> Result<SequencePosition, CloudflareEventStoreError> {
    match value {
        SqlValue::Integer(raw) if *raw >= 1 && *raw <= MAX_SAFE_POSITION => u64::try_from(*raw)
            .ok()
            .and_then(SequencePosition::new)
            .ok_or(CloudflareEventStoreError::StoredPosition { raw: *raw }),
        SqlValue::Integer(raw) => Err(CloudflareEventStoreError::StoredPosition { raw: *raw }),
        SqlValue::Real(raw) => Err(CloudflareEventStoreError::StoredPosition {
            raw: truncate_millis(*raw),
        }),
        _ => Err(CloudflareEventStoreError::ColumnType { column }),
    }
}

/// The canonical column value for a tag set.
///
/// The form is `UNIT tag UNIT tag UNIT`, with a leading *and* trailing
/// delimiter, so that a substring match on the column cannot find `course:c1`
/// inside `course:c10`. An empty set encodes to the single delimiter rather than
/// to nothing, so "no tags" and "a tag that is the empty string" could never
/// collide — the second is unconstructible, and the encoding keeps it that way
/// by shape.
fn encode_tags(tags: &Tags) -> Vec<u8> {
    let mut out = Vec::with_capacity(tags.len() * 16 + 1);
    out.push(UNIT);
    for tag in tags {
        out.extend_from_slice(tag.as_str().as_bytes());
        out.push(UNIT);
    }
    out
}

/// The columns a stored row is rebuilt from, in the order [`decode_row`] reads
/// them.
///
/// Spelled once so the `SELECT` list and the decode cannot drift apart, which is
/// the same one-codec discipline [`encode_tags`] and [`decode_tags`] follow one
/// level down. A disagreement between this list and what `migrate` created is
/// reported as [`CloudflareEventStoreError::RowShape`] rather than mis-decoded.
pub(crate) const READ_COLUMNS: &str =
    "position, event_type, data, metadata, tags, origin_store, origin_position, recorded_at";

/// The predicate separating an **event** from a row this object merely holds.
///
/// # This is where ES-18 is met, and it is not the compensating discard
///
/// **ES-18 `[FROZEN]`** — *"Either every event in the batch lands or none does"* —
/// is a clause about what a store *holds*, and a caller reads that through the
/// port. This adapter has no transaction to lean on: a Durable Object rejects
/// transaction control through `sql.exec()`, so a batch is several statements and
/// a throw at any of them leaves the earlier ones written. What it does have is
/// SQLite's own statement atomicity — **a single statement is backed out
/// whole** — and one statement at the end of the batch that covers the whole of
/// it: the `UPDATE … SET origin_store = ?, origin_position = position` in
/// [`CloudflareEventStore::write_rows`].
///
/// So that `UPDATE` is the commit point. A row this object wrote and did not
/// stamp carries no [`EventId`], and a row carrying no `EventId` is not an event
/// — it is refuse the failed batch left behind. Every path that answers a
/// question *about events* filters on this predicate: [`max_position`] (which is
/// both `head` and the read ceiling), the read plan's own statements
/// ([`render_read`]), and the append guard ([`CloudflareEventStore::evaluate`]).
/// `contains_event_id` needs no filter and gets none: it matches on
/// `origin_store = ? AND origin_position = ?`, and SQL `NULL` equals nothing.
///
/// **What changed, and what the wrong implementation was.** This adapter used to
/// rest all-or-none on the compensating `discard_from`, which meant a `DELETE`
/// that threw produced
/// [`CloudflareEventStoreError::PartialBatch`](crate::CloudflareEventStoreError) —
/// a state the adapter documented, tested and named, and which ES-18 admits no
/// exception for. `a_batch_whose_index_cleanup_fails_leaves_the_store_holding_none_of_it`
/// and `a_batch_whose_row_removal_fails_leaves_the_store_holding_none_of_it` are
/// what fail against that adapter. The discard is still issued and is still worth
/// issuing — refuse on a metered runtime is billed — but it is refuse collection
/// now, not the mechanism, and its failure costs storage rather than correctness.
///
/// **What it does not buy.** The file is not byte-identical afterwards: an
/// unswept row is still in it, and a swept one leaves a gap, because
/// `AUTOINCREMENT` keeps its high-water mark across the `DELETE` deliberately (see
/// [`CloudflareEventStore::discard_from`]): a reused position is two events
/// wearing one `EventId`. ES-18 does not ask for that. Since ADR-0118 it asks for
/// a store unchanged as observed through the port, consumed positions excepted,
/// which this adapter meets. `append_is_atomic_under_a_mid_batch_fault` asserts
/// it, and the question was first briefed at
/// `.kb/_intake/remediation-2026-09-04-briefs/unswept-rows-and-byte-identity.md`.
pub(crate) const STAMPED: &str = "origin_position IS NOT NULL";

/// How many rows one page of a read asks for.
///
/// The one number the ceiling-and-page mechanism costs, and it is a trade rather
/// than a tuning knob: a Durable Object bills by rows read, so a small page
/// multiplies round trips over a long replay and a large one holds more memory
/// than a constrained runtime wants. 128 is the same order as the contract's own
/// `MIN_SUPPORTED_EVENTS_PER_BATCH`, so a replay of a batch-sized consistency
/// boundary is one page. `measured-store-limits` is where a number measured
/// against the real runtime would replace it.
const PAGE_SIZE: usize = 128;

/// Reads the canonical tag column back.
///
/// The decode half lives beside its encode rather than in the read path,
/// because a decode that disagrees with its encode by one byte produces a store
/// that passes `append_preserves_event_payload` and fails
/// `append_preserves_event_type_and_tags_byte_for_byte`, and the diagnosis costs
/// a day. `Tags` is canonically sorted, so the round trip is order-preserving
/// rather than merely set-preserving.
fn decode_tags(raw: &[u8]) -> Result<Tags, CloudflareEventStoreError> {
    let text = core::str::from_utf8(raw).map_err(|_| CloudflareEventStoreError::CorruptTags)?;
    text.split(UNIT as char)
        .filter(|part| !part.is_empty())
        .map(|part| Tag::new(part).map_err(CloudflareEventStoreError::StoredTag))
        .collect::<Result<Vec<Tag>, _>>()
        .map(|tags| tags.into_iter().collect())
}

/// The stream [`CloudflareEventStore::read`] returns.
///
/// **ADR-0011's ceiling-and-page, and the state machine is hand-written on
/// purpose.** A generator (`async_stream::stream!`) is the natural spelling of a
/// chunked-cursor read, and ADR-0011 deliberately declined an `Unpin` bound so
/// one would stay legal — but a coroutine's auto traits are *inferred*, and this
/// crate's whole value is that its `Send`-ness is decided by its **fields**.
/// The probe at the crate root asserts `SqlRowStream: !Send`, and it means
/// something only while that remains a property of what this type holds.
///
/// # Why no cursor is held between polls
///
/// Cloudflare documents that a `SqlStorageCursor` held across an `await` "does
/// not provide a stable snapshot of query results". The caller's suspension
/// points are *between polls*, which is exactly where a cursor would have to
/// span. So each page is `exec`-ed, drained into memory immediately, and yielded
/// from there; the next page is a fresh statement bounded by the ceiling and by
/// the last position yielded. Nothing is held across a poll boundary, which is
/// also what stops a live replay from wedging an object that is single-threaded
/// but re-entrant.
///
/// The predecessor of this design opened one cursor at the first poll and
/// checked afterwards whether the storage had moved under it. That detected a
/// torn read rather than preventing one, and it is gone.
#[derive(Debug)]
#[non_exhaustive]
pub struct SqlRowStream {
    state: StreamState,
}

/// Where the stream has got to.
#[derive(Debug)]
enum StreamState {
    /// Nothing has been executed. ES-11 permits laziness and never requires it;
    /// deferring here is what makes "no later than the first poll" the sample
    /// point rather than the call.
    Deferred {
        /// The storage to execute against.
        sql: SqlStorage,
        /// The names to render statements with.
        tables: Rc<Tables>,
        /// Cloned rather than borrowed, so the stream outlives the caller's
        /// query without a lifetime on the stream type.
        query: Query,
        /// `Copy`, so nothing is cloned.
        options: ReadOptions,
        /// How many rows one page asks for.
        page_size: usize,
    },
    /// The sample is fixed and a page is in hand.
    Paging {
        /// The storage to execute against.
        sql: SqlStorage,
        /// The names to render statements with.
        tables: Rc<Tables>,
        /// The caller's query.
        query: Query,
        /// The caller's options.
        options: ReadOptions,
        /// The position ceiling captured at the first poll. **Every** statement
        /// after the first is bounded by it, which is what makes one `read` one
        /// sample — and, because it is one ceiling rather than one per item,
        /// what makes every item of one query share that sample.
        ceiling: SequencePosition,
        /// The last position yielded, which is where the next page resumes.
        cursor: Option<SequencePosition>,
        /// The rows of the current page, oldest first in the caller's own
        /// direction. Bounded by `page_size`, so the working set is one page
        /// however large the result is.
        page: VecDeque<SqlRow>,
        /// Whether the last page came back full. A short page is the end of the
        /// result set and saves a statement that would return nothing.
        page_was_full: bool,
        /// How many rows one page asks for.
        page_size: usize,
        /// What is left of [`ReadOptions::limit`], or `None` when unlimited.
        /// Spent on **matched** rows only: the page statement carries the
        /// caller's predicate, so a row that reaches this counter is a row the
        /// caller asked for.
        remaining: Option<usize>,
        /// How far ahead a page looks at a time, for a query that could
        /// otherwise search the rest of the log on every page.
        strides: Option<Strides>,
    },
    /// Terminal.
    Done,
}

impl Stream for SqlRowStream {
    type Item = Result<SequencedEvent, CloudflareEventStoreError>;

    fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();

        loop {
            match core::mem::replace(&mut this.state, StreamState::Done) {
                StreamState::Deferred {
                    sql,
                    tables,
                    query,
                    options,
                    page_size,
                } => {
                    // `limit(0)` reads nothing, deliberately — the contract
                    // diverges from the DCB reference implementation's falsy
                    // zero here — so there is nothing to sample either.
                    if options.limit == Some(0) {
                        return Poll::Ready(None);
                    }
                    // The ceiling. An empty store has none, and that is not an
                    // error: it is the state every adapter is in on its first
                    // run, and arithmetic on it is the registered failure mode
                    // of this very mechanism.
                    match max_position(&sql, &tables) {
                        Err(err) => return Poll::Ready(Some(Err(err))),
                        Ok(None) => return Poll::Ready(None),
                        Ok(Some(ceiling)) => {
                            let strides = Strides::of(&query, row_count(page_size));
                            this.state = StreamState::Paging {
                                sql,
                                tables,
                                query,
                                options,
                                ceiling,
                                cursor: None,
                                page: VecDeque::new(),
                                page_was_full: true,
                                page_size,
                                remaining: options.limit,
                                strides,
                            };
                        }
                    }
                }

                StreamState::Paging {
                    sql,
                    tables,
                    query,
                    options,
                    ceiling,
                    cursor,
                    mut page,
                    page_was_full,
                    page_size,
                    remaining,
                    mut strides,
                } => {
                    if let Some(row) = page.pop_front() {
                        let decoded = match decode_row(&row) {
                            // A row this store cannot represent ends the
                            // replay rather than being skipped: the position is
                            // what the next page resumes from, so a row whose
                            // position did not decode leaves nowhere to resume.
                            // The error is an item on the stream, never a panic
                            // and never a narrowed value.
                            Err(err) => return Poll::Ready(Some(Err(err))),
                            Ok(decoded) => decoded,
                        };
                        this.state = StreamState::Paging {
                            sql,
                            tables,
                            query,
                            options,
                            ceiling,
                            cursor: Some(decoded.position),
                            page,
                            page_was_full,
                            page_size,
                            remaining: remaining.map(|left| left.saturating_sub(1)),
                            strides,
                        };
                        return Poll::Ready(Some(Ok(decoded)));
                    }

                    if !page_was_full || remaining == Some(0) {
                        return Poll::Ready(None);
                    }

                    let want = remaining.map_or(page_size, |left| left.min(page_size));
                    let window = page_window(options, ceiling, cursor, want);
                    let rows = match fill_page(&sql, &tables, &query, window, want, &mut strides) {
                        Err(err) => return Poll::Ready(Some(Err(err))),
                        Ok(rows) => rows,
                    };
                    let filled = rows.len() >= want;
                    if rows.is_empty() {
                        return Poll::Ready(None);
                    }
                    this.state = StreamState::Paging {
                        sql,
                        tables,
                        query,
                        options,
                        ceiling,
                        cursor,
                        page: rows,
                        page_was_full: filled,
                        page_size,
                        remaining,
                        strides,
                    };
                }

                StreamState::Done => return Poll::Ready(None),
            }
        }
    }
}

/// The highest position the store holds, or `None` on an empty store.
///
/// The ceiling capture and `head`'s body are the same question, so they are the
/// same statement. A failure here fails the read **loudly** rather than falling
/// back to unbounded paging: a read that quietly drops its ceiling is the wrong
/// implementation ES-11 and ES-12 exist to reject, and it would pass every other
/// assertion this adapter carries.
///
/// `origin_position IS NOT NULL` is [`STAMPED`], and it is the reason ES-18 holds
/// here rather than an optimisation. See that constant.
fn max_position(
    sql: &SqlStorage,
    tables: &Tables,
) -> Result<Option<SequencePosition>, CloudflareEventStoreError> {
    let mut cursor = sql.exec(
        &format!(
            "SELECT max(position) AS position FROM {} WHERE {STAMPED}",
            tables.event
        ),
        &[],
    )?;
    let Some(row) = cursor.next_row().transpose()? else {
        return Ok(None);
    };
    match row.values() {
        [SqlValue::Null] => Ok(None),
        [value] => decode_position(value, "position").map(Some),
        values => Err(CloudflareEventStoreError::RowShape {
            expected: 1,
            actual: values.len(),
        }),
    }
}

/// Runs one page statement and drains its cursor completely.
///
/// Draining before returning is the whole point: the cursor is dead before this
/// function returns, so nothing of it can be held across the caller's next
/// suspension point.
fn drain_page(
    sql: &SqlStorage,
    statement: &str,
    bindings: &[SqlValue],
) -> Result<VecDeque<SqlRow>, CloudflareEventStoreError> {
    let mut cursor = sql.exec(statement, bindings)?;
    let mut rows = VecDeque::new();
    while let Some(row) = cursor.next_row() {
        rows.push_back(row?);
    }
    Ok(rows)
}

/// Reads the next `want` matching rows of `window`, or every one it has left.
///
/// Usually one plan over the whole window. A query with `strides` is read a
/// stride at a time instead, and only what is still missing is asked of the next
/// one. The page is filled here rather than handed over short, because the stream
/// reads a short page as the end of the result: only the end of `window` may
/// produce one.
fn fill_page(
    sql: &SqlStorage,
    tables: &Tables,
    query: &Query,
    window: Window,
    want: usize,
    strides: &mut Option<Strides>,
) -> Result<VecDeque<SqlRow>, CloudflareEventStoreError> {
    let Some(strides) = strides else {
        let plan = render_read(tables, query, window);
        return drain_plan(sql, &plan, window.backwards, want);
    };
    let mut rows = VecDeque::new();
    for stride in strides.windows(window) {
        let missing = want.saturating_sub(rows.len());
        let limit = row_count(missing);
        let plan = render_read(tables, query, Window { limit, ..stride });
        rows.append(&mut drain_plan(sql, &plan, window.backwards, missing)?);
        if rows.len() >= want {
            break;
        }
    }
    if let Some(last) = rows.back() {
        strides.learn(window, page_position(last)?);
    }
    Ok(rows)
}

/// A count of rows as SQL spells it. Saturating is exact here: no log holds more
/// rows than the greatest `i64`.
fn row_count(rows: usize) -> i64 {
    i64::try_from(rows).unwrap_or(i64::MAX)
}

/// Runs every statement of one page's plan and merges them into one page.
///
/// # Why the merge truncates after every chunk rather than once at the end
///
/// Each statement returns the first `want` rows of its own arms, in the caller's
/// direction, so the page is the first `want` of their union. Sorting and
/// truncating incrementally is **exact**, not an approximation: a row already
/// beyond the `want`-th position of a prefix of the chunks is beyond it in the
/// full union too, because adding a chunk can only push a discarded row further
/// out. What it buys is the residency bound — one page plus one chunk, rather
/// than `chunks x page` — and on a Durable Object that is the difference the
/// sibling adapter does not have to care about, because a single isolate has a
/// real memory ceiling and `tests/wf11_memory_ceiling.rs` walks it.
///
/// **A one-statement plan is the overwhelmingly common case and takes neither
/// the sort nor the decode**, so the read this replaced is byte-identical for
/// every query narrow enough to plan as one statement: five items or fewer,
/// which covers every scenario model this workspace has walked. VT-23's
/// 128-item rule is 26 statements. The consequence worth stating: a row whose
/// `position` column is not an integer at all ends the read one step earlier on
/// a multi-statement plan than on a single-statement one, because the merge has
/// to order by it. It ends the read either way; only the moment moves.
///
/// De-duplication is the merge's own, and it is needed: `UNION` removes a
/// duplicate *within* a statement, and an event matching items that landed in
/// two different chunks comes back from both.
fn drain_plan(
    sql: &SqlStorage,
    plan: &[(String, Vec<SqlValue>)],
    backwards: bool,
    want: usize,
) -> Result<VecDeque<SqlRow>, CloudflareEventStoreError> {
    let [(statement, bindings)] = plan else {
        let mut merged: Vec<(i64, SqlRow)> = Vec::new();
        for (statement, bindings) in plan {
            for row in drain_page(sql, statement, bindings)? {
                merged.push((page_position(&row)?, row));
            }
            absorb(&mut merged, backwards, want);
        }
        return Ok(merged.into_iter().map(|(_, row)| row).collect());
    };
    drain_page(sql, statement, bindings)
}

/// Orders, de-duplicates and truncates the rows gathered so far.
///
/// Split out from [`drain_plan`] so that it can be *executed by a test*. It is
/// otherwise reachable only through a plan of more than one statement, which
/// the conformance suite now builds: `MIN_SUPPORTED_QUERY_ITEMS`' 128 items
/// are 26 statements at `workerd`'s five compound terms. The arithmetic still
/// lives here, generic over what it is carrying, so that `query_sql`'s host
/// tests can drive it over integers and name each wrong merge on its own
/// rather than through the sum an end-to-end rule sees.
///
/// `sort_by` rather than a negated key: a comparator has no value it cannot
/// order, where negating the key is a panic in debug on `i64::MIN`. The sort is
/// stable, so `dedup_by_key` keeps the row from the earliest chunk — they are
/// the same row, since the two chunks matched the same event through different
/// items, and "the same row" is what makes the choice free rather than lucky.
///
/// De-duplicating **before** truncating is not interchangeable with the other
/// order: `want` distinct positions is the page the caller asked for, and
/// truncating first would spend the budget on duplicates and return a short
/// page that looks like the end of the result set.
pub(crate) fn absorb<T>(merged: &mut Vec<(i64, T)>, backwards: bool, want: usize) {
    merged.sort_by(|(a, _), (b, _)| if backwards { b.cmp(a) } else { a.cmp(b) });
    merged.dedup_by_key(|(position, _)| *position);
    merged.truncate(want);
}

/// The `position` column of a read row, as the integer the merge orders by.
///
/// Deliberately *not* [`decode_position`]: ordering needs the stored integer and
/// nothing else, and validating the value here would move where a stored
/// position out of the contract's range is reported. That belongs to
/// [`decode_row`], which every row still passes through before it is yielded.
/// The one thing this must reject is a column that is not an integer, because
/// there is no order to put such a row in.
fn page_position(row: &SqlRow) -> Result<i64, CloudflareEventStoreError> {
    match row.values().first() {
        Some(SqlValue::Integer(position)) => Ok(*position),
        _ => Err(CloudflareEventStoreError::ColumnType { column: "position" }),
    }
}

/// Renders the plan of one page, `window` being the part of the log it may come
/// from.
///
/// The window goes into every arm, so that a page costs a page (#553).
///
/// `position IN (…)` rather than a join is what makes "no event is yielded
/// twice across items" true by construction: the query's arms are `UNION`-ed and
/// `IN` is a membership test, so an event matching three items is one row.
///
/// # One page, several statements
///
/// The plan is one statement per chunk of the query's items, and every one of
/// them carries the whole window and the same `LIMIT`. That is what makes them
/// mergeable: each returns the first `limit` matching rows of its own arms in
/// the caller's direction, and the first `limit` of the union is the first
/// `limit` of the merge. One ceiling shared across every statement of every page
/// is also how ES-12 stays discharged when a page becomes several statements.
fn render_read(tables: &Tables, query: &Query, window: Window) -> Vec<(String, Vec<SqlValue>)> {
    query_sql::page_statements(
        tables,
        query,
        CloudflareEventStore::MAX_QUERY_ARMS_PER_STATEMENT,
        CloudflareEventStore::MAX_QUERY_PARAMETERS_PER_STATEMENT,
        window,
    )
}

/// The part of the log the next page may come from.
///
/// Four bounds compose into one [`Window`], the tightest at each end winning
/// rather than one being chosen over another:
///
/// * **the ceiling** — `position <= H` in *both* directions. The events a
///   ceiling excludes are the ones appended after the sample, and those are
///   above `H` whichever way the read walks; a `>= H` bound under `backwards`
///   would exclude the log instead of the future.
/// * **`from`** — a threshold, not a seek. Forwards it is a lower bound,
///   backwards an upper one; a position nothing occupies simply yields the next
///   match past it.
/// * **`to`** — inclusive, and the caller-side spelling of a window. It
///   composes with the ceiling rather than replacing it, so the effective bound
///   is the tighter of the two by construction.
/// * **the page cursor** — strict, so the row already yielded is not yielded
///   twice. The window's own ends are inclusive, hence the one position either
///   side of it.
///
/// With no lower bound the window starts at the least integer this runtime can
/// bind, not at zero. No event sits below one, but a corrupt row can, and a read
/// has to *report* a position it cannot represent rather than step over it.
fn page_window(
    options: ReadOptions,
    ceiling: SequencePosition,
    cursor: Option<SequencePosition>,
    limit: usize,
) -> Window {
    let ceiling = position_as_i64(ceiling);
    let from = options.from.map(position_as_i64);
    let to = options.to.map(position_as_i64);
    let cursor = cursor.map(position_as_i64);
    let (lowest, highest) = if options.backwards {
        ([to, None], [from, cursor.map(|at| at.saturating_sub(1))])
    } else {
        ([from, cursor.map(|at| at.saturating_add(1))], [to, None])
    };
    Window {
        lo: lowest
            .into_iter()
            .flatten()
            .fold(-MAX_SAFE_POSITION, i64::max),
        hi: highest.into_iter().flatten().fold(ceiling, i64::min),
        limit: row_count(limit),
        backwards: options.backwards,
    }
}

/// The most bound parameters a statement adds around one chunk's arms.
///
/// A page adds its `LIMIT` and [`evaluate`]'s guard statement adds its boundary:
/// one each. A chunk may therefore spend at most [`WORKERD_BOUND_PARAMETERS`]
/// minus this, and the assertion below holds
/// [`CloudflareEventStore::MAX_QUERY_PARAMETERS_PER_STATEMENT`] to it.
///
/// [`evaluate`]: CloudflareEventStore::evaluate
pub(crate) const MAX_WRAPPER_BINDINGS: usize = 1;

/// The bound parameters one statement may carry inside a Durable Object.
///
/// `workerd` sets `SQLITE_LIMIT_VARIABLE_NUMBER` to 100 on every database it
/// opens, measured by `harness/workerd/src/probe.rs` on two `workerd` releases
/// and a deployed object (`experiments/durable-object-limits/results/`,
/// ADR-0079). It is used only by the assertion below.
pub(crate) const WORKERD_BOUND_PARAMETERS: usize = 100;

// A chunk's parameters plus its widest wrapper fit inside a Durable Object's
// statement, or every wide statement this store plans is one `workerd` refuses.
const _: () = assert!(
    CloudflareEventStore::MAX_QUERY_PARAMETERS_PER_STATEMENT + MAX_WRAPPER_BINDINGS
        <= WORKERD_BOUND_PARAMETERS
);

/// Decodes one raw row into a [`SequencedEvent`].
///
/// Three things here are decisions rather than plumbing:
///
/// * **`metadata` keeps `NULL` and an empty blob apart.** They are two values
///   the contract keeps apart, and coercing one into the other loses a state a
///   caller can observe.
/// * **The [`EventId`] is reconstructed from the *stored* origin pair**, never
///   from this object's own incarnation plus the row's own position. Those agree
///   for a locally appended event and disagree for every ingested one, so the
///   shortcut is correct exactly until replication exists.
/// * **`recorded_at` is returned as stored.** A read that stamps `now()` is a
///   store that loses the time it accepted the event at.
fn decode_row(row: &SqlRow) -> Result<SequencedEvent, CloudflareEventStoreError> {
    decode_values(row.values())
}

/// [`decode_row`] over the row's values, [`READ_COLUMNS`] in order: the
/// write-group read selects two more after them and decodes these eight here.
fn decode_values(values: &[SqlValue]) -> Result<SequencedEvent, CloudflareEventStoreError> {
    let [
        position,
        event_type,
        data,
        metadata,
        tags,
        origin_store,
        origin_position,
        recorded_at,
    ] = values
    else {
        return Err(CloudflareEventStoreError::RowShape {
            expected: 8,
            actual: values.len(),
        });
    };

    let position = decode_position(position, "position")?;

    let SqlValue::Text(event_type) = event_type else {
        return Err(CloudflareEventStoreError::ColumnType {
            column: "event_type",
        });
    };
    let SqlValue::Blob(data) = data else {
        return Err(CloudflareEventStoreError::ColumnType { column: "data" });
    };
    let SqlValue::Blob(tags) = tags else {
        return Err(CloudflareEventStoreError::ColumnType { column: "tags" });
    };
    let SqlValue::Integer(recorded_at) = recorded_at else {
        return Err(CloudflareEventStoreError::ColumnType {
            column: "recorded_at",
        });
    };

    let mut event = Event::new(event_type.clone(), data.clone())?.with_tags(decode_tags(tags)?);
    match metadata {
        SqlValue::Null => {}
        SqlValue::Blob(metadata) => event = event.with_metadata(metadata.clone()),
        _ => {
            return Err(CloudflareEventStoreError::ColumnType { column: "metadata" });
        }
    }

    let SqlValue::Blob(origin_store) = origin_store else {
        return Err(CloudflareEventStoreError::UnstampedEvent { position });
    };
    let origin_store = <[u8; 16]>::try_from(origin_store.as_slice())
        .map(StoreId::from_bytes)
        .map_err(|_| CloudflareEventStoreError::ColumnType {
            column: "origin_store",
        })?;
    if matches!(origin_position, SqlValue::Null) {
        return Err(CloudflareEventStoreError::UnstampedEvent { position });
    }
    let origin_position = decode_position(origin_position, "origin_position")?;

    Ok(SequencedEvent::new(
        position,
        EventId::new(origin_store, origin_position),
        RecordedAt::from_millis(*recorded_at),
        event,
    ))
}

#[cfg(all(test, target_arch = "wasm32"))]
mod write_path_tests {
    use happenstance_core::{
        AppendCondition, AppendError, Event, EventId, EventStore, Query, QueryItem,
        SequencePosition, StoreId, StoreLimit, Tag, Tags,
    };
    use wasm_bindgen_test::wasm_bindgen_test;

    use super::{Ceilings, CloudflareEventStore, CloudflareEventStoreError};
    use crate::host::{arm_throw, arm_throws, durable_object};
    use crate::sql_storage::{SqlStorage, SqlValue};

    /// One fresh Durable Object, migrated, reached through the one constructor.
    fn open() -> (SqlStorage, CloudflareEventStore) {
        let sql = durable_object();
        let store = CloudflareEventStore::new(sql.clone());
        store.migrate().expect("the schema applies");
        (sql, store)
    }

    fn event(event_type: &str) -> Event {
        Event::new(event_type.to_owned(), &b"payload"[..]).expect("a valid event type")
    }

    fn sized_event(event_type: &str, bytes: usize) -> Event {
        Event::new(event_type.to_owned(), vec![0_u8; bytes]).expect("a valid event type")
    }

    fn tagged(event_type: &str, tags: &[&str]) -> Event {
        let tags: Tags = tags
            .iter()
            .map(|tag| Tag::new((*tag).to_owned()).expect("a valid tag"))
            .collect();
        event(event_type).with_tags(tags)
    }

    fn condition_on(event_type: &str) -> AppendCondition {
        AppendCondition::new(Query::from_item(
            QueryItem::of_types([event_type.to_owned()]).expect("a valid query item"),
        ))
    }

    /// Every position the store holds, in order, read through raw SQL rather
    /// than through `read` — which is `durable-object-read-path`'s.
    fn stored_positions(sql: &SqlStorage) -> Vec<i64> {
        let mut cursor = sql
            .exec("SELECT position FROM event ORDER BY position", &[])
            .expect("the select runs");
        let mut out = Vec::new();
        while let Some(row) = cursor.next_row() {
            let row = row.expect("the row decodes");
            match row.values() {
                [SqlValue::Integer(position)] => out.push(*position),
                other => panic!("unexpected position row: {other:?}"),
            }
        }
        out
    }

    /// Every position the store holds that carries **no identity stamp**.
    ///
    /// The refuse a failed batch leaves behind, read through raw SQL because no
    /// public surface of this adapter will admit it exists — which is exactly
    /// the property under test. It is here so that a case which *arranges*
    /// refuse can assert it actually got some: an arrangement that quietly
    /// stopped working would otherwise leave the assertion below it true and
    /// empty.
    fn unstamped_positions(sql: &SqlStorage) -> Vec<i64> {
        let mut cursor = sql
            .exec(
                "SELECT position FROM event WHERE origin_position IS NULL ORDER BY position",
                &[],
            )
            .expect("the select runs");
        let mut out = Vec::new();
        while let Some(row) = cursor.next_row() {
            let row = row.expect("the row decodes");
            match row.values() {
                [SqlValue::Integer(position)] => out.push(*position),
                other => panic!("unexpected position row: {other:?}"),
            }
        }
        out
    }

    /// Leaves one unstamped row in `event` and nothing else, then clears the way.
    ///
    /// The one arrangement that reaches this state, and it needs two mechanisms
    /// because no single one covers both statements: a real SQLite trigger
    /// refuses the tag insert, and the shim throws on the compensating `DELETE
    /// FROM event`, which a `BEFORE INSERT` trigger cannot express. Both are
    /// spent by the time this returns — the trigger is dropped and
    /// [`arm_throw`] arms exactly one throw — so what follows runs against a
    /// working store that happens to be holding refuse.
    ///
    /// Spelled once here and once in `read_path_tests`, which needs the same
    /// state to reach a different filter. The duplication is two modules, not
    /// two arrangements.
    async fn leave_unstamped_refuse_behind(sql: &SqlStorage, store: &CloudflareEventStore) {
        sql.exec(
            "CREATE TRIGGER refuse_tag_rows BEFORE INSERT ON event_tag \
             BEGIN SELECT RAISE(ABORT, 'no space left on device'); END",
            &[],
        )
        .expect("the refusal applies");
        arm_throw(
            sql,
            "DELETE FROM event WHERE position",
            "no space left on device",
        );

        let failure = store
            .append(&[tagged("Reserved", &["seat:1"])], None)
            .await
            .expect_err("the armed refusals stop the write");
        assert!(
            matches!(failure, AppendError::Store(_)),
            "a storage fault is a transport failure, not a conflict: {failure:?}"
        );

        sql.exec("DROP TRIGGER refuse_tag_rows", &[])
            .expect("the refusal lifts, so what follows runs against a working store");

        assert_eq!(
            unstamped_positions(sql).len(),
            1,
            "the arrangement must leave exactly one unstamped row behind, or every \
             assertion downstream of it is true and empty"
        );
    }

    /// Every `(tag, position)` row the store holds, in order.
    ///
    /// Read separately from [`stored_positions`] because a batch discarded
    /// half-way can leave either table populated without the other, and a
    /// compensation that cleaned up one of them would pass an assertion written
    /// only over the other.
    fn stored_tag_rows(sql: &SqlStorage) -> Vec<(String, i64)> {
        let mut cursor = sql
            .exec(
                "SELECT tag, position FROM event_tag ORDER BY position, tag",
                &[],
            )
            .expect("the select runs");
        let mut out = Vec::new();
        while let Some(row) = cursor.next_row() {
            let row = row.expect("the row decodes");
            match row.values() {
                [SqlValue::Text(tag), SqlValue::Integer(position)] => {
                    out.push((tag.clone(), *position));
                }
                other => panic!("unexpected tag row: {other:?}"),
            }
        }
        out
    }

    fn stored_types(sql: &SqlStorage) -> Vec<String> {
        let mut cursor = sql
            .exec("SELECT event_type FROM event ORDER BY position", &[])
            .expect("the select runs");
        let mut out = Vec::new();
        while let Some(row) = cursor.next_row() {
            let row = row.expect("the row decodes");
            match row.values() {
                [SqlValue::Text(event_type)] => out.push(event_type.clone()),
                other => panic!("unexpected type row: {other:?}"),
            }
        }
        out
    }

    /// AC-001. The capability a constrained-runtime developer came for: build the
    /// store over a Durable Object's storage, migrate, append, and get a real
    /// position back that `head` agrees with.
    #[wasm_bindgen_test]
    async fn append_then_head_round_trips() {
        let (_sql, store) = open();

        let last = store
            .append(&[event("SeatMapPublished")], None)
            .await
            .expect("the append lands");

        assert_eq!(
            store.head().await.expect("head reads"),
            Some(last),
            "head must agree with the position append returned"
        );
    }

    /// AC-002. `migrate` runs on every open, so the second call must be a no-op
    /// rather than an error or a second schema.
    #[wasm_bindgen_test]
    async fn migrate_is_idempotent() {
        let (sql, store) = open();
        let first = store.store_id().expect("the incarnation is readable");

        store.migrate().expect("a second migrate is a no-op");
        store.migrate().expect("and a third");

        assert_eq!(
            store.store_id().expect("the incarnation is still readable"),
            first,
            "re-running migrate must not re-mint the object's identity"
        );
        store
            .append(&[event("StillWorks")], None)
            .await
            .expect("and the schema still accepts writes");
        assert_eq!(stored_types(&sql), ["StillWorks"]);
    }

    /// AC-002. The two identity columns are real — writable and readable —
    /// rather than a comment. `contains_event_id` cannot distinguish a foreign
    /// identity from a local one without them.
    #[wasm_bindgen_test]
    async fn schema_carries_the_identity_columns() {
        let (sql, store) = open();
        let position = store
            .append(&[event("Stamped")], None)
            .await
            .expect("the append lands");
        let store_id = store.store_id().expect("the incarnation is readable");

        let mut cursor = sql
            .exec("SELECT origin_store, origin_position FROM event", &[])
            .expect("the select runs");
        let row = cursor
            .next_row()
            .expect("one row")
            .expect("the row decodes");

        match row.values() {
            [
                SqlValue::Blob(origin_store),
                SqlValue::Integer(origin_position),
            ] => {
                assert_eq!(
                    origin_store.as_slice(),
                    &store_id.to_bytes()[..],
                    "origin_store must be this object's own incarnation"
                );
                assert_eq!(
                    u64::try_from(*origin_position).ok(),
                    Some(position.get()),
                    "origin_position must be the position the row was given"
                );
            }
            other => panic!("the identity columns did not come back: {other:?}"),
        }
    }

    /// AC-003. A second handle onto the same object adopts the incarnation the
    /// first minted, rather than minting its own — which is what makes
    /// `contains_event_id` answer `true` about an event a sibling handle wrote
    /// seconds earlier.
    #[wasm_bindgen_test]
    async fn store_id_is_read_back_on_a_second_handle() {
        let sql = durable_object();
        let first = CloudflareEventStore::new(sql.clone());
        first.migrate().expect("the schema applies");

        let position = first
            .append(&[event("WrittenByTheFirstHandle")], None)
            .await
            .expect("the append lands");
        let id = EventId::new(
            first.store_id().expect("the incarnation is readable"),
            position,
        );

        let second = CloudflareEventStore::new(sql.clone());
        second.migrate().expect("a second open is a no-op");

        assert!(
            second
                .contains_event_id(id)
                .await
                .expect("the membership probe runs"),
            "a second handle must recognise the first handle's event"
        );
    }

    /// AC-003, the other half: the incarnation is a fact of the object, not of
    /// the handle. A store that re-minted per handle would answer the test above
    /// correctly only by accident.
    #[wasm_bindgen_test]
    async fn store_id_is_not_reminted_per_handle() {
        let sql = durable_object();
        let first = CloudflareEventStore::new(sql.clone());
        first.migrate().expect("the schema applies");
        let second = CloudflareEventStore::new(sql.clone());
        second.migrate().expect("a second open is a no-op");
        let third = CloudflareEventStore::new(sql.clone());

        let minted = first.store_id().expect("the incarnation is readable");
        assert_eq!(second.store_id().expect("readable"), minted);
        assert_eq!(
            third.store_id().expect("readable without migrating"),
            minted,
            "a handle that never migrated must still read the object's identity"
        );

        let other_object = CloudflareEventStore::new(durable_object());
        other_object.migrate().expect("the schema applies");
        assert_ne!(
            other_object.store_id().expect("readable"),
            minted,
            "and two different objects must not share an incarnation"
        );
    }

    /// AC-004. An empty batch is refused **before** the condition is read from,
    /// so an application author's retry loop terminates instead of retrying a
    /// batch that will still be empty next time.
    #[wasm_bindgen_test]
    async fn an_empty_batch_is_refused_before_the_condition() {
        let (_sql, store) = open();
        store
            .append(&[event("Existing")], None)
            .await
            .expect("the anchor lands");

        // The condition matches, so a store that evaluated it first would answer
        // `ConditionViolated` and send the caller round the loop again.
        let refused = store.append(&[], Some(&condition_on("Existing"))).await;

        assert!(
            matches!(refused, Err(AppendError::NoEvents)),
            "an empty batch is a caller bug and must be reported as one: {refused:?}"
        );
    }

    /// AC-005. The classifier routes a real constraint violation into the
    /// caller-visible conflict channel rather than into a transport fault.
    ///
    /// Reached through `append` rather than by calling the classifier: the
    /// object already holds a row whose identity the next append's own stamping
    /// statement would duplicate, so `UNIQUE (origin_store, origin_position)`
    /// throws SQLite's own `UNIQUE constraint failed:` text out of
    /// `worker::SqlStorage::exec`. That is the shape a replication ingest
    /// produces, and it is a conflict rather than a fault.
    #[wasm_bindgen_test]
    async fn a_unique_constraint_message_classifies_as_condition_violated() {
        let (sql, store) = open();
        let store_id = store.store_id().expect("the incarnation is readable");

        // Occupy the identity the *next* append will stamp itself with.
        sql.exec(
            "INSERT INTO event \
             (position, event_type, data, tags, recorded_at, origin_store, origin_position) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            &[
                SqlValue::Integer(500),
                SqlValue::Text("Squatter".to_owned()),
                SqlValue::Blob(Vec::new()),
                SqlValue::Blob(vec![0x1f]),
                SqlValue::Integer(0),
                SqlValue::Blob(store_id.to_bytes().to_vec()),
                SqlValue::Integer(501),
            ],
        )
        .expect("the squatting row lands");

        let refused = store.append(&[event("Colliding")], None).await;

        assert!(
            matches!(refused, Err(AppendError::ConditionViolated(_))),
            "a constraint violation must reach the caller as a conflict, not as \
             AppendError::Store: {refused:?}"
        );
    }

    /// AC-005. A rejected condition leaves the object byte-for-byte as it was:
    /// the probe runs before any row is written, and nothing is awaited in
    /// between.
    #[wasm_bindgen_test]
    async fn a_rejected_condition_writes_nothing() {
        let (sql, store) = open();
        store
            .append(&[event("Existing")], None)
            .await
            .expect("the anchor lands");

        let refused = store
            .append(
                &[event("X"), event("Y"), event("Z")],
                Some(&condition_on("Existing")),
            )
            .await;

        assert!(
            matches!(refused, Err(AppendError::ConditionViolated(_))),
            "the condition already matches: {refused:?}"
        );
        assert_eq!(
            stored_types(&sql),
            ["Existing"],
            "a rejected batch must leave NO partial writes behind"
        );
    }

    /// AC-005. The absence is structural, and this is what makes it stay that
    /// way: an exhaustive match over the adapter's error. Adding a
    /// `ConditionViolated` variant — which looks like the fix and is the defect —
    /// stops this compiling.
    #[wasm_bindgen_test]
    fn the_error_type_has_no_condition_violated_variant() {
        fn exhaustive(error: &CloudflareEventStoreError) -> &'static str {
            match error {
                CloudflareEventStoreError::Sql(_) => "sql",
                CloudflareEventStoreError::RowShape { .. } => "row shape",
                CloudflareEventStoreError::ColumnType { .. } => "column type",
                CloudflareEventStoreError::StoredEventType(_) => "stored event type",
                CloudflareEventStoreError::StoredTag(_) => "stored tag",
                CloudflareEventStoreError::CorruptTags => "corrupt tags",
                CloudflareEventStoreError::UnstampedEvent { .. } => "unstamped event",
                CloudflareEventStoreError::StoredPosition { .. } => "stored position",
                CloudflareEventStoreError::PartialBatch { .. } => "partial batch",
                // Ingest's two refusals (#108), behind `sync` like the port.
                #[cfg(feature = "sync")]
                CloudflareEventStoreError::OriginPositionOutOfRange { .. } => "origin position",
                #[cfg(feature = "sync")]
                CloudflareEventStoreError::RecordedAtOutOfRange { .. } => "recorded at",
                // The write-group read's two (#420), behind `sync` likewise.
                #[cfg(feature = "sync")]
                CloudflareEventStoreError::StoredGuard { .. } => "stored guard",
                #[cfg(feature = "sync")]
                CloudflareEventStoreError::GroupOrder(_) => "group order",
            }
        }

        assert_eq!(
            exhaustive(&CloudflareEventStoreError::StoredPosition { raw: 0 }),
            "stored position"
        );
    }

    /// AC-006. A capacity refusal names the limit it crossed and the count that
    /// crossed it, and travels in `ExceedsStoreLimit` rather than `Store`.
    #[wasm_bindgen_test]
    async fn a_capacity_refusal_names_a_store_limit() {
        let sql = durable_object();
        let store = CloudflareEventStore::new(sql).with_ceilings(Ceilings {
            event_data_len: 8,
            tags_per_event: 2,
            events_per_batch: 3,
            ..Ceilings::UNBOUNDED
        });
        store.migrate().expect("the schema applies");

        let too_big = store.append(&[sized_event("Big", 9)], None).await;
        assert!(
            matches!(
                too_big,
                Err(AppendError::ExceedsStoreLimit {
                    limit: StoreLimit::EventDataLen,
                    len: 9
                })
            ),
            "an oversized payload names EventDataLen and its byte count: {too_big:?}"
        );

        let too_many_tags = store
            .append(&[tagged("Tagged", &["a:1", "b:2", "c:3"])], None)
            .await;
        assert!(
            matches!(
                too_many_tags,
                Err(AppendError::ExceedsStoreLimit {
                    limit: StoreLimit::TagsPerEvent,
                    len: 3
                })
            ),
            "too many tags names TagsPerEvent and its tag count: {too_many_tags:?}"
        );

        let too_long = store
            .append(&[event("A"), event("B"), event("C"), event("D")], None)
            .await;
        assert!(
            matches!(
                too_long,
                Err(AppendError::ExceedsStoreLimit {
                    limit: StoreLimit::EventsPerBatch,
                    len: 4
                })
            ),
            "an over-long batch names EventsPerBatch and its event count: {too_long:?}"
        );
    }

    /// AC-006, the other direction. A ceiling promises that exactly that many
    /// are accepted and one more refused, so a store that can only fail is not
    /// a store that passes.
    #[wasm_bindgen_test]
    async fn exactly_at_the_ceiling_is_accepted() {
        let sql = durable_object();
        let store = CloudflareEventStore::new(sql.clone()).with_ceilings(Ceilings {
            event_data_len: 8,
            tags_per_event: 2,
            events_per_batch: 3,
            ..Ceilings::UNBOUNDED
        });
        store.migrate().expect("the schema applies");

        store
            .append(
                &[
                    sized_event("Exact", 8),
                    tagged("AlsoExact", &["a:1", "b:2"]),
                    event("Third"),
                ],
                None,
            )
            .await
            .expect("a batch at every ceiling is accepted");

        assert_eq!(stored_positions(&sql).len(), 3);
    }

    /// CF-40's metadata ceiling (ADR-0043), at both ends: exactly the ceiling
    /// is accepted, one more is refused as `MetadataLen` and not as
    /// `EventDataLen`, and the refused event leaves no row.
    #[wasm_bindgen_test]
    async fn a_metadata_refusal_names_metadata_len() {
        let sql = durable_object();
        let store = CloudflareEventStore::new(sql.clone()).with_ceilings(Ceilings {
            metadata_len: 8,
            ..Ceilings::UNBOUNDED
        });
        store.migrate().expect("the schema applies");

        store
            .append(&[event("Exact").with_metadata(vec![1_u8; 8])], None)
            .await
            .expect("metadata at the ceiling is accepted");

        let refused = store
            .append(&[event("TooMuch").with_metadata(vec![1_u8; 9])], None)
            .await;
        assert!(
            matches!(
                refused,
                Err(AppendError::ExceedsStoreLimit {
                    limit: StoreLimit::MetadataLen,
                    len: 9
                })
            ),
            "oversized metadata names MetadataLen and its byte count: {refused:?}"
        );
        assert_eq!(
            stored_types(&sql),
            ["Exact"],
            "and the refused event left no row"
        );
    }

    /// CF-40's tags-per-batch ceiling (VT-36, ADR-0100): a call whose tags sum
    /// past the ceiling is refused as `TagsPerBatch`, with its total, before
    /// any SQL runs, though no event is over its own ceiling; and a call at the
    /// total lands.
    #[wasm_bindgen_test]
    async fn a_batch_over_the_tags_per_batch_ceiling_is_refused_before_any_sql() {
        let sql = durable_object();
        let store = CloudflareEventStore::new(sql.clone()).with_ceilings(Ceilings {
            tags_per_batch: 3,
            ..Ceilings::UNBOUNDED
        });
        store.migrate().expect("the schema applies");

        let refused = store
            .append(
                &[
                    tagged("Over", &["a:1", "b:2"]),
                    tagged("Over", &["c:3", "d:4"]),
                ],
                None,
            )
            .await;
        assert!(
            matches!(
                refused,
                Err(AppendError::ExceedsStoreLimit {
                    limit: StoreLimit::TagsPerBatch,
                    len: 4
                })
            ),
            "four tags over two events names TagsPerBatch and the total: {refused:?}"
        );
        assert!(
            stored_positions(&sql).is_empty(),
            "and neither event of the refused call landed"
        );

        store
            .append(
                &[tagged("At", &["a:1", "b:2"]), tagged("At", &["c:3"])],
                None,
            )
            .await
            .expect("three tags over two events is at the ceiling, and lands");
        assert_eq!(stored_types(&sql), ["At", "At"]);
    }

    /// AC-007. `append` returns the position of the **last** event in slice
    /// order, and the batch's positions follow slice order. Compared against the
    /// positions the store actually assigned, never against literals — the
    /// specification permits gaps.
    #[wasm_bindgen_test]
    async fn append_returns_the_last_written_position() {
        let (sql, store) = open();

        let returned = store
            .append(&[event("First"), event("Second"), event("Third")], None)
            .await
            .expect("the batch lands");

        let assigned = stored_positions(&sql);
        assert_eq!(assigned.len(), 3, "every event of the batch is visible");
        assert_eq!(
            assigned.last().and_then(|last| u64::try_from(*last).ok()),
            Some(returned.get()),
            "append returns the position of the last event, not the store's head"
        );
        assert_eq!(
            stored_types(&sql),
            ["First", "Second", "Third"],
            "and positions follow slice order"
        );
    }

    /// AC-007. A batch refused part way through its own validation leaves
    /// nothing behind — the ceilings are checked before any statement runs, so
    /// a store that validated as it wrote is rejected here.
    #[wasm_bindgen_test]
    async fn a_failed_batch_leaves_no_partial_rows() {
        let sql = durable_object();
        let store = CloudflareEventStore::new(sql.clone()).with_ceilings(Ceilings {
            event_data_len: 8,
            ..Ceilings::UNBOUNDED
        });
        store.migrate().expect("the schema applies");

        let refused = store
            .append(
                &[
                    sized_event("One", 4),
                    sized_event("Two", 4),
                    sized_event("ThreeIsTooBig", 9),
                    sized_event("Four", 4),
                ],
                None,
            )
            .await;

        assert!(
            matches!(refused, Err(AppendError::ExceedsStoreLimit { .. })),
            "the third event crosses the ceiling: {refused:?}"
        );
        assert!(
            stored_positions(&sql).is_empty(),
            "and none of the first two may have landed"
        );
    }

    /// AC-007, the half `a_failed_batch_leaves_no_partial_rows` cannot reach.
    ///
    /// That test refuses on the pre-flight ceiling check, where **zero**
    /// statements have run — so it observes a batch that never started, not a
    /// batch that started and stopped. This one arms a throw on the *tag* insert,
    /// which is issued after every `event` row already exists, and is therefore
    /// the only test in this module that can observe all-or-none at all.
    ///
    /// The named wrong implementation it rejects is the one this adapter was:
    /// issue N inserts, convert the throw into `Err(…)`, return normally. A
    /// Durable Object commits its turn's writes when the handler returns
    /// normally, so the rows written before the throw survive — an append that
    /// failed and half-landed, which is the one outcome a DCB command loop
    /// cannot recover from, because its retry re-reads a log containing events
    /// its own failed append put there.
    #[wasm_bindgen_test]
    async fn a_batch_that_throws_after_its_first_row_leaves_nothing_behind() {
        let (sql, store) = open();
        arm_throw(&sql, "INSERT INTO event_tag", "no space left on device");

        let failure = store
            .append(
                &[tagged("First", &["a:1"]), tagged("Second", &["b:2"])],
                None,
            )
            .await
            .expect_err("the armed throw refuses the write");

        assert!(
            matches!(failure, AppendError::Store(_)),
            "a storage fault is a transport failure, not a conflict: {failure:?}"
        );
        assert!(
            stored_positions(&sql).is_empty(),
            "and the `event` rows written before the throw must not survive it"
        );
        assert!(
            stored_tag_rows(&sql).is_empty(),
            "nor may the tag rows of the events that did insert"
        );
    }

    /// AC-007, for a batch whose rows take several statements (#563).
    ///
    /// The database itself refuses the last row, so the statements before it,
    /// the first row's and one of 24, have landed. The wrong implementation is
    /// a discard that sweeps only from the statement that failed.
    #[wasm_bindgen_test]
    async fn a_batch_that_throws_in_a_later_statement_leaves_nothing_behind() {
        let (sql, store) = open();
        let _ = sql
            .exec(
                "CREATE TRIGGER refuse BEFORE INSERT ON event WHEN NEW.event_type = 'Refused' \
                 BEGIN SELECT RAISE(ABORT, 'refused'); END",
                &[],
            )
            .expect("the trigger is created");
        let landed = store
            .append(&[tagged("Before", &["a:1"])], None)
            .await
            .expect("an append without the refused type lands");
        let mut batch = vec![tagged("Taken", &["a:1"]); 26];
        batch.push(tagged("Refused", &["a:1"]));

        let failure = store
            .append(&batch, None)
            .await
            .expect_err("the trigger refuses the last row");
        assert!(matches!(failure, AppendError::Store(_)), "{failure:?}");
        assert_eq!(stored_positions(&sql).len(), 1, "only the first append");
        assert_eq!(stored_tag_rows(&sql).len(), 1, "and only its tag");

        let next = store
            .append(&[tagged("After", &["a:1"])], None)
            .await
            .expect("the store still takes an append");
        assert!(
            next.get() > landed.get() + 25,
            "{next:?} reuses a number the discarded rows held, after {landed:?}"
        );
    }

    /// AC-007. The same property at the last statement of the batch — the
    /// `UPDATE … SET origin_store` that stamps identity, which runs after every
    /// `event` **and** every `event_tag` row exists.
    ///
    /// Separate from the test above rather than a second `arm_throw` inside it,
    /// because the two failure points compensate through different amounts of
    /// written state and a single test would only ever prove the first.
    #[wasm_bindgen_test]
    async fn a_batch_that_throws_while_stamping_identity_leaves_nothing_behind() {
        let (sql, store) = open();
        arm_throw(
            &sql,
            "UPDATE event SET origin_store",
            "no space left on device",
        );

        let failure = store
            .append(&[tagged("First", &["a:1"]), event("Second")], None)
            .await
            .expect_err("the armed throw refuses the write");

        assert!(
            matches!(failure, AppendError::Store(_)),
            "a storage fault is a transport failure, not a conflict: {failure:?}"
        );
        assert!(
            stored_positions(&sql).is_empty(),
            "every row of an unstamped batch is discarded"
        );
        assert!(
            stored_tag_rows(&sql).is_empty(),
            "tag rows included, or the object keeps rows pointing at nothing"
        );
    }

    /// AC-007. The store a discarded batch leaves behind is still a usable
    /// store: the next append lands, and it lands *above* the discarded
    /// positions rather than reusing them.
    ///
    /// The second half is why `AUTOINCREMENT` is in the schema. A position this
    /// object once handed out — even to a batch that was then discarded — must
    /// never be handed out again, because `EventId` is `(store, position)` and a
    /// reused position is two different events with one identity.
    #[wasm_bindgen_test]
    async fn a_discarded_batch_does_not_wedge_or_rewind_the_store() {
        let (sql, store) = open();
        arm_throw(&sql, "INSERT INTO event_tag", "no space left on device");

        let discarded = store
            .append(&[tagged("First", &["a:1"])], None)
            .await
            .expect_err("the armed throw refuses the first write");
        assert!(matches!(discarded, AppendError::Store(_)), "{discarded:?}");

        let landed = store
            .append(&[event("Second")], None)
            .await
            .expect("the arming disarmed as it fired, so the next batch lands");

        assert_eq!(
            stored_positions(&sql),
            vec![i64::try_from(landed.get()).expect("a position fits an i64")],
            "the surviving log is exactly the batch that succeeded"
        );
        assert!(
            landed.get() > 1,
            "and the discarded batch's position was not reused: {landed:?}"
        );
    }

    /// AC-007. When the compensation *itself* fails, the caller is told — with
    /// both failures and the position the surviving rows start at.
    ///
    /// The reachable shape, not a defensive one: the failure that stops a batch
    /// is most often the object running out of room, and an object with no room
    /// fails the `DELETE` that would undo the `INSERT` just as readily. Arming
    /// two throws on `event_tag` fires the first on the batch's tag insert and
    /// the second on the discard that answers it.
    ///
    /// Without this test [`CloudflareEventStoreError::PartialBatch`] would be a
    /// variant no execution reaches — a claim about a state, rather than the
    /// report of one.
    ///
    /// It asserts what the object is still *carrying*, which is a different
    /// question from what it *holds*: the surviving row is refuse and not an
    /// event, and `a_batch_whose_index_cleanup_fails_leaves_the_store_holding_none_of_it`
    /// is the one that asks ES-18 over the same fault, through the port.
    #[wasm_bindgen_test]
    async fn a_batch_whose_discard_also_fails_reports_both_failures() {
        let (sql, store) = open();
        arm_throws(&sql, "event_tag", "no space left on device", 2);

        let failure = store
            .append(&[tagged("First", &["a:1"])], None)
            .await
            .expect_err("the armed throw refuses the write");

        let AppendError::Store(CloudflareEventStoreError::PartialBatch {
            from,
            cause,
            while_discarding,
        }) = &failure
        else {
            panic!("a batch whose discard failed reports PartialBatch: {failure:?}");
        };

        assert_eq!(
            stored_positions(&sql),
            vec![i64::try_from(from.get()).expect("a position fits an i64")],
            "`from` names where the rows the object still holds begin"
        );
        assert!(
            cause.to_string().contains("no space left on device"),
            "the original failure is not discarded: {cause}"
        );
        assert!(
            while_discarding
                .to_string()
                .contains("no space left on device"),
            "and neither is the reason the cleanup could not run: {while_discarding}"
        );
    }

    /// **ES-18 `[FROZEN]`**, asked through the port rather than through the shim:
    /// *"Either every event in the batch lands or none does."* A batch whose
    /// compensating `DELETE FROM event_tag` also fails must still leave the
    /// store holding none of it.
    ///
    /// The named wrong implementation is the one this adapter was: give up on
    /// the statement that removes the **events** because the statement that
    /// removes the *index over* them threw, and report the leftover to the
    /// caller as a state they must reconcile by hand. `event_tag` is derived
    /// data; `event` is what makes a batch landed, and abandoning the second
    /// because the first failed is a partial batch produced by the ordering of
    /// two `DELETE`s and by nothing else.
    ///
    /// `head` and not `stored_positions`: ES-18 is a clause about what a store
    /// *holds*, and a caller reads that through the port. A raw `SELECT` sees
    /// rows this adapter may legitimately still be carrying as refuse.
    #[wasm_bindgen_test]
    async fn a_batch_whose_index_cleanup_fails_leaves_the_store_holding_none_of_it() {
        let (sql, store) = open();
        let before = store.head().await.expect("head reads on an empty store");
        arm_throws(&sql, "event_tag", "no space left on device", 2);

        let failure = store
            .append(&[tagged("First", &["a:1"])], None)
            .await
            .expect_err("the armed throw refuses the write");
        assert!(
            matches!(failure, AppendError::Store(_)),
            "a storage fault is a transport failure, not a conflict: {failure:?}"
        );

        assert_eq!(
            store.head().await.expect("head reads"),
            before,
            "a rejected append leaves the head where it found it, so a retry \
             re-reads the log it decided against"
        );
    }

    /// **ES-18 `[FROZEN]`**, at the one failure the ordering above cannot rescue:
    /// the `DELETE` over `event` itself throws, so the rows the batch wrote are
    /// still physically there when `append` returns.
    ///
    /// The clause is still met, and the reason is the write path's shape rather
    /// than the compensation's success. A batch becomes events only at the
    /// single `UPDATE … SET origin_store` that stamps identity over the whole
    /// range — one statement, which SQLite backs out whole — so a batch that
    /// failed before it is a batch of rows carrying no identity, and a row
    /// carrying no identity is not an event. The compensating discard is refuse
    /// collection, not the mechanism.
    ///
    /// The named wrong implementation is the adapter that makes the discard
    /// load-bearing: it reports `PartialBatch` here and leaves the leftovers
    /// readable, so `head` advances over a batch the caller was told was
    /// refused.
    ///
    /// The fault is arranged in two halves because it needs two different
    /// mechanisms: a real SQLite trigger refuses the tag insert, and the shim
    /// throws on the discard's `DELETE FROM event` — which the trigger cannot
    /// express, because a `DELETE` does not fire a `BEFORE INSERT`.
    #[wasm_bindgen_test]
    async fn a_batch_whose_row_removal_fails_leaves_the_store_holding_none_of_it() {
        let (sql, store) = open();
        let before = store.head().await.expect("head reads on an empty store");
        sql.exec(
            "CREATE TRIGGER refuse_tag_rows BEFORE INSERT ON event_tag \
             BEGIN SELECT RAISE(ABORT, 'no space left on device'); END",
            &[],
        )
        .expect("the refusal applies");
        arm_throw(
            &sql,
            "DELETE FROM event WHERE position",
            "no space left on device",
        );

        let failure = store
            .append(&[tagged("First", &["a:1"])], None)
            .await
            .expect_err("the armed refusals stop the write");
        assert!(
            matches!(failure, AppendError::Store(_)),
            "a storage fault is a transport failure, not a conflict: {failure:?}"
        );

        assert_eq!(
            store.head().await.expect("head reads"),
            before,
            "rows the failed batch could not remove are unstamped, and an \
             unstamped row is not an event"
        );
    }

    /// **ES-18 `[FROZEN]`** at the second of the stamp's three sites — the one
    /// `head` cannot reach.
    ///
    /// The two cases above assert through `head`, which is [`max_position`],
    /// which applies [`STAMPED`] once. [`CloudflareEventStore::evaluate`]
    /// applies it a second time, and nothing reached that filter: with it
    /// deleted the whole `wasm32` unit target passed, 86 of 86, and so did the
    /// conformance suite's 93 rules. A leg of a `[FROZEN]` clause that no test
    /// rejects is this repository's own named failure mode, and the fix it
    /// belongs to is the place it is least expected.
    ///
    /// `evaluate` answers *what is the highest event matching this guard*,
    /// inside the append turn, with the caller's decision already taken. The
    /// story is the ordinary one: a caller's append is refused by a storage
    /// fault and they retry the same decision. The retry has to be judged
    /// against the events the store holds, not against the rows the failure left
    /// behind.
    ///
    /// **The named wrong implementation**: a store that refuses a caller's retry
    /// because its own failed write is in the way. They are told they lost a
    /// race — `ConditionViolated { conflicting_position: Some(…) }` at a
    /// position holding nothing — and retrying never clears it, because refuse
    /// does not go away. Measured, with `evaluate`'s filter removed and every
    /// other line of this file unchanged, this case reports exactly that.
    #[wasm_bindgen_test]
    async fn an_append_guard_does_not_count_a_row_a_failed_batch_left_behind() {
        let (sql, store) = open();
        leave_unstamped_refuse_behind(&sql, &store).await;

        // The retry, guarded the way a DCB command loop guards it: the same
        // query the decision was taken over, and no `after` — so any match at
        // all is a conflict.
        let landed = store
            .append(
                &[tagged("Reserved", &["seat:1"])],
                Some(&condition_on("Reserved")),
            )
            .await
            .expect("the retry is judged against events, and the store holds none");

        assert_eq!(
            store.head().await.expect("head reads"),
            Some(landed),
            "the retry is the only event the store holds"
        );
        assert_eq!(
            stored_positions(&sql).len(),
            2,
            "and the refuse is still physically there — the point is that nothing \
             counts it, not that something swept it"
        );
    }

    /// AC-008. An empty store has no head.
    #[wasm_bindgen_test]
    async fn head_of_an_empty_store_is_none() {
        let (_sql, store) = open();
        assert_eq!(store.head().await.expect("head reads"), None);
    }

    /// AC-008. `head` is the highest position this store assigned, decoded
    /// through the one shared decoder and compared against what `append`
    /// returned rather than against a number.
    #[wasm_bindgen_test]
    async fn head_is_the_highest_position_this_store_assigned() {
        let (_sql, store) = open();

        let first = store
            .append(&[event("First")], None)
            .await
            .expect("the first append lands");
        assert_eq!(store.head().await.expect("head reads"), Some(first));

        let second = store
            .append(&[event("Second"), event("Third")], None)
            .await
            .expect("the second append lands");
        assert_eq!(
            store.head().await.expect("head reads"),
            Some(second),
            "head advances to the last position of the newest batch"
        );
        assert!(second > first, "and positions are monotonic");
    }

    /// AC-009. A foreign `StoreId` at a position this store *did* assign must
    /// read `false`. `WHERE position = ?` is the named wrong implementation and
    /// it answers this `true`.
    #[wasm_bindgen_test]
    async fn a_foreign_origin_is_not_a_member() {
        let (_sql, store) = open();
        let position = store
            .append(&[event("Local")], None)
            .await
            .expect("the append lands");
        let local = store.store_id().expect("the incarnation is readable");

        let mut flipped = local.to_bytes();
        for byte in &mut flipped {
            *byte = !*byte;
        }
        let foreign = EventId::new(StoreId::from_bytes(flipped), position);

        assert!(
            !store
                .contains_event_id(foreign)
                .await
                .expect("the membership probe runs"),
            "a foreign origin at a position this store assigned is not a member"
        );
    }

    /// AC-009, the positive half — without it the rule above passes against a
    /// store that answers `false` to everything.
    #[wasm_bindgen_test]
    async fn a_local_identity_is_a_member() {
        let (_sql, store) = open();
        let position = store
            .append(&[event("Local")], None)
            .await
            .expect("the append lands");
        let local = EventId::new(store.store_id().expect("readable"), position);

        assert!(
            store
                .contains_event_id(local)
                .await
                .expect("the membership probe runs"),
            "the store must recognise an identity it minted"
        );

        let never_assigned = EventId::new(
            store.store_id().expect("readable"),
            position.next().expect("a next position exists"),
        );
        assert!(
            !store
                .contains_event_id(never_assigned)
                .await
                .expect("the membership probe runs"),
            "and must not recognise one it never assigned"
        );
    }

    /// AC-010. A stored position above `Number.MAX_SAFE_INTEGER` is reported,
    /// never narrowed. Seeded through `exec` — a store-side fact this adapter is
    /// allowed to arrange — and asserted on the **variant**, never on a number.
    #[wasm_bindgen_test]
    async fn a_position_above_two_pow_53_is_reported_not_narrowed() {
        let (sql, store) = open();
        // Written as a literal rather than a binding: binding it would already
        // have widened it through a JS number on the way *in*, and the fact
        // under test is what happens on the way out. The identity columns are
        // seeded too, and they are not decoration: `origin_position IS NOT NULL`
        // is what separates an event from refuse a failed batch left behind, so
        // an unstamped row is invisible to `head` and this would assert nothing.
        sql.exec(
            "INSERT INTO event \
             (position, event_type, data, tags, recorded_at, origin_store, origin_position) \
             VALUES (9007199254740993, 'Unreachable', x'00', x'1f', 0, \
                     x'000102030405060708090a0b0c0d0e0f', 1)",
            &[],
        )
        .expect("the seeded row lands");

        let head = store.head().await;
        assert!(
            matches!(head, Err(CloudflareEventStoreError::StoredPosition { .. })),
            "a position this runtime cannot round-trip must be reported: {head:?}"
        );
    }

    /// AC-010. The other end of the same decoder: below one is not a
    /// `SequencePosition` at all.
    #[wasm_bindgen_test]
    async fn a_position_below_one_is_reported() {
        let (sql, store) = open();
        // Stamped, like its two siblings above and below: an unstamped row is
        // refuse rather than an event and `head` does not look at it.
        sql.exec(
            "INSERT INTO event \
             (position, event_type, data, tags, recorded_at, origin_store, origin_position) \
             VALUES (0, 'Unreachable', x'00', x'1f', 0, \
                     x'000102030405060708090a0b0c0d0e0f', 1)",
            &[],
        )
        .expect("the seeded row lands");

        let head = store.head().await;
        assert!(
            matches!(head, Err(CloudflareEventStoreError::StoredPosition { .. })),
            "a position below one must be reported rather than coerced: {head:?}"
        );
    }

    /// AC-010. The half of "below one" that the **match guard alone** is
    /// holding: a negative stored position is reported, never reported at its
    /// positive twin.
    ///
    /// `a_position_below_one_is_reported` seeds `0`, and `0` is the one value
    /// below one that `SequencePosition::new` refuses on its own — so that case
    /// stays green against a decoder carrying no range guard at all. A negative
    /// does not. `i64::unsigned_abs` maps `-3` onto `3`, so a decoder that
    /// reaches for it behind a weakened guard hands back a position the store
    /// never assigned rather than an error: a second event at an occupied
    /// [`SequencePosition`] (VT-11) and, through `origin_position`, a second
    /// event wearing an occupied `EventId` (VT-8), both `[FROZEN]`.
    ///
    /// That is the named wrong implementation, and it is not hypothetical:
    /// `*raw != 0` reads as an equivalent spelling of *"reject the value that
    /// is not a position"*, and `happenstance-sqlite` reaches `unsigned_abs`
    /// with no guard in front of it at all. Nothing here rests on the guard
    /// being the only thing that is right.
    #[wasm_bindgen_test]
    async fn a_negative_position_is_reported_not_absolutised() {
        let (sql, store) = open();
        // Stamped, for the reason its sibling above gives.
        sql.exec(
            "INSERT INTO event \
             (position, event_type, data, tags, recorded_at, origin_store, origin_position) \
             VALUES (-3, 'Unreachable', x'00', x'1f', 0, \
                     x'000102030405060708090a0b0c0d0e0f', 1)",
            &[],
        )
        .expect("the seeded row lands");

        let head = store.head().await;
        assert!(
            matches!(head, Err(CloudflareEventStoreError::StoredPosition { .. })),
            "a negative position must be reported, never handed back as its twin: {head:?}"
        );
    }

    /// A guard on the shared decoder itself: a position at the ceiling is
    /// accepted, so the three rejections above are not a decoder that refuses
    /// everything.
    #[wasm_bindgen_test]
    fn the_ceiling_itself_is_a_usable_position() {
        let at_ceiling =
            super::decode_position(&SqlValue::Integer(super::MAX_SAFE_POSITION), "position");
        assert_eq!(
            at_ceiling.ok().map(SequencePosition::get),
            u64::try_from(super::MAX_SAFE_POSITION).ok()
        );
    }
}

// Test modules that live in their own files, under `event_store/tests/`,
// because this file is already the crate's largest and a third inline module
// would only make it larger (ARC-06).
#[cfg(all(test, target_arch = "wasm32"))]
mod tests {
    mod paging;
    mod remint;
}

/// ADR-0011's ceiling-and-page, observed the way a caller observes it.
///
/// Every test here reaches the store through the one construction root
/// `CloudflareEventStore::new(sql)` and reads through `EventStore::read`, and
/// every assertion about position compares against positions the store actually
/// assigned — never a literal, because the specification permits gaps and a
/// conformant adapter may leave them.
#[cfg(all(test, target_arch = "wasm32"))]
mod read_path_tests {
    use core::future::poll_fn;
    use core::pin::{Pin, pin};
    use core::task::{Context, Poll};
    use std::collections::VecDeque;

    use futures_core::Stream;
    use happenstance_core::{
        Event, EventId, EventStore, Query, QueryItem, ReadOptions, RecordedAt, SequencePosition,
        SequencedEvent, StoreId, Tag, Tags,
    };
    use wasm_bindgen_test::wasm_bindgen_test;
    use worker::wasm_bindgen::JsValue;

    use super::{CloudflareEventStore, CloudflareEventStoreError, PAGE_SIZE};
    use crate::host::{arm_throw, durable_object, statements};
    use crate::js::JsHandle;
    use crate::sql_storage::{SqlCursor, SqlRow, SqlStorage, SqlValue};

    /// One fresh Durable Object, migrated, reached through the one constructor —
    /// the same shape the write path's tests use, because a read reachable only
    /// through a second construction path would be unmounted.
    fn open() -> (SqlStorage, CloudflareEventStore) {
        let sql = durable_object();
        let store = CloudflareEventStore::new(sql.clone());
        store.migrate().expect("the schema applies");
        (sql, store)
    }

    /// The same object, paging a handful of rows at a time so that paging
    /// *happens* over a test-sized log. The mechanism is identical at any page
    /// size, which is what `read_pages_at_the_shipped_page_size` checks by not
    /// using this seam.
    fn open_paged(page_size: usize) -> (SqlStorage, CloudflareEventStore) {
        let sql = durable_object();
        let store = CloudflareEventStore::new(sql.clone()).with_page_size(page_size);
        store.migrate().expect("the schema applies");
        (sql, store)
    }

    fn event(event_type: &str) -> Event {
        Event::new(event_type.to_owned(), &b"payload"[..]).expect("a valid event type")
    }

    fn tagged(event_type: &str, tags: &[&str]) -> Event {
        event(event_type).with_tags(tag_set(tags))
    }

    fn tag_set(tags: &[&str]) -> Tags {
        tags.iter()
            .map(|tag| Tag::new((*tag).to_owned()).expect("a valid tag"))
            .collect()
    }

    fn of_types(types: &[&str]) -> QueryItem {
        QueryItem::of_types(types.iter().map(|value| (*value).to_owned()))
            .expect("a valid query item")
    }

    /// Advances a pinned stream by one item.
    ///
    /// Hand-rolled because this crate carries no `futures-util`, and useful for
    /// that reason: `read` returns `impl Stream` at the top level, so a caller
    /// reaches the next item through `poll_next` and nothing else. It is also
    /// the shape the interleaving tests need — they suspend *between* polls,
    /// which is exactly where a held cursor would have to span.
    async fn step<S: Stream + ?Sized>(stream: &mut Pin<&mut S>) -> Option<S::Item> {
        poll_fn(|cx| stream.as_mut().poll_next(cx)).await
    }

    /// Drains a stream to exhaustion.
    async fn drain<S: Stream>(stream: S) -> Vec<S::Item> {
        let mut stream = pin!(stream);
        let mut out = Vec::new();
        while let Some(item) = step(&mut stream).await {
            out.push(item);
        }
        out
    }

    /// The positions a read yields, in the order it yielded them.
    async fn read_positions(
        store: &CloudflareEventStore,
        query: &Query,
        options: ReadOptions,
    ) -> Vec<SequencePosition> {
        drain(store.read(query, options))
            .await
            .into_iter()
            .map(|item| item.expect("every row decodes").position)
            .collect()
    }

    /// The same replay, reached through **generic code binding the bare
    /// [`EventStore`]** — the weaker of the two flavours, which accepts both.
    ///
    /// Its value is entirely at compile time: `read` is called *without*
    /// `.await` and the stream it returns is pinned at the top level. An
    /// `async fn read` refactor, or a `+ Send` appearing on the stream, stops
    /// this function compiling.
    async fn replay_through_the_port<S: EventStore>(
        store: &S,
        query: &Query,
        options: ReadOptions,
    ) -> Vec<SequencePosition> {
        let stream = store.read(query, options);
        let mut stream = pin!(stream);
        let mut out = Vec::new();
        while let Some(item) = step(&mut stream).await {
            let Ok(event) = item else {
                panic!("every row decodes");
            };
            out.push(event.position);
        }
        out
    }

    /// Leaves one unstamped row in `event` and nothing else, then clears the way.
    ///
    /// The twin of `write_path_tests::leave_unstamped_refuse_behind`, spelled
    /// again here because these are two modules rather than two arrangements —
    /// a real SQLite trigger refuses the tag insert, and the shim throws on the
    /// compensating `DELETE FROM event`, which a `BEFORE INSERT` trigger cannot
    /// express. Both faults are spent by the time this returns.
    async fn leave_unstamped_refuse_behind(sql: &SqlStorage, store: &CloudflareEventStore) {
        sql.exec(
            "CREATE TRIGGER refuse_tag_rows BEFORE INSERT ON event_tag \
             BEGIN SELECT RAISE(ABORT, 'no space left on device'); END",
            &[],
        )
        .expect("the refusal applies");
        arm_throw(
            sql,
            "DELETE FROM event WHERE position",
            "no space left on device",
        );

        store
            .append(&[tagged("Reserved", &["seat:1"])], None)
            .await
            .expect_err("the armed refusals stop the write");

        sql.exec("DROP TRIGGER refuse_tag_rows", &[])
            .expect("the refusal lifts, so what follows runs against a working store");

        let mut cursor = sql
            .exec(
                "SELECT count(*) FROM event WHERE origin_position IS NULL",
                &[],
            )
            .expect("the select runs");
        let row = cursor
            .next_row()
            .expect("count returns a row")
            .expect("the row decodes");
        assert_eq!(
            row.values(),
            [SqlValue::Integer(1)],
            "the arrangement must leave exactly one unstamped row behind, or every \
             assertion downstream of it is true and empty"
        );
    }

    /// Appends `types` one at a time, returning the position each landed at.
    async fn append_each(store: &CloudflareEventStore, types: &[&str]) -> Vec<SequencePosition> {
        let mut out = Vec::new();
        for event_type in types {
            out.push(
                store
                    .append(&[event(event_type)], None)
                    .await
                    .expect("the append lands"),
            );
        }
        out
    }

    fn event_types(items: &[Result<SequencedEvent, CloudflareEventStoreError>]) -> Vec<String> {
        items
            .iter()
            .map(|item| {
                item.as_ref()
                    .expect("every row decodes")
                    .event_type()
                    .as_str()
                    .to_owned()
            })
            .collect()
    }

    fn positions_of(
        items: &[Result<SequencedEvent, CloudflareEventStoreError>],
    ) -> Vec<SequencePosition> {
        items
            .iter()
            .map(|item| item.as_ref().expect("every row decodes").position)
            .collect()
    }

    /// The positions of the items that decoded, ignoring any error item.
    ///
    /// [`positions_of`] panics on an error, which is exactly right for the tests
    /// that must not produce one — and useless for the negative controls, whose
    /// whole purpose is to produce one.
    fn ok_positions_of(items: &[Item]) -> Vec<SequencePosition> {
        items
            .iter()
            .filter_map(|item| item.as_ref().ok().map(|event| event.position))
            .collect()
    }

    /// The identities of the items that decoded, ignoring any error item.
    ///
    /// The [`ok_positions_of`] argument one column across. `position` and
    /// `EventId` are two facts a corrupt row can forge independently — a row
    /// can sit at a position the store really assigned it and still carry a
    /// narrowed `origin_position` — so the negative controls for the two
    /// decode sites need one of these each.
    fn ok_ids_of(items: &[Item]) -> Vec<EventId> {
        items
            .iter()
            .filter_map(|item| item.as_ref().ok().map(|event| event.id))
            .collect()
    }

    /// A row built by hand, for the decoder's own boundary cases.
    fn row(values: Vec<SqlValue>) -> SqlRow {
        SqlRow::new(JsHandle::new(JsValue::NULL), values)
    }

    /// What both the real read and every wrong shape below yield.
    type Item = Result<SequencedEvent, CloudflareEventStoreError>;

    /// Which decision the wrong paging shape gets wrong.
    ///
    /// One type with two policies rather than two types, because everything else
    /// about them — the statement, the decode, the page loop — must stay
    /// *identical to the shipped read*, or the control proves that two
    /// implementations differ rather than that one decision matters.
    #[derive(Debug, Clone, Copy)]
    enum WrongCeiling {
        /// AC-003's named wrong implementation: no stable sample. The ceiling is
        /// re-captured before every page, which is what "pages without a
        /// ceiling" amounts to against a store whose maximum only grows — and it
        /// is the shape a careful implementer reaches honestly, by treating the
        /// bound as a detail of rendering one page rather than as the sample
        /// point of the whole read.
        RecapturedPerPage,
        /// AC-006's `NullHeadPagingStore`: the ceiling is arithmetic over
        /// `head()`, and an empty store's head is `None`. Spelled as an error
        /// item rather than a panic because that is the milder of the two
        /// outcomes ES-9 records, and the milder one still has to be rejected.
        ArithmeticOnHead,
    }

    /// A paging read that gets its ceiling wrong, and nothing else.
    ///
    /// **A committed negative control, not a fixture.** It reuses the shipped
    /// [`render_read`](super::render_read), [`drain_page`](super::drain_page)
    /// and [`decode_row`](super::decode_row) verbatim, so the only difference
    /// between it and [`SqlRowStream`](super::SqlRowStream) is the one line each
    /// [`WrongCeiling`] names. That is what makes a test that rejects it a test
    /// about the ceiling.
    ///
    /// It is deliberately reachable only from this module: it is evidence that
    /// the read-path assertions can fail, never an alternative read.
    struct WrongPagingStream {
        sql: SqlStorage,
        query: Query,
        options: ReadOptions,
        page_size: usize,
        ceiling: WrongCeiling,
        cursor: Option<SequencePosition>,
        page: VecDeque<SqlRow>,
        page_was_full: bool,
        done: bool,
    }

    impl WrongPagingStream {
        fn new(
            sql: &SqlStorage,
            query: Query,
            options: ReadOptions,
            page_size: usize,
            ceiling: WrongCeiling,
        ) -> Self {
            Self {
                sql: sql.clone(),
                query,
                options,
                page_size,
                ceiling,
                cursor: None,
                page: VecDeque::new(),
                page_was_full: true,
                done: false,
            }
        }
    }

    impl Stream for WrongPagingStream {
        type Item = Item;

        fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            let this = self.get_mut();
            loop {
                if let Some(row) = this.page.pop_front() {
                    return match super::decode_row(&row) {
                        Ok(decoded) => {
                            this.cursor = Some(decoded.position);
                            Poll::Ready(Some(Ok(decoded)))
                        }
                        Err(err) => {
                            this.done = true;
                            Poll::Ready(Some(Err(err)))
                        }
                    };
                }
                if this.done || !this.page_was_full {
                    return Poll::Ready(None);
                }

                let ceiling = match super::max_position(&this.sql, &super::Tables::UNPREFIXED) {
                    Err(err) => {
                        this.done = true;
                        return Poll::Ready(Some(Err(err)));
                    }
                    Ok(Some(ceiling)) => ceiling,
                    Ok(None) => match this.ceiling {
                        WrongCeiling::RecapturedPerPage => return Poll::Ready(None),
                        WrongCeiling::ArithmeticOnHead => {
                            // The registered failure mode, and the whole of it:
                            // arithmetic on an absent head. The shipped read
                            // returns an empty stream here.
                            this.done = true;
                            return Poll::Ready(Some(Err(
                                CloudflareEventStoreError::StoredPosition { raw: 0 },
                            )));
                        }
                    },
                };

                let (statement, bindings) = the_only_statement(super::render_read(
                    &super::Tables::UNPREFIXED,
                    &this.query,
                    super::page_window(this.options, ceiling, this.cursor, this.page_size),
                ));
                match super::drain_page(&this.sql, &statement, &bindings) {
                    Err(err) => {
                        this.done = true;
                        return Poll::Ready(Some(Err(err)));
                    }
                    Ok(rows) => {
                        if rows.is_empty() {
                            return Poll::Ready(None);
                        }
                        this.page_was_full = rows.len() >= this.page_size;
                        this.page = rows;
                    }
                }
            }
        }
    }

    /// The single statement of a one-chunk plan.
    ///
    /// Both controls below are about the *ceiling* and the *cursor*, so each
    /// drives a narrow query that plans as one statement — and the assertion is
    /// what keeps that true. A control that quietly answered from the first of
    /// several statements would differ from the shipped read in two ways at
    /// once, and the second would be the one it was not written to isolate.
    fn the_only_statement(plan: Vec<(String, Vec<SqlValue>)>) -> (String, Vec<SqlValue>) {
        let [statement] = <[_; 1]>::try_from(plan)
            .expect("these controls drive a query narrow enough to plan as one statement");
        statement
    }

    /// A read that opens one cursor at the first poll and advances it one row
    /// per poll — the predecessor design [`SqlRowStream`](super::SqlRowStream)'s
    /// own documentation describes and rejects.
    ///
    /// **A committed negative control.** The statement it runs is the shipped
    /// one, rendered by [`render_read`](super::render_read) under a real ceiling
    /// captured up front, so the single difference from the shipped read is that
    /// the cursor is *held across the caller's suspension point* rather than
    /// drained before the poll returns. Cloudflare documents that a cursor held
    /// across an `await` is not a stable snapshot; this is what that costs.
    struct CursorHoldingStream {
        sql: SqlStorage,
        statement: Option<(String, Vec<SqlValue>)>,
        cursor: Option<SqlCursor>,
        done: bool,
    }

    impl CursorHoldingStream {
        fn new(sql: &SqlStorage, query: &Query, options: ReadOptions) -> Self {
            let ceiling = super::max_position(sql, &super::Tables::UNPREFIXED)
                .expect("the ceiling capture runs")
                .expect("this control is only ever pointed at a non-empty store");
            Self {
                sql: sql.clone(),
                statement: Some(the_only_statement(super::render_read(
                    &super::Tables::UNPREFIXED,
                    query,
                    super::page_window(options, ceiling, None, usize::MAX),
                ))),
                cursor: None,
                done: false,
            }
        }
    }

    impl Stream for CursorHoldingStream {
        type Item = Item;

        fn poll_next(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            let this = self.get_mut();
            if this.done {
                return Poll::Ready(None);
            }
            if this.cursor.is_none() {
                let Some((statement, bindings)) = this.statement.take() else {
                    this.done = true;
                    return Poll::Ready(None);
                };
                match this.sql.exec(&statement, &bindings) {
                    Err(err) => {
                        this.done = true;
                        return Poll::Ready(Some(Err(err.into())));
                    }
                    Ok(cursor) => this.cursor = Some(cursor),
                }
            }

            let cursor = this
                .cursor
                .as_mut()
                .expect("the cursor was just opened or already held");
            match cursor.next_row() {
                None => {
                    this.done = true;
                    Poll::Ready(None)
                }
                Some(Err(err)) => {
                    this.done = true;
                    Poll::Ready(Some(Err(err.into())))
                }
                Some(Ok(row)) => Poll::Ready(Some(super::decode_row(&row))),
            }
        }
    }

    /// A well-formed stored row, which each decode test breaks in exactly one
    /// place — so a failure names the break rather than the scaffolding.
    fn well_formed_row() -> Vec<SqlValue> {
        vec![
            SqlValue::Integer(1),
            SqlValue::Text("SeatMapPublished".to_owned()),
            SqlValue::Blob(b"payload".to_vec()),
            SqlValue::Null,
            SqlValue::Blob(vec![super::UNIT]),
            SqlValue::Blob(vec![0_u8; 16]),
            SqlValue::Integer(1),
            SqlValue::Integer(0),
        ]
    }

    /// AC-001. The backbone activity's second half: store **and replay** events
    /// inside a Durable Object. Every appended event comes back, in ascending
    /// position order, at the positions the store itself assigned.
    #[wasm_bindgen_test]
    async fn read_all_replays_every_appended_event() {
        let (_sql, store) = open();
        let assigned = append_each(&store, &["One", "Two", "Three", "Four"]).await;

        let replayed = drain(store.read(&Query::all(), ReadOptions::new())).await;

        assert_eq!(
            positions_of(&replayed),
            assigned,
            "a replay yields exactly the positions the store assigned, in order"
        );
        assert_eq!(event_types(&replayed), ["One", "Two", "Three", "Four"]);
    }

    /// **ES-18 `[FROZEN]`** at the third of the stamp's three sites, and the
    /// only one on the read path.
    ///
    /// [`max_position`] keeps refuse out of the **ceiling**; it does nothing
    /// about refuse that now sits *below* one. The next batch that succeeds
    /// lifts the ceiling over it, and from that moment the only thing keeping it
    /// out of a replay is the page statement's own [`STAMPED`] predicate. Nothing
    /// reached that predicate: with it deleted the whole `wasm32` unit target
    /// passed, 86 of 86, and so did the conformance suite's 93 rules — because
    /// the two cases that made the stamp load-bearing both assert through
    /// `head`, which is one filter of three.
    ///
    /// **The named wrong implementation**: a poisoned replay. A caller's append
    /// is refused by a storage fault, a later one succeeds, and every read from
    /// then on carries an error item for a row that is not an event —
    /// `UnstampedEvent { position: … }`, measured, with that statement's filter
    /// removed and every other line of this file unchanged. A projection runner
    /// meeting it stops at the fault and cannot pass it, because rereading
    /// produces it again.
    ///
    /// The query is `Query::all()` deliberately. The refuse row's tag insert was
    /// the statement that was refused, so it carries no tag rows and a tagged
    /// query would miss it for the wrong reason.
    #[wasm_bindgen_test]
    // A tagged query over refuse that *does* carry tag rows is
    // `tests/paging.rs`'s.
    async fn a_replay_across_a_refused_append_yields_only_what_landed() {
        let (sql, store) = open();
        leave_unstamped_refuse_behind(&sql, &store).await;

        let landed = store
            .append(&[event("Landed")], None)
            .await
            .expect("the append lands, and lifts the ceiling over the refuse");

        let replayed = drain(store.read(&Query::all(), ReadOptions::new())).await;

        let failures: Vec<String> = replayed
            .iter()
            .filter_map(|item| item.as_ref().err().map(|err| format!("{err:?}")))
            .collect();
        assert!(
            failures.is_empty(),
            "a replay after a refused append must not fail: {failures:?}"
        );
        assert_eq!(
            positions_of(&replayed),
            [landed],
            "a replay yields the events, and a row carrying no identity is not one"
        );
    }

    /// AC-001. Everything a replayed event carries survives the round trip:
    /// type, opaque payload, tags in canonical order, and the identity the store
    /// stamped.
    #[wasm_bindgen_test]
    async fn a_replayed_event_carries_everything_it_was_appended_with() {
        let (_sql, store) = open();
        let written =
            tagged("SeatReserved", &["seat:A1", "order:7"]).with_metadata(&b"trace-id"[..]);
        let position = store
            .append(core::slice::from_ref(&written), None)
            .await
            .expect("the append lands");
        let store_id = store.store_id().expect("the incarnation is readable");

        let replayed = drain(store.read(&Query::all(), ReadOptions::new())).await;
        let [Ok(only)] = replayed.as_slice() else {
            panic!("exactly one event was appended: {replayed:?}");
        };

        assert_eq!(only.position, position);
        assert_eq!(only.id, EventId::new(store_id, position));
        assert_eq!(only.event.event_type(), written.event_type());
        assert_eq!(only.event.data(), written.data());
        assert_eq!(only.event.tags(), written.tags());
        assert_eq!(only.event.metadata(), written.metadata());
    }

    /// AC-001. A sibling handle built the same way over the same object replays
    /// the same log — "one instance, many handles", from the read side.
    #[wasm_bindgen_test]
    async fn read_reaches_the_store_only_through_new() {
        let (sql, store) = open();
        let assigned = append_each(&store, &["One", "Two"]).await;

        let second = CloudflareEventStore::new(sql.clone());
        assert_eq!(
            read_positions(&second, &Query::all(), ReadOptions::new()).await,
            assigned,
            "a sibling handle over the same object sees the same log"
        );
    }

    /// AC-001. Paging at the shipped [`PAGE_SIZE`] rather than through the test
    /// seam, so the mechanism is exercised at the size that actually ships.
    #[wasm_bindgen_test]
    async fn read_pages_at_the_shipped_page_size() {
        let (_sql, store) = open();
        let mut assigned = Vec::new();
        for index in 0..=PAGE_SIZE {
            assigned.push(
                store
                    .append(&[event(&format!("Event{index}"))], None)
                    .await
                    .expect("the append lands"),
            );
        }

        assert_eq!(
            read_positions(&store, &Query::all(), ReadOptions::new()).await,
            assigned,
            "a log longer than one page replays completely"
        );
    }

    /// AC-002. `read` is reachable from generic code binding the **bare**
    /// `EventStore`, and the stream comes back at the top level rather than
    /// inside a future. The proof is that [`replay_through_the_port`] compiles.
    #[wasm_bindgen_test]
    async fn read_is_usable_from_generic_code_binding_the_bare_port() {
        let (_sql, store) = open();
        let assigned = append_each(&store, &["One", "Two", "Three"]).await;

        assert_eq!(
            replay_through_the_port(&store, &Query::all(), ReadOptions::new()).await,
            assigned
        );
    }

    /// AC-003's assertion body, written **once** so that the real read and the
    /// named wrong shape face the same predicate rather than two predicates that
    /// happen to be spelled alike.
    ///
    /// Drains two items, appends mid-drain on the same handle, drains the rest,
    /// and hands back everything it saw plus the position the late append
    /// landed at. The caller decides what that means.
    async fn drain_across_an_interleaved_append<S>(
        stream: S,
        store: &CloudflareEventStore,
    ) -> (Vec<Item>, SequencePosition)
    where
        S: Stream<Item = Item>,
    {
        let mut stream = pin!(stream);
        let mut seen = vec![
            step(&mut stream).await.expect("a first event"),
            step(&mut stream).await.expect("a second event"),
        ];

        let late = store
            .append(&[event("AppendedMidDrain")], None)
            .await
            .expect("an append during a live read lands");

        while let Some(item) = step(&mut stream).await {
            seen.push(item);
        }
        (seen, late)
    }

    /// AC-003. The ceiling as a caller observes it: drain part of a paged read,
    /// append, drain the rest — and the late event is absent. A paging read that
    /// re-`exec`s *without* a ceiling picks it up on the next page, which is the
    /// wrong implementation this rejects — committed as
    /// [`WrongCeiling::RecapturedPerPage`] and driven through the same helper by
    /// `a_ceilingless_paging_read_is_rejected` below.
    #[wasm_bindgen_test]
    async fn read_is_stable_under_an_interleaved_append() {
        let (_sql, store) = open_paged(2);
        append_each(&store, &["One", "Two", "Three", "Four"]).await;

        // Bound to a local rather than written inline: `read` returns
        // `impl Stream` capturing the query's lifetime, so a temporary would be
        // dropped while the stream still holds it.
        let all = Query::all();
        let (seen, late) =
            drain_across_an_interleaved_append(store.read(&all, ReadOptions::new()), &store).await;

        assert_eq!(
            event_types(&seen),
            ["One", "Two", "Three", "Four"],
            "a read is one sample: nothing appended mid-drain appears part-way through"
        );
        assert!(
            !positions_of(&seen).contains(&late),
            "and the late event is absent by position too"
        );
    }

    /// AC-003's **negative control**, committed rather than swept.
    ///
    /// The named wrong implementation, driven through
    /// [`drain_across_an_interleaved_append`] — the same helper, the same
    /// assertions — and shown to fail both of them. Without this the test above
    /// is a rule no adapter can fail, which is the decorative shape `CLAUDE.md`
    /// names; a mutation sweep proves the same thing on the afternoon it is run
    /// and nothing re-runs it afterwards.
    #[wasm_bindgen_test]
    async fn a_ceilingless_paging_read_is_rejected() {
        let (sql, store) = open_paged(2);
        append_each(&store, &["One", "Two", "Three", "Four"]).await;

        let wrong = WrongPagingStream::new(
            &sql,
            Query::all(),
            ReadOptions::new(),
            2,
            WrongCeiling::RecapturedPerPage,
        );
        let (seen, late) = drain_across_an_interleaved_append(wrong, &store).await;

        assert!(
            event_types(&seen) != ["One", "Two", "Three", "Four"],
            "the ceiling-less shape must fail the assertion the real read passes: {:?}",
            event_types(&seen)
        );
        assert!(
            positions_of(&seen).contains(&late),
            "and it fails it by picking the mid-drain append up on the next page"
        );
    }

    /// AC-003. The sample point is *the first poll*, not the call. An event
    /// appended between the two may appear; everything appended after the first
    /// poll may not.
    #[wasm_bindgen_test]
    async fn the_ceiling_is_captured_no_later_than_the_first_poll() {
        let (_sql, store) = open_paged(1);
        append_each(&store, &["Before"]).await;

        let all = Query::all();
        let stream = store.read(&all, ReadOptions::new());
        let mut stream = pin!(stream);

        // Between the call and the first poll. A caller may not depend on
        // whether this one appears, so nothing is asserted about it.
        store
            .append(&[event("BetweenCallAndPoll")], None)
            .await
            .expect("the append lands");

        let first = step(&mut stream).await.expect("a first event");
        assert!(first.is_ok(), "the first poll yields an event: {first:?}");

        // After the sample. This one may not appear.
        let after = store
            .append(&[event("AfterTheFirstPoll")], None)
            .await
            .expect("the append lands");

        let mut seen = vec![first];
        while let Some(item) = step(&mut stream).await {
            seen.push(item);
        }

        assert!(
            !positions_of(&seen).contains(&after),
            "nothing appended after the first poll may appear: {:?}",
            event_types(&seen)
        );
    }

    /// AC-003. The ceiling is not decoration: **every** page statement carries
    /// it, so a page issued after the caller suspended cannot reach past the
    /// sample. This is the committed detector for a paging read that drops it.
    #[wasm_bindgen_test]
    async fn every_page_statement_carries_the_ceiling_bound() {
        let (sql, store) = open_paged(1);
        append_each(&store, &["One", "Two", "Three"]).await;

        drain(store.read(&Query::all(), ReadOptions::new())).await;

        let pages: Vec<String> = statements(&sql)
            .into_iter()
            .filter(|statement| {
                statement.starts_with("SELECT position, event_type")
                    && statement.contains("LIMIT ?")
            })
            .collect();
        assert!(
            pages.len() > 1,
            "the read must have paged for this assertion to mean anything: {pages:?}"
        );
        for page in &pages {
            assert!(
                page.contains("AND position <= ?"),
                "every page statement is bounded by the ceiling: {page}"
            );
        }
    }

    /// AC-004. A multi-item query is served by one ceiling, so an event matching
    /// an early item that lands between two statements is excluded by the same
    /// predicate that bounds every other statement.
    #[wasm_bindgen_test]
    async fn all_items_of_one_query_share_one_ceiling() {
        let (_sql, store) = open_paged(1);
        append_each(&store, &["Alpha", "Beta", "Alpha", "Beta"]).await;
        let query =
            Query::from_items([of_types(&["Alpha"]), of_types(&["Beta"])]).expect("a valid query");

        let stream = store.read(&query, ReadOptions::new());
        let mut stream = pin!(stream);
        let mut seen = vec![step(&mut stream).await.expect("a first event")];

        let late_alpha = store
            .append(&[event("Alpha")], None)
            .await
            .expect("the append lands");
        let late_beta = store
            .append(&[event("Beta")], None)
            .await
            .expect("the append lands");

        while let Some(item) = step(&mut stream).await {
            seen.push(item);
        }

        let positions = positions_of(&seen);
        assert_eq!(
            positions.len(),
            4,
            "the four events that existed at the sample, and only those: {:?}",
            event_types(&seen)
        );
        assert!(
            !positions.contains(&late_alpha) && !positions.contains(&late_beta),
            "neither item picks up an event that landed after the sample"
        );
    }

    /// AC-004. One ceiling capture per `read`, not one per `QueryItem` — counted
    /// at the storage seam, because on a store nobody is writing to the rows
    /// that come back look identical either way.
    #[wasm_bindgen_test]
    async fn one_ceiling_is_captured_per_read_not_one_per_item() {
        let (sql, store) = open_paged(1);
        append_each(&store, &["Alpha", "Beta", "Gamma"]).await;
        let query = Query::from_items([
            of_types(&["Alpha"]),
            of_types(&["Beta"]),
            of_types(&["Gamma"]),
        ])
        .expect("a valid query");

        let before = statements(&sql).len();
        drain(store.read(&query, ReadOptions::new())).await;

        let captures = statements(&sql)
            .into_iter()
            .skip(before)
            .filter(|statement| statement.contains("max(position)"))
            .count();
        assert_eq!(
            captures, 1,
            "a three-item query samples the store once, not three times"
        );
    }

    /// AC-004. `UNION` and not `UNION ALL`: an event matching two items of one
    /// query is one event on the stream.
    #[wasm_bindgen_test]
    async fn query_union_is_item_concatenation() {
        let (_sql, store) = open();
        let both = store
            .append(&[tagged("Alpha", &["shared"])], None)
            .await
            .expect("the append lands");
        let query = Query::from_items([
            of_types(&["Alpha"]),
            QueryItem::tagged(tag_set(&["shared"])).expect("a valid item"),
        ])
        .expect("a valid query");

        assert_eq!(
            read_positions(&store, &query, ReadOptions::new()).await,
            [both],
            "an event matching two items is yielded once"
        );
    }

    /// AC-005's assertion body, written **once** so the real read and the named
    /// cursor-holding shape face the same predicate.
    ///
    /// Steps one item, appends on the same handle while the read is suspended,
    /// then drains what is left and hands all of it back.
    async fn replay_across_an_append_on_one_handle<S>(
        stream: S,
        store: &CloudflareEventStore,
    ) -> Vec<Item>
    where
        S: Stream<Item = Item>,
    {
        let mut stream = pin!(stream);
        let mut seen = vec![step(&mut stream).await.expect("a first event")];

        store
            .append(&[event("WhileTheReadIsLive")], None)
            .await
            .expect("an append must not be blocked by a suspended read");

        while let Some(item) = step(&mut stream).await {
            seen.push(item);
        }
        seen
    }

    /// AC-005. A suspended read holds no borrow of the object and no live
    /// cursor, so an `append` on the same handle completes mid-drain **and the
    /// replay survives it**.
    ///
    /// Both halves are asserted, and the second is the one with teeth. A stream
    /// that held its cursor across the poll would let the append through — the
    /// cursor holds an `Rc`, not a `Ref` — and then break on its next advance
    /// with [`SqlError::CursorInvalidated`]. An assertion that only counted
    /// items would pass against it, so it counts *outcomes*. See
    /// `a_cursor_held_across_a_poll_is_rejected`.
    #[wasm_bindgen_test]
    async fn a_live_read_stream_does_not_block_an_append_on_one_handle() {
        let (_sql, store) = open_paged(1);
        let assigned = append_each(&store, &["One", "Two"]).await;

        let all = Query::all();
        let seen =
            replay_across_an_append_on_one_handle(store.read(&all, ReadOptions::new()), &store)
                .await;

        assert!(
            seen.iter().all(Result::is_ok),
            "the replay survives an append on the same handle: {seen:?}"
        );
        assert_eq!(
            positions_of(&seen),
            assigned,
            "and it completes, rather than stopping where the append interrupted it"
        );
    }

    /// AC-005's **negative control**, committed rather than swept.
    ///
    /// [`CursorHoldingStream`] is the predecessor design `SqlRowStream`'s own
    /// documentation describes and rejects: one cursor opened at the first poll
    /// and advanced one row per poll. It differs from the shipped read in
    /// exactly one decision — the cursor is held across the caller's suspension
    /// point instead of being drained before the poll returns — and it is
    /// driven through the same helper and rejected by the same predicate.
    #[wasm_bindgen_test]
    async fn a_cursor_held_across_a_poll_is_rejected() {
        let (sql, store) = open_paged(1);
        let assigned = append_each(&store, &["One", "Two"]).await;

        let wrong = CursorHoldingStream::new(&sql, &Query::all(), ReadOptions::new());
        let seen = replay_across_an_append_on_one_handle(wrong, &store).await;

        assert!(
            seen.iter().any(Result::is_err),
            "a held cursor cannot survive another statement, so this must fail: {seen:?}"
        );
        assert!(
            ok_positions_of(&seen) != assigned,
            "and the replay it hands back is short of the log it was reading"
        );
    }

    /// AC-005. The other direction, and the obligation no clause states: a read
    /// issued while an `append` future on the same handle is suspended
    /// completes.
    #[wasm_bindgen_test]
    async fn a_read_issued_during_a_suspended_append_completes() {
        let (_sql, store) = open();
        let assigned = append_each(&store, &["One"]).await;

        // Created and deliberately not polled: the append is suspended at its
        // very first suspension point, holding nothing.
        let batch = [event("Suspended")];
        let suspended = store.append(&batch, None);

        assert_eq!(
            read_positions(&store, &Query::all(), ReadOptions::new()).await,
            assigned,
            "a read issued during a suspended append completes"
        );

        suspended.await.expect("and the append still lands");
    }

    /// AC-005. Two live reads over one object interleave. If either held the
    /// object's SQL state across a poll boundary the other would be refused with
    /// `SqlError::AlreadyBorrowed`; if either held a cursor, the other's
    /// statement would invalidate it.
    #[wasm_bindgen_test]
    async fn two_live_reads_interleave_without_borrowing_the_object() {
        let (_sql, store) = open_paged(1);
        let assigned = append_each(&store, &["One", "Two", "Three"]).await;

        let all = Query::all();
        let first = store.read(&all, ReadOptions::new());
        let second = store.read(&all, ReadOptions::new());
        let mut first = pin!(first);
        let mut second = pin!(second);

        let mut left = Vec::new();
        let mut right = Vec::new();
        loop {
            let a = step(&mut first).await;
            let b = step(&mut second).await;
            if a.is_none() && b.is_none() {
                break;
            }
            left.extend(a);
            right.extend(b);
        }

        for side in [&left, &right] {
            assert_eq!(
                positions_of(side),
                assigned,
                "both interleaved reads complete in full"
            );
        }
    }

    /// The option sets AC-006's empty-store case is exercised under.
    ///
    /// A function rather than a literal repeated in two tests, because the
    /// negative control is only a control while it faces the *same* inputs.
    fn empty_store_option_sets() -> [ReadOptions; 5] {
        [
            ReadOptions::new(),
            ReadOptions::new().backwards(),
            ReadOptions::new().limit(3),
            ReadOptions::new().from(SequencePosition::new(1).expect("one is a position")),
            ReadOptions::new().to(SequencePosition::new(9).expect("nine is a position")),
        ]
    }

    /// AC-006. An empty store reads as empty, with no error — the state every
    /// adapter is in on its first run, and the registered failure mode of
    /// ceiling arithmetic on `head() == None`. The options are exercised against
    /// it rather than short-circuited.
    #[wasm_bindgen_test]
    async fn reading_an_empty_store_yields_nothing() {
        let (_sql, store) = open();

        for options in empty_store_option_sets() {
            let items = drain(store.read(&Query::all(), options)).await;
            assert!(
                items.is_empty(),
                "an empty store yields nothing and no error under {options:?}: {items:?}"
            );
        }
    }

    /// AC-006's **negative control**, committed rather than swept.
    ///
    /// `NullHeadPagingStore` is the registered failing adapter ES-9 already
    /// names (`references/adr/0011-read-laziness-and-isolation.md:374-384`): its
    /// ceiling is arithmetic over `head()`, so the one store state every adapter
    /// starts in — `head() == None` — becomes an error rather than an empty
    /// replay. [`WrongCeiling::ArithmeticOnHead`] is that shape, held to the
    /// same option sets and the same predicate as the test above.
    #[wasm_bindgen_test]
    async fn a_null_head_ceiling_is_rejected_on_the_empty_store() {
        let (sql, _store) = open();

        for options in empty_store_option_sets() {
            let items = drain(WrongPagingStream::new(
                &sql,
                Query::all(),
                options,
                2,
                WrongCeiling::ArithmeticOnHead,
            ))
            .await;
            assert!(
                !items.is_empty(),
                "the null-head shape must fail the empty-store case under {options:?}"
            );
            assert!(
                items.iter().any(Result::is_err),
                "and it fails it by erroring on a store whose only fault is being new: {items:?}"
            );
        }
    }

    /// AC-006. `from` is inclusive.
    #[wasm_bindgen_test]
    async fn read_from_is_inclusive() {
        let (_sql, store) = open_paged(1);
        let assigned = append_each(&store, &["One", "Two", "Three"]).await;

        assert_eq!(
            read_positions(&store, &Query::all(), ReadOptions::new().from(assigned[1])).await,
            assigned[1..],
            "the event at `from` is included"
        );
    }

    /// AC-006. `from` is a threshold, not a seek: a position nothing occupies
    /// yields the next match above it rather than erroring or coming back empty.
    #[wasm_bindgen_test]
    async fn read_from_a_gap_position() {
        let (sql, store) = open_paged(1);
        let assigned = append_each(&store, &["One", "Two"]).await;

        // A gap this store is allowed to leave, arranged store-side rather than
        // asserted as a literal.
        sql.exec(
            "DELETE FROM event WHERE position = ?",
            &[SqlValue::Integer(super::position_as_i64(assigned[0]))],
        )
        .expect("the row is removed");

        assert_eq!(
            read_positions(&store, &Query::all(), ReadOptions::new().from(assigned[0])).await,
            assigned[1..],
            "a read from a gap yields the next match above it"
        );
    }

    /// AC-006. `to` is inclusive, and composes with the internal ceiling as the
    /// tighter of the two.
    #[wasm_bindgen_test]
    async fn read_to_is_inclusive() {
        let (_sql, store) = open_paged(1);
        let assigned = append_each(&store, &["One", "Two", "Three"]).await;

        assert_eq!(
            read_positions(&store, &Query::all(), ReadOptions::new().to(assigned[1])).await,
            assigned[..2],
            "the event at `to` is included and nothing above it is"
        );
    }

    /// AC-006. `from` and `to` bound a closed window.
    #[wasm_bindgen_test]
    async fn read_from_and_to_bound_a_closed_window() {
        let (_sql, store) = open_paged(1);
        let assigned = append_each(&store, &["One", "Two", "Three", "Four"]).await;

        assert_eq!(
            read_positions(
                &store,
                &Query::all(),
                ReadOptions::new().from(assigned[1]).to(assigned[2]),
            )
            .await,
            assigned[1..3]
        );
    }

    /// AC-006. Backwards: `from` stays the higher bound, and the order reverses.
    #[wasm_bindgen_test]
    async fn read_backwards_from_with_limit() {
        let (_sql, store) = open_paged(1);
        let assigned = append_each(&store, &["One", "Two", "Three", "Four"]).await;

        assert_eq!(
            read_positions(
                &store,
                &Query::all(),
                ReadOptions::new().backwards().from(assigned[2]).limit(2),
            )
            .await,
            [assigned[2], assigned[1]],
            "backwards from the third event, two of them, newest first"
        );
    }

    /// AC-006. Backwards, `to` is the *older* end.
    #[wasm_bindgen_test]
    async fn read_to_under_backwards_bounds_the_older_end() {
        let (_sql, store) = open_paged(1);
        let assigned = append_each(&store, &["One", "Two", "Three"]).await;

        assert_eq!(
            read_positions(
                &store,
                &Query::all(),
                ReadOptions::new().backwards().to(assigned[1]),
            )
            .await,
            [assigned[2], assigned[1]],
            "`to` stops the walk at the older end"
        );
    }

    /// AC-006. The caller's budget is spent on **matched** events only: a page
    /// that scanned rows the query item excluded must not consume it.
    #[wasm_bindgen_test]
    async fn read_limit_applies_after_filtering() {
        let (_sql, store) = open_paged(1);
        let mut wanted = Vec::new();
        for event_type in ["Skip", "Want", "Skip", "Want", "Skip", "Want"] {
            let position = store
                .append(&[event(event_type)], None)
                .await
                .expect("the append lands");
            if event_type == "Want" {
                wanted.push(position);
            }
        }
        let query = Query::from_item(of_types(&["Want"]));

        assert_eq!(
            read_positions(&store, &query, ReadOptions::new().limit(2)).await,
            wanted[..2],
            "two matched events, not two scanned rows"
        );
    }

    /// AC-006. The same, backwards.
    #[wasm_bindgen_test]
    async fn read_backwards_limit_applies_after_filtering() {
        let (_sql, store) = open_paged(1);
        let mut wanted = Vec::new();
        for event_type in ["Want", "Skip", "Want", "Skip", "Want"] {
            let position = store
                .append(&[event(event_type)], None)
                .await
                .expect("the append lands");
            if event_type == "Want" {
                wanted.push(position);
            }
        }
        let query = Query::from_item(of_types(&["Want"]));

        assert_eq!(
            read_positions(&store, &query, ReadOptions::new().backwards().limit(2)).await,
            [wanted[2], wanted[1]]
        );
    }

    /// AC-006. `limit(0)` yields nothing — the deliberate divergence from the
    /// reference implementation's falsy zero, and the one that stops a paging
    /// loop turning into a full scan at parity.
    #[wasm_bindgen_test]
    async fn read_limit_zero_yields_nothing() {
        let (sql, store) = open();
        append_each(&store, &["One", "Two"]).await;

        let before = statements(&sql).len();
        let items = drain(store.read(&Query::all(), ReadOptions::new().limit(0))).await;

        assert!(items.is_empty(), "limit(0) reads nothing: {items:?}");
        assert_eq!(
            statements(&sql).len(),
            before,
            "and it reads nothing by not asking the store at all"
        );
    }

    /// AC-006. The budget is the query's, not each item's.
    #[wasm_bindgen_test]
    async fn limit_applies_across_items_not_per_item() {
        let (_sql, store) = open_paged(1);
        append_each(&store, &["Alpha", "Beta", "Alpha", "Beta"]).await;
        let query =
            Query::from_items([of_types(&["Alpha"]), of_types(&["Beta"])]).expect("a valid query");

        assert_eq!(
            read_positions(&store, &query, ReadOptions::new().limit(3))
                .await
                .len(),
            3,
            "three events across the whole query, not three per item"
        );
    }

    /// AC-006. Tags AND within an item with **superset** matching, and types OR
    /// within an item.
    #[wasm_bindgen_test]
    async fn tags_and_within_an_item_types_or_within_an_item() {
        let (_sql, store) = open_paged(1);
        let superset = store
            .append(&[tagged("Alpha", &["seat:A1", "order:7", "extra:1"])], None)
            .await
            .expect("the append lands");
        store
            .append(&[tagged("Alpha", &["seat:A1"])], None)
            .await
            .expect("the append lands");
        let other_type = store
            .append(&[tagged("Beta", &["seat:A1", "order:7"])], None)
            .await
            .expect("the append lands");

        let query = Query::from_item(
            QueryItem::new(
                ["Alpha".to_owned(), "Beta".to_owned()],
                tag_set(&["seat:A1", "order:7"]),
            )
            .expect("a valid item"),
        );

        assert_eq!(
            read_positions(&store, &query, ReadOptions::new()).await,
            [superset, other_type],
            "a superset matches, a partial overlap does not, and both types match"
        );
    }

    /// AC-006. An item naming no tags still matches an untagged event — which is
    /// why `Query::all` does not go through the tag index at all.
    #[wasm_bindgen_test]
    async fn an_item_naming_no_tags_matches_an_untagged_event() {
        let (_sql, store) = open_paged(1);
        let untagged = store
            .append(&[event("Alpha")], None)
            .await
            .expect("the append lands");

        assert_eq!(
            read_positions(
                &store,
                &Query::from_item(of_types(&["Alpha"])),
                ReadOptions::new(),
            )
            .await,
            [untagged]
        );
    }

    /// AC-007. A column count that disagrees with the `SELECT` is reported, not
    /// mis-decoded: the schema on disk is not the schema this build expects.
    #[wasm_bindgen_test]
    fn decode_row_reports_row_shape() {
        let mut values = well_formed_row();
        values.pop();

        assert!(
            matches!(
                super::decode_row(&row(values)),
                Err(CloudflareEventStoreError::RowShape { .. })
            ),
            "a short row is reported"
        );
    }

    /// AC-007. An undecodable `SqlValue` names its column.
    #[wasm_bindgen_test]
    fn decode_row_reports_column_type() {
        let mut values = well_formed_row();
        values[2] = SqlValue::Text("not a blob".to_owned());

        assert!(
            matches!(
                super::decode_row(&row(values)),
                Err(CloudflareEventStoreError::ColumnType { column: "data" })
            ),
            "the offending column is named"
        );
    }

    /// AC-007. A stored event type that no longer validates is reported rather
    /// than handed back.
    #[wasm_bindgen_test]
    fn decode_row_reports_stored_event_type() {
        let mut values = well_formed_row();
        values[1] = SqlValue::Text(String::new());

        assert!(
            matches!(
                super::decode_row(&row(values)),
                Err(CloudflareEventStoreError::StoredEventType(_))
            ),
            "a stored type that fails validation is reported"
        );
    }

    /// AC-007. The 2^53 boundary on the way *out*, constructed rather than
    /// asserted as a number: a stored position Workers SQL cannot round-trip
    /// arrives back as [`SqlValue::Real`], and the decoder reports it.
    #[wasm_bindgen_test]
    fn decode_row_reports_stored_position_at_the_boundary() {
        let mut values = well_formed_row();
        #[allow(clippy::cast_precision_loss)]
        let above = (super::MAX_SAFE_POSITION as f64) + 2.0;
        values[0] = SqlValue::Real(above);

        assert!(
            matches!(
                super::decode_row(&row(values)),
                Err(CloudflareEventStoreError::StoredPosition { .. })
            ),
            "a position this runtime cannot round-trip is reported, never narrowed"
        );
    }

    /// AC-007. The same fact reached the way a caller reaches it — as an **error
    /// item on the stream**, never a panic and never a narrowed position.
    #[wasm_bindgen_test]
    async fn an_unrepresentable_position_is_an_error_item_on_the_stream() {
        let (sql, store) = open();
        // A literal rather than a binding: binding it would widen it through a
        // JS number on the way *in*, and the fact under test is the way out.
        // Stamped, because the read path filters `origin_position IS NOT NULL`:
        // an unstamped row is refuse a failed batch left behind rather than an
        // event, and a replay would skip it instead of reporting it.
        sql.exec(
            "INSERT INTO event \
             (position, event_type, data, tags, recorded_at, origin_store, origin_position) \
             VALUES (9007199254740993, 'Unreachable', x'00', x'1f', 0, \
                     x'000102030405060708090a0b0c0d0e0f', 1)",
            &[],
        )
        .expect("the seeded row lands");

        let items = drain(store.read(&Query::all(), ReadOptions::new())).await;
        assert!(
            items
                .iter()
                .any(|item| matches!(item, Err(CloudflareEventStoreError::StoredPosition { .. }))),
            "the caller receives the error rather than a narrowed position: {items:?}"
        );
    }

    /// AC-007. A negative stored position is reported, never absolutised onto a
    /// position the store has already handed out.
    ///
    /// The sharp form of the criterion
    /// `write_path_tests::a_negative_position_is_reported_not_absolutised`
    /// states about `head`. One honest row is appended, and one corrupt row is
    /// seeded whose position is the honest one **negated** and whose origin pair
    /// is this incarnation at that same negated value — so a decoder narrowing
    /// through `i64::unsigned_abs` does not merely fail to reject the row, it
    /// *forges* the honest event's coordinate and its identity together. That is
    /// the VT-11 and VT-8 hazard itself, and asserting `Err` alone would not
    /// reach it: an unstamped corrupt row is reported by a decoder that has
    /// already narrowed the position.
    ///
    /// Read **backwards**, and that is load-bearing rather than incidental.
    /// Forwards, the negative row sorts first, ends the replay on the error
    /// item, and the honest event is never yielded — so the collision under test
    /// could not be observed. Backwards, the honest event is yielded first and
    /// the corrupt row is reached second, which is what lets both assertions
    /// below discriminate.
    #[wasm_bindgen_test]
    async fn a_negative_position_is_never_absolutised_onto_an_occupied_one() {
        let (sql, store) = open();
        let honest = store
            .append(&[event("Honest")], None)
            .await
            .expect("the append lands");
        let incarnation = store.store_id().expect("the incarnation is readable");
        // Derived from the position the store actually assigned, never written
        // as a literal: the specification permits gaps, so the twin of an
        // honest position is only nameable through that position.
        let twin = -super::position_as_i64(honest);

        sql.exec(
            "INSERT INTO event \
             (position, event_type, data, tags, origin_store, origin_position, recorded_at) \
             VALUES (?, 'Corrupt', x'00', x'1f', ?, ?, 0)",
            &[
                SqlValue::Integer(twin),
                SqlValue::Blob(incarnation.to_bytes().to_vec()),
                SqlValue::Integer(twin),
            ],
        )
        .expect("the seeded row lands");

        let items = drain(store.read(&Query::all(), ReadOptions::new().backwards())).await;

        assert_eq!(
            ok_positions_of(&items),
            [honest],
            "the store assigned one position and exactly one event may be yielded at it: {items:?}"
        );
        assert_eq!(
            ok_ids_of(&items),
            [EventId::new(incarnation, honest)],
            "and exactly one event may wear the identity that position minted: {items:?}"
        );
        assert!(
            items
                .iter()
                .any(|item| matches!(item, Err(CloudflareEventStoreError::StoredPosition { .. }))),
            "the corrupt row is reported rather than silently dropped: {items:?}"
        );
    }

    /// AC-007. The same criterion at [`decode_row`](super::decode_row)'s
    /// **other** decode site.
    ///
    /// `decode_row` decodes two positions, and the second one is not covered by
    /// the criterion above: an `origin_position` narrowed through
    /// `i64::unsigned_abs` forges an `EventId` rather than a coordinate, and no
    /// assertion about `position` can see it. So the corrupt row here sits at a
    /// position the store really did assign it, and carries this incarnation
    /// paired with the honest event's position *negated*. A narrowing decoder
    /// yields two events at two positions wearing one `EventId`, which is
    /// exactly what VT-8 `[FROZEN]` forbids — and every position assertion in
    /// this module stays green while it does.
    #[wasm_bindgen_test]
    async fn a_negative_origin_position_never_forges_an_occupied_identity() {
        let (sql, store) = open();
        let honest = store
            .append(&[event("Honest")], None)
            .await
            .expect("the append lands");
        let incarnation = store.store_id().expect("the incarnation is readable");

        // No `position` column: the store assigns this row an honest one of its
        // own, so the only thing wrong with it is the origin pair.
        sql.exec(
            "INSERT INTO event \
             (event_type, data, tags, origin_store, origin_position, recorded_at) \
             VALUES ('Corrupt', x'00', x'1f', ?, ?, 0)",
            &[
                SqlValue::Blob(incarnation.to_bytes().to_vec()),
                SqlValue::Integer(-super::position_as_i64(honest)),
            ],
        )
        .expect("the seeded row lands");

        let items = drain(store.read(&Query::all(), ReadOptions::new())).await;

        assert_eq!(
            ok_ids_of(&items),
            [EventId::new(incarnation, honest)],
            "one appended event is one identity, whatever a corrupt origin column holds: {items:?}"
        );
        assert!(
            items
                .iter()
                .any(|item| matches!(item, Err(CloudflareEventStoreError::StoredPosition { .. }))),
            "the corrupt origin position is reported rather than narrowed: {items:?}"
        );
    }

    /// AC-007. Payloads stay opaque, and `metadata: None` and `Some(<empty>)`
    /// stay two distinguishable values.
    #[wasm_bindgen_test]
    async fn metadata_none_and_some_empty_stay_distinguishable() {
        let (_sql, store) = open_paged(1);
        store
            .append(&[event("NoMetadata")], None)
            .await
            .expect("the append lands");
        store
            .append(&[event("EmptyMetadata").with_metadata(&b""[..])], None)
            .await
            .expect("the append lands");

        let items = drain(store.read(&Query::all(), ReadOptions::new())).await;
        let [Ok(none), Ok(empty)] = items.as_slice() else {
            panic!("two events were appended: {items:?}");
        };

        assert!(none.event.metadata().is_none(), "absent stays absent");
        assert_eq!(
            empty
                .event
                .metadata()
                .map(happenstance_core::bytes::Bytes::len),
            Some(0),
            "and an empty payload stays present and empty"
        );
    }

    /// AC-007. `recorded_at` is returned **as stored**. A read that stamped
    /// `now()` would lose the time the store accepted the event at.
    #[wasm_bindgen_test]
    fn decode_row_returns_recorded_at_as_stored() {
        let mut values = well_formed_row();
        values[7] = SqlValue::Integer(1_700_000_000_000);

        let decoded = super::decode_row(&row(values)).expect("the row decodes");
        assert_eq!(
            decoded.recorded_at,
            RecordedAt::from_millis(1_700_000_000_000)
        );
    }

    /// AC-007. The identity comes from the *stored* origin pair, not from this
    /// object's incarnation plus the row's own position — the two agree for a
    /// locally appended event and disagree for every ingested one.
    #[wasm_bindgen_test]
    fn decode_row_rebuilds_the_identity_from_the_stored_origin() {
        let mut values = well_formed_row();
        values[0] = SqlValue::Integer(9);
        values[5] = SqlValue::Blob(vec![7_u8; 16]);
        values[6] = SqlValue::Integer(4);

        let decoded = super::decode_row(&row(values)).expect("the row decodes");
        assert_eq!(
            decoded.id,
            EventId::new(
                StoreId::from_bytes([7_u8; 16]),
                SequencePosition::new(4).expect("four is a position"),
            ),
        );
        assert_ne!(
            decoded.id.position(),
            decoded.position,
            "an ingested row's identity is not its local coordinate"
        );
    }

    /// The control on the whole decode-error family: the well-formed row the
    /// tests above break one field of at a time really does decode, so those
    /// assertions are not a decoder that refuses everything.
    #[wasm_bindgen_test]
    fn the_well_formed_row_decodes() {
        let decoded = super::decode_row(&row(well_formed_row())).expect("the control row decodes");
        assert_eq!(decoded.event_type().as_str(), "SeatMapPublished");
        assert!(decoded.event.tags().is_empty());
    }

    /// Whether an append guarded by `query` is refused as a conflict. Any other
    /// refusal fails the test: a guard must answer, not error.
    async fn guard_violated(store: &CloudflareEventStore, query: Query) -> bool {
        let condition = happenstance_core::AppendCondition::new(query);
        match store.append(&[event("Decided")], Some(&condition)).await {
            Ok(_) => false,
            Err(happenstance_core::AppendError::ConditionViolated(_)) => true,
            Err(other) => panic!("the guard was refused rather than answered: {other:?}"),
        }
    }

    /// One item of exactly `tags`.
    fn tag_item(tags: &[&str]) -> Query {
        Query::from_item(QueryItem::tagged(tag_set(tags)).expect("a valid item"))
    }

    /// A tag's text reaches `json_each` as a JSON string and comes back
    /// byte-exactly: a quote, a backslash and a decomposed accent are matched
    /// as themselves and never as their near misses. Through the one-tag arm,
    /// which binds the text raw, and the several-tag arm, which escapes it.
    #[wasm_bindgen_test]
    async fn tags_with_json_metacharacters_match_exactly() {
        let (_sql, store) = open();
        let quoted = r#"k:"a\b""#;
        let composed = "city:caf\u{e9}";
        let decomposed = "city:cafe\u{301}";
        let exact = store
            .append(&[tagged("Alpha", &[quoted, composed])], None)
            .await
            .expect("the append lands");
        let near_miss = store
            .append(&[tagged("Alpha", &[r"k:a\b", decomposed])], None)
            .await
            .expect("the append lands");

        for (query, expected) in [
            (tag_item(&[quoted]), vec![exact]),
            (tag_item(&[decomposed]), vec![near_miss]),
            (tag_item(&[quoted, composed]), vec![exact]),
            (tag_item(&[quoted, decomposed]), vec![]),
        ] {
            assert_eq!(
                read_positions(&store, &query, ReadOptions::new()).await,
                expected,
                "{query:?}"
            );
        }

        assert!(guard_violated(&store, tag_item(&[quoted, composed])).await);
        assert!(!guard_violated(&store, tag_item(&[quoted, decomposed])).await);
        assert!(guard_violated(&store, tag_item(&[decomposed])).await);
    }

    /// An item of the declared `tags_per_event` matches by superset: the event
    /// carrying all of them, and not one carrying all but one, nor an item
    /// with one foreign tag. Read and guard. Under the `AND position IN (…)`
    /// chain this replaced, 46 tags exceeded `workerd`'s expression depth.
    #[wasm_bindgen_test]
    async fn an_item_of_the_declared_tag_ceiling_matches_by_superset() {
        let (_sql, store) = open();
        let wide = super::Ceilings::DECLARED.tags_per_event;
        let names: Vec<String> = (0..wide).map(|n| format!("t:{n}")).collect();
        let all: Vec<&str> = names.iter().map(String::as_str).collect();
        let carrying_all = store
            .append(&[tagged("Alpha", &all)], None)
            .await
            .expect("the declared ceiling is accepted");
        store
            .append(&[tagged("Alpha", &all[1..])], None)
            .await
            .expect("the append lands");
        let mut foreign = all.clone();
        foreign[0] = "t:foreign";

        assert_eq!(
            read_positions(&store, &tag_item(&all), ReadOptions::new()).await,
            [carrying_all],
            "all {wide} tags match the event carrying them, and not the one missing one"
        );
        assert_eq!(
            read_positions(&store, &tag_item(&foreign), ReadOptions::new()).await,
            [],
            "one foreign tag matches nothing"
        );
        assert!(guard_violated(&store, tag_item(&all)).await);
        assert!(!guard_violated(&store, tag_item(&foreign)).await);
    }
}

/// The host half, reachable by a plain `cargo test -p happenstance-cloudflare`
/// with no wasm toolchain installed at all — the pattern `lib.rs`'s
/// `#[cfg(all(test, not(target_arch = "wasm32")))] mod tests` already uses.
/// `write_path_tests` and `read_path_tests` above are both
/// `#[cfg(all(test, target_arch = "wasm32"))]`, because they drive a real
/// Durable Object through `crate::host`; this module needs none of that
/// machinery, since it constructs `PartialBatch` directly rather than forcing
/// a live throw, so it runs on every target rather than only under
/// `wasm-bindgen-test`.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod source_chain_tests {
    use core::error::Error;

    use happenstance_core::SequencePosition;

    use super::CloudflareEventStoreError;

    /// G-1. `PartialBatch` is the report of an ES-18 `[FROZEN]` violation — the
    /// one failure of this adapter a DCB command loop must not retry — and
    /// today it reaches every error walker as a leaf: neither `cause` nor
    /// `while_discarding` is marked `#[source]`, so `Error::source()` returns
    /// `None` even though the typed cause is sitting right there in the
    /// variant. RS-30-2 requires the foreign cause to survive as a `#[source]`
    /// so a `dyn Error` walker — `anyhow`'s `.chain()`, `tracing-error`,
    /// Sentry-style reporters, a hand-written `while let Some(next) =
    /// e.source()` loop — no longer stops dead at this variant.
    ///
    /// The downcast target is `Box<CloudflareEventStoreError>`, not
    /// `CloudflareEventStoreError` bare: `std::error::Error` has a blanket
    /// `impl<T: Error> Error for Box<T>` (needed for `Box<dyn Error>`), and
    /// thiserror's `#[source]` codegen calls `.as_dyn_error()` on the field by
    /// method syntax, which finds that impl on `Box<CloudflareEventStoreError>`
    /// itself before autoderef ever reaches the `CloudflareEventStoreError`
    /// inside — confirmed empirically against a two-line reproduction using
    /// the same thiserror 2.0.19. `cause` cannot be unboxed (the enum is
    /// self-referential; `PartialBatch` is itself a `CloudflareEventStoreError`
    /// variant, so the field needs indirection to have a finite size), so this
    /// is the concrete type `#[source]` actually produces here — a caller one
    /// `downcast_ref::<Box<CloudflareEventStoreError>>()` plus a deref away
    /// from the original variant, and no longer a dead end.
    #[test]
    fn partial_batch_source_chain_reaches_the_original_cause() {
        let err = CloudflareEventStoreError::PartialBatch {
            from: SequencePosition::new(1).expect("one is a position"),
            cause: Box::new(CloudflareEventStoreError::CorruptTags),
            while_discarding: Box::new(CloudflareEventStoreError::CorruptTags),
        };

        let source =
            Error::source(&err).and_then(|s| s.downcast_ref::<Box<CloudflareEventStoreError>>());
        assert!(
            matches!(
                source.map(|b| &**b),
                Some(CloudflareEventStoreError::CorruptTags)
            ),
            "PartialBatch must chain to its cause via #[source], not just print it: {err}"
        );
    }
}

/// A read's options as the window its pages carry, and the widest page against
/// `workerd`'s statement walls, on the host.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod wrapper_tests {
    use happenstance_core::{Query, QueryItem, ReadOptions, SequencePosition, Tag};

    use super::{
        Ceilings, CloudflareEventStore, WORKERD_BOUND_PARAMETERS, page_window, render_read,
    };
    use crate::namespace::{TableNamespace, Tables};

    /// The low end of a window nothing bounds from below.
    const FLOOR: i64 = -super::MAX_SAFE_POSITION;

    fn position(n: u64) -> SequencePosition {
        SequencePosition::new(n).expect("a test position is non-zero")
    }

    /// Every option set, forwards.
    fn widest_options() -> ReadOptions {
        ReadOptions::new()
            .from(position(2))
            .to(position(9))
            .limit(3)
    }

    /// The window of a page at ceiling 10, as `(lo, hi)`.
    fn ends(options: ReadOptions, cursor: Option<u64>) -> (i64, i64) {
        let window = page_window(options, position(10), cursor.map(position), 3);
        assert_eq!(window.backwards, options.backwards);
        assert_eq!(window.limit, 3);
        (window.lo, window.hi)
    }

    /// Each bound moves the end it belongs to, and the tightest wins.
    #[test]
    fn the_window_is_the_tightest_of_every_bound() {
        let none = ReadOptions::new();
        assert_eq!(ends(none, None), (FLOOR, 10), "the ceiling alone");
        assert_eq!(ends(none, Some(4)), (5, 10), "the cursor is exclusive");
        assert_eq!(ends(none.from(position(3)), None), (3, 10));
        assert_eq!(ends(none.from(position(3)), Some(6)), (7, 10));
        assert_eq!(ends(none.to(position(8)), Some(6)), (7, 8));
        assert_eq!(
            ends(none.to(position(80)), None),
            (FLOOR, 10),
            "`to` never lifts the ceiling"
        );
        assert_eq!(ends(widest_options(), None), (2, 9));
    }

    /// Backwards, `from` and the cursor bound the top and `to` the bottom.
    #[test]
    fn the_window_turns_round_when_the_read_does() {
        let none = ReadOptions::new().backwards();
        assert_eq!(ends(none, None), (FLOOR, 10));
        assert_eq!(ends(none, Some(4)), (FLOOR, 3), "the cursor is exclusive");
        assert_eq!(ends(none.from(position(8)), None), (FLOOR, 8));
        assert_eq!(ends(none.from(position(80)), None), (FLOOR, 10));
        assert_eq!(
            ends(none.from(position(8)).to(position(3)), Some(6)),
            (3, 5)
        );
    }

    /// A page past the end of its bounds is an empty window, not a wrapped one.
    #[test]
    fn a_window_with_nothing_left_in_it_is_empty() {
        let (lo, hi) = ends(ReadOptions::new(), Some(10));
        assert!(lo > hi);
        let (lo, hi) = ends(ReadOptions::new().from(position(u64::MAX)), None);
        assert!(lo > hi);
        let (lo, hi) = ends(ReadOptions::new().backwards().to(position(4)), Some(4));
        assert!(lo > hi);
    }

    /// Five of the widest arm, under the longest namespace and with every option
    /// set, against `workerd`'s 100,000-byte statement wall and its
    /// 100 bound parameters.
    #[test]
    fn the_widest_statement_fits_workerds_text_wall() {
        let namespace = TableNamespace::new(&"a".repeat(TableNamespace::MAX_LEN))
            .expect("the longest namespace is valid");
        let tables = Tables::namespaced(&namespace);
        let arms = CloudflareEventStore::MAX_QUERY_ARMS_PER_STATEMENT;
        let query = Query::from_items((0..arms).map(|item| {
            let tags = (0..Ceilings::DECLARED.tags_per_event)
                .map(|n| Tag::new(format!("k{item}:v{n}")).expect("a valid tag"))
                .collect();
            QueryItem::new([format!("A{item}"), format!("B{item}")], tags).expect("a valid item")
        }))
        .expect("a non-empty item list");

        for options in [widest_options(), widest_options().backwards()] {
            let window = page_window(options, position(10), Some(position(4)), 3);
            let plan = render_read(&tables, &query, window);
            assert_eq!(plan.len(), 1, "the arm width is one statement");
            for (sql, bindings) in plan {
                assert!(sql.len() < 100_000, "{} bytes", sql.len());
                assert!(
                    bindings.len() <= WORKERD_BOUND_PARAMETERS,
                    "{} bindings",
                    bindings.len()
                );
            }
        }
    }
}

// `happenstance-sync`'s ingest port over this module's row writer (#108, part
// F). A child so it reaches the writer, the identity read and the decoders
// without widening any of them, behind the `sync` feature since part E, which
// published the port. Declared last, so the lines above keep the
// numbers the specification and the decision records cite.
#[cfg(feature = "sync")]
mod ingest;

#[cfg(feature = "sync")]
#[cfg_attr(docsrs, doc(cfg(feature = "sync")))]
pub use ingest::CloudflareIngestStore;

// Write groups (#420): the two columns `migrate` adds, and the group read. A
// child for `ingest`'s reason, and declared below it for the same one.
mod write_group;

// The incarnation read with no feature (#485): what a typed view's `Source` is
// built from. A child for `ingest`'s reason, and declared last for the same one.
mod identity;

// The removal record (#483, #484, SY-40): the table and trigger `migrate`
// creates, and the probe ingest consults. A child for `ingest`'s reason, and
// declared last for the same one.
mod removal;

// A batch's rows in few statements (#563): `event` after the first row, and
// `event_tag` as one bound parameter. Declared last for the same reason again.
mod event_rows;
mod tag_rows;
