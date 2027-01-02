//! A log, written out as a backup file.

use alloc::vec::Vec;
use core::num::NonZeroUsize;

use happenstance_core::{SequencePosition, StoreId};
use sha2::{Digest, Sha256};

use super::chain::{BackupEnd, BackupFile};
use super::error::ExportError;
use super::format::{Header, Trailer};
use super::record;
use crate::ingest::IngestStore;
use crate::peer::Waiting;
use crate::write_group::WriteGroupStore;

/// How many events a page asks the store for, unless told otherwise.
const PAGE_EVENTS: NonZeroUsize = NonZeroUsize::MIN.saturating_add(255);

/// Writes a store's log out as one backup file, a chunk at a time.
///
/// Call [`next`](Self::next) until it answers [`Exported::Done`], and write each
/// chunk before asking for another. The [module documentation](super) has a
/// whole example.
///
/// Appends may go on while it runs: it reads forward to the end of the log, in
/// pages, and what lands behind it is the next file's. Positions become visible
/// in order (ES-10), so nothing can land below what it has passed.
///
/// **It never pauses on its own.** Over a store whose reads never wait, such as
/// a Durable Object's, a loop over [`next`](Self::next) holds the thread until
/// the file is finished, and every other request waits behind it. If anything
/// else runs there, wait on a timer after each chunk. This crate names no
/// runtime, so the timer is yours. [`with_page`](Self::with_page) bounds how
/// much is read between two of them.
///
/// If a call fails, or its future is dropped, make the same call again: it goes
/// on from the last chunk you were handed, with nothing left out or repeated.
#[derive(Debug)]
pub struct Export<'s, S> {
    store: &'s S,
    header: Header,
    stage: Stage,
    hasher: Sha256,
    end: Option<SequencePosition>,
    groups: u64,
    events: u64,
    page: NonZeroUsize,
    stopping: bool,
    caught_up: bool,
}

/// What the next chunk is.
#[derive(Debug, Clone, Copy)]
enum Stage {
    Header,
    Groups,
    Trailer,
    Done(BackupFile),
}

/// What one [`Export::next`] produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exported {
    /// The file's next bytes. Write them after the ones before.
    Chunk(Vec<u8>),
    /// The file is finished, and every chunk of it has been handed out.
    ///
    /// Keep its [`end`](BackupFile::end) once the bytes are safely stored: it is
    /// what the next incremental export follows.
    Done(BackupFile),
}

/// How an [`Export`] over `S` fails.
type StoreExportError<S> = ExportError<<S as WriteGroupStore>::Error, <S as IngestStore>::Error>;

impl<'s, S: WriteGroupStore + IngestStore> Export<'s, S> {
    /// An export of the whole log.
    ///
    /// # Errors
    ///
    /// [`ExportError::Identity`] if the store cannot say which store it is.
    pub async fn full(store: &'s S) -> Result<Self, StoreExportError<S>> {
        let origin = identity(store).await?;
        Ok(Self::starting(
            store,
            Header {
                origin,
                follows: None,
            },
        ))
    }

    /// An export of everything written since the file that ended at `end`.
    ///
    /// With nothing written since, the file holds no events, and it still counts
    /// as a link of the chain.
    ///
    /// # Errors
    ///
    /// [`ExportError::StoreChanged`] if this store is not the one that file came
    /// from, or has been re-minted since; [`ExportError::Identity`] if the store
    /// cannot say.
    pub async fn following(store: &'s S, end: BackupEnd) -> Result<Self, StoreExportError<S>> {
        let origin = identity(store).await?;
        unchanged(end.store(), origin)?;
        Ok(Self::starting(
            store,
            Header {
                origin,
                follows: Some(end),
            },
        ))
    }

    fn starting(store: &'s S, header: Header) -> Self {
        Self {
            store,
            header,
            stage: Stage::Header,
            hasher: Sha256::new(),
            end: header.start(),
            groups: 0,
            events: 0,
            page: PAGE_EVENTS,
            stopping: false,
            caught_up: false,
        }
    }

    /// The same export, reading up to `events` events at a time. A chunk holds
    /// one page, so this and the store's own cap on a page bound its size.
    #[must_use]
    pub const fn with_page(mut self, events: NonZeroUsize) -> Self {
        self.page = events;
        self
    }

    /// Ends the file after the chunks already handed out, and leaves the rest of
    /// the log for a file that [follows](Self::following) it.
    ///
    /// For a log too long to export in one go: a Durable Object can write one
    /// file per alarm, and the files form a chain all the same.
    pub const fn stop(&mut self) {
        self.stopping = true;
    }

    /// Whether the export reached the end of the log. `false` after a
    /// [`stop`](Self::stop) that left some of it.
    #[must_use]
    pub const fn is_caught_up(&self) -> bool {
        self.caught_up
    }

    /// The file's next bytes, or its description once there are no more.
    ///
    /// # Errors
    ///
    /// [`ExportError::Read`] or [`ExportError::Identity`] if the store fails, and
    /// [`ExportError::StoreChanged`] if it was re-minted while the export ran.
    /// The first two can be tried again; after the third the file is worthless.
    pub async fn next(&mut self) -> Result<Exported, StoreExportError<S>> {
        match self.stage {
            Stage::Header => {
                self.stage = Stage::Groups;
                let bytes = self.header.encode();
                self.hasher.update(&bytes);
                Ok(Exported::Chunk(bytes))
            }
            Stage::Groups if !self.stopping => self.groups().await,
            Stage::Groups | Stage::Trailer => self.trailer().await,
            Stage::Done(file) => Ok(Exported::Done(file)),
        }
    }

    /// One page of records, or the trailer when the log has no more.
    async fn groups(&mut self) -> Result<Exported, StoreExportError<S>> {
        let page = self
            .store
            .read_groups(self.end, self.page)
            .await
            .map_err(ExportError::Read)?;
        // Nothing below awaits, so a dropped call leaves the page unread.
        let mut bytes = Vec::new();
        for group in &page.groups {
            record::encode(group, self.header.origin, &mut bytes);
            self.end = Some(group.first());
            self.groups = self.groups.saturating_add(1);
            self.events = self
                .events
                .saturating_add(u64::try_from(group.events().len()).unwrap_or(u64::MAX));
        }
        // An empty page ends the log whatever it says of the rest: a store
        // returns at least one group while there is one.
        if page.groups.is_empty() || page.waiting == Waiting::Nothing {
            self.caught_up = true;
            self.stage = Stage::Trailer;
        }
        if bytes.is_empty() {
            return self.trailer().await;
        }
        self.hasher.update(&bytes);
        Ok(Exported::Chunk(bytes))
    }

    async fn trailer(&mut self) -> Result<Exported, StoreExportError<S>> {
        // Read again at the end: pages from before and after a re-mint are pages
        // of two logs, and must not close as one file.
        unchanged(self.header.origin, identity(self.store).await?)?;
        let (bytes, checksum) =
            Trailer::encode(self.hasher.clone(), self.groups, self.events, self.end);
        self.stage = Stage::Done(BackupFile::new(
            self.header,
            Trailer {
                groups: self.groups,
                events: self.events,
                end: self.end,
                checksum,
            },
        ));
        Ok(Exported::Chunk(bytes))
    }
}

async fn identity<S: WriteGroupStore + IngestStore>(
    store: &S,
) -> Result<StoreId, StoreExportError<S>> {
    store.store_id().await.map_err(ExportError::Identity)
}

fn unchanged<R, I>(expected: StoreId, found: StoreId) -> Result<(), ExportError<R, I>> {
    if expected == found {
        Ok(())
    } else {
        Err(ExportError::StoreChanged { expected, found })
    }
}
