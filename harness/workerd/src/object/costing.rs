//! The `/read-cost/...` routes: the adapter half of what `worker.mjs` meters.
//!
//! `migrate` creates the schema, `watermark` answers how many origins the
//! store's watermark names, `read/<shape>[?backwards]` drains one read,
//! `append/<shape>[?after=<position>]` appends one event behind a guard, and
//! `batch?events=<n>&tags=<k>` appends `n` events with `k` tags each (#563).
//! Bodies are one word or one number. Status codes: 200 done, 400 a bad
//! parameter, 404 an unknown route or shape, 500 a harness fault.

use happenstance_cloudflare::happenstance_sync::IngestStore;
use happenstance_cloudflare::worker::worker_sys::DurableObjectState;
use happenstance_cloudflare::{CloudflareEventStore, CloudflareIngestStore, SqlStorage};
use happenstance_core::SequencePosition;
use worker::{Request, Response, Result, State};

use crate::projection::beside::metered_save;
use crate::read_cost::{self, Shape};

/// The object-side context a cost request runs in.
#[derive(Debug)]
pub(super) struct Costing<'a> {
    pub(super) state: &'a State,
    /// The same JavaScript object as `state`, the type the ingest store's
    /// published constructors take.
    pub(super) object_state: &'a DurableObjectState,
}

impl Costing<'_> {
    /// How many origins the watermark names (#666).
    async fn watermark(&self) -> Result<Response> {
        let read = match CloudflareIngestStore::from_object_state(self.object_state) {
            Ok(store) => store.watermark().await,
            Err(err) => Err(err),
        };
        match read {
            Ok(watermark) => Response::ok(watermark.len().to_string()),
            Err(err) => Response::error(err.to_string(), 500),
        }
    }

    /// `migrate`, `watermark`, `batch`, `read/<shape>` or `append/<shape>`.
    pub(super) async fn run(&self, route: &str, req: &Request) -> Result<Response> {
        let store = CloudflareEventStore::new(SqlStorage::from_state(self.state));
        let (action, shape) = match route.split_once('/') {
            None if route == "migrate" => {
                return match store.migrate() {
                    Ok(()) => Response::ok("migrated"),
                    Err(err) => Response::error(err.to_string(), 500),
                };
            }
            None if route == "watermark" => return self.watermark().await,
            None if route == "batch" => return batch(&store, req).await,
            None if route == "save" => {
                let with_view = req.url()?.query_pairs().any(|(key, _)| key == "view");
                metered_save(self.state, with_view)?;
                return Response::ok("saved");
            }
            Some((action, shape)) => (action, shape),
            None => return Response::error(format!("no read-cost route {route}"), 404),
        };
        let shape: Shape = match shape.parse() {
            Ok(shape) => shape,
            Err(unknown) => return Response::error(format!("{unknown}"), 404),
        };
        let url = req.url()?;
        let answer = match action {
            "read" => {
                let backwards = url.query_pairs().any(|(key, _)| key == "backwards");
                read_cost::read(&store, shape, backwards)
                    .await
                    .map(|events| events.to_string())
            }
            "append" => {
                let after = url.query_pairs().find(|(key, _)| key == "after");
                let after = match after.map(|(_, value)| value.parse().map(SequencePosition::new)) {
                    None => None,
                    Some(Ok(Some(after))) => Some(after),
                    Some(_) => return Response::error("after= is not a position", 400),
                };
                read_cost::guarded_append(&store, shape, after)
                    .await
                    .map(|landed| if landed { "landed" } else { "violated" }.to_owned())
            }
            other => return Response::error(format!("no read-cost action {other}"), 404),
        };
        match answer {
            Ok(answer) => Response::ok(answer),
            Err(err) => Response::error(err.to_string(), 500),
        }
    }
}

/// `batch?events=<n>&tags=<k>`: one append of `n` events, `k` tags on each.
async fn batch(store: &CloudflareEventStore, req: &Request) -> Result<Response> {
    let url = req.url()?;
    let count = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .and_then(|(_, value)| value.parse::<usize>().ok())
    };
    let (Some(events), Some(tags)) = (count("events"), count("tags")) else {
        return Response::error("events= and tags= must be numbers", 400);
    };
    match read_cost::append_batch(store, events, tags).await {
        Ok(()) => Response::ok(events.to_string()),
        Err(err) => Response::error(err.to_string(), 500),
    }
}
