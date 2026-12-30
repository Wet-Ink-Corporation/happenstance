//! What `synchronous = FULL` adds to an append, by batch size.
//!
//! `append_cost <directory>`: one writer, both arms interleaved round by round
//! on fresh files in `directory`, with the setting read back off each store.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use happenstance_core::{Event, EventStore};
use synced_tail_power_cut::{Failure, open_arm};

/// Rounds per arm and batch size. Each round is a fresh file.
const ROUNDS: usize = 5;

/// The appends timed in one round, by batch size.
const SHAPES: [(usize, usize); 3] = [(1, 400), (10, 200), (100, 50)];

/// The payload every event carries, in bytes.
const PAYLOAD: usize = 256;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Failure> {
    let directory = std::env::args_os()
        .nth(1)
        .ok_or("usage: append_cost <dir>")?;
    let directory = Path::new(&directory);
    let mut out = std::io::stdout();
    writeln!(
        out,
        "| batch | arm | synchronous | median µs | mean µs | p99 µs |"
    )?;
    writeln!(out, "| ---: | --- | ---: | ---: | ---: | ---: |")?;
    for (batch, appends) in SHAPES {
        let mut normal = Samples::default();
        let mut full = Samples::default();
        for round in 0..ROUNDS {
            for (arm, samples) in [("normal", &mut normal), ("full", &mut full)] {
                let file = directory.join(format!("cost-{batch}-{arm}-{round}.db"));
                run(&file, arm, batch, appends, samples).await?;
            }
        }
        normal.report(&mut out, batch, "normal")?;
        full.report(&mut out, batch, "full")?;
    }
    Ok(())
}

/// The timings of one arm at one batch size, across every round.
#[derive(Default)]
struct Samples {
    synchronous: i64,
    each: Vec<Duration>,
}

impl Samples {
    fn report(&mut self, out: &mut impl Write, batch: usize, arm: &str) -> Result<(), Failure> {
        self.each.sort_unstable();
        let at = |percent: usize| {
            let index = self.each.len() * percent / 100;
            self.each
                .get(index)
                .ok_or("no samples")
                .map(Duration::as_micros)
        };
        let mean = self.each.iter().sum::<Duration>() / u32::try_from(self.each.len())?;
        writeln!(
            out,
            "| {batch} | {arm} | {} | {} | {} | {} |",
            self.synchronous,
            at(50)?,
            mean.as_micros(),
            at(99)?,
        )?;
        Ok(())
    }
}

async fn run(
    file: &Path,
    arm: &str,
    batch: usize,
    appends: usize,
    samples: &mut Samples,
) -> Result<(), Failure> {
    let store = open_arm(file, arm)?;
    samples.synchronous = store.settings()?.synchronous();
    let events = (0..batch)
        .map(|_| Event::new("Measured", vec![b'x'; PAYLOAD]))
        .collect::<Result<Vec<_>, _>>()?;
    for _ in 0..appends {
        let start = Instant::now();
        EventStore::append(&store, &events, None).await?;
        samples.each.push(start.elapsed());
    }
    Ok(())
}
