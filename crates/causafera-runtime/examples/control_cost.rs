//! End-to-end time of the control workloads that hydrology does not enter: W0,
//! the default recipe, and WA, nine chunks with eight promoted actors.
//!
//! `control_cost <w0|wa> <legacy|v10> <warm-up ticks> <timed ticks>`
//!
//! `legacy` is `Runtime::tick`, which builds its read model, the path a build
//! from before V10 also has. `v10` commits a tick of an unaudited V10 session.

use std::{error::Error, hint::black_box, time::Instant};

use causafera_runtime::{AuditTap, Runtime, RuntimeConfig, bootstrap_closure_config};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [case, engine, warm_up, ticks] = args.as_slice() else {
        return Err("usage: control_cost <w0|wa> <legacy|v10> <warm-up> <ticks>".into());
    };
    let config = match case.as_str() {
        "w0" => RuntimeConfig::new(20_260_731),
        "wa" => bootstrap_closure_config(20_260_731),
        _ => return Err(format!("unknown case: {case}").into()),
    };
    let (warm_up, ticks): (u64, u32) = (warm_up.parse()?, ticks.parse()?);
    let v10 = match engine.as_str() {
        "legacy" => false,
        "v10" => true,
        _ => return Err(format!("unknown engine: {engine}").into()),
    };
    let mut runtime = if v10 {
        Runtime::new_continuation(config, AuditTap::None)?
    } else {
        Runtime::new(config)?
    };
    let advance = |runtime: &mut Runtime| -> Result<()> {
        if v10 {
            runtime.advance_tick()?;
        } else {
            black_box(runtime.tick()?);
        }
        Ok(())
    };
    for _ in 0..warm_up {
        advance(&mut runtime)?;
    }
    let started = Instant::now();
    for _ in 0..ticks {
        advance(&mut runtime)?;
    }
    println!(
        "{:.6}",
        started.elapsed().as_secs_f64() * 1_000.0 / f64::from(ticks)
    );
    Ok(())
}
