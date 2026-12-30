//! The threads a tick's independent field calculations run on.

use std::cmp::Ordering;
use std::num::NonZeroUsize;

use rayon::prelude::*;

/// How a tick's independent field calculations are spread over threads.
///
/// Nothing a tick computes depends on it: work is split at chunk boundaries the
/// data already has, results are taken back in input order, and a sort leaves
/// no choice that a caller can see.
#[derive(Debug)]
pub struct HydrologyWorkers {
    pool: Option<rayon::ThreadPool>,
    part: NonZeroUsize,
    reversed: bool,
}

/// How many items of a long list one part takes, unless told otherwise.
const PART: NonZeroUsize = NonZeroUsize::new(1 << 14).unwrap();

impl Default for HydrologyWorkers {
    fn default() -> Self {
        Self {
            pool: None,
            part: PART,
            reversed: false,
        }
    }
}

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
            .map(|pool| Self {
                pool: Some(pool),
                ..Self::default()
            })
    }

    /// Workers for determinism tests: parts of `part` items, and with
    /// `reversed` every list of parts run, and every list to be sorted given,
    /// last first.
    pub fn stressed(
        threads: NonZeroUsize,
        part: NonZeroUsize,
        reversed: bool,
    ) -> Result<Self, rayon::ThreadPoolBuildError> {
        Ok(Self {
            part,
            reversed,
            ..Self::new(threads)?
        })
    }

    /// How many items of a long list to give one part.
    pub fn part(&self) -> usize {
        self.part.get()
    }

    /// How many threads compute: one is the calling thread alone.
    pub fn threads(&self) -> usize {
        self.pool
            .as_ref()
            .map_or(1, rayon::ThreadPool::current_num_threads)
    }

    pub fn is_sequential(&self) -> bool {
        self.pool.is_none()
    }

    /// `work` on each item, the results in item order. When several items fail,
    /// the error is that of the first of them, as it would be on one thread.
    pub fn map<I: Sync, T: Send, E: Send>(
        &self,
        items: &[I],
        work: impl Fn(usize, &I) -> Result<T, E> + Sync,
    ) -> Result<Vec<T>, E> {
        let at = |(index, item): (usize, &I)| work(index, item);
        match &self.pool {
            None if !self.reversed => items.iter().enumerate().map(at).collect(),
            None => {
                let done = items.iter().enumerate().rev().map(at).collect::<Vec<_>>();
                done.into_iter().rev().collect()
            }
            Some(pool) if !self.reversed => pool
                .install(|| items.par_iter().enumerate().map(at).collect::<Vec<_>>())
                .into_iter()
                .collect(),
            Some(pool) => pool
                .install(|| {
                    let backwards = items.par_iter().enumerate().rev();
                    backwards.map(at).collect::<Vec<_>>()
                })
                .into_iter()
                .rev()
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
        match &self.pool {
            None if !self.reversed => items.into_iter().map(work).collect(),
            None => {
                let done = items.into_iter().rev().map(work).collect::<Vec<_>>();
                done.into_iter().rev().collect()
            }
            Some(pool) if !self.reversed => pool
                .install(|| items.into_par_iter().map(work).collect::<Vec<_>>())
                .into_iter()
                .collect(),
            Some(pool) => pool
                .install(|| items.into_par_iter().rev().map(work).collect::<Vec<_>>())
                .into_iter()
                .rev()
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
        if self.reversed {
            items.reverse();
        }
        match &self.pool {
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

    #[test]
    fn reversed_workers_run_last_first_and_answer_in_item_order() {
        let reversed =
            HydrologyWorkers::stressed(NonZeroUsize::MIN, NonZeroUsize::MIN, true).unwrap();
        let ran = std::sync::Mutex::new(Vec::new());
        let done = reversed.map(&[1, 2, 3], |at, &item| {
            ran.lock().unwrap().push(at);
            Ok::<_, ()>(item * 10)
        });
        assert_eq!(done, Ok(vec![10, 20, 30]));
        assert_eq!(*ran.lock().unwrap(), [2, 1, 0]);
        let failed = reversed.map(&[1, 2, 3], |_, &item| Err::<(), _>(item));
        assert_eq!(failed, Err(1));
        assert_eq!(reversed.part(), 1);
    }
}
