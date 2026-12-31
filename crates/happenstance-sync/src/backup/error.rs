//! Why a backup or a restore stopped.

use happenstance_core::{SequencePosition, StoreId};

use super::format::FILE_VERSION;
use crate::ingest::IngestError;

/// Why bytes are not a backup file this build can restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FileError {
    /// The first bytes are not a backup file's.
    #[error("this is not a happenstance backup file")]
    NotABackup,
    /// A newer build wrote it. Every later build reads it, so upgrade.
    #[error("this backup file is version {found}, and this build reads up to {FILE_VERSION}")]
    #[non_exhaustive]
    UnsupportedVersion {
        /// The version the file states.
        found: u16,
    },
    /// The file does not end the way a whole one does: it was cut short, or
    /// something was written after it.
    #[error("this backup file is incomplete")]
    Incomplete,
    /// The checksum in the file is not the checksum of its bytes.
    #[error("this backup file is damaged: its checksum does not match its bytes")]
    Damaged,
    /// The checksum matches and the layout does not hold. Damage cannot do
    /// this; whatever wrote the file has a defect.
    #[error("this backup file is malformed: {what}")]
    #[non_exhaustive]
    Malformed {
        /// Which part of the layout does not hold.
        what: &'static str,
    },
}

/// Why a list of files is not one backup.
///
/// Files are counted from 1, in the order they were given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ChainError {
    /// The list has no file.
    #[error("a backup needs at least one file")]
    Empty,
    /// The first file follows an earlier one, so the start of the log is missing.
    #[error("the first file follows an earlier one that is not here")]
    MissingBeginning,
    /// The file was exported from another store than the first.
    #[error("file {file} was exported from store {found:?}, and the first from {expected:?}")]
    #[non_exhaustive]
    AnotherStore {
        /// Which file.
        file: usize,
        /// The store the first file was exported from.
        expected: StoreId,
        /// The store this one was exported from.
        found: StoreId,
    },
    /// The file does not follow the one before it: one is missing, repeated, out
    /// of order, or a second full copy.
    #[error("file {file} does not follow the one before it")]
    #[non_exhaustive]
    DoesNotFollow {
        /// Which file.
        file: usize,
    },
}

/// Why an [`Export`](super::Export) stopped. `R` is the store's
/// [`WriteGroupStore`](crate::WriteGroupStore) error and `I` its
/// [`IngestStore`](crate::IngestStore) one.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExportError<R, I> {
    /// The store could not read its log.
    #[error("the store could not read its log")]
    Read(#[source] R),
    /// The store could not read its own identity.
    #[error("the store could not read its identity")]
    Identity(#[source] I),
    /// The store is not the one the earlier file came from, or was re-minted
    /// since, as after a point-in-time restore. Positions from before mean
    /// nothing now: start again with [`Export::full`](super::Export::full).
    #[error("this store is {found:?}, and the backup it would continue is of {expected:?}")]
    #[non_exhaustive]
    StoreChanged {
        /// The store the backup is of.
        expected: StoreId,
        /// The store's identity now.
        found: StoreId,
    },
}

/// Why a [`Restore`](super::Restore) stopped. `R` is the store's
/// [`WriteGroupStore`](crate::WriteGroupStore) error and `I` its
/// [`IngestStore`](crate::IngestStore) one.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RestoreError<R, I> {
    /// The bytes do not follow the layout, though their checksum passed.
    #[error("file {file} could not be read")]
    #[non_exhaustive]
    File {
        /// Which file, counted from 1.
        file: usize,
        /// What is wrong with it.
        source: FileError,
    },
    /// The bytes are not the ones that were checked, or came in another order.
    #[error("file {file} is not the one that was checked")]
    #[non_exhaustive]
    NotTheCheckedFile {
        /// Which file, counted from 1.
        file: usize,
    },
    /// The bytes ended before the last file did.
    #[error("the bytes ended inside or before file {file}")]
    #[non_exhaustive]
    Unfinished {
        /// Which file, counted from 1.
        file: usize,
    },
    /// Bytes were left over after the last file.
    #[error("there are bytes after the last file")]
    PastTheEnd,
    /// The store holds another write where the backup holds this one. Nothing
    /// was written.
    #[error("the store does not hold the write the backup has at position {write}")]
    #[non_exhaustive]
    StoreDiffers {
        /// The write's first position in the store that was backed up.
        write: SequencePosition,
    },
    /// A [`comparing`](super::Restore::comparing) restore found the store ends
    /// before the backup does.
    ///
    /// On Postgres and Neon a long transaction elsewhere can hide the newest
    /// writes until it ends. If one was open, compare again after it.
    #[error("the store ends before the write the backup has at position {write}")]
    #[non_exhaustive]
    MissingFromStore {
        /// The write's first position in the store that was backed up.
        write: SequencePosition,
    },
    /// The store skipped events as already held, though the backup's place for
    /// them was empty.
    ///
    /// Either it took a write during the restore, or it records them as removed
    /// (SY-40): restore into a new store. Or, on Postgres and Neon, this restore
    /// ran again while a long transaction elsewhere hid what the first run
    /// wrote: wait for that to end, and run it once more.
    #[error("the store skipped {skipped} events of the backup")]
    #[non_exhaustive]
    Skipped {
        /// How many events it skipped.
        skipped: usize,
    },
    /// The store could not read its log.
    #[error("the store could not read its log")]
    Read(#[source] R),
    /// The store refused or failed a write.
    ///
    /// [`IngestError::ExceedsStoreLimit`] means a write of the backup is larger
    /// than this store takes, and running it again stops at the same place:
    /// restore into the kind of store the backup came from.
    #[error("the store could not take the backup's events")]
    Ingest(#[source] IngestError<I>),
    /// An earlier call failed or was dropped before it finished. Going on could
    /// leave events out, so start the restore again.
    #[error("this restore already stopped; start it again")]
    Stopped,
}
