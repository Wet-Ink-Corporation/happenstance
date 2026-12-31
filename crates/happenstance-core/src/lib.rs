// The README's code blocks are compiled as doctests. `cfg(doctest)` keeps the
// prose out of the rendered documentation — it would otherwise appear twice, once
// here and once in the module docs below — while still type-checking every
// example. A README example that does not compile is worse than no example: it
// is the first thing a reader tries, and the first impression the crate makes.
// (D10)
#![cfg_attr(doctest, doc = include_str!("../README.md"))]
//! The happenstance contract: DCB-compliant event sourcing types and storage ports.
//!
//! This crate defines *what* an event store is and nothing about *how* one is
//! built. It holds no I/O, opens no connections, and takes no opinion on
//! serialisation. Everything else in the happenstance ecosystem — SQLite, Postgres,
//! replication — depends on it, so it is deliberately the smallest and most
//! stable crate in the workspace.
//!
//! It implements the [Dynamic Consistency Boundary specification][spec].
//!
//! [spec]: https://dcb.events/specification/
//!
//! # DCB in a paragraph
//!
//! Classical event sourcing draws consistency boundaries ahead of time, as
//! aggregates, and every decision must fit inside one. DCB draws them per
//! decision instead. A command handler reads whatever events it needs — across
//! any number of entities — and then appends conditioned on *nothing matching
//! that same query having appeared since*. The boundary is whatever the handler
//! actually looked at, so invariants that span entities stop requiring either an
//! oversized aggregate or a saga.
//!
//! # The shape of the API
//!
//! | Concern | Type |
//! |---|---|
//! | What happened | [`Event`], [`EventType`], [`Tag`], [`Tags`] |
//! | Where it sits in the log | [`SequencePosition`], [`SequencedEvent`] |
//! | What to read | [`Query`], [`QueryItem`], [`ReadOptions`] |
//! | What must not have changed | [`AppendCondition`] |
//! | Storage seams | [`EventStore`], [`ProjectionStore`] |
//!
//! # Design notes
//!
//! **Illegal states are unrepresentable.** [`Query`] is an enum rather than a
//! vector because the specification permits "at least one item" or "match
//! everything" and nothing else. [`SequencePosition`] wraps a [`NonZeroU64`],
//! so position zero cannot exist and `Option<SequencePosition>` costs no extra
//! space. [`Tags`] is canonically sorted at construction, so it can never be
//! observed out of order.
//!
//! [`NonZeroU64`]: core::num::NonZeroU64
//!
//! **Payloads are opaque.** [`Event::data`] is [`Bytes`](bytes::Bytes) with no
//! `serde` bound in sight. Adapters stay free of domain knowledge, and
//! replication can forward an event byte-for-byte without deserialising it.
//! Encoding is a job for the layer above.
//!
//! **The concurrency signal is in the type system.** An append returns
//! [`AppendError`], which separates [`ConditionViolated`] — routine under
//! contention, and a cue to retry — from adapter-specific failures. No caller
//! has to match on a string to tell them apart.
//!
//! **There are two flavours of each port.** [`EventStore`] carries no `Send`
//! bound so it can be implemented on `wasm32`; [`SendEventStore`] is derived
//! from it for native use. Implementing the latter gives you the former. See
//! the [`store`] module documentation for the full rationale.
//!
//! # Getting started
//!
//! Enable the `memory` feature (on by default) and use `MemoryEventStore` — see
//! its documentation for a runnable walkthrough of the read-decide-append loop.
//! `MemoryProjectionStore` is its projection-side twin, and its page carries a
//! runnable `begin` → write → `commit` → read-back walkthrough of its own.
//!
//! Neither name is a link here. It would be a broken one whenever `memory` is
//! off, and `cargo doc --no-default-features` treats a broken intra-doc link as a
//! hard error rather than a warning (D13).
//!
//! # Feature flags
//!
//! * **`std`** *(default)* — standard library support.
//! * **`memory`** *(default)* — the `MemoryEventStore` and
//!   `MemoryProjectionStore` reference implementations. Implies `std`.
//! * **`serde`** — `Serialize`/`Deserialize` for the wire types. Off by
//!   default so the contract crate carries no serialisation opinion; enabled by
//!   replication adapters that need one.
//! * **`unstable-projection`** — **removed in `0.4.0`.** From `0.2.0` to
//!   ADR-0063 it held the `ProjectionStore` port out of the semver promise, for
//!   the reason the [`projection`] module header records; from ADR-0063 to
//!   `0.4.0` it was declared empty, so a `0.2.0` manifest kept resolving. The
//!   port is unconditional and frozen, and a manifest that still names the
//!   feature fails to resolve — the break `0.4.0` was the release to make.
//! * **`conformance`** — `ProjectionProbe`, the write seam the projection
//!   conformance suite drives an adapter's read model through. For adapter
//!   authors running that suite against their own store; nothing in the runtime
//!   path needs it. Off by default, pulls in no dependency, and implies no other
//!   feature — not `std` and not `memory`. It implied `unstable-projection`
//!   until ADR-0063, because the module it lives in was gated then; it is
//!   not gated now, and that feature is gone.
//!
//!   The name is deliberately not a link here: a link into a `cfg`-gated item is
//!   a hard error when the feature is off, and `cargo doc --no-default-features`
//!   is a gate step.
#![doc(/* one line: rustfmt keeps a commented list whole, and the lines below are cited by number */ html_logo_url = "https://raw.githubusercontent.com/Wet-Ink-Corporation/happenstance/main/assets/brand/favicon.svg", html_favicon_url = "https://raw.githubusercontent.com/Wet-Ink-Corporation/happenstance/main/assets/brand/favicon.svg")]
#![cfg_attr(not(feature = "std"), no_std)]
#![cfg_attr(docsrs, feature(doc_cfg))]

extern crate alloc;

mod append;
mod derivation;
mod error;
mod event;
mod identity;
mod limits;
mod query;
mod tag;
mod validate;

pub mod store;

// Unconditional since ADR-0063. It sat behind `unstable-projection` from
// phase 6 to the lift, and the `xtask` tests that held it there now hold the
// opposite: no `cfg` on this line, none on the re-exports below, no feature.
pub mod projection;

#[cfg(feature = "memory")]
#[cfg_attr(docsrs, doc(cfg(feature = "memory")))]
mod memory;

// `memory` alone, like its event-store twin: the port it implements is
// unconditional.
#[cfg(feature = "memory")]
#[cfg_attr(docsrs, doc(cfg(feature = "memory")))]
mod projection_memory;

pub use append::{AppendCondition, Guard};
pub use error::{AppendError, ConditionViolated, InvalidEventType, InvalidQuery, InvalidTag};
pub use event::{
    Event, EventParts, EventType, MAX_EVENT_TYPE_LEN, SequencePosition, SequencedEvent,
};
pub use identity::{EventId, RecordedAt, StoreId};
pub use limits::{
    MIN_SUPPORTED_EVENT_DATA_LEN, MIN_SUPPORTED_EVENTS_PER_BATCH, MIN_SUPPORTED_QUERY_ITEMS,
    MIN_SUPPORTED_TAGS_PER_BATCH, MIN_SUPPORTED_TAGS_PER_EVENT, StoreLimit,
};
pub use query::{Query, QueryItem, ReadOptions};
pub use store::{EventStore, SendEventStore, collect, read_decision_model};
pub use tag::{MAX_TAG_LEN, Tag, Tags};

pub use projection::{
    Authority, Checkpoint, CommitError, InvalidProjectionId, MAX_PROJECTION_ID_LEN, ProjectionId,
    ProjectionStore, ResetError, SendProjectionStore,
};

#[cfg(feature = "conformance")]
#[cfg_attr(docsrs, doc(cfg(feature = "conformance")))]
pub use projection::ProjectionProbe;

#[cfg(feature = "memory")]
#[cfg_attr(docsrs, doc(cfg(feature = "memory")))]
pub use error::InvalidSnapshot;
#[cfg(feature = "memory")]
#[cfg_attr(docsrs, doc(cfg(feature = "memory")))]
pub use memory::{MemoryEventStore, MemoryStoreError};

#[cfg(feature = "memory")]
#[cfg_attr(docsrs, doc(cfg(feature = "memory")))]
pub use projection_memory::{
    MemoryProjectionBatch, MemoryProjectionStore, MemoryProjectionStoreError,
};

/// Re-exported so adapters and callers can name payload types without adding a
/// direct dependency on a specific `bytes` version.
pub use bytes;

/// Re-exported for the reason [`bytes`] is, one trait over: `Stream` appears at
/// the *top level* of [`EventStore::read`]'s signature, so every adapter and
/// every generic caller is forced to name it, and two `Stream` traits that print
/// identically fail as `error[E0277]` naming a trait the author can see is
/// implemented.
pub use futures_core;

/// Compiled proof that every path this crate promises a caller actually
/// resolves from outside it — and the statement of what that promise is not.
///
/// A re-export is a **type-identity and discoverability** guarantee: one
/// `Bytes` and one `Stream` in a build rather than two that print identically,
/// and reachable without a second manifest line for a caller to get wrong. It
/// is **not** a substitute for a consumer's own dependency — features a caller
/// did not enable do not arrive through it — and it is not a statement about
/// which versions of which crates travel together.
///
/// `#[cfg(doctest)]` because the module carries no items. It exists to be
/// compiled by `cargo test -p happenstance-core --doc`, which is the only place
/// in this workspace where a `happenstance_core::…` path is resolved the way a
/// consumer resolves it: from outside.
///
/// ```
/// fn payload(b: happenstance_core::bytes::Bytes) -> usize { b.len() }
/// # fn main() { assert_eq!(payload(happenstance_core::bytes::Bytes::from_static(b"{}")), 2); }
/// ```
///
/// `Stream` sits at the *top level* of `EventStore::read`'s signature rather
/// than inside a future (ADR-0008), so no adapter and no generic caller can
/// avoid naming it:
///
/// ```
/// fn readable<S: happenstance_core::futures_core::Stream>(_s: S) {}
/// # fn main() {}
/// ```
#[cfg(doctest)]
mod reexported_paths {}
