//! The threads a tick's independent field calculations run on.

use std::cmp::Ordering;
use std::num::NonZeroUsize;

use rayon::prelude::*;

/// How a tick's independent field calculations are spread over threads.
///
/// Nothing a tick computes depends on it: work is split at chunk boundaries the
/// data already has, results are taken back in input order, and a sort leaves
/// no choice that a caller can see.
#[derive(Debug, Default)]
pub struct HydrologyWorkers(Option<rayon::ThreadPool>);

impl HydrologyWorkers {
    /// Everything on the calling thread.
    pub fn sequential() -> Self {
        Self::default()
    }

    /// A pool of `threads` of its own; one is [`Self::sequential`].
    pub fn new(threads: NonZeroUsize) -> Result<Self, rayon::ThreadPoolBuildError> {
        if threads.get() == 1 {
            return Ok(Self::sequential());
        }
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads.get())
            .thread_name(|index| format!("field-{index}"))
            .build()
            .map(|pool| Self(Some(pool)))
    }

    /// How many threads compute: one is the calling thread alone.
    pub fn threads(&self) -> usize {
        self.0
            .as_ref()
            .map_or(1, rayon::ThreadPool::current_num_threads)
    }

    pub fn is_sequential(&self) -> bool {
        self.0.is_none()
    }

    /// `work` on each item, the results in item order. When several items fail,
    /// the error is that of the first of them, as it would be on one thread.
    pub fn map<I: Sync, T: Send, E: Send>(
        &self,
        items: &[I],
        work: impl Fn(usize, &I) -> Result<T, E> + Sync,
    ) -> Result<Vec<T>, E> {
        let at = |(index, item): (usize, &I)| work(index, item);
        match &self.0 {
            None => items.iter().enumerate().map(at).collect(),
            Some(pool) => pool
                .install(|| items.par_iter().enumerate().map(at).collect::<Vec<_>>())
                .into_iter()
                .collect(),
        }
    }

    /// [`Self::map`] over items taken by value, which may hold exclusive
    /// borrows of parts that do not overlap.
    pub fn map_owned<I: Send, T: Send, E: Send>(
        &self,
        items: Vec<I>,
        work: impl Fn(I) -> Result<T, E> + Send + Sync,
    ) -> Result<Vec<T>, E> {
        match &self.0 {
            None => items.into_iter().map(work).collect(),
            Some(pool) => pool
                .install(|| items.into_par_iter().map(work).collect::<Vec<_>>())
                .into_iter()
                .collect(),
        }
    }

    /// An unstable sort. Items that compare equal must be interchangeable to the
    /// caller: which of them comes first depends on the threads.
    pub fn sort_unstable_by<T: Send>(
        &self,
        items: &mut [T],
        compare: impl Fn(&T, &T) -> Ordering + Send + Sync,
    ) {
        match &self.0 {
            None => items.sort_unstable_by(compare),
            Some(pool) => pool.install(|| items.par_sort_unstable_by(compare)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_threads_give_the_results_and_the_error_one_thread_gives() {
        let items: Vec<u32> = (0..10_000).collect();
        let one = HydrologyWorkers::sequential();
        let many = HydrologyWorkers::new(NonZeroUsize::new(8).unwrap()).unwrap();
        assert!(!many.is_sequential());
        for failing in [None, Some(17_u32), Some(9_000)] {
            let work = |_: usize, &item: &u32| match failing {
                Some(first) if item >= first => Err(item),
                _ => Ok(item * 3),
            };
            assert_eq!(many.map(&items, work), one.map(&items, work));
            assert_eq!(many.map(&items, work).err(), failing);
        }
    }
}
