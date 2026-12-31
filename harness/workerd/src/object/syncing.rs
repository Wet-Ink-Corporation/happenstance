//! The object as a sync peer over HTTP (#130), mounted as an application
//! mounts it, over the object's own unprefixed log; and `/sync-reset`, which
//! empties the object.
//!
//! Each sync request migrates the log first (a no-op once it exists, and what
//! mints the identity on the first request after a reset), builds the ingest
//! store from the object's state with the published constructor, and hands
//! the request to `serve_sync_request`. A failure to do either answers the
//! status its class maps to, as a refusal from the peer would.
//!
//! Two mounts serve the one log, each under the limits its clients declare
//! for the far side: the four wire messages carry no limits (ADR-0097), so
//! both ends are configured alike. `/sync/pull` and `/sync/push` declare
//! `PeerLimits::minimum`, which every client of them declares.
//! `/sync-wide/pull` and `/sync-wide/push` declare
//! [`wide_limits`](crate::sync_mount::wide_limits), the only limits under which
//! a push can carry more than Cloudflare's tags-per-call ceiling (VT-36).

use happenstance_cloudflare::happenstance_sync::{Classify, PeerLimits, StoreSyncPeer};
use happenstance_cloudflare::sync_http::{
    SYNC_PATH_PREFIX, serve_sync_request, status_for, sync_route,
};
use happenstance_cloudflare::worker::worker_sys::DurableObjectState;
use happenstance_cloudflare::{
    CloudflareEventStore, CloudflareEventStoreError, CloudflareIngestStore, SqlStorage,
};
use happenstance_core::SequencePosition;
use worker::{Request, Response, Result, State};

use crate::pull_memory::{self, linear_memory};
use crate::push_memory;

/// The object-side context a sync request runs in.
#[derive(Debug)]
pub(super) struct Syncing<'a> {
    pub(super) state: &'a State,
    /// The same JavaScript object as `state`, the type the ingest store's
    /// published constructors take.
    pub(super) object_state: &'a DurableObjectState,
}

impl Syncing<'_> {
    /// `pull` or `push` under a mount, `rest` being the path after it, served
    /// under the mount's `limits`; 404 for anything else.
    ///
    /// `rest` is read through `sync_route`, so the published crate's table
    /// stays the only one naming the routes.
    pub(super) async fn serve(
        &self,
        request: Request,
        rest: &str,
        limits: PeerLimits,
    ) -> Result<Response> {
        let Some(route) = sync_route(&format!("{SYNC_PATH_PREFIX}{rest}")) else {
            return Response::error(format!("no sync route {}", request.path()), 404);
        };
        let store = match self.open() {
            Ok(store) => store,
            Err(error) => return Response::error(error.to_string(), status_for(error.class())),
        };
        // Two handles onto one store: a clone is two `Rc` bumps.
        let peer = StoreSyncPeer::with_limits(store.clone(), store, limits);
        serve_sync_request(&peer, route, request).await
    }

    /// The object's own log, migrated.
    fn open(&self) -> core::result::Result<CloudflareIngestStore, CloudflareEventStoreError> {
        CloudflareEventStore::new(SqlStorage::from_state(self.state)).migrate()?;
        CloudflareIngestStore::from_object_state(self.object_state)
    }

    /// `/pull-memory/seed?events=<n>` and `/pull-memory/pull`: the log and the
    /// pull that `test/pull-memory.test.ts` measures (#566).
    pub(super) async fn pull_memory(&self, route: &str, request: &Request) -> Result<Response> {
        let store = match self.open() {
            Ok(store) => store,
            Err(error) => return Response::error(error.to_string(), 500),
        };
        let answered = match route {
            "seed" => {
                let url = request.url()?;
                let events = url.query_pairs().find(|(key, _)| key == "events");
                let Some(Ok(events)) = events.map(|(_, value)| value.parse()) else {
                    return Response::error("events= is not a count", 400);
                };
                pull_memory::seed(&store, events)
                    .await
                    .map(|()| "seeded".to_owned())
            }
            "pull" => pull_memory::pull(&store).await.map(|pulled| {
                format!(
                    r#"{{"grew":{},"events":{},"payload":{}}}"#,
                    pulled.grew, pulled.events, pulled.payload
                )
            }),
            other => return Response::error(format!("no pull-memory route {other}"), 404),
        };
        match answered {
            Ok(body) => Response::ok(body),
            Err(fault) => Response::error(fault.to_string(), 500),
        }
    }

    /// `/push-memory/one/<position>/<tags>/<tag length>`, a push of one event's
    /// bytes, or of none at position 0; and `/push-memory/push/<batch bytes>`,
    /// the request's body served as a push to a peer of
    /// [`PeerLimits::minimum`] with that `max_batch_bytes`, with how far the
    /// instance's memory grew in `x-grew`. `test/push-memory.test.ts` joins the
    /// first into the second (#591).
    pub(super) async fn push_memory(&self, route: &str, request: Request) -> Result<Response> {
        let mut segments = route.split('/');
        let kind = segments.next();
        let numbers: core::result::Result<Vec<usize>, _> = segments.map(str::parse).collect();
        match (kind, numbers.as_deref()) {
            (Some("one"), Ok(&[position, tags, tag_len])) => {
                let position = u64::try_from(position).ok().and_then(SequencePosition::new);
                match push_memory::one(position, tags, tag_len).await {
                    Ok(body) => Response::from_bytes(body),
                    Err(fault) => Response::error(fault.to_string(), 500),
                }
            }
            (Some("push"), Ok(&[batch_bytes])) => {
                let mut limits = PeerLimits::minimum();
                limits.max_batch_bytes = batch_bytes;
                let before = linear_memory();
                let mut response = self.serve(request, "push", limits).await?;
                let grew = linear_memory().saturating_sub(before);
                response.headers_mut().set("x-grew", &grew.to_string())?;
                Ok(response)
            }
            _ => Response::error(format!("no push-memory route {route}"), 404),
        }
    }

    /// `/sync-reset`: every row of the object's storage, gone. The next sync
    /// request migrates a fresh log under a fresh identity, which is how a
    /// restore to nothing looks to a peer.
    pub(super) async fn reset(&self) -> Result<Response> {
        self.state.storage().delete_all().await?;
        Response::ok("reset")
    }
}
