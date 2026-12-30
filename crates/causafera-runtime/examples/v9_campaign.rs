//! The "before" half of `TODO-PERF-004`: one durable V9 bundle of the nine-chunk
//! wet world, on the same build, seed and hardware as `v10_campaign`'s `w9`.
//!
//! `v9_campaign <directory> <ticks>` creates the bundle, ticks and saves it;
//! `v9_campaign <directory> open` opens it, in a process of its own so that the
//! reading does not inherit the writer's memory. A V9 tick is published when it
//! returns, so its durability is `v10_campaign`'s `every`.

use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::Instant;

use causafera_runtime::{ActiveChunkShape, BundleOptions, Runtime, hydrology_benchmark_config};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn milliseconds(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1_000.0
}

/// User and system time of this process, at the kernel's 100 ticks a second.
fn processor_seconds() -> Option<f64> {
    let stat = fs::read_to_string("/proc/self/stat").ok()?;
    let after = stat.rsplit_once(')')?.1;
    let mut fields = after.split_whitespace().skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    Some((user + system) as f64 / 100.0)
}

fn proc_value(path: &str, name: &str) -> Option<u64> {
    let text = fs::read_to_string(path).ok()?;
    let line = text.lines().find(|line| line.starts_with(name))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn bytes_under(path: &Path) -> std::io::Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        total += if metadata.is_dir() {
            bytes_under(&entry.path())?
        } else {
            metadata.len()
        };
    }
    Ok(total)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [directory, mode] = args.as_slice() else {
        return Err("usage: v9_campaign <directory> <ticks|open>".into());
    };
    let directory = Path::new(directory);
    if mode == "open" {
        let started = Instant::now();
        let (runtime, recovery) = Runtime::open_bundle(directory)?;
        let open_ms = milliseconds(started);
        if recovery.lost.is_some() {
            return Err("the reopened bundle lost a tail".into());
        }
        let history = hex(&runtime.snapshot()?.history_digest.bytes());
        let peak_kib = proc_value("/proc/self/status", "VmHWM:").unwrap_or(0);
        println!(
            "{{\"open_ms\":{open_ms:.1},\"replayed_ticks\":{},\"peak_rss_kib\":{peak_kib},\
             \"history\":\"{history}\"}}",
            recovery.replayed_ticks
        );
        return Ok(());
    }
    let ticks: u64 = mode.parse()?;
    let config = hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true);
    let started = Instant::now();
    let mut runtime = Runtime::create_bundle(config, directory, BundleOptions::default())?;
    let bootstrap_ms = milliseconds(started);

    let run = Instant::now();
    let processor_before = processor_seconds().unwrap_or(0.0);
    let device_before = proc_value("/proc/self/io", "write_bytes:").unwrap_or(0);
    for tick in 1..=ticks {
        let started = Instant::now();
        runtime.tick()?;
        println!("{{\"tick\":{tick},\"ms\":{:.3}}}", milliseconds(started));
    }
    let run_ms = milliseconds(run);
    let processor_s = processor_seconds().unwrap_or(0.0) - processor_before;
    let device_written = proc_value("/proc/self/io", "write_bytes:")
        .unwrap_or(0)
        .saturating_sub(device_before);
    let started = Instant::now();
    runtime.save_bundle()?;
    let save_ms = milliseconds(started);
    let history = hex(&runtime.snapshot()?.history_digest.bytes());
    let peak_kib = proc_value("/proc/self/status", "VmHWM:").unwrap_or(0);
    drop(runtime);
    let archive_bytes = bytes_under(directory)?;
    println!(
        "{{\"ticks\":{ticks},\"bootstrap_ms\":{bootstrap_ms:.1},\"run_ms\":{run_ms:.1},\
         \"save_ms\":{save_ms:.1},\"archive_bytes\":{archive_bytes},\"peak_rss_kib\":{peak_kib},\
         \"processor_s\":{processor_s:.2},\"device_write_bytes\":{device_written},\
         \"history\":\"{history}\"}}"
    );
    Ok(())
}
