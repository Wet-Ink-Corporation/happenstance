//! The one view: each customer, what they ordered, and who they are if that can
//! still be read.

use std::path::Path;

use anyhow::{Result, ensure};
use happenstance::{
    Chunk, Delivered, Json, Projection, ProjectionId, Source, Tags, run_projection,
};
use happenstance_sqlite::connection::open_configured;
use happenstance_sqlite::event_store::SqliteEventStore;
use happenstance_sqlite::projection_store::{
    SqliteBatch, SqliteProjectionStore, SqliteProjectionStoreError,
};
use rusqlite::types::Value;

use crate::domain::{Contact, Shop};
use crate::keys::{KeyError, KeyRing, Opened};

/// How many events one chunk commits.
const CHUNK: usize = 16;

/// The view's table. `contact` is `NULL` for a customer who was erased.
const DDL: &str = "
CREATE TABLE IF NOT EXISTS customers (
    customer TEXT PRIMARY KEY,
    contact  TEXT,
    orders   INTEGER NOT NULL,
    spent    INTEGER NOT NULL
) STRICT;
";

/// Why the view stopped.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ViewError {
    /// The view's own store failed.
    #[error(transparent)]
    Store(#[from] SqliteProjectionStoreError),
    /// A key is lost, or does not fit. Nothing from this event's chunk is
    /// written, and the view goes on from its checkpoint once the key store is
    /// repaired.
    #[error(transparent)]
    Key(#[from] KeyError),
}

/// The view, borrowing the keys it opens contacts with.
struct Customers<'k> {
    id: ProjectionId,
    scope: Tags,
    keys: &'k KeyRing,
}

impl Projection for Customers<'_> {
    type Event = Shop;
    type Store = SqliteProjectionStore;
    type Error = ViewError;

    fn id(&self) -> &ProjectionId {
        &self.id
    }

    fn scope(&self) -> &Tags {
        &self.scope
    }

    async fn apply(
        &mut self,
        event: Delivered<Shop>,
        batch: &mut SqliteBatch,
    ) -> Result<(), ViewError> {
        match event.into_event() {
            Shop::CustomerRegistered { customer, contact } => {
                let contact = match self.keys.open::<Contact>(customer.as_str(), &contact)? {
                    Opened::Readable(Contact { name, email }) => {
                        Value::Text(format!("{name} <{email}>"))
                    }
                    Opened::Erased => Value::Null,
                };
                batch.push(
                    "INSERT INTO customers (customer, contact, orders, spent) \
                     VALUES (?1, ?2, 0, 0)",
                    [Value::Text(customer.into()), contact],
                );
            }
            Shop::OrderPlaced { customer, amount } => batch.push(
                "UPDATE customers SET orders = orders + 1, spent = spent + ?2 \
                 WHERE customer = ?1",
                [
                    Value::Text(customer.into()),
                    Value::Integer(i64::from(amount)),
                ],
            ),
            // The row was written while the key was live, so destroying the key
            // did nothing to it.
            Shop::CustomerErased { customer } => batch.push(
                "UPDATE customers SET contact = NULL WHERE customer = ?1",
                [Value::Text(customer.into())],
            ),
        }

        Ok(())
    }
}

/// Brings the view in the file at `path` up to date with `events`, making the
/// file if it is not there, and returns the view's rows.
pub(crate) async fn catch_up(
    path: &Path,
    events: &SqliteEventStore,
    keys: &KeyRing,
) -> Result<Vec<String>> {
    let models = SqliteProjectionStore::open(path)?;
    let app = open_configured(path)?;
    app.execute_batch(DDL)?;

    let mut view = Customers {
        id: ProjectionId::from_static("customers"),
        scope: Tags::empty(),
        keys,
    };
    let source = Source::new(events, events.store_id());
    let chunk = Chunk::of(CHUNK.try_into()?);
    let progress = run_projection(source, &models, &mut view, &Json, chunk).await?;
    ensure!(progress.skipped == 0, "the view skipped an event");

    let mut rows = app.prepare(
        "SELECT customer || '  ' || coalesce(contact, '(erased)') \
         || '  ' || orders || ' orders  ' || spent \
         FROM customers ORDER BY customer",
    )?;
    let rows = rows.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}
