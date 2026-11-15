//! Opt-in diagnostic counters and nested wall timers. Never an execution input.
//!
//! Collection is local to the calling thread; workers must collect separately.
//! Disabled spans do not read a clock or allocate. CPU and allocator measurements
//! belong to the harness and are not inferred from these wall timers.

use std::{cell::RefCell, collections::BTreeMap, marker::PhantomData, rc::Rc, time::Instant};

use serde::Serialize;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Timing {
    pub calls: u64,
    pub inclusive_ns: u128,
    pub exclusive_ns: u128,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub timings: BTreeMap<&'static str, Timing>,
    pub counters: BTreeMap<&'static str, u64>,
}

#[derive(Default)]
struct Collector {
    generation: u64,
    report: Option<Report>,
    children_ns: Vec<u128>,
}

thread_local! {
    static COLLECTOR: RefCell<Collector> = RefCell::new(Collector::default());
}

/// One diagnostic capture, confined to its thread. Nested captures are refused.
pub struct Capture(PhantomData<Rc<()>>);

impl Capture {
    pub fn start() -> Result<Self, &'static str> {
        COLLECTOR.with_borrow_mut(|collector| {
            if collector.report.is_some() {
                return Err("cost capture already active on this thread");
            }
            collector.generation += 1;
            collector.report = Some(Report::default());
            Ok(Self(PhantomData))
        })
    }

    pub fn finish(self) -> Result<Report, &'static str> {
        COLLECTOR.with_borrow_mut(|collector| {
            if !collector.children_ns.is_empty() {
                return Err("cost capture has unfinished spans");
            }
            collector.report.take().ok_or("cost capture is inactive")
        })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        COLLECTOR.with_borrow_mut(|collector| {
            collector.report = None;
            collector.children_ns.clear();
        });
    }
}

/// Drop in reverse construction order, before finishing the capture.
pub struct Span {
    name: &'static str,
    started: Option<(u64, Instant, usize)>,
    thread: PhantomData<Rc<()>>,
}

pub fn span(name: &'static str) -> Span {
    let started = COLLECTOR.with_borrow_mut(|collector| {
        collector.report.as_ref()?;
        let depth = collector.children_ns.len();
        collector.children_ns.push(0);
        Some((collector.generation, Instant::now(), depth))
    });
    Span {
        name,
        started,
        thread: PhantomData,
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        let Some((generation, started, depth)) = self.started else {
            return;
        };
        let elapsed = started.elapsed().as_nanos();
        COLLECTOR.with_borrow_mut(|collector| {
            if collector.report.is_none() || generation != collector.generation {
                return;
            }
            assert_eq!(
                collector.children_ns.len(),
                depth + 1,
                "cost span drop order"
            );
            let child_ns = collector.children_ns.pop().expect("active span");
            if let Some(parent) = collector.children_ns.last_mut() {
                *parent += elapsed;
            }
            let timing = collector
                .report
                .as_mut()
                .expect("active capture")
                .timings
                .entry(self.name)
                .or_default();
            timing.calls += 1;
            timing.inclusive_ns += elapsed;
            timing.exclusive_ns += elapsed.saturating_sub(child_ns);
        });
    }
}

pub fn count(name: &'static str, amount: u64) {
    COLLECTOR.with_borrow_mut(|collector| {
        if let Some(report) = &mut collector.report {
            *report.counters.entry(name).or_default() += amount;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_times_partition_the_root_and_counters_reconcile() {
        let capture = Capture::start().unwrap();
        {
            let _root = span("root");
            for _ in 0..2 {
                let _child = span("child");
                count("records", 3);
            }
        }
        let report = capture.finish().unwrap();
        let root = &report.timings["root"];
        let child = &report.timings["child"];
        assert_eq!(root.inclusive_ns, root.exclusive_ns + child.inclusive_ns);
        assert_eq!(child.calls, 2);
        assert_eq!(report.counters["records"], 6);
    }

    #[test]
    fn captures_are_isolated_and_disabled_spans_do_not_leak() {
        let disabled = span("disabled");
        let capture = Capture::start().unwrap();
        assert!(Capture::start().is_err());
        drop(disabled);
        std::thread::spawn(|| count("other_thread", 1))
            .join()
            .unwrap();
        assert!(capture.finish().unwrap().counters.is_empty());
        let capture = Capture::start().unwrap();
        assert!(capture.finish().unwrap().timings.is_empty());
    }
}
