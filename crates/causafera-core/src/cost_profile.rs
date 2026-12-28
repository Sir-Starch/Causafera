//! Opt-in diagnostic counters and nested wall timers. Never an execution input.
//!
//! Collection is local to the calling thread; workers must collect separately.
//! Disabled spans do not read a clock or allocate. CPU and allocator measurements
//! belong to the harness and are not inferred from these wall timers. A harness
//! with a counting allocator may register [`set_allocation_probe`], after which
//! each span also reports the heap bytes requested while it was open. That
//! includes the collector's own small bookkeeping for nested spans.

use std::{
    cell::RefCell, collections::BTreeMap, marker::PhantomData, rc::Rc, sync::OnceLock,
    time::Instant,
};

use serde::Serialize;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Timing {
    pub calls: u64,
    pub inclusive_ns: u128,
    pub exclusive_ns: u128,
    /// `None` when no allocation probe is registered.
    pub inclusive_allocated_bytes: Option<u64>,
    pub exclusive_allocated_bytes: Option<u64>,
}

static ALLOCATION_PROBE: OnceLock<fn() -> u64> = OnceLock::new();

/// Register a monotonic count of requested heap bytes. The first caller wins.
pub fn set_allocation_probe(probe: fn() -> u64) {
    let _ = ALLOCATION_PROBE.set(probe);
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
    /// Time and heap bytes already claimed by the children of each open span.
    children: Vec<(u128, u64)>,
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
            if !collector.children.is_empty() {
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
            collector.children.clear();
        });
    }
}

/// Drop in reverse construction order, before finishing the capture.
pub struct Span {
    name: &'static str,
    started: Option<(u64, Instant, usize, Option<u64>)>,
    thread: PhantomData<Rc<()>>,
}

pub fn span(name: &'static str) -> Span {
    let started = COLLECTOR.with_borrow_mut(|collector| {
        collector.report.as_ref()?;
        let depth = collector.children.len();
        collector.children.push((0, 0));
        // Read after the push so the stack's own growth is not charged here.
        let allocated = ALLOCATION_PROBE.get().map(|probe| probe());
        Some((collector.generation, Instant::now(), depth, allocated))
    });
    Span {
        name,
        started,
        thread: PhantomData,
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        let Some((generation, started, depth, allocated_before)) = self.started else {
            return;
        };
        let elapsed = started.elapsed().as_nanos();
        let allocated = allocated_before
            .zip(ALLOCATION_PROBE.get())
            .map(|(before, probe)| probe().saturating_sub(before));
        COLLECTOR.with_borrow_mut(|collector| {
            if collector.report.is_none() || generation != collector.generation {
                return;
            }
            assert_eq!(collector.children.len(), depth + 1, "cost span drop order");
            let (child_ns, child_bytes) = collector.children.pop().expect("active span");
            if let Some(parent) = collector.children.last_mut() {
                parent.0 += elapsed;
                parent.1 += allocated.unwrap_or(0);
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
            if let Some(bytes) = allocated {
                *timing.inclusive_allocated_bytes.get_or_insert(0) += bytes;
                *timing.exclusive_allocated_bytes.get_or_insert(0) +=
                    bytes.saturating_sub(child_bytes);
            }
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

/// Record one finalized digest and the number of bytes it consumed.
pub fn hashed(input_bytes: u64) {
    count("hash.digests", 1);
    count("hash.input_bytes", input_bytes);
}

/// A deliberate deep copy, attributed under `name`: calls, time and, with an
/// allocation probe, the heap bytes it requested.
pub fn cloned<T: ToOwned + ?Sized>(name: &'static str, value: &T) -> T::Owned {
    let _cost = span(name);
    value.to_owned()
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

    thread_local! {
        static REQUESTED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    struct Requests64Bytes;

    impl Clone for Requests64Bytes {
        fn clone(&self) -> Self {
            REQUESTED.set(REQUESTED.get() + 64);
            Self
        }
    }

    #[test]
    fn named_copies_attribute_calls_and_probed_bytes() {
        set_allocation_probe(|| REQUESTED.get());
        let capture = Capture::start().unwrap();
        {
            let _root = span("root");
            REQUESTED.set(REQUESTED.get() + 10);
            let _copy = cloned("clone.value", &Requests64Bytes);
        }
        let report = capture.finish().unwrap();
        let copy = &report.timings["clone.value"];
        assert_eq!(copy.calls, 1);
        assert_eq!(copy.inclusive_allocated_bytes, Some(64));
        let root = &report.timings["root"];
        assert_eq!(root.inclusive_allocated_bytes, Some(74));
        assert_eq!(root.exclusive_allocated_bytes, Some(10));
    }

    #[test]
    fn digests_count_finalizations_and_input_bytes() {
        let capture = Capture::start().unwrap();
        hashed(3);
        hashed(40);
        let report = capture.finish().unwrap();
        assert_eq!(report.counters["hash.digests"], 2);
        assert_eq!(report.counters["hash.input_bytes"], 43);
    }
}
