//! The `/backup/...` routes: the restore drill between two objects (#557).
//!
//! `seed?events=<n>` writes a log of every kind of write; `export` and
//! `export?after=<end>` answer a backup file, with its end as hex in
//! `x-backup-end`, and `pause_ms=<n>` on either sleeps after each chunk;
//! `restore?lengths=<n,n>` and `compare?lengths=<n,n>` take the files of a
//! chain, one after another in one body, and answer what the restore did as
//! JSON.
//!
//! For a log too large to hold in memory (#805), in pieces: `stream` takes what
//! `export` takes and answers the file as it is written, without its end, and
//! breaks off if the export fails after it began; `check?file=<n>` takes the
//! chain's file `n`, counted from 1, remembers it and answers its end;
//! `restore?checked` and `compare?checked` take the files checked so far. What
//! was checked is held by the instance, so an object that restarts has to be
//! told again.
//!
//! Status codes: 200 done, 400 a bad parameter, 404 an unknown route, 409 a
//! refused file or store, 500 a harness fault.

mod pieces;

use core::cell::RefCell;
use core::error::Error;
use core::time::Duration;

use happenstance_cloudflare::happenstance_sync::{IngestGroup, IngestStore, ReplicatedEvent};
use happenstance_cloudflare::worker::worker_sys::DurableObjectState;
use happenstance_cloudflare::{CloudflareEventStore, CloudflareIngestStore, SqlStorage};
use happenstance_core::{
    AppendCondition, Event, EventId, EventStore, Query, QueryItem, RecordedAt, SequencePosition,
    StoreId, Tags,
};
use happenstance_sync::backup::{
    BackupCheck, BackupEnd, BackupFile, Chain, Export, Exported, Restore, Restored,
};
use worker::{Delay, Request, Response, Result, State};

use pieces::FileStream;

/// How a drill step fails: only its text is reported.
type Fault = Box<dyn Error>;

/// The bytes handed to a check or a restore at a time, as an upload's would be.
const CHUNK: usize = 1_000;

/// The object-side context a drill request runs in.
#[derive(Debug)]
pub(super) struct BackingUp<'a> {
    pub(super) state: &'a State,
    /// The same JavaScript object as `state`, the type the ingest store's
    /// published constructors take.
    pub(super) object_state: &'a DurableObjectState,
    /// The files `check` took, oldest first. Every borrow is a `try_borrow`
    /// with nothing awaited under it.
    pub(super) checked: &'a RefCell<Vec<BackupFile>>,
}

impl BackingUp<'_> {
    pub(super) async fn run(&self, route: &str, mut request: Request) -> Result<Response> {
        let store = match self.open() {
            Ok(store) => store,
            Err(fault) => return Response::error(fault.to_string(), 500),
        };
        let url = request.url()?;
        let parameter = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        match route {
            "seed" => {
                let Some(Ok(events)) = parameter("events").map(|value| value.parse()) else {
                    return Response::error("events= is not a count", 400);
                };
                match seed(&store, events).await {
                    Ok(()) => Response::ok("seeded"),
                    Err(fault) => Response::error(fault.to_string(), 500),
                }
            }
            "export" | "stream" => {
                let after = match parameter("after").map(|hex| parse_end(&hex)) {
                    None => None,
                    Some(Some(end)) => Some(end),
                    Some(None) => return Response::error("after= is not a backup's end", 400),
                };
                let pause = match parameter("pause_ms").map(|value| value.parse()) {
                    None => None,
                    Some(Ok(ms)) => Some(Duration::from_millis(ms)),
                    Some(Err(_)) => return Response::error("pause_ms= is not a duration", 400),
                };
                if route == "stream" {
                    return match FileStream::open(store, after, pause).await {
                        Ok(file) => Response::from_stream(file),
                        Err(fault) => Response::error(fault.to_string(), 409),
                    };
                }
                match export(&store, after, pause).await {
                    Ok((bytes, file)) => {
                        let mut response = Response::from_bytes(bytes)?;
                        let end = hex(&file.end().to_bytes());
                        response.headers_mut().set("x-backup-end", &end)?;
                        Ok(response)
                    }
                    Err(fault) => Response::error(fault.to_string(), 409),
                }
            }
            "check" => {
                let Some(Ok(number)) = parameter("file").map(|value| value.parse()) else {
                    return Response::error("file= is not a count", 400);
                };
                let file = pieces::check(request.stream()?).await;
                match file.and_then(|file| self.remember(number, file)) {
                    Ok(end) => Response::ok(end),
                    Err(fault) => Response::error(fault.to_string(), 409),
                }
            }
            "restore" | "compare" if parameter("checked").is_some() => {
                let files = match self.checked.try_borrow() {
                    Ok(files) => files.clone(),
                    Err(busy) => return Response::error(busy.to_string(), 500),
                };
                let body = request.stream()?;
                match pieces::restore(&store, files, body, route == "restore").await {
                    Ok(done) => Response::ok(done),
                    Err(fault) => Response::error(fault.to_string(), 409),
                }
            }
            "restore" | "compare" => {
                let lengths = parameter("lengths").unwrap_or_default();
                let lengths: core::result::Result<Vec<usize>, _> =
                    lengths.split(',').map(str::parse).collect();
                let Ok(lengths) = lengths else {
                    return Response::error("lengths= is not a list of lengths", 400);
                };
                let bytes = request.bytes().await?;
                match restore(&store, &bytes, &lengths, route == "restore").await {
                    Ok(done) => Response::ok(done),
                    Err(fault) => Response::error(fault.to_string(), 409),
                }
            }
            other => Response::error(format!("no backup route {other}"), 404),
        }
    }

    /// Remembers `file` as the chain's file `number`, dropping any after it, and
    /// answers its end as hex.
    fn remember(&self, number: usize, file: BackupFile) -> core::result::Result<String, Fault> {
        let mut files = self.checked.try_borrow_mut()?;
        let before = number.checked_sub(1).ok_or("files are counted from 1")?;
        if files.len() < before {
            return Err(format!("file {number} was sent, and {} are checked", files.len()).into());
        }
        files.truncate(before);
        files.push(file);
        Ok(hex(&file.end().to_bytes()))
    }

    /// The object's own log, migrated.
    fn open(&self) -> core::result::Result<CloudflareIngestStore, Fault> {
        CloudflareEventStore::new(SqlStorage::from_state(self.state)).migrate()?;
        Ok(CloudflareIngestStore::from_object_state(self.object_state)?)
    }
}

/// `events` single writes, one write of three, and one taken from another store
/// under a guard, with an answer beside it.
async fn seed(store: &CloudflareIngestStore, events: usize) -> core::result::Result<(), Fault> {
    let tags = Tags::from_pairs([("course", "c1"), ("student", "s9")])?;
    let event = |kind: &str| Event::new(kind, &b"\x00\xffpayload"[..]);
    for _ in 0..events {
        let single = event("Opened")?.with_tags(tags.clone());
        store.append(&[single], None).await?;
    }
    let three = [
        event("Joined")?,
        event("Joined")?.with_metadata(&b"trace"[..]),
        event("Joined")?.with_metadata(&b""[..]),
    ];
    store.append(&three, None).await?;

    // An origin position no earlier seed used, so seeding twice is two writes.
    let next = store.head().await?.map_or(1, SequencePosition::get);
    let position = SequencePosition::new(next).ok_or("a head is never 0")?;
    let shipped = ReplicatedEvent::new(
        EventId::new(StoreId::from_bytes([9; 16]), position),
        RecordedAt::from_millis(-86_400_000),
        event("Shipped")?,
    );
    let guard = AppendCondition::new(Query::from_item(QueryItem::new(["Shipped"], tags)?));
    let answer = [event("Refunded")?];
    let group = IngestGroup::new(core::slice::from_ref(&shipped), &answer).with_guard(Some(&guard));
    store.ingest(&[group]).await?;
    Ok(())
}

/// Exports the log, sleeping for `pause` after each chunk.
///
/// The sleep is a timer and not a bare yield: a future that only wakes itself is
/// polled again in the same turn of the event loop, and no request gets in.
async fn export(
    store: &CloudflareIngestStore,
    after: Option<BackupEnd>,
    pause: Option<Duration>,
) -> core::result::Result<(Vec<u8>, BackupFile), Fault> {
    let mut export = match after {
        None => Export::full(store).await?,
        Some(end) => Export::following(store, end).await?,
    };
    let mut bytes = Vec::new();
    loop {
        match export.next().await? {
            Exported::Chunk(chunk) => bytes.extend(chunk),
            Exported::Done(file) => return Ok((bytes, file)),
        }
        if let Some(pause) = pause {
            Delay::from(pause).await;
        }
    }
}

/// Checks each file of `bytes`, then restores or compares the chain they make.
async fn restore(
    store: &CloudflareIngestStore,
    bytes: &[u8],
    lengths: &[usize],
    writes: bool,
) -> core::result::Result<String, Fault> {
    let mut rest = bytes;
    let mut checked = Vec::new();
    for &length in lengths {
        let (file, after) = rest.split_at_checked(length).ok_or("the body is short")?;
        let mut check = BackupCheck::new();
        for chunk in file.chunks(CHUNK) {
            check.feed(chunk)?;
        }
        checked.push(check.finish()?);
        rest = after;
    }
    let chain = Chain::new(checked)?;
    let mut restore = if writes {
        Restore::new(store, chain)
    } else {
        Restore::comparing(store, chain)
    };
    for chunk in bytes.chunks(CHUNK) {
        restore.feed(chunk).await?;
    }
    Ok(restored(&restore.finish().await?))
}

/// What a restore or a comparison did, as JSON.
fn restored(done: &Restored) -> String {
    format!(
        r#"{{"appended":{},"already_held":{},"store_goes_on":{}}}"#,
        done.appended, done.already_held, done.store_goes_on
    )
}

fn hex(bytes: &[u8]) -> String {
    // Four bits are always a digit, so `filter_map` drops nothing.
    bytes
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .filter_map(|digit| char::from_digit(u32::from(digit), 16))
        .collect()
}

fn parse_end(hex: &str) -> Option<BackupEnd> {
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|at| {
            let digits = hex.get(at..at.checked_add(2)?)?;
            u8::from_str_radix(digits, 16).ok()
        })
        .collect();
    BackupEnd::from_bytes(&bytes?)
}
