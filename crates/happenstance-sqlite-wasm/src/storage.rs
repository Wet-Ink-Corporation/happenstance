//! The browser's origin-private file system, as somewhere to keep a log.

use rusqlite::{Connection, OpenFlags};
use sqlite_wasm_rs::WasmOsCallback;
use sqlite_wasm_vfs::sahpool::{OpfsSAHError, OpfsSAHPoolCfgBuilder, install};

use crate::error::{BrowserEventStoreError, BrowserProjectionStoreError};
use crate::event_store::BrowserEventStore;
use crate::projection_store::BrowserProjectionStore;

/// The name SQLite knows this storage by, and the directory it uses. Both are
/// this crate's own, so that an application's other SQLite files do not meet
/// them.
const VFS: &str = "happenstance";
const DIRECTORY: &str = ".happenstance";

/// Files that stay after the page is closed, private to this site.
///
/// **It works in a dedicated worker only**, and one worker at a time may hold
/// it. It is held until the worker ends, so a second tab on the same site is
/// refused for as long as the first is open. An application open in two tabs
/// has to send the second one's work to the first.
///
/// A browser may still clear a site's storage when the disk fills up, unless
/// the page has asked it not to with `navigator.storage.persist()`.
#[derive(Debug)]
pub struct OriginStorage {
    /// Only [`take`](Self::take) makes one, so holding it proves that the
    /// storage is there to open.
    _taken: (),
}

impl OriginStorage {
    /// Takes the storage for this worker.
    ///
    /// Taking it again in the same worker succeeds and changes nothing.
    ///
    /// # Errors
    ///
    /// [`InUse`](OriginStorageError::InUse) if another tab or worker has it, and
    /// [`Unsupported`](OriginStorageError::Unsupported) outside a dedicated
    /// worker or in a browser without it.
    pub async fn take() -> Result<Self, OriginStorageError> {
        let options = OpfsSAHPoolCfgBuilder::new()
            .vfs_name(VFS)
            .directory(DIRECTORY)
            .build();
        // `false`: SQLite's default stays the in-memory storage, so nothing else
        // the application opens lands in this directory.
        install::<WasmOsCallback>(&options, false)
            .await
            .map_err(OriginStorageError::from_pool)?;
        Ok(Self { _taken: () })
    }

    /// Opens the log called `name`, creating it if there is none.
    ///
    /// There is room for three databases. Each takes two files, itself and
    /// SQLite's rollback journal, and the storage sets six aside.
    ///
    /// # Errors
    ///
    /// SQLite failed, or the file is at a version this build does not read.
    pub fn open(&self, name: &str) -> Result<BrowserEventStore, BrowserEventStoreError> {
        BrowserEventStore::new(self.connect(name)?)
    }

    /// Opens the read models called `name`, creating the file if there is none.
    ///
    /// The name may be the log's. Both are then in one file, and take one of the
    /// three places.
    ///
    /// # Errors
    ///
    /// SQLite failed, or the file is at a version this build does not read.
    pub fn open_projections(
        &self,
        name: &str,
    ) -> Result<BrowserProjectionStore, BrowserProjectionStoreError> {
        BrowserProjectionStore::new(self.connect(name)?)
    }

    /// Opens a plain connection onto the file called `name`, creating it if
    /// there is none.
    ///
    /// This is how an application creates the tables its read models need, and
    /// how it queries them. **End every transaction before the next `.await`**:
    /// while one is open, a store on the same file cannot write.
    ///
    /// # Errors
    ///
    /// SQLite failed.
    pub fn connect(&self, name: &str) -> rusqlite::Result<Connection> {
        // Without `SQLITE_OPEN_URI`, which `rusqlite` turns on by default: a
        // name with a `?` in it is a name.
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE;
        Connection::open_with_flags_and_vfs(name, flags, VFS)
    }
}

/// Why the storage could not be taken.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OriginStorageError {
    /// Another tab or worker on this site holds it. It is free again when that
    /// one closes.
    #[error("another tab or worker holds this site's storage")]
    InUse(#[source] OpfsSAHError),

    /// The browser does not have it, the page is not served over HTTPS, or this
    /// is not a dedicated worker.
    #[error("the origin-private file system is not available here")]
    Unsupported,

    /// The browser refused for another reason, such as a full disk.
    #[error("the browser's storage failed")]
    Failed(#[source] OpfsSAHError),
}

impl OriginStorageError {
    fn from_pool(error: OpfsSAHError) -> Self {
        match error {
            OpfsSAHError::NotSupported => Self::Unsupported,
            // The name of the exception a browser throws when a file already
            // has a synchronous handle. The pool puts it first in the message.
            OpfsSAHError::Opfs { ref message, .. }
                if message.starts_with("NoModificationAllowedError") =>
            {
                Self::InUse(error)
            }
            error => Self::Failed(error),
        }
    }
}
