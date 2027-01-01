//! Runs [`part_of_a_log`], on files it removes afterwards.
//!
//! ```console
//! cargo run -p two-devices-one-seat --example part-of-a-log
//! ```
//!
//! With a number after `--` it measures the storage a slice store costs instead,
//! over that many pairs of ten-event appends:
//!
//! ```console
//! cargo run --release -p two-devices-one-seat --example part-of-a-log -- 5000
//! ```
//!
//! [`part_of_a_log`]: two_devices_one_seat::part_of_a_log

use std::io::Write;
use std::path::Path;
use std::{env, fs, io, process};

use anyhow::{Context as _, Result};
use two_devices_one_seat::part_of_a_log::{storage, tell};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    // Under the process id, so two runs never share a file.
    let dir = env::temp_dir().join(format!("happenstance-part-of-a-log-{}", process::id()));
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let ran = run(&dir).await;
    let removed = fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()));
    // The run's own failure first: it is the one worth reading.
    ran.and(removed)
}

async fn run(dir: &Path) -> Result<()> {
    let Some(pairs) = env::args_os().nth(1) else {
        return tell(dir, &mut io::stdout().lock())
            .await
            .context("telling the story");
    };
    let pairs = pairs
        .to_string_lossy()
        .parse()
        .context("how many pairs of appends to measure")?;
    let sizes = storage(dir, pairs).await.context("measuring")?;
    writeln!(
        io::stdout().lock(),
        "the hub: {} events in {} bytes\na slice store: {} events in {} bytes",
        sizes.hub_events,
        sizes.hub_bytes,
        sizes.slice_events,
        sizes.slice_bytes,
    )?;
    Ok(())
}
