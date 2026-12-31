//! Serves the stock service from Postgres.
//!
//! ```console
//! DATABASE_URL=postgres://user:password@localhost/scratch cargo run -p stock-over-axum
//! curl -i localhost:3000/stock/teapot/received --json '{"quantity": 5}'
//! curl -i localhost:3000/stock/teapot/sold --json '{"quantity": 6}'
//! curl -i localhost:3000/stock/teapot
//! ```
//!
//! It creates the event store's tables in that database and leaves them there.
//! Set `LISTEN` to serve on another address than `127.0.0.1:3000`.

use std::env::{self, VarError};
use std::io::Write;

use anyhow::Context as _;
use happenstance_postgres::event_store::PostgresEventStore;
use happenstance_postgres::migration;
use happenstance_postgres::sqlx::PgPool;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let url = env::var("DATABASE_URL").context("set DATABASE_URL to a scratch database")?;
    let address = match env::var("LISTEN") {
        Ok(address) => address,
        Err(VarError::NotPresent) => String::from("127.0.0.1:3000"),
        Err(error) => return Err(error).context("LISTEN is not text"),
    };

    let pool = PgPool::connect(&url).await?;
    // Safe at every start: it does nothing to a database that has them.
    migration::apply(&pool).await?;

    let listener = TcpListener::bind(&address)
        .await
        .with_context(|| format!("could not listen on {address}"))?;
    writeln!(
        std::io::stdout().lock(),
        "listening on http://{}",
        listener.local_addr()?
    )?;
    axum::serve(
        listener,
        stock_over_axum::router(PostgresEventStore::new(pool)),
    )
    .await?;
    Ok(())
}
