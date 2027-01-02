//! Cases beside the projection family, on the real runtime. The family has a rule
//! for large positions too; the case here also tries 2^53 + 1, the first integer a
//! JavaScript number cannot hold.
//!
//! [`Case::WithTheAppend`] is the one that matters most: `commit_sync` opens its
//! `transactionSync` inside the caller's, and whether a nested one is undone by
//! its parent is the runtime's behaviour, which the shim only models.

use core::fmt;

use happenstance_cloudflare::projection_store::CloudflareProjectionStore;
use happenstance_cloudflare::{CloudflareEventStore, SqlStorage, SqlValue};
use happenstance_core::{Authority, Checkpoint, Event, EventStore, ProjectionId, SequencePosition};
use worker::{Error, Result, State};

use super::beside;
use crate::append_in_transaction::Verdict;

/// The case a route names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// An append, its row and its checkpoint in one transaction of the caller's.
    WithTheAppend,
    /// Statements bound to too few values, and to too many.
    WrongArity,
    /// Checkpoints at positions no JavaScript number holds exactly.
    LargePositions,
    /// `happenstance::project_appended` beside an append (#804).
    SaveAndProject,
    /// `read_sync` inside the caller's transaction (#803).
    ReadInTransaction,
    /// The half before an eviction: a commit.
    Seed,
    /// The half after it: the commit is still there.
    Survived,
}

impl Case {
    /// The case a route names, or `None`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "with-the-append" => Some(Self::WithTheAppend),
            "wrong-arity" => Some(Self::WrongArity),
            "large-positions" => Some(Self::LargePositions),
            "save-and-project" => Some(Self::SaveAndProject),
            "read-in-transaction" => Some(Self::ReadInTransaction),
            "seed" => Some(Self::Seed),
            "survived" => Some(Self::Survived),
            _ => None,
        }
    }

    /// Whether the object's storage is spent once this case has answered.
    #[must_use]
    pub fn is_last_on_its_object(self) -> bool {
        self != Self::Seed
    }

    /// Runs the case.
    ///
    /// # Errors
    ///
    /// When the harness itself fails: a statement of its own, or a step the case
    /// only relies on. What the case is about is a [`Verdict`].
    pub async fn run(self, state: &State) -> Result<Verdict> {
        let subject = Subject::open(state)?;
        match self {
            Self::WithTheAppend => with_the_append(state, &subject).await,
            Self::WrongArity => wrong_arity(&subject).await,
            Self::LargePositions => large_positions(&subject),
            Self::SaveAndProject => beside::save_and_project(state).await,
            Self::ReadInTransaction => beside::read_in_transaction(state),
            Self::Seed => seed(&subject),
            Self::Survived => survived(&subject).await,
        }
    }
}

/// Both stores over the object's unprefixed tables, and an application's own.
struct Subject {
    sql: SqlStorage,
    log: CloudflareEventStore,
    models: CloudflareProjectionStore,
    id: ProjectionId,
}

/// What the object holds: events, the balance, and the projection's checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Held {
    head: Option<SequencePosition>,
    balance: Option<i64>,
    checkpoint: Checkpoint,
}

impl Subject {
    fn open(state: &State) -> Result<Self> {
        let sql = SqlStorage::from_state(state);
        let log = CloudflareEventStore::new(sql.clone());
        log.migrate().map_err(failed)?;
        let models =
            CloudflareProjectionStore::from_object_state(state.as_raw()).map_err(failed)?;
        models.migrate().map_err(failed)?;
        sql.exec(
            "CREATE TABLE IF NOT EXISTS balance (account TEXT PRIMARY KEY, amount INTEGER NOT NULL)",
            &[],
        )
        .map_err(failed)?;
        let id = ProjectionId::new("balances").map_err(failed)?;
        Ok(Self {
            sql,
            log,
            models,
            id,
        })
    }

    async fn held(&self) -> Result<Held> {
        let mut rows = self
            .sql
            .exec("SELECT amount FROM balance WHERE account = 'a'", &[])
            .map_err(failed)?;
        let balance = match rows.next_row().transpose().map_err(failed)? {
            None => None,
            Some(row) => match row.values() {
                [SqlValue::Integer(amount)] => Some(*amount),
                other => return Err(failed(format!("not a balance: {other:?}"))),
            },
        };
        Ok(Held {
            head: self.log.head().await.map_err(failed)?,
            balance,
            checkpoint: self.models.checkpoint_sync(&self.id).map_err(failed)?,
        })
    }

    /// Appends one event, credits account `a` through a step that reads the
    /// balance first, and moves the checkpoint to the event.
    fn deposit(&self, amount: i64) -> Result<()> {
        let event = Event::new("Deposited", "{}").map_err(failed)?;
        let position = self.log.append_sync(&[event], None).map_err(failed)?;
        let mut batch = self.models.batch();
        batch.push(
            "INSERT OR IGNORE INTO balance (account, amount) VALUES ('a', 0)",
            [],
        );
        batch.push_step(move |sql| {
            let mut rows = sql.exec("SELECT amount FROM balance WHERE account = 'a'", &[])?;
            if let Some(row) = rows.next_row().transpose()?
                && let [SqlValue::Integer(held)] = row.values()
            {
                sql.exec(
                    "UPDATE balance SET amount = ?1 WHERE account = 'a'",
                    &[SqlValue::Integer(held.saturating_add(amount))],
                )?;
            }
            Ok(())
        });
        self.models
            .commit_sync(batch, &self.id, position, Authority::Live)
            .map_err(failed)
    }
}

/// An append, its row and its checkpoint in one transaction of the caller's:
/// together when it commits, none when it fails after all three, and only the
/// projection's half undone when the caller swallows its error.
///
/// Rejects a runtime, or a store, whose inner `transactionSync` is durable before
/// the outer one returns.
///
/// # Errors
///
/// [`Case::run`]'s.
async fn with_the_append(state: &State, subject: &Subject) -> Result<Verdict> {
    let storage = state.storage();

    storage.transaction_sync(|| subject.deposit(7))?;
    let committed = subject.held().await?;
    let Some(head) = committed.head else {
        return Ok(Verdict::Violated("the event did not land".to_owned()));
    };
    let expected = Held {
        head: Some(head),
        balance: Some(7),
        checkpoint: Checkpoint::Live { through: head },
    };
    if committed != expected {
        return Ok(violated("a transaction that commits", committed, expected));
    }

    let changed_its_mind = "the application changed its mind";
    match storage.transaction_sync(|| -> Result<()> {
        subject.deposit(100)?;
        Err(Error::RustError(changed_its_mind.to_owned()))
    }) {
        Ok(()) => {
            return Ok(Verdict::Violated(
                "the callback's error did not come back".to_owned(),
            ));
        }
        Err(error) if error.to_string().contains(changed_its_mind) => {}
        Err(error) => return Err(error),
    }
    let rolled_back = subject.held().await?;
    if rolled_back != committed {
        return Ok(violated("a transaction that fails", rolled_back, committed));
    }

    // The inner transaction alone: its failure is swallowed, so the event stays
    // and the rows its batch had written do not.
    subject
        .sql
        .exec(
            "CREATE TRIGGER refuse_checkpoint BEFORE UPDATE ON projection_checkpoint \
             BEGIN SELECT RAISE(ABORT, 'armed'); END",
            &[],
        )
        .map_err(failed)?;
    let mut refused = false;
    storage.transaction_sync(|| -> Result<()> {
        refused = subject.deposit(100).is_err();
        Ok(())
    })?;
    if !refused {
        return Ok(Verdict::Violated(
            "the armed commit was accepted".to_owned(),
        ));
    }
    let behind = subject.held().await?;
    if behind.head <= committed.head
        || (behind.balance, behind.checkpoint) != (committed.balance, committed.checkpoint)
    {
        return Ok(Verdict::Violated(format!(
            "after a swallowed commit failure the object holds {behind:?}; before it, {committed:?}"
        )));
    }
    Ok(Verdict::Holds)
}

/// The runtime refuses a statement bound to too few values or too many, and the
/// commit moves nothing: `CloudflareBatch::push` promises both.
///
/// # Errors
///
/// [`Case::run`]'s.
async fn wrong_arity(subject: &Subject) -> Result<Verdict> {
    let before = subject.held().await?;
    for (what, values) in [("too few", 1), ("too many", 3)] {
        let mut batch = subject.models.batch();
        batch.push("INSERT INTO balance (account, amount) VALUES ('a', 7)", []);
        batch.push(
            "INSERT INTO balance (account, amount) VALUES (?1, ?2)",
            (0..values).map(SqlValue::Integer),
        );
        let commit = subject.models.commit_sync(
            batch,
            &subject.id,
            SequencePosition::FIRST,
            Authority::Live,
        );
        if commit.is_ok() {
            return Ok(Verdict::Violated(format!("{what} values were accepted")));
        }
        let after = subject.held().await?;
        if after != before {
            return Ok(violated(what, after, before));
        }
    }
    Ok(Verdict::Holds)
}

/// A checkpoint reads back exactly at positions a JavaScript number rounds.
///
/// `happenstance`'s runner commits one before it reads an event: a 63-bit
/// fingerprint of the log it reads. A store that binds a position as a number
/// refuses it, or hands back its neighbour.
///
/// # Errors
///
/// [`Case::run`]'s.
fn large_positions(subject: &Subject) -> Result<Verdict> {
    // The first integer a double cannot hold, then the runner's largest.
    for raw in [(1_u64 << 53) + 1, i64::MAX.unsigned_abs()] {
        let position = SequencePosition::new(raw).ok_or_else(|| failed("zero is no position"))?;
        subject
            .models
            .commit_sync(
                subject.models.batch(),
                &subject.id,
                position,
                Authority::Live,
            )
            .map_err(failed)?;
        let read = subject
            .models
            .checkpoint_sync(&subject.id)
            .map_err(failed)?;
        if read != (Checkpoint::Live { through: position }) {
            return Ok(Verdict::Violated(format!(
                "committed at {raw}, the checkpoint reads {read:?}"
            )));
        }
    }
    Ok(Verdict::Holds)
}

/// The rows and the checkpoint [`survived`] looks for.
///
/// # Errors
///
/// [`Case::run`]'s.
fn seed(subject: &Subject) -> Result<Verdict> {
    subject.deposit(7)?;
    Ok(Verdict::Holds)
}

/// In a new instance of the object, both halves of the commit are there.
///
/// # Errors
///
/// [`Case::run`]'s.
async fn survived(subject: &Subject) -> Result<Verdict> {
    match subject.held().await? {
        Held {
            head: Some(head),
            balance: Some(7),
            checkpoint: Checkpoint::Live { through },
        } if through == head => Ok(Verdict::Holds),
        lost => Ok(Verdict::Violated(format!(
            "after an eviction the object holds {lost:?}"
        ))),
    }
}

/// A violation naming what was held and what should have been.
fn violated(when: &str, held: Held, expected: Held) -> Verdict {
    Verdict::Violated(format!(
        "after {when} the object holds {held:?}, not {expected:?}"
    ))
}

/// `error` as the one error type `transaction_sync` accepts.
fn failed(error: impl fmt::Display) -> Error {
    Error::RustError(error.to_string())
}
