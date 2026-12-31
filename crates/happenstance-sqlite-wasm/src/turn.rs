//! Whose turn it is to use SQLite.

use std::cell::Cell;

thread_local! {
    static TAKEN: Cell<bool> = const { Cell::new(false) };
}

/// Held by one store while it works, so that no other one in the worker starts
/// in the middle.
///
/// Neither storage a browser has, its files or SQLite's own memory, has locks
/// between connections. A store that ran inside another's transaction, even to
/// read, would take that one's rollback journal for one left by a crash and undo
/// it, and the file could then be past reading.
///
/// **There is one turn to a thread, and not one to a file.** A store cannot tell
/// whether a connection it was given and another one are on the same file. No
/// store can leave its thread, so the thread is as far as it has to reach.
#[derive(Debug)]
pub(crate) struct Turn(());

impl Turn {
    /// Takes the turn until the answer is dropped. `None` if a store has it.
    pub(crate) fn take() -> Option<Self> {
        // `then` and not `then_some`, which would build a turn to throw away
        // when there is none to take, and dropping that would free this one.
        (!TAKEN.replace(true)).then(|| Self(()))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        TAKEN.set(false);
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use crate::{
        BrowserEventStore, BrowserEventStoreError, BrowserProjectionStore,
        BrowserProjectionStoreError,
    };

    fn connection() -> Connection {
        Connection::open_in_memory().expect("SQLite opens in memory")
    }

    /// Rejects stores that each guard their own connection only, and a turn
    /// that has to be handed from one store to the next. SQLite would keep them
    /// apart on the host, so the turn is all that this can look at.
    #[test]
    fn no_other_store_runs_while_the_connection_is_lent() {
        let log = BrowserEventStore::new(connection()).expect("the log opens");
        let models = BrowserProjectionStore::new(connection()).expect("the read models open");

        models
            .with_connection(|_| {
                assert!(matches!(
                    log.store_id(),
                    Err(BrowserEventStoreError::Reentered)
                ));
                // To make a connection creates the file, in one of five places
                // that nothing gives back.
                assert!(matches!(
                    BrowserEventStore::open(|| panic!("a refused call made a file")),
                    Err(BrowserEventStoreError::Reentered)
                ));
                assert!(matches!(
                    BrowserProjectionStore::open(|| panic!("a refused call made a file")),
                    Err(BrowserProjectionStoreError::Reentered)
                ));
                Ok(())
            })
            .expect("the work itself is fine");

        log.store_id().expect("the log's turn comes afterwards");

        assert!(matches!(
            BrowserEventStore::open(|| Err(rusqlite::Error::InvalidQuery)),
            Err(BrowserEventStoreError::Sqlite(_))
        ));
        log.store_id().expect("and after a store that did not open");
    }
}
