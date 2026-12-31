//! The real spans. `docs/run-in-production.md` lists the names and fields, and
//! `tests/tracing_spans.rs` captures them.

use happenstance_core::{ProjectionId, SequencePosition};
use tracing::Instrument;
use tracing::field::Empty;

/// One span, which closes when this and every future it wrapped are dropped.
pub(crate) struct Span(tracing::Span);

impl Span {
    /// Runs `work` inside this span: entered at each poll, left after it.
    pub(crate) fn wrap<F: Future>(&self, work: F) -> impl Future<Output = F::Output> + use<F> {
        // `Instrumented` owns its span, and this one is used again. The clone
        // is a second handle on one span: the subscriber owns what it describes.
        work.instrument(self.0.clone())
    }
}

/// One command, from its first read to its answer.
pub(crate) fn commit() -> Span {
    Span(tracing::debug_span!(
        "commit",
        attempts = Empty,
        position = Empty
    ))
}

/// How many attempts the command made, and where it committed if it did.
pub(crate) fn decided(span: &Span, attempts: u32, position: Option<SequencePosition>) {
    span.0.record("attempts", attempts);
    if let Some(position) = position {
        span.0.record("position", position.get());
    }
}

/// One append, inside the command that decided it.
pub(crate) fn append(attempt: u32, events: usize) -> Span {
    Span(tracing::debug_span!("append", attempt, events))
}

/// The append wrote nothing, and the command reads and decides again.
pub(crate) fn deciding_again(attempt: u32, busy: bool) {
    tracing::debug!(attempt, busy, "append refused, deciding again");
}

/// One call to a runner, over `views` projections.
pub(crate) fn run(views: usize) -> Span {
    Span(tracing::info_span!("run_projection", views))
}

/// One chunk of one projection, from its write set opening to its commit.
pub(crate) fn chunk(projection: &ProjectionId) -> Span {
    Span(tracing::info_span!(
        "chunk",
        projection = projection.as_str()
    ))
}

/// The chunk's rows and checkpoint are durable, through this position.
///
/// An event as well as a span, because a subscriber that prints events and
/// ignores spans is the common one, and this line is what tells a long
/// rebuild from a hang. It names the view for the same reason, although the
/// span around it does too.
pub(crate) fn chunk_committed(
    span: &Span,
    projection: &ProjectionId,
    through: SequencePosition,
    applied: usize,
    skipped: usize,
) {
    tracing::info!(
        parent: &span.0,
        projection = projection.as_str(),
        through = through.get(),
        applied,
        skipped,
        "chunk committed"
    );
}
