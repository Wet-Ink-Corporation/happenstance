//! A checked backup, written into a store or compared with one.

use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use happenstance_core::SequencePosition;

use super::chain::{BackupFile, Chain};
use super::error::RestoreError;
use super::read::{Read, Reader};
use crate::ingest::{IngestGroup, IngestStore};
use crate::peer::{PeerLimits, Waiting};
use crate::write_group::{WriteGroup, WriteGroupStore};

/// How many events a comparison reads from the store at a time.
const PAGE_EVENTS: NonZeroUsize = NonZeroUsize::MIN.saturating_add(255);

/// Writes a checked backup into a store.
///
/// [Feed](Self::feed) it the bytes of the chain's files, oldest first, in chunks
/// of any size, and then [`finish`](Self::finish). The [module
/// documentation](super) has a whole example.
///
/// Each write group lands in one write, with its events' identities, recorded
/// times and guard. It compares before it writes: whatever the store already
/// holds must be the start of this backup, or nothing is written.
///
/// If a call fails, or its future is dropped, every later call is refused with
/// [`RestoreError::Stopped`]. Start again with a new `Restore` over the same
/// store: it passes over what landed and writes the rest.
///
/// Keep other writers away from the store until it has finished. A comparison
/// writes nothing and can run on a live store; like an
/// [`Export`](super::Export), it never pauses on its own, so there feed it small
/// chunks and wait on a timer between them.
#[derive(Debug)]
pub struct Restore<'s, S> {
    store: &'s S,
    chain: Chain,
    /// How many of the chain's files have ended.
    ended: usize,
    reader: Reader,
    held: Held,
    writes: bool,
    pending: Vec<WriteGroup>,
    pending_events: usize,
    pending_bytes: usize,
    batch_events: usize,
    batch_bytes: usize,
    done: Restored,
    /// Set while a call runs and cleared when it succeeds, so a failure and a
    /// dropped future both leave it set.
    stopped: bool,
}

/// What the store held before the restore, read as the backup is walked.
#[derive(Debug, Default)]
struct Held {
    page: VecDeque<WriteGroup>,
    after: Option<SequencePosition>,
    exhausted: bool,
}

/// What a finished [`Restore`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Restored {
    /// Events the store already held, each equal to the backup's.
    pub already_held: usize,
    /// Events written.
    pub appended: usize,
    /// Whether the store holds writes past the end of the backup. A new store
    /// never does; a live one compared with last night's backup usually will.
    pub store_goes_on: bool,
}

/// How a [`Restore`] over `S` fails.
type StoreRestoreError<S> = RestoreError<<S as WriteGroupStore>::Error, <S as IngestStore>::Error>;

impl<'s, S: WriteGroupStore + IngestStore> Restore<'s, S> {
    /// A restore of `chain` into `store`, which should be new.
    ///
    /// Its schema must exist. Nothing is read or written yet.
    #[must_use]
    pub fn new(store: &'s S, chain: Chain) -> Self {
        let floor = PeerLimits::minimum();
        Self {
            store,
            chain,
            ended: 0,
            reader: Reader::default(),
            held: Held::default(),
            writes: true,
            pending: Vec::new(),
            pending_events: 0,
            pending_bytes: 0,
            batch_events: floor.max_batch_events,
            batch_bytes: floor.max_batch_bytes,
            done: Restored::default(),
            stopped: false,
        }
    }

    /// A comparison of `chain` with `store` that writes nothing.
    ///
    /// It fails at the first write that differs or is missing. The store may be
    /// the restored one, or the live one straight after an export.
    #[must_use]
    pub fn comparing(store: &'s S, chain: Chain) -> Self {
        Self {
            writes: false,
            ..Self::new(store, chain)
        }
    }

    /// The same restore, handing the store up to `events` events and `bytes`
    /// payload bytes in one ingest. A write group over either goes alone.
    ///
    /// The default is [`PeerLimits::minimum`], which every store accepts. A
    /// larger batch means fewer commits.
    #[must_use]
    pub const fn with_batch(mut self, events: NonZeroUsize, bytes: usize) -> Self {
        self.batch_events = events.get();
        self.batch_bytes = bytes;
        self
    }

    /// Takes the next bytes of the backup, and writes what they complete.
    ///
    /// # Errors
    ///
    /// A [`RestoreError`]. [`StoreDiffers`](RestoreError::StoreDiffers) always
    /// means that nothing was written. After any other the store may hold the
    /// first part of the backup.
    pub async fn feed(&mut self, bytes: &[u8]) -> Result<(), StoreRestoreError<S>> {
        self.start_call()?;
        self.reader.feed(bytes);
        loop {
            if self.ended == self.chain.files().len() {
                if !self.reader.is_between_files() {
                    return Err(RestoreError::PastTheEnd);
                }
                break;
            }
            let file = self.current();
            let read = self.reader.next();
            match read.map_err(|source| RestoreError::File { file, source })? {
                Read::More => break,
                Read::Header(header) => self.expect(|file| file.header() == header)?,
                Read::Group(group) => self.group(group).await?,
                Read::End(ended) => {
                    self.expect(|file| *file == ended)?;
                    self.ended = self.ended.saturating_add(1);
                }
            }
        }
        self.stopped = false;
        Ok(())
    }

    /// Writes what is left, and says what the restore did.
    ///
    /// # Errors
    ///
    /// [`RestoreError::Unfinished`] if the bytes ended before the chain did, and
    /// whatever [`feed`](Self::feed) returns for the last write.
    pub async fn finish(mut self) -> Result<Restored, StoreRestoreError<S>> {
        self.start_call()?;
        if self.ended < self.chain.files().len() {
            return Err(RestoreError::Unfinished {
                file: self.current(),
            });
        }
        self.write_pending().await?;
        self.done.store_goes_on = self.next_held().await?.is_some();
        Ok(self.done)
    }

    fn start_call(&mut self) -> Result<(), StoreRestoreError<S>> {
        if core::mem::replace(&mut self.stopped, true) {
            Err(RestoreError::Stopped)
        } else {
            Ok(())
        }
    }

    /// The file being read, counted from 1.
    fn current(&self) -> usize {
        self.ended.saturating_add(1)
    }

    /// Requires the file being read to be the one the chain holds there.
    fn expect(&self, same: impl FnOnce(&BackupFile) -> bool) -> Result<(), StoreRestoreError<S>> {
        if self.chain.files().get(self.ended).is_some_and(same) {
            Ok(())
        } else {
            Err(RestoreError::NotTheCheckedFile {
                file: self.current(),
            })
        }
    }

    /// Passes over `group` if the store holds it, and queues it if not.
    async fn group(&mut self, group: WriteGroup) -> Result<(), StoreRestoreError<S>> {
        if let Some(held) = self.next_held().await? {
            if !same_write(&held, &group) {
                return Err(RestoreError::StoreDiffers {
                    write: group.first(),
                });
            }
            self.done.already_held = self.done.already_held.saturating_add(group.events().len());
            return Ok(());
        }
        if !self.writes {
            return Err(RestoreError::MissingFromStore {
                write: group.first(),
            });
        }
        let events = self.pending_events.saturating_add(group.events().len());
        let bytes = self.pending_bytes.saturating_add(group.payload_len());
        if events > self.batch_events || bytes > self.batch_bytes {
            self.write_pending().await?;
        }
        self.pending_events = self.pending_events.saturating_add(group.events().len());
        self.pending_bytes = self.pending_bytes.saturating_add(group.payload_len());
        self.pending.push(group);
        Ok(())
    }

    async fn write_pending(&mut self) -> Result<(), StoreRestoreError<S>> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let groups: Vec<IngestGroup<'_>> = self.pending.iter().map(as_ingest).collect();
        let ingested = self
            .store
            .ingest(&groups)
            .await
            .map_err(RestoreError::Ingest)?;
        if ingested.skipped > 0 {
            return Err(RestoreError::Skipped {
                skipped: ingested.skipped,
            });
        }
        self.done.appended = self.done.appended.saturating_add(ingested.appended);
        self.pending.clear();
        self.pending_events = 0;
        self.pending_bytes = 0;
        Ok(())
    }

    /// The next write the store held before this restore wrote anything.
    async fn next_held(&mut self) -> Result<Option<WriteGroup>, StoreRestoreError<S>> {
        if self.held.page.is_empty() && !self.held.exhausted {
            let page = self
                .store
                .read_groups(self.held.after, PAGE_EVENTS)
                .await
                .map_err(RestoreError::Read)?;
            // From here on the store's log is what this restore writes, so it is
            // never read again once it has ended.
            self.held.exhausted = page.groups.is_empty() || page.waiting == Waiting::Nothing;
            self.held.page = page.groups.into();
        }
        let next = self.held.page.pop_front();
        if let Some(group) = &next {
            self.held.after = Some(group.first());
        }
        Ok(next)
    }
}

/// Whether the store holds `written` as `held`: the same events in the same
/// order, under the same guard as far as a store keeps one.
///
/// Not the position: a store numbers what it takes in for itself. And both
/// guards go through `kept_guard`: a log upgraded from 0.8 can hold one with a
/// boundary, which no store keeps now.
fn same_write(held: &WriteGroup, written: &WriteGroup) -> bool {
    held.events() == written.events()
        && as_ingest(held).kept_guard() == as_ingest(written).kept_guard()
}

fn as_ingest(group: &WriteGroup) -> IngestGroup<'_> {
    IngestGroup::new(group.events(), &[]).with_guard(group.guard())
}
