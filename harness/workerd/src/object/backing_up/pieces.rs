//! A backup file crossing one request in pieces, in and out.
//!
//! The drill's other routes hold a whole file in memory, which a large log's
//! does not fit. Here a file leaves as it is written and arrives as it is read,
//! so the object holds about a page of it.

use core::cell::Cell;
use core::future::{Future, poll_fn};
use core::pin::{Pin, pin};
use core::task::{Context, Poll};
use core::time::Duration;
use std::rc::Rc;

use futures_core::Stream;
use happenstance_cloudflare::CloudflareIngestStore;
use happenstance_sync::backup::{
    BackupCheck, BackupEnd, BackupFile, Chain, Export, Exported, Restore,
};
use worker::{ByteStream, Delay};

use super::{Fault, restored};

/// The place one chunk waits between the export and the response's body.
///
/// Both ends belong to one [`FileStream`] and run in its `poll_next`, one after
/// the other. An `Rc` because the future cannot borrow from the struct that
/// owns it.
type Slot = Rc<Cell<Option<Vec<u8>>>>;

/// The export, as one future that puts its chunks in a [`Slot`]. Boxed because
/// an `async` block's type has no name, and pinned because it borrows from
/// itself.
type Writing = Pin<Box<dyn Future<Output = Result<(), Fault>>>>;

/// A backup file as the body of a response.
///
/// The export borrows the store, so the two live together inside one `async`
/// block, which is the only safe way to own a value and a borrow of it. The
/// runtime polls for a chunk when the last one has gone, so a slow reader slows
/// the export down and nothing piles up.
pub(super) struct FileStream {
    /// `None` once it has finished.
    writing: Option<Writing>,
    slot: Slot,
}

impl FileStream {
    /// The whole log, or what follows `after`, sleeping for `pause` after each
    /// chunk. Its first chunk is ready when this returns, so an export that
    /// cannot begin fails here, while the response can still say so.
    pub(super) async fn open(
        store: CloudflareIngestStore,
        after: Option<BackupEnd>,
        pause: Option<Duration>,
    ) -> Result<Self, Fault> {
        let slot = Slot::default();
        let mut writing: Writing = Box::pin(write(store, after, pause, Rc::clone(&slot)));
        let first = poll_fn(|cx| match writing.as_mut().poll(cx) {
            Poll::Ready(Ok(())) => Poll::Ready(Err(Fault::from("the export had no chunks"))),
            Poll::Ready(Err(fault)) => Poll::Ready(Err(fault)),
            Poll::Pending => slot
                .take()
                .map_or(Poll::Pending, |chunk| Poll::Ready(Ok(chunk))),
        })
        .await?;
        slot.set(Some(first));
        Ok(Self {
            writing: Some(writing),
            slot,
        })
    }
}

impl Stream for FileStream {
    type Item = Result<Vec<u8>, worker::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        // The one `open` left.
        if let Some(chunk) = self.slot.take() {
            return Poll::Ready(Some(Ok(chunk)));
        }
        let Some(writing) = self.writing.as_mut() else {
            return Poll::Ready(None);
        };
        let written = writing.as_mut().poll(cx);
        if let Some(chunk) = self.slot.take() {
            return Poll::Ready(Some(Ok(chunk)));
        }
        match written {
            Poll::Pending => Poll::Pending,
            Poll::Ready(done) => {
                self.writing = None;
                Poll::Ready(done.err().map(|fault| {
                    // The client only sees the body break off.
                    worker::console_error!("an export broke off: {fault}");
                    Err(worker::Error::RustError(fault.to_string()))
                }))
            }
        }
    }
}

async fn write(
    store: CloudflareIngestStore,
    after: Option<BackupEnd>,
    pause: Option<Duration>,
    slot: Slot,
) -> Result<(), Fault> {
    let mut export = match after {
        None => Export::full(&store).await?,
        Some(end) => Export::following(&store, end).await?,
    };
    while let Exported::Chunk(chunk) = export.next().await? {
        slot.set(Some(chunk));
        // `Pending` once, so that `poll_next` hands the chunk over. Its next
        // call is what polls this again, and it has emptied the slot by then.
        let mut handed_over = false;
        poll_fn(|_| {
            if core::mem::replace(&mut handed_over, true) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        if let Some(pause) = pause {
            Delay::from(pause).await;
        }
    }
    Ok(())
}

/// The next bytes of an upload.
async fn piece(body: &mut Pin<&mut ByteStream>) -> Option<Result<Vec<u8>, worker::Error>> {
    poll_fn(|cx| body.as_mut().poll_next(cx)).await
}

/// Reads what a refusal left unread and drops it.
///
/// An answer sent while the client is still sending resets the connection, and
/// the client sees that in place of the reason.
async fn drain(body: &mut Pin<&mut ByteStream>) {
    while let Some(Ok(_)) = piece(body).await {}
}

/// Checks the file `body` carries.
pub(super) async fn check(body: ByteStream) -> Result<BackupFile, Fault> {
    let mut body = pin!(body);
    let checked = check_all(&mut body).await;
    if checked.is_err() {
        drain(&mut body).await;
    }
    checked
}

async fn check_all(body: &mut Pin<&mut ByteStream>) -> Result<BackupFile, Fault> {
    let mut check = BackupCheck::new();
    while let Some(piece) = piece(body).await {
        check.feed(&piece?)?;
    }
    Ok(check.finish()?)
}

/// Restores or compares the chain `files` make, whose bytes `body` carries one
/// file after another.
pub(super) async fn restore(
    store: &CloudflareIngestStore,
    files: Vec<BackupFile>,
    body: ByteStream,
    writes: bool,
) -> Result<String, Fault> {
    let mut body = pin!(body);
    let done = restore_all(store, files, &mut body, writes).await;
    if done.is_err() {
        drain(&mut body).await;
    }
    done
}

async fn restore_all(
    store: &CloudflareIngestStore,
    files: Vec<BackupFile>,
    body: &mut Pin<&mut ByteStream>,
    writes: bool,
) -> Result<String, Fault> {
    let chain = Chain::new(files)?;
    let mut restore = if writes {
        Restore::new(store, chain)
    } else {
        Restore::comparing(store, chain)
    };
    while let Some(piece) = piece(body).await {
        restore.feed(&piece?).await?;
    }
    Ok(restored(&restore.finish().await?))
}
