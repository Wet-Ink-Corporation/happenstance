//! The same names with nothing in them, for a build without the feature.

use happenstance_core::{ProjectionId, SequencePosition};

/// No span, and no size. Not `Copy`, so code that compiles here also compiles
/// over the real one.
pub(crate) struct Span(());

impl Span {
    /// Returns `work` as it is.
    pub(crate) fn wrap<F: Future>(&self, work: F) -> F {
        let Self(()) = self;
        work
    }
}

pub(crate) const fn commit() -> Span {
    Span(())
}

pub(crate) const fn decided(_: &Span, _: u32, _: Option<SequencePosition>) {}

pub(crate) const fn append(_: u32, _: usize) -> Span {
    Span(())
}

pub(crate) const fn deciding_again(_: u32, _: bool) {}

pub(crate) const fn run(_: usize) -> Span {
    Span(())
}

pub(crate) const fn chunk(_: &ProjectionId) -> Span {
    Span(())
}

pub(crate) const fn chunk_committed(
    _: &Span,
    _: &ProjectionId,
    _: SequencePosition,
    _: usize,
    _: usize,
) {
}
