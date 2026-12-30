//! The laboratory runs the continuation runtime (plan P11). What it may not do
//! is change what happens in the world: at every checkpoint the physical state
//! is the one a V9 session of the same configuration reaches.

use causafera_lab::{ExperimentConfig, ExperimentRunner};
use causafera_runtime::{Runtime, RuntimeConfig, RuntimeSnapshot};
use causafera_types::{ExperimentId, SimulationTime};

/// The runtime configuration an experiment stands for.
fn world(config: &ExperimentConfig) -> RuntimeConfig {
    let mut runtime = RuntimeConfig::new(config.world_seed);
    runtime.pattern_schedule = config.pattern_schedule;
    runtime.bootstrap_population = config.bootstrap_population;
    if config.bootstrap_population > 0 {
        runtime.actor_count = 1;
        runtime.sensor_count = 1;
    }
    runtime
}

fn v9_checkpoints(config: &ExperimentConfig) -> Vec<(RuntimeSnapshot, [u8; 32])> {
    let mut runtime = Runtime::new(world(config)).expect("v9 world");
    let mut checkpoints = vec![(
        runtime.snapshot().expect("genesis"),
        runtime.physical_roots().expect("roots").root,
    )];
    for tick in 1..=config.ticks {
        let snapshot = runtime.tick().expect("tick");
        if tick % config.checkpoint_interval == 0 || tick == config.ticks {
            checkpoints.push((snapshot, runtime.physical_roots().expect("roots").root));
        }
    }
    checkpoints
}

fn experiment(seed: u64, ticks: u64, interval: u64, suppressed: (u64, u64)) -> ExperimentConfig {
    ExperimentConfig::new(ExperimentId::new(1), seed, ticks, interval)
        .and_then(|config| config.with_bootstrap_population(1))
        .and_then(|config| {
            config.with_suppression(
                SimulationTime::new(suppressed.0),
                SimulationTime::new(suppressed.1),
            )
        })
        .expect("config")
}

fn assert_reaches_v9_states(config: ExperimentConfig) {
    let result = ExperimentRunner::run_replay_verified(config.clone())
        .expect("experiment")
        .result;
    let expected = v9_checkpoints(&config);

    assert_eq!(result.checkpoints.len(), expected.len());
    for (actual, (v9, root)) in result.checkpoints.iter().zip(&expected) {
        assert_eq!(actual.time, v9.time);
        assert_eq!(
            (
                actual.mana_total,
                actual.mana_maximum,
                actual.mana_changed_components,
                actual.physical_events,
                actual.actor_actions_committed,
                actual.population_total,
                actual.material_activity_events,
                actual.thermal_total_cell_energy,
                actual.causal_trace_count,
            ),
            (
                v9.mana_total,
                v9.mana_maximum,
                v9.mana_changed_components,
                v9.physical_events,
                v9.actor_actions_committed,
                v9.population_total,
                v9.material_activity_events,
                v9.thermal_total_cell_energy,
                v9.causal_trace_count,
            ),
            "tick {}",
            v9.time.raw()
        );
        assert_eq!(
            &actual.physical_state_digest.fingerprint.bytes()[..],
            &root[..],
            "tick {}",
            v9.time.raw()
        );
    }
}

#[test]
fn an_experiment_reaches_the_physical_states_a_v9_session_does() {
    assert_reaches_v9_states(experiment(42, 24, 8, (9, 16)));
}

/// The run `causafera lab` does when it is given no parameters.
#[test]
#[ignore = "long comparison"]
fn the_default_long_run_reaches_the_physical_states_a_v9_session_does() {
    assert_reaches_v9_states(experiment(0, 1_000, 100, (400, 600)));
}
