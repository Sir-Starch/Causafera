//! Per-tick wall time and peak memory of an unaudited V10 session on a wet
//! rectangle of chunks, for a chosen number of field workers.
//!
//! `field_scale <width> <height> <workers> <warm-up ticks> <timed ticks>`
//!
//! A chunk holds 1024 hydrology cells, so `32 32` is 1,048,576. The session is
//! in memory. One untimed tick after the timed ones reports what it worked on,
//! and the continuation root after it is printed: it does not depend on the
//! number of workers. Peak memory is read from `/proc`, counts
//! from the end of the warm-up, and is left out where `/proc` has none.

use std::{error::Error, fmt::Write, num::NonZeroUsize, time::Instant};

use causafera_runtime::{
    ActiveChunkShape, AuditTap, ChunkRectangle, Runtime, hydrology_benchmark_config,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// A field of `/proc/self/status`, in KiB.
fn status_kib(field: &str) -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with(field))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [width, height, workers, warm_up, ticks] = args.as_slice() else {
        return Err("usage: field_scale <width> <height> <workers> <warm-up> <ticks>".into());
    };
    let (width, height): (u16, u16) = (width.parse()?, height.parse()?);
    let workers: NonZeroUsize = workers.parse()?;
    let (warm_up, ticks): (u64, usize) = (warm_up.parse()?, ticks.parse()?);
    if ticks == 0 {
        return Err("at least one tick must be timed".into());
    }
    let origin = |side: u16| -i32::from(side / 2);
    let rectangle = ChunkRectangle::new(origin(width), origin(height), width, height)?;
    let shape = ActiveChunkShape::Rectangle(rectangle);
    let config = hydrology_benchmark_config(0, shape, true, true);
    let mut runtime = Runtime::new_continuation(config, AuditTap::None)?;
    runtime.set_field_workers(workers)?;
    for _ in 0..warm_up {
        runtime.advance_tick()?;
    }
    // Restart the high-water mark, so that it does not count the bootstrap.
    // Without `/proc` there is neither.
    let restarted = std::fs::write("/proc/self/clear_refs", "5").is_ok();
    let mut samples = Vec::with_capacity(ticks);
    for _ in 0..ticks {
        let started = Instant::now();
        runtime.advance_tick()?;
        samples.push(started.elapsed().as_secs_f64() * 1_000.0);
    }
    samples.sort_by(f64::total_cmp);
    let rank = |percent: usize| samples[(ticks * percent).div_ceil(100) - 1];
    println!(
        "{width}x{height} chunks, {workers} workers, {ticks} ticks after {warm_up}: \
         median {:.0} ms, p95 {:.0} ms, max {:.0} ms",
        rank(50),
        rank(95),
        rank(100),
    );
    if let Some(peak) = status_kib("VmHWM:").filter(|_| restarted) {
        println!("peak resident {:.2} GiB", peak as f64 / (1024.0 * 1024.0));
    }
    // One more tick, untimed, under the profiler for what it works on.
    let capture = causafera_core::cost_profile::Capture::start()?;
    runtime.advance_tick()?;
    for (name, count) in capture.finish()?.counters {
        if name.starts_with("hydrology.") {
            println!("{name} {count}");
        }
    }
    let mut root = String::new();
    for byte in runtime.continuation_root()? {
        write!(root, "{byte:02x}")?;
    }
    println!("continuation root {root}");
    Ok(())
}
