//! What folding one decision costs, by the size of its boundary (#599).
//!
//! Two arms over one store:
//!
//! * **`collected`** is the command loop's read half as it stood until #599,
//!   spelled from the public functions it was made of: `read_decision_model`
//!   gathers every matching event into a `Vec`, then `Boundary::absorb` folds
//!   them one at a time and derives the boundary's query again for each.
//! * **`commit`** is the shipped loop, given a decision that appends nothing,
//!   so the region holds the read and the fold and no append.
//!
//! Keeping the old arm here is what lets one checkout reproduce the comparison.
//! On a tree from before #599 the two arms measure the same work, which is the
//! control: they agreed there.
//!
//! The store is SQLite because it reads a page at a time. `MemoryEventStore`
//! selects every match before its stream starts, so no change to the loop can
//! bound memory over it.
//!
//! ```console
//! cargo run --release --bin decision_fold
//! ```
//!
//! CSV on stdout. Nothing here asserts a number.

use std::convert::Infallible;
use std::hint::black_box;
use std::io::Write;
use std::time::{Duration, Instant};

use happenstance::{Boundary, CommandOutcome, DomainEvent, Json, Retry, commit};
use happenstance_benchmarks::counting::{self, Counting};
use happenstance_benchmarks::domain::{Recorded, Total};
use happenstance_benchmarks::fixtures::sqlite::SqliteFixture;
use happenstance_benchmarks::runtime;
use happenstance_core::{Event, EventStore, read_decision_model};
use happenstance_sqlite::event_store::SqliteEventStore;
use happenstance_testkit::Fixture;

/// The counting allocator, installed for this binary and nothing else.
#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The account every event belongs to.
const ACCOUNT: &str = "a1";

/// Boundary sizes: ten times apart, ending at the size #599 asks about.
const LENGTHS: [usize; 2] = [2_000, 20_000];

/// Timed runs per arm; the median is reported.
const RUNS: usize = 9;

fn main() -> anyhow::Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "events,boundary,arm,median_ms,heap_ops,peak_live_bytes"
    )?;

    for length in LENGTHS {
        let fixture = SqliteFixture::new();
        let store = runtime::block_on(fixture.connect());
        let batch = u32::try_from(length)?;
        let events = (0..batch)
            .map(encoded)
            .collect::<anyhow::Result<Vec<_>>>()?;
        for chunk in events.chunks(128) {
            runtime::block_on(store.append(chunk, None))?;
        }
        drop(events);
        fixture.checkpoint();

        let one = Total::new(ACCOUNT)?;
        report(&mut out, length, "one model", &store, &one)?;
        report(&mut out, length, "two models", &store, &(one.clone(), one))?;
    }
    Ok(())
}

/// One event as the typed layer writes it.
fn encoded(amount: u32) -> anyhow::Result<Event> {
    let event = Recorded::new(ACCOUNT, amount, 64);
    Ok(Event::new(event.event_type(), event.encode(&Json)?)?.with_tags(event.tags()))
}

/// Measures both arms over one boundary, their timed runs interleaved.
fn report(
    out: &mut impl Write,
    length: usize,
    label: &str,
    store: &SqliteEventStore,
    boundary: &(impl Boundary + Clone),
) -> anyhow::Result<()> {
    let mut timings = [Vec::new(), Vec::new()];
    for _ in 0..RUNS {
        let started = Instant::now();
        collected(store, boundary)?;
        timings[0].push(started.elapsed());

        let started = Instant::now();
        shipped(store, boundary)?;
        timings[1].push(started.elapsed());
    }
    let (folded, before) = counting::measure(|| collected(store, boundary));
    folded?;
    let (folded, after) = counting::measure(|| shipped(store, boundary));
    folded?;

    for ((arm, region), runs) in [("collected", before), ("commit", after)]
        .into_iter()
        .zip(timings)
    {
        writeln!(
            out,
            "{length},{label},{arm},{:.1},{},{}",
            median(runs)?.as_secs_f64() * 1_000.0,
            region.counts.heap_ops(),
            region.peak_above_baseline,
        )?;
    }
    Ok(())
}

/// The middle of the timed runs.
fn median(mut runs: Vec<Duration>) -> anyhow::Result<Duration> {
    runs.sort_unstable();
    runs.get(runs.len() / 2)
        .copied()
        .ok_or_else(|| anyhow::anyhow!("no timed runs to take a median of"))
}

/// The read half of the loop as it was: collect, then fold.
fn collected(store: &SqliteEventStore, boundary: &(impl Boundary + Clone)) -> anyhow::Result<()> {
    let mut model = boundary.clone();
    let query = model.query()?;
    let (events, _) = runtime::block_on(read_decision_model(store, &query))?;
    for event in &events {
        model.absorb(event, &Json)?;
    }
    black_box(model);
    Ok(())
}

/// The loop as it ships, over a decision that appends nothing.
fn shipped<B: Boundary + Clone>(store: &SqliteEventStore, boundary: &B) -> anyhow::Result<()> {
    let outcome = runtime::block_on(commit(
        store,
        boundary.clone(),
        Retry::once(),
        |model: &B| {
            black_box(model);
            Ok::<Vec<B::Event>, Infallible>(Vec::new())
        },
    ))?;
    anyhow::ensure!(
        matches!(outcome, CommandOutcome::Nothing),
        "the decision appends nothing, so the region holds no append"
    );
    Ok(())
}
