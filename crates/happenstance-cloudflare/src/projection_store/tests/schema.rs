//! Construction, migration and the tables a namespace keeps apart.

use wasm_bindgen_test::wasm_bindgen_test;

use super::{
    Authority, Checkpoint, CloudflareProjectionStore, CloudflareProjectionStoreError, at, connect,
    id, live, object, open,
};
use crate::host::DurableObjectHost;
use crate::namespace::TableNamespace;

/// `migrate` a second time changes nothing, through any handle.
#[wasm_bindgen_test]
fn migrating_again_keeps_the_checkpoint() {
    let (host, _sql, store) = open();
    store
        .commit_sync(store.batch(), &id(), at(4), Authority::Live)
        .expect("the commit lands");

    let again = connect(&host);
    again.migrate().expect("the schema is already there");

    assert_eq!(again.checkpoint_sync(&id()).expect("it reads"), live(4));
}

/// One projection id in two namespaces is two projections, and the unprefixed
/// store sees neither.
#[wasm_bindgen_test]
fn namespaces_share_no_checkpoint_and_no_protection() {
    let (host, _sql) = object();
    let namespaced = |name: &str| {
        let namespace = TableNamespace::new(name).expect("a valid namespace");
        let store = CloudflareProjectionStore::namespaced_from_object_state(
            &host.object_state(),
            &namespace,
        )
        .expect("the model's transactionSync is installed");
        store.migrate().expect("the namespace's schema applies");
        store
    };
    let (left, right, plain) = (namespaced("left"), namespaced("right"), connect(&host));
    plain.migrate().expect("the schema applies");

    left.commit_sync(left.batch(), &id(), at(4), Authority::Rebuilding)
        .expect("the commit lands");
    left.protect_from_reset(&id()).expect("the mark is written");

    assert_eq!(
        left.checkpoint_sync(&id()).expect("it reads"),
        Checkpoint::Rebuilding { through: at(4) }
    );
    for other in [&right, &plain] {
        assert_eq!(
            other.checkpoint_sync(&id()).expect("it reads"),
            Checkpoint::NeverRun
        );
        assert!(!other.is_protected_from_reset(&id()).expect("it reads"));
    }
}

/// An object that cannot transact yields no store, rather than one that commits
/// in two halves.
#[wasm_bindgen_test]
fn a_storage_without_transaction_sync_yields_no_store() {
    // The bare shim: no model installed.
    let host = DurableObjectHost::new();
    let refused = CloudflareProjectionStore::from_object_state(&host.object_state());
    assert!(
        matches!(refused, Err(CloudflareProjectionStoreError::Sql(_))),
        "{refused:?}"
    );
}
