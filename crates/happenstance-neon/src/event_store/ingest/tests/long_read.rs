//! A read longer than one page (#601): what it answers while the log grows, and
//! what it does with a log no one response can carry.
//!
//! Beside the ingest port's tests for the live endpoint and the fresh schema
//! they already have. Nothing here ingests.

use core::future::poll_fn;
use core::pin::Pin;

use futures_core::Stream as _;
use happenstance_core::{Event, Query, ReadOptions, SequencePosition, SequencedEvent, collect};

use super::endpoint::{LiveTransport, fresh_schema, live_store};
use super::{append, event, log};
use crate::error::NeonError;
use crate::event_store::{NeonEventStore, NeonReadStream, PAGE_ROWS};

/// The stream's next event, or `None` at its end.
async fn next(stream: &mut NeonReadStream<'_, LiveTransport>) -> Option<SequencedEvent> {
    poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx))
        .await
        .map(|event| event.expect("a page of a reachable store reads"))
}

/// A read of several pages answers the log as its first page found it, and
/// each event once, however its options cut it.
///
/// Rejects a read that asks for its frontier again on each page, which grows
/// under its caller; one that continues from the wrong end reading backwards;
/// and one that counts its limit afresh on every page.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_long_read_answers_the_log_its_first_page_found() {
    let length = 2 * PAGE_ROWS + 300;
    let store = live_store().await;
    let events: Vec<Event> = vec![event("Common", "common"); length];
    for batch in events.chunks(NeonEventStore::<LiveTransport>::MAX_EVENTS_PER_BATCH) {
        append(&store, batch).await;
    }
    let mut positions: Vec<_> = log(&store).await.iter().map(|e| e.position).collect();
    assert_eq!(positions.len(), length, "every event is read, each once");
    let last = length - 1;

    for backwards in [false, true] {
        for limit in [None, Some(PAGE_ROWS), Some(2 * PAGE_ROWS + 7)] {
            for bounds in [None, Some((10, last - 10))] {
                let mut expected = positions.clone();
                let mut options = ReadOptions::new();
                if backwards {
                    options = options.backwards();
                }
                if let Some(limit) = limit {
                    options = options.limit(limit);
                }
                if let Some((low, high)) = bounds {
                    let ends = (positions[low], positions[high]);
                    let (from, to) = if backwards { (ends.1, ends.0) } else { ends };
                    options = options.from(from).to(to);
                    expected = positions[low..=high].to_vec();
                }
                if backwards {
                    expected.reverse();
                }
                expected.truncate(limit.unwrap_or(usize::MAX));

                let mut stream = NeonReadStream::unsent(&store, &Query::all(), options);
                let first = next(&mut stream).await.expect("the log is not empty");
                let late = append(&store, &[event("Late", "late")]).await;
                let mut read: Vec<SequencePosition> = vec![first.position];
                while let Some(event) = next(&mut stream).await {
                    read.push(event.position);
                }

                assert!(
                    read == expected,
                    "a read with {options:?} answered {} events, from {:?} to {:?}, \
                     and the log it started on has {}, from {:?} to {:?}",
                    read.len(),
                    read.first(),
                    read.last(),
                    expected.len(),
                    expected.first(),
                    expected.last(),
                );
                // The next read may see it, so the next expectation counts it.
                positions.push(late);
            }
        }
    }
}

/// A log larger than one response is read to its end, in both directions, and
/// what fails is one event that no response can carry. The ceiling is lowered so
/// that twenty events of 10 KiB stand for a log over the default 64 MiB.
///
/// Rejects the one statement a read used to be, which failed as
/// `ResponseTooLarge` whenever its whole answer did not fit; and a page whose
/// bound leaves out an event larger than it, so the read ends there in silence.
#[tokio::test]
#[ignore = "needs a live Neon endpoint; set NEON_CONNECTION and run with `-- --ignored`"]
async fn a_log_larger_than_one_response_is_read_to_its_end() {
    let (config, transport) = fresh_schema().await;
    let store = NeonEventStore::new(transport, config.with_max_response_bytes(65_536));
    let sized = |bytes: usize| Event::new("Big", vec![b'x'; bytes]).expect("a valid event type");
    for _ in 0..20 {
        append(&store, &[sized(10_240)]).await;
    }

    let forward = log(&store).await;
    assert_eq!(forward.len(), 20);
    let options = ReadOptions::new().backwards();
    let stream = NeonReadStream::unsent(&store, &Query::all(), options);
    let mut backward = collect(stream).await.expect("every page fits");
    backward.reverse();
    assert_eq!(backward, forward);

    // 40 KiB is over a page and answers in 57 KB; 80 KiB never fits.
    append(&store, &[sized(40_960)]).await;
    assert_eq!(log(&store).await.len(), 21);
    append(&store, &[sized(81_920)]).await;
    let stream = NeonReadStream::unsent(&store, &Query::all(), ReadOptions::new());
    let refused = collect(stream).await;
    assert!(
        matches!(refused, Err(NeonError::ResponseTooLarge { .. })),
        "the read says it could not go on: {:?}",
        refused.map(|events| events.len())
    );
}
