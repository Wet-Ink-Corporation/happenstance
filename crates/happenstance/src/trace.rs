//! The spans the `tracing` feature turns on, and nothing at all without it.
//!
//! Every use of the `tracing` crate is under this module (ADR-0132). `on` and
//! `off` declare the same names with the same signatures, and one of them is
//! compiled, so the command loop and the runners have one control flow
//! whatever the features are. The alternative was a `#[cfg]` at each call
//! site: two versions of two loops, of which any one build tests one.
//!
//! Two rules hold for everything here. A field is a count, a position or the
//! projection's own name, **never** a payload, a tag, a query, metadata or an
//! error's text, because any of those may be personal data. And a span is
//! only ever attached to a future, never entered by hand: a guard held across
//! an `.await` would claim whatever else the executor ran while this future
//! was parked.

#[cfg(feature = "tracing")]
mod on;
#[cfg(feature = "tracing")]
pub(crate) use on::{Span, append, chunk, chunk_committed, commit, decided, deciding_again, run};

#[cfg(not(feature = "tracing"))]
mod off;
#[cfg(not(feature = "tracing"))]
pub(crate) use off::{Span, append, chunk, chunk_committed, commit, decided, deciding_again, run};
