//! An append inside the caller's own `transactionSync`, on the real primitive
//! (#555).
//!
//! The rule is [`a_later_error_removes_the_events`]: an application appends
//! inside its own transaction, writes a row of its own, and then fails. The
//! events, their tags and the application's row must all be gone, and the store
//! must still work. A second transaction that succeeds is the control: both the
//! event and the row must be there.
//!
//! # The wrong implementation it rejects
//!
//! [`Subject::SpawnedAppend`]. `EventStore::append` is `async` and the callback of
//! `transactionSync` is not, so the obvious bridge is to spawn the future and
//! let it finish when the callback has returned. It compiles, it lands every
//! event when nothing goes wrong, and it writes them **outside** the
//! transaction: a rollback removes the application's row and leaves the event
//! that says it happened. `CloudflareEventStore::append_sync` is what the rule
//! accepts.

use core::fmt;

use happenstance_cloudflare::happenstance_core::{
    AppendCondition, Event, EventStore, Query, QueryItem, Tags,
};
use happenstance_cloudflare::{CloudflareEventStore, SqlStorage, SqlValue};
use worker::js_sys::Promise;
use worker::wasm_bindgen::JsValue;
use worker::wasm_bindgen_futures::{JsFuture, spawn_local};
use worker::{Error, Result, State, Storage};

/// The events one transaction appends: enough that the store writes their rows
/// in several statements (#563), so a rollback has positions the store chose
/// itself to take back, and not only one from the table's counter.
const BATCH: u32 = 26;

/// The subjects a runner may name in `/append-in-transaction/<subject>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    /// `CloudflareEventStore::append_sync`.
    AppendSync,
    /// The wrong bridge: `append`, spawned from inside the callback.
    SpawnedAppend,
}

impl Subject {
    /// The subject a route names, or `None`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "append-sync" => Some(Self::AppendSync),
            "spawned-append" => Some(Self::SpawnedAppend),
            _ => None,
        }
    }

    /// Appends `events` from inside a `transactionSync` callback, the subject's
    /// way.
    fn append(self, store: &CloudflareEventStore, events: Vec<Event>) -> Result<()> {
        match self {
            Self::AppendSync => store.append_sync(&events, None).map(drop).map_err(failed),
            Self::SpawnedAppend => {
                // A second handle onto the same log, because the task outlives
                // the callback.
                let store = store.clone();
                spawn_local(async move {
                    if let Err(error) = store.append(&events, None).await {
                        worker::console_error!("the spawned append failed: {error}");
                    }
                });
                Ok(())
            }
        }
    }
}

/// What the rule found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Every assertion held.
    Holds,
    /// One did not; the text says which.
    Violated(String),
}

/// What the object holds: events, tag rows, and the application's balance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    events: i64,
    tags: i64,
    balance: i64,
}

impl Held {
    fn read(sql: &SqlStorage) -> Result<Self> {
        Ok(Self {
            events: integer(sql, "SELECT count(*) AS n FROM event")?,
            tags: integer(sql, "SELECT count(*) AS n FROM event_tag")?,
            balance: integer(sql, "SELECT balance AS n FROM account")?,
        })
    }
}

/// Runs the rule against `subject`, over the object's own unprefixed log.
///
/// # Errors
///
/// When the harness itself fails: a statement of its own, or the control
/// transaction. A subject that breaks the rule is a [`Verdict::Violated`].
pub async fn a_later_error_removes_the_events(state: &State, subject: Subject) -> Result<Verdict> {
    let sql = SqlStorage::from_state(state);
    let storage = state.storage();
    let store = CloudflareEventStore::new(sql.clone());
    store.migrate().map_err(failed)?;
    sql.exec("CREATE TABLE account (balance INTEGER NOT NULL)", &[])
        .map_err(failed)?;
    sql.exec("INSERT INTO account VALUES (0)", &[])
        .map_err(failed)?;

    // The control: with no error the events and the row all land, so a subject
    // that writes nothing at all cannot pass.
    deposit(&storage, &sql, &store, subject, "Opened", None)?;
    turn().await?;
    let opened = Held::read(&sql)?;
    let expected = Held {
        events: i64::from(BATCH),
        tags: i64::from(BATCH),
        balance: 7,
    };
    if opened != expected {
        return Ok(Verdict::Violated(format!(
            "a transaction that commits holds {opened:?}, not {expected:?}"
        )));
    }
    let head = store.head().await.map_err(failed)?;

    let changed_its_mind = "the application changed its mind";
    match deposit(
        &storage,
        &sql,
        &store,
        subject,
        "Deposited",
        Some(changed_its_mind),
    ) {
        Ok(()) => {
            return Ok(Verdict::Violated(
                "the callback's error did not come back".to_owned(),
            ));
        }
        Err(error) if error.to_string().contains(changed_its_mind) => {}
        Err(error) => return Err(error),
    }
    // A write a subject put off past the callback lands by now, if ever.
    turn().await?;

    let after = Held::read(&sql)?;
    if after != opened {
        return Ok(Verdict::Violated(format!(
            "after a rollback the object holds {after:?}, not {opened:?}"
        )));
    }
    let head_after = store.head().await.map_err(failed)?;
    if head_after != head {
        return Ok(Verdict::Violated(format!(
            "after a rollback head is {head_after:?}, not {head:?}"
        )));
    }

    // Usable, and under a condition the rolled-back event would violate.
    let nothing_deposited = AppendCondition::new(Query::from_item(
        QueryItem::of_types(["Deposited"]).map_err(failed)?,
    ));
    let next = store
        .append(&[event("Deposited")?], Some(&nothing_deposited))
        .await;
    match next {
        Ok(position) if Some(position) > head => Ok(Verdict::Holds),
        Ok(position) => Ok(Verdict::Violated(format!(
            "the next append landed at {position}, not past {head:?}"
        ))),
        Err(error) => Ok(Verdict::Violated(format!(
            "the store is not usable after a rollback: {error}"
        ))),
    }
}

/// One application transaction: append, credit the account, and then fail with
/// `then_fail` if it is given.
fn deposit(
    storage: &Storage,
    sql: &SqlStorage,
    store: &CloudflareEventStore,
    subject: Subject,
    event_type: &str,
    then_fail: Option<&str>,
) -> Result<()> {
    let events = (0..BATCH)
        .map(|_| event(event_type))
        .collect::<Result<Vec<_>>>()?;
    storage.transaction_sync(|| {
        subject.append(store, events)?;
        sql.exec(
            "UPDATE account SET balance = balance + ?",
            &[SqlValue::Integer(7)],
        )
        .map_err(failed)?;
        then_fail.map_or(Ok(()), |why| Err(Error::RustError(why.to_owned())))
    })
}

/// Yields to the microtask queue twice, so a task spawned before the call has
/// run.
async fn turn() -> Result<()> {
    for _ in 0..2 {
        JsFuture::from(Promise::resolve(&JsValue::UNDEFINED)).await?;
    }
    Ok(())
}

/// One event carrying one tag.
fn event(event_type: &str) -> Result<Event> {
    let tags = Tags::from_pairs([("account", "a")]).map_err(failed)?;
    Ok(Event::new(event_type, "{}")
        .map_err(failed)?
        .with_tags(tags))
}

/// The one integer `statement` answers.
fn integer(sql: &SqlStorage, statement: &str) -> Result<i64> {
    let mut cursor = sql.exec(statement, &[]).map_err(failed)?;
    match cursor.next_row().transpose().map_err(failed)? {
        Some(row) => match row.values() {
            [SqlValue::Integer(value)] => Ok(*value),
            other => Err(Error::RustError(format!(
                "`{statement}` answered {other:?}"
            ))),
        },
        None => Err(Error::RustError(format!("`{statement}` answered no row"))),
    }
}

/// `error` as the one error type `transaction_sync` accepts.
fn failed(error: impl fmt::Display) -> Error {
    Error::RustError(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::Subject;

    #[test]
    fn a_route_names_one_subject_or_none() {
        assert_eq!(Subject::parse("append-sync"), Some(Subject::AppendSync));
        assert_eq!(
            Subject::parse("spawned-append"),
            Some(Subject::SpawnedAppend)
        );
        assert_eq!(Subject::parse("append"), None);
    }
}
