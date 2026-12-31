//! Whose turn it is to use SQLite.

use std::cell::{BorrowMutError, RefCell, RefMut};
use std::rc::Rc;

/// Held by one store while it works, so that no other one it is shared with
/// starts in the middle.
///
/// The browser's storage has no locks between connections. A store that ran
/// inside another's transaction, even to read, would take that one's rollback
/// journal for one left by a crash and undo it, and the file could then be past
/// reading. So every store one worker opens there shares a single turn. A store
/// over a connection the application opened has a turn of its own.
#[derive(Debug, Clone, Default)]
pub(crate) struct Turn(Rc<RefCell<()>>);

impl Turn {
    /// Takes the turn until the answer is dropped.
    ///
    /// # Errors
    ///
    /// A store has it already.
    pub(crate) fn take(&self) -> Result<RefMut<'_, ()>, BorrowMutError> {
        self.0.try_borrow_mut()
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use super::Turn;
    use crate::{
        BrowserEventStore, BrowserEventStoreError, BrowserProjectionStore,
        BrowserProjectionStoreError,
    };

    fn connection() -> Connection {
        Connection::open_in_memory().expect("SQLite opens in memory")
    }

    /// Rejects stores that each guard their own connection only. SQLite would
    /// keep them apart on the host, so the turn is all that this can look at.
    #[test]
    fn no_other_store_runs_while_the_connection_is_lent() {
        let turn = Turn::default();
        let log = BrowserEventStore::open(connection(), turn.clone()).expect("the log opens");
        let models =
            BrowserProjectionStore::open(connection(), turn.clone()).expect("the read models open");

        models
            .with_connection(|_| {
                assert!(matches!(
                    log.store_id(),
                    Err(BrowserEventStoreError::Reentered)
                ));
                assert!(matches!(
                    BrowserEventStore::open(connection(), turn.clone()),
                    Err(BrowserEventStoreError::Reentered)
                ));
                assert!(matches!(
                    BrowserProjectionStore::open(connection(), turn.clone()),
                    Err(BrowserProjectionStoreError::Reentered)
                ));
                Ok(())
            })
            .expect("the work itself is fine");

        log.store_id().expect("the log's turn comes afterwards");
    }
}
