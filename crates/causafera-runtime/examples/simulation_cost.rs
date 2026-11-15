//! Bounded P0 profiling, using the production bundle path without the desktop.
//!
//! cargo run --release -p causafera-runtime --example simulation_cost --
//!   baseline --case wet9 --ticks 3 --repetitions 3 --budget-seconds 45
//!
//! Child stdout goes directly to disk: pipes cannot deadlock or hide partial
//! progress when a child times out. Reports and owned bundles are retained.

#[path = "simulation_cost/allocator.rs"]
mod allocator;
#[path = "simulation_cost/runner.rs"]
mod runner;

#[global_allocator]
static ALLOCATOR: allocator::CountingAllocator = allocator::CountingAllocator;

fn main() -> std::process::ExitCode {
    match runner::run(std::env::args().skip(1).collect()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("simulation_cost: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
