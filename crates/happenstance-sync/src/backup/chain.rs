//! What a file says about itself, and the files that make one backup.

use alloc::vec::Vec;

use happenstance_core::{SequencePosition, StoreId};

use super::error::ChainError;
use super::format::{Header, Trailer, position_or_zero};

/// Where a backup file ends: all the next export needs to know of it.
///
/// Keep it where the next export can read it. [`to_bytes`](Self::to_bytes) is a
/// fixed 56 bytes for a row or a key-value entry. If it is lost, a
/// [`BackupCheck`](super::BackupCheck) of the last file gives it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupEnd {
    store: StoreId,
    position: Option<SequencePosition>,
    checksum: [u8; 32],
}

impl BackupEnd {
    /// The end of a file exported from `store`, reaching `position` and closing
    /// with `checksum`.
    pub(super) const fn new(
        store: StoreId,
        position: Option<SequencePosition>,
        checksum: [u8; 32],
    ) -> Self {
        Self {
            store,
            position,
            checksum,
        }
    }

    /// The store the file was exported from.
    #[must_use]
    pub const fn store(&self) -> StoreId {
        self.store
    }

    /// The position the next file starts after: the first position of the last
    /// write group exported so far. `None` if nothing has been.
    #[must_use]
    pub const fn position(&self) -> Option<SequencePosition> {
        self.position
    }

    /// The file's SHA-256 checksum, which the next file names.
    #[must_use]
    pub const fn checksum(&self) -> [u8; 32] {
        self.checksum
    }

    /// The store, the position and the checksum, in that order; the position is
    /// little-endian, and 0 for none.
    #[must_use]
    pub fn to_bytes(self) -> [u8; 56] {
        let mut bytes = [0; 56];
        let fields = self
            .store
            .to_bytes()
            .into_iter()
            .chain(position_or_zero(self.position).to_le_bytes())
            .chain(self.checksum);
        for (byte, field) in bytes.iter_mut().zip(fields) {
            *byte = field;
        }
        bytes
    }

    /// Reads back what [`to_bytes`](Self::to_bytes) wrote, or `None` if `bytes`
    /// is not 56 bytes long.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (store, rest) = bytes.split_first_chunk::<16>()?;
        let (position, rest) = rest.split_first_chunk::<8>()?;
        let checksum = <[u8; 32]>::try_from(rest).ok()?;
        Some(Self::new(
            StoreId::from_bytes(*store),
            SequencePosition::new(u64::from_le_bytes(*position)),
            checksum,
        ))
    }
}

/// One whole backup file, described.
///
/// Only a finished [`Export`](super::Export) or a finished
/// [`BackupCheck`](super::BackupCheck) makes one, so holding a value means the
/// file's checksum was computed over all of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupFile {
    header: Header,
    trailer: Trailer,
}

impl BackupFile {
    pub(super) const fn new(header: Header, trailer: Trailer) -> Self {
        Self { header, trailer }
    }

    pub(super) const fn header(&self) -> Header {
        self.header
    }

    /// The store the file was exported from.
    #[must_use]
    pub const fn store(&self) -> StoreId {
        self.header.origin
    }

    /// The end of the file this one follows, or `None` if it starts at the
    /// beginning of the log.
    #[must_use]
    pub const fn follows(&self) -> Option<BackupEnd> {
        self.header.follows
    }

    /// Where this file ends, for [`Export::following`](super::Export::following).
    #[must_use]
    pub const fn end(&self) -> BackupEnd {
        BackupEnd::new(self.header.origin, self.trailer.end, self.trailer.checksum)
    }

    /// How many write groups the file holds.
    #[must_use]
    pub const fn groups(&self) -> u64 {
        self.trailer.groups
    }

    /// How many events the file holds.
    #[must_use]
    pub const fn events(&self) -> u64 {
        self.trailer.events
    }
}

/// The files of one backup, from the beginning of the log, each following the
/// one before it.
///
/// A [`Restore`](super::Restore) takes one, so a gap, an overlap or a file out
/// of order is refused before anything is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    files: Vec<BackupFile>,
}

impl Chain {
    /// Checks that `files`, oldest first, are one backup.
    ///
    /// # Errors
    ///
    /// A [`ChainError`] naming the first file that does not fit.
    pub fn new(files: impl IntoIterator<Item = BackupFile>) -> Result<Self, ChainError> {
        let files: Vec<BackupFile> = files.into_iter().collect();
        let Some(first) = files.first() else {
            return Err(ChainError::Empty);
        };
        if first.follows().is_some() {
            return Err(ChainError::MissingBeginning);
        }
        for (before, (index, file)) in files.iter().zip(files.iter().enumerate().skip(1)) {
            let number = index.saturating_add(1);
            if file.store() != first.store() {
                return Err(ChainError::AnotherStore {
                    file: number,
                    expected: first.store(),
                    found: file.store(),
                });
            }
            if file.follows() != Some(before.end()) {
                return Err(ChainError::DoesNotFollow { file: number });
            }
        }
        Ok(Self { files })
    }

    /// The files, oldest first. Never empty.
    #[must_use]
    pub fn files(&self) -> &[BackupFile] {
        &self.files
    }
}
