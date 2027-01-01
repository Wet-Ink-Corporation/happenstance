//! A device that may hold only part of a log, on SQLite files.
//!
//! ```console
//! cargo run -p two-devices-one-seat --example part-of-a-log
//! ```
//!
//! One account has two areas, the shop and the payroll, and one rule over both:
//! spending stays within 100. The shop's devices may not see the payroll, and
//! the rule still has to hold.
//!
//! The hub keeps the whole log. For each part that somebody may hold it also
//! keeps a *slice store*: an ordinary store, which the hub's own edge feeds. A
//! device syncs the slice store whole, and to the device that is an ordinary
//! central store. ADR-0129 is the decision behind it, and the guide page
//! `docs/hold-part-of-a-log.md` has the how-to.
//!
//! - [`Slice`] is the view the hub's edge reads through.
//! - [`Checked`] refuses a push of anything a device may not write.
//! - [`WithinBudget`] is the hub's rule, and [`spend`] a decision anywhere.
//! - [`SliceStore`] and [`Till`] put the files and edges together.
//! - [`tell`] is the program, and [`storage`] measures what a slice costs.
//!
//! # What it does not show
//!
//! A network, or who is asking: a real server works out who signed in and picks
//! their slice store before it calls `serve_sync`.

mod budget;
mod error;
mod measure;
mod push_check;
mod slice;
mod story;
mod world;

pub use budget::{
    Area, BUDGET, BudgetError, WithinBudget, account, area_tag, is_spending, spend, spent, total_in,
};
pub use error::{FeedStep, PartError, TillStep};
pub use measure::{Sizes, storage};
pub use push_check::{Checked, CheckedError};
pub use slice::Slice;
pub use story::tell;
pub use world::{Door, DoorError, SliceStore, Till, log};
