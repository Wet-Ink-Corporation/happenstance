//! One account, two areas, and one rule over both: spending stays within 100.

use core::fmt;

use happenstance::{
    AppendCondition, AppendError, Event, EventStore, EventType, InvalidEventType, InvalidQuery,
    InvalidTag, Query, QueryItem, SequencePosition, Tag, Tags, read_decision_model,
};
use happenstance_sqlite::event_store::{SqliteEventStore, SqliteEventStoreError};
use happenstance_sync::runner::Adjudicate;
use happenstance_sync::{Classify, EventGroup, FailureClass};

/// The most the account may spend, over every area.
pub const BUDGET: u64 = 100;

const SPENT: EventType = EventType::from_static("Spent");
const REVERSED: EventType = EventType::from_static("SpendingReversed");

/// A part of the account. Who may see it is decided by its tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    /// The shop's own purchases.
    Shop,
    /// Wages, which the shop's devices may not see.
    Payroll,
}

impl fmt::Display for Area {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Shop => "shop",
            Self::Payroll => "payroll",
        })
    }
}

/// The tag every event of the account carries.
///
/// # Errors
///
/// None in practice, because the tag is fixed. Parsing a tag is fallible, and
/// the error costs a caller that already returns one nothing.
pub fn account() -> Result<Tag, InvalidTag> {
    Tag::key_value("account", "1")
}

/// The tag every event of `area` carries.
///
/// # Errors
///
/// As [`account`].
pub fn area_tag(area: Area) -> Result<Tag, InvalidTag> {
    Tag::key_value("area", &area.to_string())
}

/// `amount` spent in `area`.
///
/// # Errors
///
/// [`BudgetError::Tag`] or [`BudgetError::EventType`], and neither in practice:
/// see [`account`].
pub fn spent(area: Area, amount: u64) -> Result<Event, BudgetError> {
    entry(SPENT, area, amount.to_string())
}

/// An entry of nothing spent in `area`, written in `len` digits: a payload of a
/// known size that the rule still reads.
pub(super) fn nothing_spent(area: Area, len: usize) -> Result<Event, BudgetError> {
    entry(SPENT, area, "0".repeat(len))
}

/// The payload is the amount in decimal, which keeps this module free of a
/// codec. An application uses typed events, as the rest of this crate does.
fn entry(event_type: EventType, area: Area, amount: String) -> Result<Event, BudgetError> {
    let tags: Tags = [account()?, area_tag(area)?].into_iter().collect();
    Ok(Event::new(event_type, amount.into_bytes())?.with_tags(tags))
}

/// The amount in an entry's payload, or `None` if it holds something else.
fn amount(event: &Event) -> Option<u64> {
    core::str::from_utf8(event.data()).ok()?.parse().ok()
}

/// Whether `event` is spending on the account, of an amount the budget could
/// ever allow: the only kind of event a device may write.
///
/// The type matters as much as the tag. A device that could write a reversal
/// would free budget it never had, and one that could write an amount nobody
/// can read would stop the hub's rule for everyone. No device's own decision
/// lets through more than [`BUDGET`], so a larger amount did not come from one.
#[must_use]
pub fn is_spending(event: &Event) -> bool {
    event.event_type() == &SPENT
        && amount(event).is_some_and(|amount| amount <= BUDGET)
        && account().is_ok_and(|tag| event.tags().contains(&tag))
}

/// Spending among `events`, less what was reversed.
///
/// The two sums are wider than an entry, so no log is long enough to reach
/// their ceiling. In a `u64`, one huge entry and its reversal would hold both
/// sums at the ceiling, and the total would be nothing ever after.
fn total<'a>(events: impl IntoIterator<Item = &'a Event>) -> Result<u64, BudgetError> {
    let (mut added, mut taken) = (0_u128, 0_u128);
    for event in events {
        let amount = u128::from(amount(event).ok_or(BudgetError::NotAnAmount)?);
        let side = if event.event_type() == &REVERSED {
            &mut taken
        } else {
            &mut added
        };
        *side = side.saturating_add(amount);
    }
    // A total too large for a `u64` is over any budget, and stays so as its
    // largest value.
    Ok(u64::try_from(added.saturating_sub(taken)).unwrap_or(u64::MAX))
}

/// The entries that count towards the budget, in `area` or over the account.
fn entries(area: Option<Area>) -> Result<Query, BudgetError> {
    let scope: Tags = [area.map_or_else(account, area_tag)?].into_iter().collect();
    Ok(Query::from_item(QueryItem::new([SPENT, REVERSED], scope)?))
}

/// What `store` knows was spent in `area`, or over the whole account.
///
/// # Errors
///
/// [`BudgetError`] if the log cannot be read or holds an entry with no amount.
pub async fn total_in(store: &SqliteEventStore, area: Option<Area>) -> Result<u64, BudgetError> {
    Ok(known(store, area).await?.0)
}

/// The total, and the condition that it still holds when something is appended.
async fn known(
    store: &SqliteEventStore,
    area: Option<Area>,
) -> Result<(u64, AppendCondition), BudgetError> {
    let query = entries(area)?;
    let (found, last) = read_decision_model(store, &query)
        .await
        .map_err(BudgetError::Read)?;
    let condition = AppendCondition::new(query).after_every_guard_opt(last);
    Ok((total(found.iter().map(|held| &held.event))?, condition))
}

/// Spends `amount` in `area`, deciding against every entry `store` holds. At the
/// hub that is the whole account. On a device it is only what the slice shows.
///
/// # Errors
///
/// [`BudgetError::OverBudget`] if the history in view already refuses it.
pub async fn spend(
    store: &SqliteEventStore,
    area: Area,
    amount: u64,
) -> Result<SequencePosition, BudgetError> {
    let (known, condition) = known(store, None).await?;
    if known.saturating_add(amount) > BUDGET {
        return Err(BudgetError::OverBudget { known, amount });
    }
    EventStore::append(store, &[spent(area, amount)?], Some(&condition))
        .await
        .map_err(BudgetError::Append)
}

/// The hub's rule, judged over the whole log as each write arrives from a
/// slice store: spending past the budget lands with its reversal.
///
/// It reads the hub, and the edge ingests after that in a write of its own. So
/// something the hub appends between the two is not counted, and nothing judges
/// it later. This program runs one thing at a time. A server that does not must
/// let one writer into the hub at once, or total the account again afterwards.
#[derive(Debug, Clone)]
pub struct WithinBudget {
    hub: SqliteEventStore,
    answer: Area,
}

impl WithinBudget {
    /// The rule for writes that arrive from `area`'s slice store, reading what
    /// `hub` holds.
    ///
    /// The reversal carries that area's tag. Without it the reversal is outside
    /// the slice, and the device that spent the money never hears.
    #[must_use]
    pub const fn new(hub: SqliteEventStore, area: Area) -> Self {
        Self { hub, answer: area }
    }

    /// What `group` adds that the hub does not hold yet.
    ///
    /// The runner asks about every write it pulls, the hub's own included when
    /// they come back from the slice store. Those were counted when they were
    /// written. An event that is not an entry is passed over: this rule has no
    /// opinion on it, and failing would stop the edge for everyone.
    async fn new_spending(&self, group: &EventGroup) -> Result<u64, BudgetError> {
        let entries = entries(None)?;
        let counted = group.events.iter().filter(|replicated| {
            let event = &replicated.event;
            entries.matches(event.event_type(), event.tags())
        });
        let mut new = Vec::with_capacity(group.events.len());
        for replicated in counted {
            let held = EventStore::contains_event_id(&self.hub, replicated.id)
                .await
                .map_err(BudgetError::Read)?;
            if !held {
                new.push(&replicated.event);
            }
        }
        total(new)
    }
}

impl Adjudicate for WithinBudget {
    type Error = BudgetError;

    /// # Errors
    ///
    /// [`BudgetError`] if the hub cannot be read or an entry has no amount.
    /// Nothing in the batch is written.
    async fn compensation(
        &self,
        group: &EventGroup,
        earlier: &[EventGroup],
    ) -> Result<Vec<Event>, BudgetError> {
        let arriving = self.new_spending(group).await?;
        if arriving == 0 {
            return Ok(Vec::new());
        }
        let mut held = total_in(&self.hub, None).await?;
        // The writes before this one in the same batch have not landed yet. One
        // that breaks the budget lands with its reversal and adds nothing.
        for before in earlier {
            let after = held.saturating_add(self.new_spending(before).await?);
            if after <= BUDGET {
                held = after;
            }
        }
        if held.saturating_add(arriving) <= BUDGET {
            return Ok(Vec::new());
        }
        Ok(vec![entry(REVERSED, self.answer, arriving.to_string())?])
    }
}

/// What a decision or the rule can fail with.
#[derive(Debug, thiserror::Error)]
pub enum BudgetError {
    /// The decision said no.
    #[error("{amount} more would pass the budget of {BUDGET}, with {known} spent here already")]
    OverBudget {
        /// What this store knows was spent.
        known: u64,
        /// What was asked for.
        amount: u64,
    },
    /// The log could not be read.
    #[error("reading the log")]
    Read(#[source] SqliteEventStoreError),
    /// The append was refused or failed.
    #[error("appending")]
    Append(#[source] AppendError<SqliteEventStoreError>),
    /// An entry's payload is not an amount.
    #[error("an entry with no amount")]
    NotAnAmount,
    /// A tag did not parse.
    #[error(transparent)]
    Tag(#[from] InvalidTag),
    /// A query did not build.
    #[error(transparent)]
    Query(#[from] InvalidQuery),
    /// An event type did not parse.
    #[error(transparent)]
    EventType(#[from] InvalidEventType),
}

impl Classify for BudgetError {
    /// A failed read keeps the store's own class. Everything else fails the
    /// same way on every retry.
    fn class(&self) -> FailureClass {
        match self {
            Self::Read(error) => error.class(),
            Self::OverBudget { .. }
            | Self::Append(_)
            | Self::NotAnAmount
            | Self::Tag(_)
            | Self::Query(_)
            | Self::EventType(_) => FailureClass::Stop,
        }
    }
}
