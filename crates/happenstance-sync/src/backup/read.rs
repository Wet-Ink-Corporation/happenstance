//! A backup file read back into write groups, from chunks of any size.

use alloc::vec::Vec;

use happenstance_core::SequencePosition;
use sha2::{Digest, Sha256};

use super::chain::BackupFile;
use super::error::FileError;
use super::format::{HEADER_LEN, Header, TRAILER_LEN, Trailer, malformed};
use super::record;
use crate::write_group::WriteGroup;

/// What the bytes held so far amount to.
#[derive(Debug)]
pub(super) enum Read {
    /// Not yet a whole piece: feed more.
    More,
    /// The file's header.
    Header(Header),
    /// The file's next group.
    Group(WriteGroup),
    /// The file ended, and its checksum holds.
    End(BackupFile),
}

/// A decoder of consecutive files. It holds at most one undecoded piece past
/// what it was last fed.
#[derive(Debug, Default)]
pub(super) struct Reader {
    buffer: Vec<u8>,
    /// How much of `buffer` is already decoded.
    taken: usize,
    file: Option<Open>,
}

/// A file whose header has been read.
#[derive(Debug)]
struct Open {
    header: Header,
    hasher: Sha256,
    end: Option<SequencePosition>,
    groups: u64,
    events: u64,
}

impl Reader {
    pub(super) fn feed(&mut self, bytes: &[u8]) {
        self.buffer.drain(..self.taken);
        self.taken = 0;
        self.buffer.extend_from_slice(bytes);
    }

    /// Whether every byte fed so far belonged to a file that has ended.
    pub(super) fn is_between_files(&self) -> bool {
        self.file.is_none() && self.taken == self.buffer.len()
    }

    pub(super) fn next(&mut self) -> Result<Read, FileError> {
        let rest = self.buffer.get(self.taken..).unwrap_or_default();
        let Some(file) = &mut self.file else {
            let Some((bytes, _)) = rest.split_first_chunk::<HEADER_LEN>() else {
                return Ok(Read::More);
            };
            let header = Header::parse(bytes)?;
            self.file = Some(Open {
                header,
                hasher: Sha256::new_with_prefix(bytes),
                end: header.start(),
                groups: 0,
                events: 0,
            });
            self.taken = self.taken.saturating_add(HEADER_LEN);
            return Ok(Read::Header(header));
        };
        let Some((len, prefix)) = record::leading_len(rest)? else {
            return Ok(Read::More);
        };
        if len == 0 {
            let Some((bytes, _)) = rest.split_first_chunk::<TRAILER_LEN>() else {
                return Ok(Read::More);
            };
            let ended = file.close(bytes)?;
            self.file = None;
            self.taken = self.taken.saturating_add(TRAILER_LEN);
            return Ok(Read::End(ended));
        }
        let len = usize::try_from(len).map_err(|_| malformed("a record is over this target's"))?;
        let whole = prefix.saturating_add(len);
        let Some((bytes, _)) = rest.split_at_checked(whole) else {
            return Ok(Read::More);
        };
        let group = file.group(bytes, prefix)?;
        self.taken = self.taken.saturating_add(whole);
        Ok(Read::Group(group))
    }
}

impl Open {
    /// Takes one record, `prefix` bytes of which say its length.
    fn group(&mut self, bytes: &[u8], prefix: usize) -> Result<WriteGroup, FileError> {
        let body = bytes.get(prefix..).unwrap_or_default();
        let group = record::decode(body, self.header.origin)?;
        if self.end.is_some_and(|end| group.first() <= end) {
            return Err(malformed("its groups are out of order"));
        }
        self.end = Some(group.first());
        self.groups = self.groups.saturating_add(1);
        self.events = self
            .events
            .saturating_add(u64::try_from(group.events().len()).unwrap_or(u64::MAX));
        self.hasher.update(bytes);
        Ok(group)
    }

    fn close(&self, bytes: &[u8; TRAILER_LEN]) -> Result<BackupFile, FileError> {
        let trailer = Trailer::parse(self.hasher.clone(), bytes)?;
        if (trailer.groups, trailer.events, trailer.end) != (self.groups, self.events, self.end) {
            return Err(malformed("its trailer counts what it does not hold"));
        }
        Ok(BackupFile::new(self.header, trailer))
    }
}
