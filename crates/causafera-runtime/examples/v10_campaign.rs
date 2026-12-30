//! One sample of the P11 campaign: a fresh durable V10 world, every tick timed,
//! then saved, reopened and measured on disk. One process is one sample, so that
//! peak memory and the allocator start clean.
//!
//! `v10_campaign <empty directory> <workload> <group|every> <ticks> <workers|default>`
//!
//! Workloads: `w0` (the default recipe), `w1`, `w9`, `w81` (conductive wet
//! squares), `w256`, `w1m` (conductive wet rectangles of 16 and 32 chunks a
//! side), `wa` (the bounded actor envelope: nine chunks, eight actors, bootstrap
//! 512), `w9fine` (`w9` with every cell evaluated fine), and `ws9` and `ws81`
//! (the same squares dry at genesis, wetted only by the two targeted cells of
//! the recipe's forcing). The directory should be on the disk whose cost is
//! meant to be counted.
//!
//! `v10_campaign <directory> open` only times the opening of a world a sample
//! left there, for a driver that has dropped it from the page cache.
//!
//! The summary also counts, over the ticks, the journal rows and pages written,
//! the processor time of all threads and, where the system says, the bytes the
//! process sent to the device.
//! Every output line is one JSON object: one for each tick, then a summary.

use std::{error::Error, fmt::Write as _, fs, num::NonZeroUsize, path::Path, time::Instant};

use causafera_domains::HydrologyResolutionPolicy;
use causafera_runtime::{
    ActiveChunkShape, ChunkRectangle, Durability, DurableSession, RuntimeConfig,
    bootstrap_closure_config, hydrology_benchmark_config,
};
use causafera_types::WaterVolume;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The interval `create` uses.
const CHECKPOINT_INTERVAL: u64 = 64;

fn config(workload: &str) -> Result<RuntimeConfig> {
    let square = |radius| hydrology_benchmark_config(radius, ActiveChunkShape::Area, true, true);
    let side = |side: u16| -> Result<RuntimeConfig> {
        let origin = -i32::from(side / 2);
        let rectangle = ChunkRectangle::new(origin, origin, side, side)?;
        Ok(hydrology_benchmark_config(
            0,
            ActiveChunkShape::Rectangle(rectangle),
            true,
            true,
        ))
    };
    let dry = |radius| -> Result<RuntimeConfig> {
        let mut config = square(radius);
        let parameters = config
            .hydrology
            .bootstrap_parameters
            .as_mut()
            .ok_or("the recipe has no hydrology")?;
        parameters.initial_surface = WaterVolume::ZERO;
        parameters.initial_soil = WaterVolume::ZERO;
        parameters.initial_groundwater = WaterVolume::ZERO;
        parameters.conveyance_initial_storage = WaterVolume::ZERO;
        Ok(config)
    };
    Ok(match workload {
        "w0" => RuntimeConfig::new(20_260_731),
        "wa" => bootstrap_closure_config(20_260_731),
        "w9fine" => {
            let mut config = square(1);
            config.hydrology.resolution_policy = HydrologyResolutionPolicy::DISABLED;
            config
        }
        "ws9" => dry(1)?,
        "ws81" => dry(4)?,
        "w1" => hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true),
        "w9" => square(1),
        "w81" => square(4),
        "w256" => side(16)?,
        "w1m" => side(32)?,
        _ => return Err("unknown workload".into()),
    })
}

/// A field of `/proc/self/status`, in KiB.
fn status_kib(field: &str) -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with(field))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn bytes_under(path: &Path) -> Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let held = entry.metadata()?;
        total += if held.is_dir() {
            bytes_under(&entry.path())?
        } else {
            held.len()
        };
    }
    Ok(total)
}

fn hex(bytes: &[u8; 32]) -> Result<String> {
    let mut text = String::new();
    for byte in bytes {
        write!(text, "{byte:02x}")?;
    }
    Ok(text)
}

/// Processor time of all threads, from `/proc/self/stat` at its usual 100
/// ticks a second.
fn processor_seconds() -> Option<f64> {
    let stat = fs::read_to_string("/proc/self/stat").ok()?;
    // The command name may hold spaces; the fields follow its parenthesis.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let user: u64 = fields.next()?.parse().ok()?;
    let system: u64 = fields.next()?.parse().ok()?;
    Some((user + system) as f64 / 100.0)
}

/// Bytes this process has caused to be written to storage.
fn device_bytes() -> Option<u64> {
    let io = fs::read_to_string("/proc/self/io").ok()?;
    let line = io.lines().find(|line| line.starts_with("write_bytes:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn milliseconds(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1_000.0
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [directory, mode] = args.as_slice()
        && mode == "open"
    {
        let started = Instant::now();
        let reopened = DurableSession::open(Path::new(directory))?;
        let open_ms = milliseconds(started);
        let continuation = hex(&reopened.continuation_root()?)?;
        println!("{{\"open_ms\":{open_ms:.1},\"continuation\":\"{continuation}\"}}");
        return Ok(());
    }
    let [directory, workload, durability, ticks, workers] = args.as_slice() else {
        return Err(
            "usage: v10_campaign <directory> <workload> <group|every> <ticks> <workers>".into(),
        );
    };
    let directory = Path::new(directory);
    let durability = match durability.as_str() {
        "group" => Durability::Group,
        "every" => Durability::EveryTick,
        _ => return Err("durability is group or every".into()),
    };
    let ticks: u64 = ticks.parse()?;

    let started = Instant::now();
    let mut session = DurableSession::create(directory, config(workload)?, CHECKPOINT_INTERVAL)?;
    let bootstrap_ms = milliseconds(started);
    if workers != "default" {
        session.set_field_workers(workers.parse::<NonZeroUsize>()?)?;
    }
    session.set_durability(durability)?;
    let bootstrap_peak_kib = status_kib("VmHWM:").unwrap_or(0);
    // Restart the high-water mark: the peak of the simulation is its own figure.
    let restarted = fs::write("/proc/self/clear_refs", "5").is_ok();

    let run = Instant::now();
    let processor_before = processor_seconds().unwrap_or(0.0);
    let device_before = device_bytes().unwrap_or(0);
    let mut written = [0_u64; 3];
    for tick in 1..=ticks {
        let started = Instant::now();
        session.advance_tick()?;
        let wrote = session.last_write();
        written[0] += wrote.journal_rows;
        written[1] += wrote.pages_written;
        written[2] += wrote.page_bytes;
        println!("{{\"tick\":{tick},\"ms\":{:.3}}}", milliseconds(started));
    }
    session.flush()?;
    let run_ms = milliseconds(run);
    let processor_s = processor_seconds().unwrap_or(0.0) - processor_before;
    let device_written = device_bytes().unwrap_or(0).saturating_sub(device_before);
    let [journal_rows, pages_written, page_bytes] = written;
    let started = Instant::now();
    session.save()?;
    let save_ms = milliseconds(started);
    let used = session.field_workers()?.get();
    let continuation = hex(&session.continuation_root()?)?;
    let physical = hex(&session.physical_roots()?.root)?;
    let peak_kib = status_kib("VmHWM:").filter(|_| restarted).unwrap_or(0);
    drop(session);

    let archive_bytes = bytes_under(directory)?;
    let started = Instant::now();
    let reopened = DurableSession::open(directory)?;
    let open_ms = milliseconds(started);
    let replayed = reopened
        .open_report()
        .map_or(0, |report| report.replayed_ticks);
    if hex(&reopened.continuation_root()?)? != continuation {
        return Err("the reopened session holds another state".into());
    }
    println!(
        "{{\"workload\":\"{workload}\",\"ticks\":{ticks},\"workers\":{used},\
         \"bootstrap_ms\":{bootstrap_ms:.1},\"run_ms\":{run_ms:.1},\"save_ms\":{save_ms:.1},\
         \"open_ms\":{open_ms:.1},\"replayed_ticks\":{replayed},\
         \"archive_bytes\":{archive_bytes},\"bootstrap_peak_rss_kib\":{bootstrap_peak_kib},\
         \"peak_rss_kib\":{peak_kib},\
         \"processor_s\":{processor_s:.2},\"device_write_bytes\":{device_written},\
         \"journal_rows\":{journal_rows},\"pages_written\":{pages_written},\
         \"page_bytes\":{page_bytes},\
         \"continuation\":\"{continuation}\",\"physical\":\"{physical}\"}}"
    );
    Ok(())
}
