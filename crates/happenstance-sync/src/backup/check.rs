//! Whether a file is whole, before anything is restored from it.

use alloc::vec::Vec;

use sha2::{Digest, Sha256};

use super::chain::BackupFile;
use super::error::FileError;
use super::format::{HEADER_LEN, Header, TRAILER_LEN, Trailer, could_open};

/// Reads a backup file through once and says whether it is whole.
///
/// Feed it the file's bytes in chunks of any size. It hashes them, and keeps
/// only the header and as many of the last bytes as a trailer has, so a file of
/// any length is checked in a few hundred bytes of its own.
///
/// It does not decode the events. A file whose checksum matches holds exactly
/// what the export wrote.
#[derive(Debug, Clone, Default)]
pub struct BackupCheck {
    hasher: Sha256,
    header: Vec<u8>,
    /// The last bytes seen, at most a trailer's worth: they may be the trailer,
    /// which its own checksum does not wholly cover, so they wait unhashed.
    held: Vec<u8>,
}

impl BackupCheck {
    /// A check of a file none of whose bytes have been seen.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the file's next bytes.
    ///
    /// # Errors
    ///
    /// [`FileError::NotABackup`] or [`FileError::UnsupportedVersion`] as soon as
    /// the header has been seen, so a wrong file is not read to its end.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<(), FileError> {
        let header_was_whole = self.header.len() == HEADER_LEN;
        // What no longer fits in a trailer's worth is known not to be trailer.
        let surplus = self
            .held
            .len()
            .saturating_add(bytes.len())
            .saturating_sub(TRAILER_LEN);
        let from_held = surplus.min(self.held.len());
        let passed: Vec<u8> = self.held.drain(..from_held).collect();
        self.pass(&passed);
        let (now, later) = bytes
            .split_at_checked(surplus.saturating_sub(from_held))
            .unwrap_or((bytes, &[]));
        self.pass(now);
        self.held.extend_from_slice(later);
        if !header_was_whole && self.header.len() == HEADER_LEN {
            self.header()?;
        }
        Ok(())
    }

    /// Ends the file here, and describes it if it is whole.
    ///
    /// # Errors
    ///
    /// A [`FileError`]: the bytes are not a backup, stop short, do not match
    /// their checksum, or are a version this build does not read.
    pub fn finish(self) -> Result<BackupFile, FileError> {
        let header = self.header()?;
        let trailer = <&[u8; TRAILER_LEN]>::try_from(self.held.as_slice())
            .map_err(|_| FileError::Incomplete)?;
        let trailer = Trailer::parse(self.hasher, trailer)?;
        Ok(BackupFile::new(header, trailer))
    }

    /// Hashes bytes known to come before the trailer, and keeps the first of
    /// them as the header.
    fn pass(&mut self, bytes: &[u8]) {
        self.hasher.update(bytes);
        let wanted = HEADER_LEN.saturating_sub(self.header.len());
        self.header.extend(bytes.iter().take(wanted));
    }

    fn header(&self) -> Result<Header, FileError> {
        let Ok(header) = <&[u8; HEADER_LEN]>::try_from(self.header.as_slice()) else {
            // Too short to hold both ends. The start may still be in `held`.
            let start: Vec<u8> = self.header.iter().chain(&self.held).copied().collect();
            return Err(if could_open(&start) {
                FileError::Incomplete
            } else {
                FileError::NotABackup
            });
        };
        Header::parse(header)
    }
}
