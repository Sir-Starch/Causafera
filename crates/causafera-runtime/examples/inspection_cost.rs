//! What watching a live V10 world costs its ticks (plan P11's observer and
//! inspection gates). One wet nine-chunk durable world, one process a sample.
//!
//! `inspection_cost <empty directory> <plain|observed|inspected> <ticks>`
//!
//! `observed` reads the summary, the world and one raster after every tick.
//! `inspected` keeps one other thread replaying the last 32 committed ticks,
//! starting a new replay whenever the last one has finished. The measured time
//! is the ticking thread's, including what it does to hand the work over. One
//! JSON object, with the final root so that runs can be compared.

use std::{
    error::Error,
    fmt::Write as _,
    ops::ControlFlow,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        mpsc,
    },
    thread,
    time::Instant,
};

use causafera_observer_api::{FieldRasterKind, FieldRasterRequest};
use causafera_runtime::{ActiveChunkShape, DurableSession, ReplayJob, hydrology_benchmark_config};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const CHECKPOINT_INTERVAL: u64 = 64;
const INSPECTED_TICKS: u64 = 32;

fn observe(session: &DurableSession) -> Result<()> {
    std::hint::black_box(session.observer_scoped_summary()?);
    let world = session.observer_scoped_world_snapshot()?;
    let chunk = world.world.chunks.first().ok_or("no chunk")?;
    let raster = session.observer_scoped_field_raster(&FieldRasterRequest {
        chart_id: chunk.chart_id,
        chunk_x: chunk.chunk_x,
        chunk_y: chunk.chunk_y,
        chunk_z: chunk.chunk_z,
        field: FieldRasterKind::HydrologySurfaceWater,
        detail_level: 0,
    })?;
    std::hint::black_box((world, raster));
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [directory, mode, ticks] = args.as_slice() else {
        return Err("usage: inspection_cost <directory> <mode> <ticks>".into());
    };
    let observed = mode == "observed";
    let inspected = mode == "inspected";
    if !(observed || inspected || mode == "plain") {
        return Err("unknown mode".into());
    }
    let ticks: u64 = ticks.parse()?;
    let config = hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true);
    let mut session = DurableSession::create(Path::new(directory), config, CHECKPOINT_INTERVAL)?;

    let idle = AtomicBool::new(true);
    let replayed = AtomicU64::new(0);
    let stop = AtomicBool::new(false);
    let (run_ms, root) = thread::scope(|scope| -> Result<(f64, [u8; 32])> {
        let (hand, jobs) = mpsc::channel::<ReplayJob>();
        let worker = scope.spawn(|| {
            for job in jobs {
                let outcome = job.run(
                    &mut || stop.load(SeqCst),
                    &mut |_| ControlFlow::Continue(()),
                );
                if let Ok(outcome) = outcome {
                    replayed.fetch_add(outcome.replayed_ticks, SeqCst);
                } else {
                    eprintln!("a replay beside the ticking session failed");
                }
                idle.store(true, SeqCst);
            }
        });
        let started = Instant::now();
        for tick in 1..=ticks {
            session.advance_tick()?;
            if observed {
                observe(&session)?;
            }
            if inspected && tick >= INSPECTED_TICKS && idle.swap(false, SeqCst) {
                hand.send(session.replay_job(tick + 1 - INSPECTED_TICKS, tick)?)?;
            }
        }
        session.flush()?;
        let run_ms = started.elapsed().as_secs_f64() * 1e3;
        stop.store(true, SeqCst);
        drop(hand);
        worker.join().map_err(|_| "the replay thread failed")?;
        Ok((run_ms, session.continuation_root()?))
    })?;

    let mut hex = String::new();
    for byte in root {
        write!(hex, "{byte:02x}")?;
    }
    println!(
        "{{\"mode\":\"{mode}\",\"ticks\":{ticks},\"run_ms\":{run_ms:.1},\
         \"ticks_replayed_beside\":{},\"continuation\":\"{hex}\"}}",
        replayed.load(SeqCst),
    );
    Ok(())
}
