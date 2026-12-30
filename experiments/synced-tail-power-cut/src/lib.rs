//! What the two binaries share: how a device's store is opened under each arm.

use std::error::Error;
use std::path::Path;

use happenstance_sqlite::connection::open_configured;
use happenstance_sqlite::event_store::SqliteEventStore;

/// Whatever a run failed with, printed at the edge.
pub type Failure = Box<dyn Error>;

/// Opens the store at `path` under `arm`.
///
/// `shipped` is `SqliteEventStore::open`, whatever it configures at this
/// commit. `normal`, `full` and so on are the same connection with only
/// `synchronous` replaced, so two arms differ in that and in nothing else.
///
/// # Errors
///
/// If the arm is not one of those, or the store cannot be opened.
pub fn open_arm(path: &Path, arm: &str) -> Result<SqliteEventStore, Failure> {
    let level = match arm {
        "shipped" => return Ok(SqliteEventStore::open(path)?),
        "normal" => 1_i64,
        "full" => 2_i64,
        other => return Err(format!("unknown arm {other}").into()),
    };
    let connection = open_configured(path)?;
    connection.pragma_update(None, "synchronous", level)?;
    Ok(SqliteEventStore::open_on(connection)?)
}
