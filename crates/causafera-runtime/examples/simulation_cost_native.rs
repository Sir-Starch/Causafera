//! System-allocator control for the same bounded simulation_cost workload.
//! No allocator wrapper or logical allocation counters are installed.

#[path = "simulation_cost/runner.rs"]
mod runner;

mod allocator {
    pub fn description() -> &'static str {
        "System (allocation metrics unavailable; no counting wrapper)"
    }

    pub fn sample() -> Option<[u64; 4]> {
        None
    }
}

#[global_allocator]
static ALLOCATOR: std::alloc::System = std::alloc::System;

fn main() -> std::process::ExitCode {
    match runner::run(std::env::args().skip(1).collect()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("simulation_cost_native: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
