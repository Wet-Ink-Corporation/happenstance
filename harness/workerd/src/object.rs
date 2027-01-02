//! The Durable Object class.
//!
//! The Worker's entry point is `worker.mjs`, in JavaScript. A failing rule traps
//! the wasm instance, and any Rust awaiting that instance traps with it; an entry
//! point that owns no wasm outlives the trap and reports the object's error.
//!
//! The class is `pub(crate)` inside a private module, and that is load-bearing:
//! `#[durable_object]` generates `pub` methods with no documentation, and the
//! workspace denies `missing_docs`. An item unreachable
//! from the crate root is not public API, so the lint has nothing to say —
//! without an `#[allow]` and without touching the lint table. `wasm-bindgen`
//! exports the class to JavaScript whatever its Rust visibility.

mod backing_up;
mod costing;
mod idling;
mod ingesting;
mod projecting;
mod reminting;
mod replaying;
mod restarts;
mod soaking;
mod syncing;

use core::cell::{OnceCell, RefCell};

use happenstance_cloudflare::happenstance_sync::PeerLimits;
use happenstance_sync::backup::BackupFile;
use worker::{
    DurableObject, Env, Request, Response, Result, State, WebSocket, WebSocketIncomingMessage,
    WebSocketPair, durable_object, wasm_bindgen,
};

use crate::append_in_transaction::{Subject, Verdict, a_later_error_removes_the_events};
use crate::dispatch::{self, Dispatched};
use crate::idle::IdleHold;
use crate::incarnation::Incarnation;
use crate::{ingest, probe, projection, sync_mount, sync_peer, write_group};

/// One Durable Object per rule: the runner names each object after the rule it
/// runs, so every rule starts from empty storage.
#[durable_object]
#[derive(Debug)]
pub(crate) struct ConformanceObject {
    /// `State::as_raw` lends the raw state the ingest store's published
    /// constructors take.
    state: State,
    /// Minted in `new`, so a new construction answers with a new one.
    incarnation: Incarnation,
    /// The store a cross-restart rule runs against, opened by the first
    /// restart request this instance serves. A `OnceCell` because it is set
    /// once per instance and only read after, so a shared reference to it may
    /// live across an `await` without any borrow flag to hold.
    held: OnceCell<restarts::Held>,
    /// The store, and maybe a parked stream, an idle object holds between
    /// `/idle/arm` and `/idle/release` (#262 item 2). Instance state on
    /// purpose: whether holding it keeps the instance alive is what is
    /// measured. A `RefCell` because a release takes it back out through
    /// `&self`; every borrow is a `try_borrow_mut` with nothing awaited under
    /// it.
    idle: RefCell<Option<IdleHold>>,
    /// The backup files `/backup/check` took, which `/backup/restore?checked`
    /// then restores: a file is sent once to be checked and once to be read.
    checked: RefCell<Vec<BackupFile>>,
    /// What a `/replay/...?alone` takes, so one goes at a time.
    turn: replaying::Turn,
}

/// The global `worker.mjs` installs to hear about a panic.
const PANIC_RELAY: &str = "__harnessPanic";

/// Hands every panic's message to JavaScript before the instance traps.
///
/// A failing rule fails by panicking, as it does under every emitter. Under
/// `panic = "abort"` the panic traps the wasm instance inside a microtask, so the
/// promise the request is waiting on never settles: without this, a red rule
/// reads as a request timeout a minute later, with the assertion only in a log.
/// The hook runs *before* the trap, while JavaScript can still be called, and
/// `worker.mjs` races each request against the relay so the request rejects at
/// once with the assertion's own text.
///
/// Replaces both of `worker` 0.10's own handlers rather than chaining to them.
/// Its panic hook and its abort handler each call the runtime's `abortIsolate`,
/// which is right for an application and wrong here: local `workerd` exits, so
/// one red rule would take its own report and every later test with it. In their
/// place [`rebuild_instance`] asks for a fresh instance, which the next *new*
/// object runs on. `test/failing-rule.test.ts` holds both halves. An object built
/// before the trap stays dead, where `worker-build` 0.8.5's shim rebuilt it too:
/// calling one ends local `workerd`, so a rule must not share its object with one
/// that can fail before it.
///
/// Installed once per wasm instance. A trap discards the instance, and the first
/// object built on the fresh one installs it again.
fn relay_panics() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        wasm_bindgen::handler::set_on_abort(rebuild_instance);
        std::panic::set_hook(Box::new(|info| {
            worker::console_error!("{info}");
            let relay = worker::js_sys::Reflect::get(
                &worker::js_sys::global(),
                &wasm_bindgen::JsValue::from_str(PANIC_RELAY),
            );
            if let Ok(relay) = relay
                && let Ok(relay) = wasm_bindgen::JsCast::dyn_into::<worker::js_sys::Function>(relay)
            {
                // A relay that throws leaves the request to time out, which is
                // where it would have been without one; there is nowhere else to
                // report it from inside a panic hook.
                if let Err(thrown) =
                    relay.call1(&wasm_bindgen::JsValue::NULL, &info.to_string().into())
                {
                    worker::console_error!("the panic relay threw: {thrown:?}");
                }
            }
        }));
    });
}

/// Has the next call into Rust run on a fresh wasm instance.
///
/// The abort handler: it runs after any trap, a panic's included, and so covers
/// one that no panic hook sees, such as exhausted memory. Only from here, not from
/// the panic hook, because the trap that follows the hook marks the instance dead
/// and would overwrite the request.
fn rebuild_instance() {
    wasm_bindgen::handler::schedule_reinit();
}

impl DurableObject for ConformanceObject {
    fn new(state: State, _env: Env) -> Self {
        relay_panics();
        Self {
            state,
            incarnation: Incarnation::mint(),
            held: OnceCell::new(),
            idle: RefCell::new(None),
            checked: RefCell::new(Vec::new()),
            turn: replaying::Turn::default(),
        }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        let path = req.path();
        let mut segments = path.trim_start_matches('/').splitn(2, '/');
        match (segments.next(), segments.next()) {
            (Some("rules"), None) => listed(&dispatch::rule_names()),
            (Some("ingest-rules"), None) => listed(&ingest::dispatch::rule_names()),
            (Some("write-group-rules"), None) => listed(&write_group::rule_names()),
            (Some("sync-peer-rules"), None) => listed(&sync_peer::rule_names()),
            (Some("projection-rules"), None) => listed(&projection::rule_names()),
            (Some(route @ ("projection-rule" | "projection-case")), Some(name)) => {
                self.projecting().run(route, name).await
            }
            (Some("replay"), Some(route)) => {
                replaying::run(&self.state, &self.turn, route, &req).await
            }
            (Some("sync"), Some(rest)) => {
                self.syncing().serve(req, rest, PeerLimits::minimum()).await
            }
            (Some("sync-wide"), Some(rest)) => {
                self.syncing()
                    .serve(req, rest, sync_mount::wide_limits())
                    .await
            }
            (Some("sync-reset"), None) => self.syncing().reset().await,
            (Some("pull-memory"), Some(route)) => self.syncing().pull_memory(route, &req).await,
            (Some("push-memory"), Some(route)) => self.syncing().push_memory(route, req).await,
            (Some("backup"), Some(route)) => self.backing_up().run(route, req).await,
            (
                Some(
                    route @ ("ingest-rule" | "ingest-ceiling" | "ingest-class" | "write-group-rule"
                    | "sync-peer-rule"),
                ),
                Some(arg),
            ) => {
                let ingesting = ingesting::Ingesting {
                    state: &self.state,
                    object_state: self.state.as_raw(),
                    incarnation: self.incarnation,
                };
                ingesting.run(route, arg, &req).await
            }
            (Some("rule"), Some(name)) => {
                let outcome = dispatch::run(&self.state, name).await;
                // A deployed object is billed for what it stores; a rule's log
                // is worthless once the rule has answered.
                self.state.storage().delete_all().await?;
                let mut response = answer(outcome)?;
                // The runner compares it with `/prime`'s to see the cold start.
                response
                    .headers_mut()
                    .set("x-incarnation", &self.incarnation.to_string())?;
                Ok(response)
            }
            (Some("prime"), None) => match dispatch::prime(&self.state) {
                Ok(()) => Response::ok(self.witness()),
                Err(fault) => Response::error(fault.to_string(), 500),
            },
            (Some("incarnation"), None) => Response::ok(self.witness()),
            (Some("restart"), Some("socket")) => self.accept_socket(),
            (Some("restart"), Some("registry")) => Response::ok(restarts::registry()),
            (Some("restart"), Some(route)) => match restarts::Route::parse(route) {
                Ok(route) => {
                    let instance = restarts::Instance {
                        state: &self.state,
                        incarnation: self.incarnation,
                        held: &self.held,
                    };
                    instance.run(route, req).await
                }
                Err(unknown) => Response::error(unknown.to_string(), 404),
            },
            (Some("idle"), Some(route)) => {
                let idle = idling::Idle {
                    state: &self.state,
                    witness: self.witness(),
                    slot: &self.idle,
                };
                idle.run(route, &req).await
            }
            (Some("read-cost"), Some(route)) => self.costing().run(route, &req).await,
            (Some("soak"), Some(route)) => soaking::run(&self.state, route, req).await,
            (Some("remint"), Some(route)) => {
                let remint = reminting::Remint {
                    state: &self.state,
                    incarnation: self.incarnation,
                    witness: self.witness(),
                };
                remint.run(route, req).await
            }
            (Some("append-in-transaction"), Some(name)) => {
                let Some(subject) = Subject::parse(name) else {
                    return Response::error(format!("no append subject {name}"), 404);
                };
                let verdict = a_later_error_removes_the_events(&self.state, subject).await?;
                self.state.storage().delete_all().await?;
                judged(verdict)
            }
            (Some("probe"), None) => self.probed().await,
            _ => Response::error(format!("no route {path}"), 404),
        }
    }

    /// Any message wakes the object; the reply names the instance that woke.
    async fn websocket_message(
        &self,
        ws: WebSocket,
        _message: WebSocketIncomingMessage,
    ) -> Result<()> {
        ws.send_with_str(format!("awake {}", self.witness()))
    }

    async fn websocket_close(
        &self,
        _ws: WebSocket,
        _code: usize,
        _reason: String,
        _was_clean: bool,
    ) -> Result<()> {
        // The runner closes its end when a cell is done; the runtime finishes
        // the close handshake, and there is nothing of this object's to release.
        Ok(())
    }

    async fn websocket_error(&self, _ws: WebSocket, error: worker::Error) -> Result<()> {
        worker::console_error!("a held WebSocket failed: {error}");
        Ok(())
    }
}

impl ConformanceObject {
    /// The statement limits' report, from storage it then clears.
    async fn probed(&self) -> Result<Response> {
        let sql = happenstance_cloudflare::SqlStorage::from_state(&self.state);
        let report = probe::report(&sql).await;
        self.state.storage().delete_all().await?;
        Response::ok(report)
    }

    /// The context `/sync/...` and `/sync-reset` run in.
    fn syncing(&self) -> syncing::Syncing<'_> {
        syncing::Syncing {
            state: &self.state,
            object_state: self.state.as_raw(),
        }
    }

    /// The context `/projection-rule/...` and `/projection-case/...` run in.
    fn projecting(&self) -> projecting::Projecting<'_> {
        projecting::Projecting {
            state: &self.state,
            incarnation: self.incarnation,
        }
    }

    /// The context `/read-cost/...` runs in.
    fn costing(&self) -> costing::Costing<'_> {
        costing::Costing {
            state: &self.state,
            object_state: self.state.as_raw(),
        }
    }

    /// The context `/backup/...` runs in.
    fn backing_up(&self) -> backing_up::BackingUp<'_> {
        backing_up::BackingUp {
            state: &self.state,
            object_state: self.state.as_raw(),
            checked: &self.checked,
        }
    }

    /// `instance=<nonce> wasm=<nonce>`: which construction answered, and in
    /// which wasm instance.
    fn witness(&self) -> String {
        format!(
            "instance={} wasm={}",
            self.incarnation,
            Incarnation::of_wasm_instance()
        )
    }

    /// Accepts a hibernatable WebSocket: the runtime, not this instance, holds
    /// it, so the object may hibernate with it open and is woken by its next
    /// message.
    fn accept_socket(&self) -> Result<Response> {
        let pair = WebSocketPair::new()?;
        self.state.accept_web_socket(&pair.server);
        Response::from_websocket(pair.client)
    }
}

/// A family's rule names, one to a line: what a runner iterates.
fn listed(names: &[&str]) -> Result<Response> {
    Response::ok(names.join("\n"))
}

fn judged(verdict: Verdict) -> Result<Response> {
    match verdict {
        Verdict::Holds => Response::ok("holds"),
        Verdict::Violated(why) => Response::error(why, 422),
    }
}

fn answer(outcome: Dispatched) -> Result<Response> {
    match outcome {
        Dispatched::Ran => Response::ok("ran"),
        Dispatched::Skipped(line) => Response::ok(format!("skipped\n{line}")),
        Dispatched::Unknown => Response::error("no such rule", 404),
        Dispatched::HarnessFault(faults) => Response::error(faults.join("\n"), 500),
        Dispatched::Violated(violation) => Response::error(format!("violated\n{violation}"), 422),
    }
}
