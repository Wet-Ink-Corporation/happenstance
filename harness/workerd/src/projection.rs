//! The projection store on `workerd` (#453): every rule of
//! `for_each_projection_store_rule!`, run against `CloudflareProjectionStore`
//! inside the object, through `/projection-rules` and `/projection-rule/<name>`.
//!
//! The Node shim's `transactionSync` is a model the adapter's tests install. Here
//! each commit is the runtime's own. The [`cases`] beside the family are what no
//! rule asks: that the store nests inside the caller's transaction, that a commit
//! outlives the instance that made it, and that the runtime refuses a statement
//! with the wrong number of values.
//!
//! The guard against a bespoke emitter dropping rules is [`crate::dispatch`]'s:
//! [`rule_names`] expands the enumeration through a callback of its own, so a rule
//! missing from the `match` answers [`Dispatched::Unknown`].

use core::cell::Cell;
use core::future::{Future, ready};

use happenstance_cloudflare::projection_store::{
    CloudflareProjectionStore, CloudflareProjectionStoreError,
};
use happenstance_cloudflare::worker::State;
use happenstance_cloudflare::{SqlStorage, TableNamespace};
use happenstance_core::ProjectionId;
use happenstance_testkit::{Capability, ProjectionFixture, Reopened, RuleOutcome};

use crate::dispatch::{DECLENSIONS, Dispatched, namespace_pool};
use crate::fixture::HarnessFaults;

pub mod beside;
pub mod cases;

/// The text the armed commit fault raises, so a failure names its cause.
pub const COMMIT_FAULT_TEXT: &str =
    "happenstance conformance fault: the checkpoint row is refused inside the commit";

/// One set of projection tables inside the object, under its own namespace.
#[derive(Debug, Clone)]
pub struct WorkerdProjectionFixture<'a> {
    state: &'a State,
    namespace: TableNamespace,
    /// A store over the namespace, handed out when a later one cannot be built.
    migrated: CloudflareProjectionStore,
    faults: &'a HarnessFaults,
}

impl<'a> WorkerdProjectionFixture<'a> {
    /// Migrates `namespace`'s projection tables.
    ///
    /// # Errors
    ///
    /// The adapter's error, from its constructor or its migration.
    pub fn open(
        state: &'a State,
        namespace: TableNamespace,
        faults: &'a HarnessFaults,
    ) -> Result<Self, CloudflareProjectionStoreError> {
        let migrated =
            CloudflareProjectionStore::namespaced_from_object_state(state.as_raw(), &namespace)?;
        migrated.migrate()?;
        Ok(Self {
            state,
            namespace,
            migrated,
            faults,
        })
    }

    /// One more store over the namespace, built from the object's state.
    fn fresh(&self) -> CloudflareProjectionStore {
        CloudflareProjectionStore::namespaced_from_object_state(
            self.state.as_raw(),
            &self.namespace,
        )
        .unwrap_or_else(|error| {
            self.faults.record(format!("connecting: {error}"));
            // An alias of the store `open` built, which exists.
            self.migrated.clone()
        })
    }
}

impl ProjectionFixture for WorkerdProjectionFixture<'_> {
    type Store = CloudflareProjectionStore;

    const SECOND_HANDLE: Capability = Capability::SUPPORTED;

    /// The store's own mark, read inside `reset`'s transaction.
    const RESET_REFUSAL: Capability = Capability::SUPPORTED;

    /// A trigger on the checkpoint table, which fires after the read model's
    /// rows are written.
    const COMMIT_FAULT: Capability = Capability::SUPPORTED;

    /// The medium is the object's SQLite database, and the store keeps nothing
    /// about it in memory: each `connect` builds one from the object's state. A
    /// rule runs inside one request, so it cannot evict the object it runs in;
    /// [`cases::Case::Survived`] is the same claim across a real eviction.
    const REOPEN: Capability = Capability::SUPPORTED;

    fn connect(&self) -> impl Future<Output = Self::Store> {
        ready(self.fresh())
    }

    async fn reopen(&self) -> Reopened {
        Reopened::Discarded
    }

    /// Both triggers, because the checkpoint write is an upsert.
    fn arm_commit_fault(&self) -> impl Future<Output = ()> {
        let sql = SqlStorage::from_state(self.state);
        let namespace = self.namespace.as_str();
        for event in ["INSERT", "UPDATE"] {
            let armed = sql.exec(
                &format!(
                    "CREATE TRIGGER {namespace}_commit_fault_{event} \
                     BEFORE {event} ON {namespace}_projection_checkpoint \
                     BEGIN SELECT RAISE(ABORT, '{COMMIT_FAULT_TEXT}'); END"
                ),
                &[],
            );
            if let Err(error) = armed {
                self.faults
                    .record(format!("arming the commit fault: {error}"));
            }
        }
        ready(())
    }

    /// Through a fresh store, so the mark has to reach the one the rule resets
    /// through.
    fn protect_from_reset(&self, id: &ProjectionId) -> impl Future<Output = ()> {
        if let Err(error) = self.fresh().protect_from_reset(id) {
            self.faults.record(format!("protecting {id}: {error}"));
        }
        ready(())
    }
}

/// Every name the runner must run.
#[must_use]
pub fn rule_names() -> Vec<&'static str> {
    let mut names =
        happenstance_testkit::for_each_projection_store_rule!(happenstance_testkit::__rule_names)
            .to_vec();
    names.push(DECLENSIONS);
    names
}

/// Runs the projection rule called `rule` inside the object whose state is
/// `state`.
///
/// A failing assertion panics, as [`crate::dispatch::run`]'s does. A fixture that
/// cannot be opened is a harness fault: a pre-flight one is opened first, and
/// stands in for a later one that fails, because the opener cannot fail by
/// signature.
pub async fn run(state: &State, rule: &str) -> Dispatched {
    let faults = HarnessFaults::default();
    let pool = match namespace_pool() {
        Ok(pool) => pool,
        Err(err) => return Dispatched::HarnessFault(vec![format!("namespace pool: {err}")]),
    };
    let Some((spare, pool)) = pool.split_last() else {
        return Dispatched::HarnessFault(vec!["the namespace pool is empty".to_owned()]);
    };
    // The fixture stores its namespace, so it gets its own copy (H-08).
    let preflight = match WorkerdProjectionFixture::open(state, spare.clone(), &faults) {
        Ok(fixture) => fixture,
        Err(err) => {
            return Dispatched::HarnessFault(vec![format!("the pre-flight fixture: {err}")]);
        }
    };
    let opened = Cell::new(0_usize);
    let faults_ref = &faults;
    let preflight_ref = &preflight;
    let open = async || {
        let index = opened.get();
        opened.set(index.saturating_add(1));
        let fixture = pool
            .get(index)
            .ok_or_else(|| format!("a rule opened more than {} fixtures", pool.len()))
            .and_then(|namespace| {
                WorkerdProjectionFixture::open(state, namespace.clone(), faults_ref)
                    .map_err(|err| err.to_string())
            });
        fixture.unwrap_or_else(|fault| {
            // Logged as well as recorded, for `crate::dispatch::run`'s reason.
            worker::console_error!("{fault}");
            faults_ref.record(fault);
            preflight_ref.clone()
        })
    };

    macro_rules! emit_projection_dispatch {
        ($($name:ident),* $(,)?) => {
            match rule {
                $(
                    ::core::stringify!($name) => Some(
                        happenstance_testkit::__private::projection_rules::$name(open).await,
                    ),
                )*
                DECLENSIONS => {
                    happenstance_testkit::__private::assert_projection_declensions_are_stated(open);
                    Some(RuleOutcome::Ran)
                }
                _ => None,
            }
        };
    }

    let outcome = happenstance_testkit::for_each_projection_store_rule!(emit_projection_dispatch);

    let recorded = faults.take();
    match outcome {
        None => Dispatched::Unknown,
        // A verdict over a broken fixture says nothing about the adapter.
        Some(_) if !recorded.is_empty() => Dispatched::HarnessFault(recorded),
        Some(outcome) => outcome
            .skip_line(rule)
            .map_or(Dispatched::Ran, Dispatched::Skipped),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::rule_names;

    /// The runner names one object per rule from these.
    #[test]
    fn the_names_are_the_projection_enumeration_plus_the_declension_check() {
        let names = rule_names();
        let enumerated = happenstance_testkit::for_each_projection_store_rule!(
            happenstance_testkit::__rule_names
        );
        let distinct: BTreeSet<_> = names.iter().collect();
        assert_eq!(distinct.len(), names.len(), "no name appears twice");
        assert_eq!(names.len(), enumerated.len() + 1);
        assert!(enumerated.iter().all(|rule| names.contains(rule)));
    }
}
