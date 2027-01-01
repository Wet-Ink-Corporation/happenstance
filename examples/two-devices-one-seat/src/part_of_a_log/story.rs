//! The program's steps, told as they happen.

use std::io::Write;
use std::path::Path;

use happenstance::EventStore;
use happenstance_sqlite::event_store::SqliteEventStore;
use happenstance_sync::runner::EdgeState;

use super::budget::{Area, BUDGET, BudgetError, spend, spent, total_in};
use super::error::PartError;
use super::world::{SliceStore, Till, log};

/// Runs the whole thing on files under `dir`, and writes what happened to
/// `out`. Every number in the text is read back from a file.
///
/// # Errors
///
/// Any [`PartError`], from the first step that failed.
pub async fn tell(dir: &Path, out: &mut impl Write) -> Result<(), PartError> {
    let hub = SqliteEventStore::open(dir.join("hub.db"))?;
    spend(&hub, Area::Payroll, 60).await?;
    let old = spend(&hub, Area::Shop, 10).await?;
    spend(&hub, Area::Shop, 5).await?;
    // One write across both areas. It is one unit, so the slice leaves it out.
    let both = [spent(Area::Shop, 1)?, spent(Area::Payroll, 1)?];
    EventStore::append(&hub, &both, None).await?;
    let (held, total) = (log(&hub).await?.len(), total_in(&hub, None).await?);
    writeln!(
        out,
        "The hub holds {held} events, and {total} of the budget of {BUDGET} is spent."
    )?;

    writeln!(out, "\nAn access boundary")?;
    let mut shop = SliceStore::open(&dir.join("shop.db"), &hub, Area::Shop, None)?;
    let mut till = Till::open(&dir.join("till.db"), &shop)?;
    shop.feed().await?;
    till.sync().await?;
    let held = log(till.store()).await?.len();
    writeln!(
        out,
        "  The till syncs the shop's slice store and holds {held} events."
    )?;

    writeln!(out, "\nA recent window")?;
    let mut recent = SliceStore::open(&dir.join("recent.db"), &hub, Area::Shop, Some(old))?;
    let mut phone = Till::open(&dir.join("phone.db"), &recent)?;
    recent.feed().await?;
    phone.sync().await?;
    let held = log(phone.store()).await?.len();
    writeln!(
        out,
        "  A phone syncs what came after the shop's first purchase, and holds {held}."
    )?;

    writeln!(out, "\nA decision that could not see everything")?;
    let known = total_in(till.store(), Some(Area::Shop)).await?;
    spend(till.store(), Area::Shop, 50).await?;
    writeln!(
        out,
        "  The till spends 50. It knows of {known}, so it sees nothing wrong."
    )?;
    till.sync().await?;
    shop.feed().await?;
    till.sync().await?;
    let known = total_in(till.store(), Some(Area::Shop)).await?;
    let total = total_in(&hub, None).await?;
    writeln!(
        out,
        "  The hub reverses it and stays at {total}. The till hears, and knows of {known} again."
    )?;

    writeln!(out, "\nA push outside the slice")?;
    EventStore::append(till.store(), &[spent(Area::Payroll, 1)?], None).await?;
    till.sync().await?;
    let sent = match till.state() {
        EdgeState::PushParked(_) => "The push is refused, and its edge sends no more",
        _ => "The push is taken",
    };
    writeln!(out, "  The till writes to the payroll. {sent}.")?;
    spend(&hub, Area::Shop, 2).await?;
    shop.feed().await?;
    till.sync().await?;
    let known = total_in(till.store(), Some(Area::Shop)).await?;
    writeln!(
        out,
        "  It still hears what the shop does, and knows of {known}."
    )?;
    match spend(till.store(), Area::Shop, 90).await {
        Err(refused @ BudgetError::OverBudget { .. }) => writeln!(
            out,
            "  It still keeps the rule as far as it can see: {refused}."
        )?,
        Err(failed) => return Err(failed.into()),
        Ok(_) => writeln!(out, "  It spent 90 more, past the budget.")?,
    }

    writeln!(out, "\nThe end of access")?;
    till.close_the_door();
    match till.sync().await {
        Err(PartError::Sync(_)) if matches!(till.state(), EdgeState::Stopped(_)) => writeln!(
            out,
            "  The till asks again and is turned away. Its edge stops."
        )?,
        Err(failed) => return Err(failed),
        Ok(()) => writeln!(out, "  The till asks again and is let in.")?,
    }
    let held = log(till.store()).await?.len();
    writeln!(
        out,
        "  Its file still holds {held} events, until the application deletes it."
    )?;
    Ok(())
}
