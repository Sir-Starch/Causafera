use causafera_core::cost_profile::{Capture, set_allocation_probe, span};
use causafera_runtime::{
    ActiveChunkShape, BundleOptions, Runtime, RuntimeConfig, hydrology_benchmark_config,
    runtime_recipe_fingerprint,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use super::allocator;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug)]
struct Options {
    case: String,
    ticks: u64,
    repetitions: u32,
    budget: u64,
    output: PathBuf,
    profile: bool,
}
impl Options {
    fn parse(args: &[String]) -> Result<Self> {
        let mut result = Self {
            case: "wet9".into(),
            ticks: 3,
            repetitions: 3,
            budget: 45,
            output: PathBuf::from(format!("target/simulation-cost-{}", std::process::id())),
            profile: true,
        };
        if !args.len().is_multiple_of(2) {
            return Err("expected --option value pairs".into());
        }
        for pair in args.chunks_exact(2) {
            match pair[0].as_str() {
                "--case" => result.case = pair[1].clone(),
                "--ticks" => result.ticks = pair[1].parse()?,
                "--repetitions" => result.repetitions = pair[1].parse()?,
                "--budget-seconds" => result.budget = pair[1].parse()?,
                "--output" => result.output = PathBuf::from(&pair[1]),
                "--profile" => result.profile = pair[1].parse()?,
                _ => return Err(format!("unknown option: {}", pair[0]).into()),
            }
        }
        let _ = workload(&result.case)?;
        if ![1, 3, 12].contains(&result.ticks)
            || result.repetitions == 0
            || result.repetitions > 20
            || !(1..=45).contains(&result.budget)
        {
            return Err("ticks must be 1/3/12, repetitions 1..20, budget-seconds 1..45".into());
        }
        Ok(result)
    }
}

fn workload(case: &str) -> Result<RuntimeConfig> {
    let mut config = match case {
        "wet1" => hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true),
        "wet9" => hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true),
        "vertical1" => hydrology_benchmark_config(0, ActiveChunkShape::Line, false, true),
        "dry9" => hydrology_benchmark_config(1, ActiveChunkShape::Area, true, false),
        "disabled" => RuntimeConfig::new(20_260_731),
        _ => return Err(format!("unknown case: {case}").into()),
    };
    if case == "dry9" {
        let parameters = config
            .hydrology
            .bootstrap_parameters
            .as_mut()
            .expect("enabled");
        parameters.initial_surface = causafera_types::WaterVolume::ZERO;
        parameters.initial_soil = causafera_types::WaterVolume::ZERO;
        parameters.initial_groundwater = causafera_types::WaterVolume::ZERO;
        parameters.conveyance_initial_storage = causafera_types::WaterVolume::ZERO;
    }
    Ok(config)
}

pub fn run(args: Vec<String>) -> Result<()> {
    if args.is_empty() || args[0] == "--help" {
        println!(
            "simulation_cost[_native] baseline --case wet1|wet9|dry9|vertical1|disabled --ticks 1|3|12 --repetitions 1..20 --budget-seconds 1..45 [--profile true|false] [--output NEW_DIRECTORY]"
        );
        return Ok(());
    }
    let options = Options::parse(&args[1..])?;
    match args[0].as_str() {
        "baseline" => baseline(&options),
        "--worker" => worker(&options),
        other => Err(format!("unknown mode: {other}").into()),
    }
}

fn emit(value: Value) -> Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, &value)?;
    stdout.write_all(b"\n")?;
    stdout.flush()?;
    Ok(())
}

fn output(command: &str, args: &[&str]) -> Option<String> {
    let result = Command::new(command).args(args).output().ok()?;
    result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).trim().to_owned())
}

fn baseline(options: &Options) -> Result<()> {
    // Never append samples to an existing campaign or overwrite somebody's report.
    fs::create_dir(&options.output)?;
    let metadata = json!({
        "event": "metadata", "report_schema": 3, "command": std::env::args().collect::<Vec<_>>(), "source_sha": output("git", &["rev-parse", "HEAD"]),
        "status": output("git", &["status", "--short"]),
        "rustc": output("rustc", &["--version", "--verbose"]),
        "lockfile_blake3": blake3::hash(&fs::read("Cargo.lock")?).to_hex().to_string(),
        "cpu": fs::read_to_string("/proc/cpuinfo").ok(),
        "filesystem": output("findmnt", &["-T", options.output.to_str().ok_or("non-UTF8 output path")?, "-o", "SOURCE,FSTYPE,OPTIONS"]),
        "affinity": fs::read_to_string("/proc/self/status").ok().and_then(|s| s.lines().find(|line| line.starts_with("Cpus_allowed_list:")).map(str::to_owned)),
        "profile": if cfg!(debug_assertions) {"debug"} else {"release"},
        "rustflags": std::env::var("RUSTFLAGS").ok(),
        "allocator": allocator::description(),
        "timers": "calling thread only; process CPU includes all threads; CPU frequency/cache state uncontrolled",
        "case": options.case, "ticks": options.ticks, "budget_seconds": options.budget,
        "instrumented": options.profile,
    });
    fs::write(
        options.output.join("metadata.json"),
        serde_json::to_vec_pretty(&metadata)?,
    )?;
    let diff = Command::new("git")
        .args(["diff", "--binary", "HEAD"])
        .output()?;
    if !diff.status.success() {
        return Err("cannot capture tracked diff".into());
    }
    fs::write(options.output.join("tracked.diff"), &diff.stdout)?;
    // Include new untracked source in the fingerprint, rather than only git diff.
    let source = Command::new("git")
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ])
        .output()?;
    if !source.status.success() {
        return Err("cannot enumerate source fingerprint".into());
    }
    let mut hasher = blake3::Hasher::new();
    for path in source
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
    {
        let path_text = std::str::from_utf8(path)?;
        if path_text.starts_with("docs/performance/evidence/") {
            continue;
        }
        let bytes = fs::read(path_text)?;
        hasher.update(&(path.len() as u64).to_le_bytes());
        hasher.update(path);
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    let fingerprint = hasher.finalize().to_hex().to_string();
    fs::write(
        options.output.join("source-blake3.txt"),
        format!("{fingerprint}\n"),
    )?;
    emit(json!({"event":"campaign", "output": options.output, "source_blake3": fingerprint}))?;
    let mut failed = false;
    for repetition in 0..options.repetitions {
        let report = options.output.join(format!("sample-{repetition}.ndjson"));
        let errors = options.output.join(format!("sample-{repetition}.stderr"));
        let bundle = options.output.join(format!("bundle-{repetition}"));
        let started = Instant::now();
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--worker",
                "--case",
                &options.case,
                "--ticks",
                &options.ticks.to_string(),
                "--profile",
                &options.profile.to_string(),
                "--output",
            ])
            .arg(&bundle)
            .stdout(Stdio::from(fs::File::create(&report)?))
            .stderr(Stdio::from(fs::File::create(&errors)?))
            .spawn()?;
        let (status, exit_code) = supervise(&mut child, Duration::from_secs(options.budget))?;
        failed |= status != "success";
        let value = json!({"event":"sample_status", "repetition": repetition, "status": status,
            "exit_code":exit_code, "elapsed_ns":started.elapsed().as_nanos(), "report":report, "stderr":errors,
            "report_blake3":blake3::hash(&fs::read(&report)?).to_hex().to_string(), "bundle":bundle});
        fs::write(
            options.output.join(format!("status-{repetition}.json")),
            serde_json::to_vec_pretty(&value)?,
        )?;
        emit(value)?;
    }
    if failed {
        return Err(
            "one or more samples timed out or failed; retained partial reports are diagnostic only"
                .into(),
        );
    }
    Ok(())
}

/// Poll without stdout pipes; always reap a timed-out child and preserve its files.
fn supervise(child: &mut Child, budget: Duration) -> io::Result<(&'static str, Option<i32>)> {
    let started = Instant::now();
    loop {
        if let Some(exit) = child.try_wait()? {
            return Ok((
                if exit.success() { "success" } else { "error" },
                exit.code(),
            ));
        }
        if started.elapsed() >= budget {
            if let Err(error) = child.kill()
                && child.try_wait()?.is_none()
            {
                return Err(error);
            }
            child.wait()?;
            return Ok(("timeout", None));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn memory() -> Value {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |key: &str| {
        status
            .lines()
            .find(|line| line.starts_with(key))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u64>().ok())
    };
    json!({"rss_kib":field("VmRSS:"), "peak_rss_kib":field("VmHWM:")})
}

fn cpu_ticks() -> Option<u64> {
    let stat = fs::read_to_string("/proc/self/stat").ok()?;
    // comm may itself contain spaces and parentheses; fields after its last ')'.
    let fields: Vec<_> = stat.rsplit_once(')')?.1.split_whitespace().collect();
    Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
}

fn measured<T>(label: &str, profile: bool, action: impl FnOnce() -> Result<T>) -> Result<T> {
    emit(json!({"event":"stage_start", "stage":label}))?;
    let capture = if profile {
        Some(Capture::start()?)
    } else {
        None
    };
    let before = allocator::sample();
    let cpu_before = cpu_ticks();
    let started = Instant::now();
    // The root span's exclusive time is whatever no named span claimed.
    let result = {
        let _cost = span("stage");
        action()
    };
    let elapsed_ns = started.elapsed().as_nanos();
    let cpu_after = cpu_ticks();
    let after = allocator::sample();
    let allocation_delta = after.zip(before);
    let counters = capture.map(Capture::finish).transpose()?;
    emit(
        json!({"event":"stage", "stage":label, "status":if result.is_ok(){"success"}else{"error"},
        "elapsed_ns":elapsed_ns, "process_cpu_ticks":cpu_after.zip(cpu_before).map(|(a,b)|a.saturating_sub(b)),
        "allocations": allocation_delta.map(|(after,before)|after[0]-before[0]),
        "allocated_bytes":allocation_delta.map(|(after,before)|after[1]-before[1]),
        "live_heap_bytes":after.map(|sample|sample[2]), "process_peak_heap_bytes":after.map(|sample|sample[3]), "memory":memory(), "costs":counters,
        "error":result.as_ref().err().map(ToString::to_string)}),
    )?;
    result
}

fn worker(options: &Options) -> Result<()> {
    let config = workload(&options.case)?;
    if allocator::sample().is_some() {
        set_allocation_probe(|| allocator::sample().map_or(0, |sample| sample[1]));
    }
    emit(
        json!({"event":"worker", "recipe_blake3":hex(&runtime_recipe_fingerprint(&config)),
        "cpu_ticks_per_second":output("getconf", &["CLK_TCK"]), "case":options.case,
        "allocator":allocator::description()}),
    )?;
    let mut runtime = measured("bootstrap", options.profile, || {
        Ok(Runtime::create_bundle(
            config,
            &options.output,
            BundleOptions::default(),
        )?)
    })?;
    for tick in 1..=options.ticks {
        let snapshot = measured("tick", options.profile, || Ok(runtime.tick()?))?;
        // Oracle/projection work is outside the timed production tick.
        let state = runtime.hydrology_state();
        let residual = state
            .retained_batches
            .last()
            .and_then(|trace| state.conservation_receipts.get(trace))
            .map(|receipt| receipt.residual());
        if state.enabled && residual != Some(0) {
            return Err("missing or nonzero conservation residual".into());
        }
        if runtime.last_checkpoint_error().is_some() {
            return Err("automatic checkpoint failed".into());
        }
        emit(
            json!({"event":"tick_oracle", "tick":tick, "physical_digest":hex(&snapshot.physical_state_digest.bytes()),
            "history_digest":hex(&snapshot.history_digest.bytes()), "experiment_digest":hex(&snapshot.canonical_state.bytes()),
            "residual":residual, "hydrology_cells":state.fields.cell_count(), "mana_total":snapshot.mana_total,
            "thermal_cell_energy":snapshot.thermal_total_cell_energy.to_string(), "thermal_reservoir_budget":snapshot.thermal_total_reservoir_budget.to_string(),
            "water_cells":state.fields.fields().iter().map(|(chunk, field)| json!({"chunk":format!("{chunk:?}"),
                "storage":field.cells().iter().map(|cell| {let s=cell.storage(); [s.surface.get(),s.soil.get(),s.groundwater.get()]}).collect::<Vec<_>>() })).collect::<Vec<_>>(),
            "anchors":state.fields.fields().values().flat_map(|field|field.cells().iter().map(|cell|[cell.surface_last_change().raw(),cell.soil_last_change().raw(),cell.groundwater_last_change().raw(),cell.forcing_last_change().raw()])).collect::<Vec<_>>() }),
        )?;
    }
    let expected = runtime.snapshot()?;
    measured("save", options.profile, || Ok(runtime.save_bundle()?))?;
    measured("shutdown", options.profile, || {
        let _cost = span("shutdown.drop");
        drop(runtime);
        Ok(())
    })?;
    let (resumed, recovery) = measured("open", options.profile, || {
        Ok(Runtime::open_bundle(&options.output)?)
    })?;
    if resumed.snapshot()? != expected || recovery.replayed_ticks != 0 || recovery.lost.is_some() {
        return Err("saved-head reopen did not preserve the exact snapshot".into());
    }
    emit(
        json!({"event":"complete", "ticks":options.ticks, "save_reopen_snapshot_equal":true,
        "replayed_ticks":recovery.replayed_ticks, "bundle_bytes":directory_bytes(&options.output)?}),
    )?;
    // Include shutdown in the supervised child budget, even after complete.
    drop(resumed);
    Ok(())
}

fn directory_bytes(path: &Path) -> io::Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        total += if metadata.is_dir() {
            directory_bytes(&entry.path())?
        } else {
            metadata.len()
        };
    }
    Ok(total)
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supervisor_reaps_timeout_and_preserves_partial_output() {
        use std::io::Read;
        let mut child = Command::new("sh")
            .args(["-c", "printf partial; exec sleep 10"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let status = supervise(&mut child, Duration::from_millis(100)).unwrap();
        assert_eq!(status, ("timeout", None));
        assert!(child.try_wait().unwrap().is_some());
        let mut output = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut output)
            .unwrap();
        assert_eq!(output, "partial");
    }

    #[test]
    fn supervisor_distinguishes_success_from_worker_error() {
        for (code, status) in [(0, "success"), (7, "error")] {
            let mut child = Command::new("sh")
                .args(["-c", &format!("exit {code}")])
                .spawn()
                .unwrap();
            assert_eq!(
                supervise(&mut child, Duration::from_secs(1)).unwrap(),
                (status, Some(code))
            );
        }
    }

    #[test]
    fn rejects_unbounded_or_invalid_campaigns() {
        for (key, value) in [
            ("--ticks", "1000"),
            ("--budget-seconds", "46"),
            ("--repetitions", "0"),
            ("--case", "invented"),
            ("--profile", "yes"),
        ] {
            assert!(Options::parse(&[key.into(), value.into()]).is_err());
        }
    }
    #[test]
    fn wet_recipe_is_exact_and_dry_control_is_really_dry() {
        assert_eq!(
            workload("wet1").unwrap(),
            hydrology_benchmark_config(0, ActiveChunkShape::Line, true, true)
        );
        assert_eq!(
            workload("wet9").unwrap(),
            hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true)
        );
        let dry = workload("dry9").unwrap();
        let p = dry.hydrology.bootstrap_parameters.unwrap();
        assert_eq!(
            p.initial_surface.get()
                + p.initial_soil.get()
                + p.initial_groundwater.get()
                + p.conveyance_initial_storage.get(),
            0
        );
        assert!(dry.hydrology.forcing_schedule.is_empty());
    }
}
