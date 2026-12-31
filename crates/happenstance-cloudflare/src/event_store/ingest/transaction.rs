//! The object's synchronous transaction, reached through `worker_sys`'s typed
//! `DurableObjectStorage::transaction_sync` binding (#556).
//!
//! **Not `worker::Storage::transaction_sync`, one layer up.** That method hands
//! back the closure's own `Err` whether or not the primitive threw, so a
//! primitive that swallowed the throw, and may have committed, reads as an
//! ordinary rollback. [`settle`] keeps the two apart. It also fixes the error at
//! `worker::Error`, which would flatten this module's typed refusals.
//!
//! The binding lives in `worker_sys`, so there is no `#[wasm_bindgen] extern`
//! block here, which would expand to `unsafe` in this crate (`host.rs`'s module
//! documentation).

use core::panic::AssertUnwindSafe;

use worker::wasm_bindgen::{JsCast, JsValue};
use worker::worker_sys::DurableObjectStorage;

use crate::event_store::CloudflareEventStoreError;
use crate::js::{JsHandle, JsThrow};
use crate::sql_storage::SqlError;

/// The property a Durable Object's storage carries its synchronous transaction
/// under.
const TRANSACTION_SYNC: &str = "transactionSync";

/// What the callback throws to make the primitive roll back. Never read back:
/// [`settle`] decides from the slot the callback filled, not from the value.
const ROLLED_BACK: &str = "happenstance: the ingest call failed, so its transaction rolls back";

/// What the callback throws if the primitive calls it a second time, rather
/// than running the body twice.
const CALLED_TWICE: &str = "happenstance: transactionSync called its callback twice";

/// The object's synchronous transaction: `storage.transactionSync`, checked
/// once.
///
/// Built only from a storage object that has the function, so "an ingest store
/// that cannot transact" is unrepresentable (API-02): there is no runtime
/// fallback to an untransacted write. The binding alone would not refuse one
/// until the first call.
///
/// `Clone` is an `Rc` bump, and aliases the same object.
#[derive(Debug, Clone)]
pub(super) struct Transactions {
    /// The storage object. A [`JsHandle`] rather than a bare
    /// `DurableObjectStorage`, which is `Send`: the `Rc` is what is not.
    storage: JsHandle,
}

impl Transactions {
    /// Checks that `storage` has a `transactionSync`.
    ///
    /// # Errors
    ///
    /// `Sql(SqlError::Thrown(..))` when reading the property throws, or when it
    /// is absent or not a function.
    pub(super) fn of(storage: JsHandle) -> Result<Self, CloudflareEventStoreError> {
        storage
            .property(TRANSACTION_SYNC)
            .map_err(SqlError::from)?
            .filter(|function| function.as_js().is_function())
            .ok_or_else(|| {
                SqlError::internal("this Durable Object's storage offers no transactionSync")
            })?;
        Ok(Self { storage })
    }

    /// Runs `body` as one transaction: committed when it returns `Ok`, rolled
    /// back when it returns `Err`.
    ///
    /// The binding takes `&mut dyn FnMut`, so the callback **borrows** `body` and
    /// the result slot for the length of the call: nothing is cloned, nothing is
    /// `'static` and no `Rc<RefCell<_>>` carries the result back (OWN-11).
    pub(super) fn run<T, R>(&self, body: impl FnOnce() -> Result<T, R>) -> Settled<T, R> {
        // An `Option`, so an `FnOnce` can sit inside the `FnMut` the binding
        // requires: a second call finds it taken and throws instead.
        let mut body = Some(body);
        let mut slot = None;
        let called = {
            // `&mut` is never `UnwindSafe`, which the binding asks for when an
            // application builds with `panic = "unwind"`. The assertion holds: a
            // body that unwinds leaves `body` taken and `slot` empty, and
            // `settle` reports that pair as a failure. What the body captures is
            // the store, whose `RefCell` guards release on the unwind, and the
            // throw rolls its rows back.
            let mut state = AssertUnwindSafe((&mut body, &mut slot));
            let mut callback = move || -> Result<JsValue, JsValue> {
                let (body, slot) = &mut *state;
                let body = body.take().ok_or_else(|| JsValue::from_str(CALLED_TWICE))?;
                let outcome = body();
                let commits = outcome.is_ok();
                **slot = Some(outcome);
                if commits {
                    Ok(JsValue::UNDEFINED)
                } else {
                    Err(JsValue::from_str(ROLLED_BACK))
                }
            };
            self.storage
                .as_js()
                .unchecked_ref::<DurableObjectStorage>()
                .transaction_sync(&mut callback)
                .map(drop)
                .map_err(JsHandle::new)
        };
        settle(called, slot)
    }
}

/// How one `transactionSync` call ended, every pairing named.
#[derive(Debug)]
pub(super) enum Settled<T, R> {
    /// The body returned `Ok` and the primitive returned normally.
    Committed(T),
    /// The body returned `Err` and the primitive rethrew.
    RolledBack(R),
    /// The primitive misbehaved: it never ran the callback, it threw after the
    /// callback returned `Ok` (a commit that failed), or it returned normally
    /// from a callback that threw.
    Primitive(CloudflareEventStoreError),
}

/// The mapping [`Transactions::run`] applies, pure so every pairing is testable
/// without a transaction.
///
/// It reads only the slot and whether the call threw, never the thrown value,
/// so a JavaScript value the platform rethrows as-is cannot be misread.
fn settle<T, R>(called: Result<(), JsHandle>, slot: Option<Result<T, R>>) -> Settled<T, R> {
    match (called, slot) {
        (Ok(()), Some(Ok(committed))) => Settled::Committed(committed),
        (Err(_), Some(Err(refused))) => Settled::RolledBack(refused),
        (Err(thrown), Some(Ok(_)) | None) => {
            Settled::Primitive(SqlError::Thrown(JsThrow::new(&thrown)).into())
        }
        (Ok(()), Some(Err(_))) => Settled::Primitive(
            SqlError::internal("transactionSync returned normally from a callback that threw")
                .into(),
        ),
        (Ok(()), None) => Settled::Primitive(
            SqlError::internal("transactionSync returned without calling its callback").into(),
        ),
    }
}

#[cfg(all(test, target_arch = "wasm32"))]
mod tests;
