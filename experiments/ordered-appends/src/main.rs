//! What ADR-0121's ordered draw and keyed locks cost an append, against the
//! published `0.8.0` in the same process. `README.md` says how to run it and what
//! it found.

use std::error::Error;
use std::io::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{Executor as _, PgPool};

/// What every writer of a cell does.
#[derive(Debug, Clone, Copy)]
struct Case {
    name: &'static str,
    writers: u32,
    /// Whether every writer uses one tag, or each a tag of its own.
    shared_tag: bool,
    /// Whether each append carries a condition on its tag, which always holds.
    guarded: bool,
    /// Events in each append. Each carries its writer's tag, and one of its own
    /// if there are more than [`TAGGED_ALONE_ABOVE`].
    events: usize,
}

/// A batch above this size gives every event a tag of its own, and so asks for
/// more locks than a stock server gives a writer.
const TAGGED_ALONE_ABOVE: usize = 10;

const CASES: [Case; 9] = [
    Case {
        name: "plain, ten events, one tag a writer",
        writers: 64,
        shared_tag: false,
        guarded: false,
        events: 10,
    },
    Case {
        name: "plain, 40 events, a tag each",
        writers: 64,
        shared_tag: false,
        guarded: false,
        events: 40,
    },
    Case {
        name: "plain, 40 events, a tag each, alone",
        writers: 1,
        shared_tag: false,
        guarded: false,
        events: 40,
    },
    Case {
        name: "plain, one tag a writer",
        writers: 64,
        shared_tag: false,
        guarded: false,
        events: 1,
    },
    Case {
        name: "plain, one tag for all",
        writers: 64,
        shared_tag: true,
        guarded: false,
        events: 1,
    },
    Case {
        name: "guarded, one tag a writer",
        writers: 64,
        shared_tag: false,
        guarded: true,
        events: 1,
    },
    Case {
        name: "guarded, one tag for all",
        writers: 64,
        shared_tag: true,
        guarded: true,
        events: 1,
    },
    Case {
        name: "plain, alone",
        writers: 1,
        shared_tag: false,
        guarded: false,
        events: 1,
    },
    Case {
        name: "guarded, alone",
        writers: 1,
        shared_tag: false,
        guarded: true,
        events: 1,
    },
];

const PAIRS: usize = 5;
const RUN: Duration = Duration::from_secs(2);

/// Appends that landed, and those refused as busy.
#[derive(Debug, Clone, Copy)]
struct Count {
    landed: u32,
    busy: u32,
}

/// One driver per release. A macro and not a generic function, because the two
/// releases have two `EventStore` traits and two `Event` types that share a name
/// and nothing the compiler could abstract over.
macro_rules! arm {
    ($arm:ident, $core:ident, $postgres:ident) => {
        mod $arm {
            use super::*;
            use $core::{
                AppendCondition, AppendError, Event, EventType, Query, QueryItem, SendEventStore,
                Tags,
            };
            use $postgres::event_store::PostgresEventStore;

            pub(super) async fn prepare(pool: &PgPool) -> Result<(), Box<dyn Error>> {
                Ok($postgres::migration::apply(pool).await?)
            }

            pub(super) async fn run(pool: &PgPool, case: Case) -> Result<Count, Box<dyn Error>> {
                let stop = Arc::new(AtomicBool::new(false));
                let (landed, busy) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
                let mut writers = Vec::new();
                for writer in 0..case.writers {
                    // A pool, like each counter below, is a handle: the clone
                    // shares it.
                    let store = PostgresEventStore::new(pool.clone());
                    let tag = if case.shared_tag { 0 } else { writer };
                    let tags = Tags::from_pairs([("writer", tag.to_string().as_str())])?;
                    let mut batch = Vec::new();
                    for n in 0..case.events {
                        // Each event owns its tags.
                        let mut own = tags.clone();
                        if case.events > TAGGED_ALONE_ABOVE {
                            let name = format!("{writer}-{n}");
                            own = Tags::from_pairs([("event", name.as_str())])?;
                        }
                        batch.push(Event::new("Measured", vec![b'x'; 128])?.with_tags(own));
                    }
                    let never = EventType::new("Never")?;
                    let guard =
                        AppendCondition::new(Query::from_item(QueryItem::of(never, [], tags)));
                    let guard = case.guarded.then_some(guard);
                    let (stop, landed, busy) = (stop.clone(), landed.clone(), busy.clone());
                    writers.push(tokio::spawn(async move {
                        while !stop.load(Ordering::Relaxed) {
                            match store.append(&batch, guard.as_ref()).await {
                                Ok(_) => landed.fetch_add(1, Ordering::Relaxed),
                                Err(AppendError::Busy(_)) => busy.fetch_add(1, Ordering::Relaxed),
                                Err(error) => return Err(error.to_string()),
                            };
                        }
                        Ok(())
                    }));
                }
                tokio::time::sleep(RUN).await;
                stop.store(true, Ordering::Relaxed);
                for writer in writers {
                    writer.await??;
                }
                Ok(Count {
                    landed: landed.load(Ordering::Relaxed),
                    busy: busy.load(Ordering::Relaxed),
                })
            }

            /// The mean time of one `head`, which is the visibility frontier.
            pub(super) async fn head(pool: &PgPool) -> Result<Duration, Box<dyn Error>> {
                let store = PostgresEventStore::new(pool.clone());
                let began = Instant::now();
                for _ in 0..2_000 {
                    store.head().await?;
                }
                Ok(began.elapsed() / 2_000)
            }
        }
    };
}

arm!(shipped, shipped_core, shipped_postgres);
arm!(ordered, happenstance_core, happenstance_postgres);

/// A pool of 64 onto a new, empty schema.
async fn pool(url: &str, schema: &str) -> Result<PgPool, Box<dyn Error>> {
    let options: PgConnectOptions = url.parse()?;
    let pool = PgPoolOptions::new()
        .max_connections(64)
        .acquire_timeout(Duration::from_secs(60))
        .connect_with(options.options([("search_path", schema)]))
        .await?;
    pool.execute(
        format!("DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}").as_str(),
    )
    .await?;
    Ok(pool)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(f64::NAN)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let url = std::env::var("HAPPENSTANCE_POSTGRES_URL")?;
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "| Case | Writers | 0.8.0, appends/s | this tree, appends/s | median ratio | range | busy, 0.8.0 / this tree |\n\
         |---|---|---|---|---|---|---|"
    )?;
    let seconds = RUN.as_secs_f64();
    for case in CASES {
        let (mut olds, mut news, mut ratios) = (Vec::new(), Vec::new(), Vec::new());
        let (mut old_busy, mut new_busy) = (0, 0);
        let old_pool = pool(&url, "ordered_appends_shipped").await?;
        let new_pool = pool(&url, "ordered_appends_ordered").await?;
        shipped::prepare(&old_pool).await?;
        ordered::prepare(&new_pool).await?;
        for pair in 0..PAIRS {
            // Alternating which goes first, so a drift in the machine favours
            // neither.
            let (old, new) = if pair.is_multiple_of(2) {
                let old = shipped::run(&old_pool, case).await?;
                (old, ordered::run(&new_pool, case).await?)
            } else {
                let new = ordered::run(&new_pool, case).await?;
                (shipped::run(&old_pool, case).await?, new)
            };
            let (o, n) = (
                f64::from(old.landed) / seconds,
                f64::from(new.landed) / seconds,
            );
            olds.push(o);
            news.push(n);
            ratios.push(n / o);
            old_busy += old.busy;
            new_busy += new.busy;
        }
        let low = ratios.iter().copied().fold(f64::INFINITY, f64::min);
        let high = ratios.iter().copied().fold(0.0, f64::max);
        writeln!(
            out,
            "| {} | {} | {:.0} | {:.0} | **{:.2}** | {low:.2} to {high:.2} | {old_busy} / {new_busy} |",
            case.name,
            case.writers,
            median(olds),
            median(news),
            median(ratios),
        )?;
        if case.writers == 1 && case.guarded {
            let old = shipped::head(&old_pool).await?;
            let new = ordered::head(&new_pool).await?;
            writeln!(
                out,
                "\nOne `head`, idle: {old:?} at 0.8.0, {new:?} in this tree."
            )?;
        }
        old_pool.close().await;
        new_pool.close().await;
    }
    Ok(())
}
