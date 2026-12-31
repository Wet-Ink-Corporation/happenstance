//! The browser's origin-private file system, as somewhere to keep a log.

use rusqlite::{Connection, OpenFlags};
use sqlite_wasm_rs::WasmOsCallback;
use sqlite_wasm_vfs::sahpool::{OpfsSAHError, OpfsSAHPoolCfgBuilder, install};

use crate::error::{BrowserEventStoreError, BrowserProjectionStoreError};
use crate::event_store::BrowserEventStore;
use crate::name::is_a_file;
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
    /// There is room for five files of any kind. The storage sets six aside, and
    /// a commit needs one for SQLite's rollback journal while it runs.
    ///
    /// **A name is taken for good.** Nothing here deletes a file, and only
    /// clearing the site's storage gives its place back, which deletes the log as
    /// well. So do not put a version in the name.
    ///
    /// # Errors
    ///
    /// SQLite failed, the file is at a version this build does not read, or
    /// another store was at work
    /// ([`Reentered`](BrowserEventStoreError::Reentered)). A name that SQLite
    /// would open in memory is refused with
    /// [`InvalidPath`](rusqlite::Error::InvalidPath): an empty one, `:memory:`,
    /// and one that starts with `file:`.
    pub fn open(&self, name: &str) -> Result<BrowserEventStore, BrowserEventStoreError> {
        BrowserEventStore::open(|| connect(name))
    }

    /// Opens the read models called `name`, creating the file if there is none.
    ///
    /// The name may be the log's. Both are then in one file, and take one of the
    /// five places. To build a read model again, use
    /// [`reset`](happenstance_core::ProjectionStore::reset) and keep the name.
    ///
    /// # Errors
    ///
    /// As for [`open`](Self::open).
    pub fn open_projections(
        &self,
        name: &str,
    ) -> Result<BrowserProjectionStore, BrowserProjectionStoreError> {
        BrowserProjectionStore::open(|| connect(name))
    }
}

/// Opens one more connection onto a file.
///
/// Not public. The storage has no locks between connections, so one that an
/// application held a transaction open on would let a store write in the middle
/// of it.
fn connect(name: &str) -> rusqlite::Result<Connection> {
    if !is_a_file(name) {
        return Err(rusqlite::Error::InvalidPath(name.into()));
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE;
    Connection::open_with_flags_and_vfs(name, flags, VFS)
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
