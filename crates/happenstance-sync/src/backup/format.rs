//! The two fixed-width ends of a backup file: its header and its trailer.
//!
//! The layout is stated in [`backup`](crate::backup) and is permanent; this file
//! and `record` are its one implementation.

use alloc::vec::Vec;

use happenstance_core::{SequencePosition, StoreId};
use sha2::{Digest, Sha256};

use super::chain::BackupEnd;
use super::error::FileError;

/// The version of the backup file this build writes. It reads every version up
/// to it, and always will: a backup does not upgrade, so no version is dropped.
///
/// Not [`wire::FORMAT_VERSION`](crate::wire::FORMAT_VERSION), which numbers
/// messages between two running stores and may drop its old versions.
pub const FILE_VERSION: u16 = 1;

/// The first bytes of every backup file.
///
/// PNG's trick: a byte over 127 catches a 7-bit copy, the carriage return and
/// line feed catch a text-mode one, and the control-Z stops a terminal.
const OPENING: [u8; 8] = [0x89, b'H', b'P', b'S', b'B', b'\r', b'\n', 0x1a];

/// The last bytes of every backup file, so that a file cut short says so.
const CLOSING: [u8; 8] = *b"HPSBEND\n";

/// The header's length in bytes.
pub(super) const HEADER_LEN: usize = 67;

/// The trailer's length in bytes, the end mark included.
pub(super) const TRAILER_LEN: usize = 65;

/// How many of the trailer's bytes its own checksum covers.
pub(super) const TRAILER_HASHED: usize = 25;

/// What the header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Header {
    /// The store the file was exported from.
    pub(super) origin: StoreId,
    /// The end of the file this one follows, or `None` at the start of a log.
    pub(super) follows: Option<BackupEnd>,
}

impl Header {
    /// The position the file starts after.
    pub(super) fn start(&self) -> Option<SequencePosition> {
        self.follows.and_then(|end| end.position())
    }

    pub(super) fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_LEN);
        bytes.extend(OPENING);
        bytes.extend(FILE_VERSION.to_le_bytes());
        bytes.extend(self.origin.to_bytes());
        bytes.push(u8::from(self.follows.is_some()));
        bytes.extend(position_or_zero(self.start()).to_le_bytes());
        bytes.extend(self.follows.map_or([0; 32], |end| end.checksum()));
        bytes
    }

    pub(super) fn parse(bytes: &[u8; HEADER_LEN]) -> Result<Self, FileError> {
        let mut fields = Fixed(bytes);
        if fields.take::<8>()? != OPENING {
            return Err(FileError::NotABackup);
        }
        let version = u16::from_le_bytes(fields.take()?);
        if version != FILE_VERSION {
            return Err(FileError::UnsupportedVersion { found: version });
        }
        let origin = StoreId::from_bytes(fields.take()?);
        let [kind] = fields.take()?;
        let start = SequencePosition::new(u64::from_le_bytes(fields.take()?));
        let checksum: [u8; 32] = fields.take()?;
        let follows = match kind {
            0 if start.is_none() && checksum == [0; 32] => None,
            0 => return Err(malformed("a file from the beginning names one it follows")),
            1 => Some(BackupEnd::new(origin, start, checksum)),
            _ => return Err(malformed("its header has an unknown kind")),
        };
        Ok(Self { origin, follows })
    }
}

/// Whether `bytes`, the whole of a file too short to hold a header, could be the
/// start of a backup file at all.
pub(super) fn could_open(bytes: &[u8]) -> bool {
    OPENING.starts_with(bytes) || bytes.starts_with(&OPENING)
}

/// What the trailer says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Trailer {
    pub(super) groups: u64,
    pub(super) events: u64,
    pub(super) end: Option<SequencePosition>,
    pub(super) checksum: [u8; 32],
}

impl Trailer {
    /// Writes a trailer for a file whose bytes so far are in `hasher`, and says
    /// what checksum it closed with.
    pub(super) fn encode(
        mut hasher: Sha256,
        groups: u64,
        events: u64,
        end: Option<SequencePosition>,
    ) -> (Vec<u8>, [u8; 32]) {
        let mut bytes = Vec::with_capacity(TRAILER_LEN);
        bytes.push(0);
        bytes.extend(groups.to_le_bytes());
        bytes.extend(events.to_le_bytes());
        bytes.extend(position_or_zero(end).to_le_bytes());
        hasher.update(&bytes);
        let checksum: [u8; 32] = hasher.finalize().into();
        bytes.extend(checksum);
        bytes.extend(CLOSING);
        (bytes, checksum)
    }

    /// Reads a trailer, `hasher` holding every byte of the file before it, and
    /// checks the checksum before it believes any other field.
    pub(super) fn parse(mut hasher: Sha256, bytes: &[u8; TRAILER_LEN]) -> Result<Self, FileError> {
        let Some((covered, _)) = bytes.split_at_checked(TRAILER_HASHED) else {
            return Err(FileError::Incomplete);
        };
        let mut fields = Fixed(bytes);
        let [mark] = fields.take()?;
        let groups = u64::from_le_bytes(fields.take()?);
        let events = u64::from_le_bytes(fields.take()?);
        let end = SequencePosition::new(u64::from_le_bytes(fields.take()?));
        let checksum: [u8; 32] = fields.take()?;
        if fields.take::<8>()? != CLOSING {
            return Err(FileError::Incomplete);
        }
        hasher.update(covered);
        let actual: [u8; 32] = hasher.finalize().into();
        if actual != checksum {
            return Err(FileError::Damaged);
        }
        if mark != 0 {
            return Err(malformed("its records run into its trailer"));
        }
        Ok(Self {
            groups,
            events,
            end,
            checksum,
        })
    }
}

/// A reader over fields of fixed width.
struct Fixed<'a>(&'a [u8]);

impl Fixed<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], FileError> {
        let (field, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or(FileError::Incomplete)?;
        self.0 = rest;
        Ok(*field)
    }
}

/// A position as the file spells an optional one: 0 is no position's number.
pub(super) fn position_or_zero(position: Option<SequencePosition>) -> u64 {
    position.map_or(0, SequencePosition::get)
}

/// A file whose bytes are what was written and do not follow the layout.
pub(super) const fn malformed(what: &'static str) -> FileError {
    FileError::Malformed { what }
}
