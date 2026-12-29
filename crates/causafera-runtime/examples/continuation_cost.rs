//! End-to-end wall time per tick of the legacy history engine against the V10
//! continuation engine, on the named hydrology workloads.
//!
//! `continuation_cost <wet1|wet9|dry9|vertical1> <ticks> <repetitions>`
//!
//! Every session is in memory, so no storage cost is counted on either side.
//! The first tick of each session is warm-up and is not timed.

use std::{error::Error, time::Instant};

use causafera_runtime::{
    ActiveChunkShape, AuditTap, Runtime, RuntimeConfig, hydrology_benchmark_config,
};
use causafera_types::WaterVolume;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn workload(case: &str) -> Result<RuntimeConfig> {
    let mut config = match case {
        "wet1" => hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true),
        "wet9" => hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true),
        "vertical1" => hydrology_benchmark_config(0, ActiveChunkShape::Line, false, true),
        "dry9" => hydrology_benchmark_config(1, ActiveChunkShape::Area, true, false),
        _ => return Err(format!("unknown case: {case}").into()),
    };
    if case == "dry9" {
        let parameters = config
            .hydrology
            .bootstrap_parameters
            .as_mut()
            .ok_or("hydrology is disabled")?;
        parameters.initial_surface = WaterVolume::ZERO;
        parameters.initial_soil = WaterVolume::ZERO;
        parameters.initial_groundwater = WaterVolume::ZERO;
        parameters.conveyance_initial_storage = WaterVolume::ZERO;
    }
    Ok(config)
}

#[derive(Clone, Copy)]
enum Engine {
    /// History engine, building a read model on every tick.
    LegacyTick,
    /// History engine, committing only.
    LegacyAdvance,
    /// V10 with the full audit tap.
    ContinuationAudited,
    /// V10 with no audit tap.
    Continuation,
}

impl Engine {
    const ALL: [Self; 4] = [
        Self::LegacyTick,
        Self::LegacyAdvance,
        Self::ContinuationAudited,
        Self::Continuation,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::LegacyTick => "legacy tick()",
            Self::LegacyAdvance => "legacy advance_tick()",
            Self::ContinuationAudited => "v10 full audit",
            Self::Continuation => "v10 no audit",
        }
    }

    /// Milliseconds per timed tick of one fresh session, and the water every
    /// cell ended with: surface, soil and groundwater.
    fn run(self, config: RuntimeConfig, ticks: u64) -> Result<(f64, Vec<[u64; 3]>)> {
        let mut runtime = match self {
            Self::LegacyTick | Self::LegacyAdvance => Runtime::new(config)?,
            Self::ContinuationAudited => Runtime::new_continuation(config, AuditTap::Full)?,
            Self::Continuation => Runtime::new_continuation(config, AuditTap::None)?,
        };
        runtime.advance_tick()?;
        let started = Instant::now();
        for _ in 0..ticks {
            match self {
                Self::LegacyTick => {
                    runtime.tick()?;
                }
                _ => {
                    runtime.advance_tick()?;
                }
            }
        }
        let per_tick = started.elapsed().as_secs_f64() * 1_000.0 / ticks as f64;
        // Anchors are left out: they are run-local numbers, and an unaudited
        // session issues fewer. The ledger tests compare them as addresses.
        let water = runtime
            .hydrology_state()
            .fields
            .fields()
            .values()
            .flat_map(|field| field.cells())
            .map(|cell| {
                let storage = cell.storage();
                [
                    storage.surface.get(),
                    storage.soil.get(),
                    storage.groundwater.get(),
                ]
            })
            .collect();
        Ok((per_tick, water))
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [case, ticks, repetitions] = args.as_slice() else {
        return Err("usage: continuation_cost <case> <ticks> <repetitions>".into());
    };
    let ticks: u64 = ticks.parse()?;
    let repetitions: usize = repetitions.parse()?;
    if ticks == 0 || repetitions == 0 {
        return Err("ticks and repetitions must be positive".into());
    }
    let config = workload(case)?;
    let mut samples = [const { Vec::new() }; 4];
    // Engines are interleaved so drift in the machine lands on all of them.
    let mut expected = None;
    for _ in 0..repetitions {
        for (engine, samples) in Engine::ALL.into_iter().zip(&mut samples) {
            let (per_tick, water) = engine.run(config.clone(), ticks)?;
            samples.push(per_tick);
            // A faster engine that computed something else measures nothing.
            if *expected.get_or_insert_with(|| water.clone()) != water {
                return Err(format!("{} ended with other water", engine.name()).into());
            }
        }
    }
    println!("{case}: ms per tick, {ticks} ticks, {repetitions} repetitions");
    for (engine, samples) in Engine::ALL.into_iter().zip(&mut samples) {
        samples.sort_by(f64::total_cmp);
        println!(
            "  {:<24} median {:>9.3}  min {:>9.3}  max {:>9.3}",
            engine.name(),
            samples[samples.len() / 2],
            samples[0],
            samples[samples.len() - 1],
        );
    }
    persistence(config, ticks)
}

/// What saving and reopening the V10 continuation costs, measured once.
fn persistence(config: RuntimeConfig, ticks: u64) -> Result<()> {
    let directory = std::env::temp_dir().join(format!("continuation-cost-{}", std::process::id()));
    let mut runtime = Runtime::new_continuation(config, AuditTap::None)?;
    for _ in 0..ticks {
        runtime.advance_tick()?;
    }
    let timed = |label: &str, started: Instant| {
        println!(
            "  {label:<24} {:>9.3} ms",
            started.elapsed().as_secs_f64() * 1_000.0
        );
    };

    let started = Instant::now();
    let pages = runtime.continuation_pages()?;
    timed("encode pages", started);
    println!(
        "  {} pages, {} payload bytes",
        pages.len(),
        pages.iter().map(|page| page.payload.len()).sum::<usize>()
    );
    let started = Instant::now();
    runtime.save_continuation(&directory)?;
    timed("first save", started);

    runtime.advance_tick()?;
    let started = Instant::now();
    let next = runtime.save_continuation(&directory)?;
    timed("save one tick later", started);
    println!(
        "  {} pages written, {} reused, {} bytes",
        next.written_pages, next.reused_pages, next.written_bytes
    );
    let started = Instant::now();
    Runtime::open_continuation(&directory, next.root)?;
    timed("open", started);
    std::fs::remove_dir_all(&directory)?;
    Ok(())
}
