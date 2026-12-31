//! Erasing one person from a log nobody can edit.
//!
//! A customer's name and email address go into the log encrypted, under a key
//! that belongs to that customer alone. When they ask to be forgotten, the key
//! is destroyed. Every event stays where it was, every order still counts, and
//! nobody can read who placed it, not from the log and not from a backup made
//! before they asked.
//!
//! The order of the two steps matters. The request is appended first and the
//! key destroyed second, by reading the requests back out of the log
//! ([`destroy_erased_keys`]). So a program that stops between the two finishes
//! the job when it next starts.
//!
//! The guide page is `docs/erase-personal-data.md`.
//!
//! Run with `cargo run -p erasing-a-customer`.

mod domain;
mod keys;
mod view;

use std::io::{self, Write as _};
use std::path::Path;

use anyhow::{Result, bail, ensure};
use happenstance::{
    DomainEvent as _, EventStore as _, Json, Query, QueryItem, ReadOptions, collect,
};
use happenstance_sqlite::connection::open_configured;
use happenstance_sqlite::event_store::SqliteEventStore;

use domain::{CUSTOMER_ERASED, Contact, CustomerId, Shop, erase, order, register};
use keys::KeyRing;
use view::catch_up;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let directory = std::env::temp_dir().join(format!("happenstance-erase-{}", std::process::id()));
    std::fs::create_dir_all(&directory)?;

    // A function of its own, so every file is closed before the directory goes.
    let outcome = run(&directory).await;
    std::fs::remove_dir_all(&directory)?;
    outcome
}

/// Everything this program does, with its files in `directory`.
async fn run(directory: &Path) -> Result<()> {
    let log = directory.join("log.db");
    let backup = directory.join("backup.db");
    let events = SqliteEventStore::open(&log)?;
    let mut keys = KeyRing::new();

    let ada = CustomerId::new("c-1")?;
    let grace = CustomerId::new("c-2")?;
    register(&events, &mut keys, &ada, &contact("Ada Lovelace", "ada")).await?;
    register(
        &events,
        &mut keys,
        &grace,
        &contact("Grace Hopper", "grace"),
    )
    .await?;
    order(&events, &ada, 120).await?;
    order(&events, &ada, 80).await?;
    order(&events, &grace, 45).await?;

    let live = directory.join("view.db");
    let before = catch_up(&live, &events, &keys).await?;
    show("the view, before", &before)?;

    // `VACUUM INTO` is how a SQLite log is backed up while it is in use.
    open_configured(&log)?.execute("VACUUM INTO ?1", [path_text(&backup)?])?;
    names_are_nowhere_in(&backup)?;
    show(
        "the log's file",
        &["no name and no email address, before anyone asked".to_owned()],
    )?;

    erase(&events, &ada).await?;
    let destroyed = destroy_erased_keys(&events, &mut keys).await?;
    show(
        "c-1 asks to be forgotten",
        &[format!("request appended, {destroyed} key(s) destroyed")],
    )?;

    let after = catch_up(&live, &events, &keys).await?;
    show("the view, caught up after the erasure", &after)?;

    let replayed = catch_up(&directory.join("replayed.db"), &events, &keys).await?;
    show("a new view, replayed from the first event", &replayed)?;
    ensure!(replayed == after, "the replay disagrees with the live view");

    // The backup has no `CustomerErased` in it. The key store has the marker,
    // and that is enough.
    let old = SqliteEventStore::open(&backup)?;
    let restored = catch_up(&directory.join("restored.db"), &old, &keys).await?;
    show("a new view, replayed from the old backup", &restored)?;

    show(
        "a decision after the erasure",
        &[refused(&events, &ada).await?],
    )?;
    show(
        "a lost key is not an erasure",
        &[stopped(&directory.join("lost.db"), &events).await?],
    )?;
    Ok(())
}

/// Destroys the key of every customer the log says was erased, and returns how
/// many there are.
///
/// Safe to run again, so run it when the program starts as well as after an
/// erasure. A device that synced the log and keeps keys of its own runs it too.
pub(crate) async fn destroy_erased_keys(
    events: &SqliteEventStore,
    keys: &mut KeyRing,
) -> Result<usize> {
    let erasures = Query::from_item(QueryItem::of_types([CUSTOMER_ERASED])?);
    let found = collect(events.read(&erasures, ReadOptions::new())).await?;
    for event in &found {
        let erased = Shop::decode(&Json, event.event_type(), event.event.data())?;
        keys.destroy(erased.customer().as_str());
    }
    Ok(found.len())
}

/// An order for an erased customer, which the decision refuses.
async fn refused(events: &SqliteEventStore, customer: &CustomerId) -> Result<String> {
    match order(events, customer, 10).await {
        Ok(()) => bail!("an order for an erased customer should have been refused"),
        Err(refusal) => Ok(format!("refused: {refusal}")),
    }
}

/// The same log replayed with an empty key store, which stops the view.
async fn stopped(path: &Path, events: &SqliteEventStore) -> Result<String> {
    match catch_up(path, events, &KeyRing::new()).await {
        Ok(rows) => bail!("a lost key was read as an erasure: {rows:?}"),
        // `:#` prints the causes too, and the lost key is one of them.
        Err(error) => Ok(format!("stopped: {error:#}")),
    }
}

/// Checks that no contact can be read in the file at `path`.
fn names_are_nowhere_in(path: &Path) -> Result<()> {
    let file = std::fs::read(path)?;
    let holds = |text: &str| {
        file.windows(text.len())
            .any(|bytes| bytes == text.as_bytes())
    };

    // The control: text this file does hold is found by the same search.
    ensure!(
        holds("CustomerRegistered"),
        "the search finds nothing at all"
    );
    for text in ["Ada", "Lovelace", "ada@", "Grace", "Hopper", "grace@"] {
        ensure!(!holds(text), "the log holds `{text}` in the clear");
    }
    Ok(())
}

/// A customer's details.
fn contact(name: &str, mailbox: &str) -> Contact {
    Contact {
        name: name.to_owned(),
        email: format!("{mailbox}@example.com"),
    }
}

/// `path` as SQLite takes it.
fn path_text(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| anyhow::anyhow!("{} is not UTF-8", path.display()))
}

/// Prints one section.
fn show(heading: &str, lines: &[String]) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "== {heading} ==")?;
    for line in lines {
        writeln!(out, "   {line}")?;
    }
    writeln!(out)
}
