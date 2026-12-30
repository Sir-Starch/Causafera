//! What one tick of a warmed V10 world costs: wall time, processor time of all
//! threads and heap bytes requested (plan P8's report). No durability.
//!
//! `tick_resources <chunks a side> <workers> <warm-up ticks> <measured ticks>`
//!
//! Processor time is read from `/proc/self/stat` and is zero where there is
//! none. Prints one JSON object, then one line for each timed span of one more
//! tick: its own time and the bytes requested while it was open and no span
//! inside it was.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cmp::Reverse,
    error::Error,
    fs,
    num::NonZeroUsize,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::Instant,
};

use causafera_core::cost_profile;
use causafera_runtime::{
    ActiveChunkShape, AuditTap, ChunkRectangle, Runtime, hydrology_benchmark_config,
};

static REQUESTED: AtomicU64 = AtomicU64::new(0);
static REQUESTS: AtomicU64 = AtomicU64::new(0);

struct Counting;

fn count(bytes: usize) {
    REQUESTED.fetch_add(bytes as u64, Relaxed);
    REQUESTS.fetch_add(1, Relaxed);
}

// SAFETY: every call is forwarded to the system allocator unchanged; the
// counters are atomics and allocate nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size());
        // SAFETY: the caller's contract is passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract is passed on.
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size);
        // SAFETY: the caller's contract is passed on.
        unsafe { System.realloc(pointer, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// User and system time of the whole process, in the hundredths of a second
/// Linux reports them in.
fn processor_milliseconds() -> u64 {
    let Ok(stat) = fs::read_to_string("/proc/self/stat") else {
        return 0;
    };
    // The command name may hold spaces; the numbered fields follow it.
    let fields = stat.rsplit_once(") ").map_or("", |(_, rest)| rest);
    fields
        .split_whitespace()
        .skip(11)
        .take(2)
        .filter_map(|field| field.parse::<u64>().ok())
        .sum::<u64>()
        * 10
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args()
        .skip(1)
        .map(|arg| arg.parse::<u32>())
        .collect::<Result<Vec<_>, _>>()?;
    let [side, workers, warm, measured] = args.as_slice() else {
        return Err("usage: tick_resources <side> <workers> <warm-up> <ticks>".into());
    };
    let side = u16::try_from(*side)?;
    let origin = -i32::from(side / 2);
    cost_profile::set_allocation_probe(|| REQUESTED.load(Relaxed));
    let config = hydrology_benchmark_config(
        0,
        ActiveChunkShape::Rectangle(ChunkRectangle::new(origin, origin, side, side)?),
        true,
        true,
    );
    let mut runtime = Runtime::new_continuation(config, AuditTap::None)?;
    runtime.set_field_workers(NonZeroUsize::new(*workers as usize).ok_or("no workers")?)?;
    for _ in 0..*warm {
        runtime.advance_tick()?;
    }
    let (processor, bytes, requests) = (
        processor_milliseconds(),
        REQUESTED.load(Relaxed),
        REQUESTS.load(Relaxed),
    );
    let mut ticks = Vec::new();
    for _ in 0..*measured {
        let started = Instant::now();
        runtime.advance_tick()?;
        ticks.push(started.elapsed().as_secs_f64() * 1e3);
    }
    let count = u64::from(*measured).max(1);
    let wall = ticks.iter().sum::<f64>() / count as f64;
    ticks.sort_by(f64::total_cmp);
    println!(
        "{{\"chunks\":{},\"workers\":{workers},\"ticks\":{measured},\
         \"wall_ms_mean\":{wall:.0},\"wall_ms_median\":{:.0},\
         \"processor_ms_per_tick\":{},\"allocated_mib_per_tick\":{},\
         \"allocations_per_tick\":{}}}",
        u32::from(side) * u32::from(side),
        ticks.get(ticks.len() / 2).copied().unwrap_or(0.0),
        (processor_milliseconds() - processor) / count,
        (REQUESTED.load(Relaxed) - bytes) / count / (1 << 20),
        (REQUESTS.load(Relaxed) - requests) / count,
    );
    let capture = cost_profile::Capture::start()?;
    runtime.advance_tick()?;
    let report = capture.finish()?;
    let mut spans = report.timings.iter().collect::<Vec<_>>();
    spans.sort_by_key(|(_, timing)| Reverse(timing.exclusive_allocated_bytes));
    for (name, timing) in spans {
        println!(
            "{{\"span\":\"{name}\",\"ms\":{:.0},\"allocated_mib\":{}}}",
            timing.exclusive_ns as f64 / 1e6,
            timing.exclusive_allocated_bytes.unwrap_or(0) >> 20,
        );
    }
    Ok(())
}
