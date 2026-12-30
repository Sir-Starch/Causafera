//! Which handles of a range were named, one bit each.
//!
//! What a state names is mostly the same handles many times over, millions of
//! names in a large world, so marking them costs one pass where sorting them to
//! drop repeats does not. Bits are paged: a run issues handles in order and
//! keeps a few old ones, so the range is wide and mostly empty.

const PAGE_BITS: u32 = 16;
const WORDS: usize = 1 << (PAGE_BITS - 6);

type Page = Box<[u64; WORDS]>;

pub(super) struct HandleMarks {
    first: u64,
    last: u64,
    pages: Vec<Option<Page>>,
    marked: usize,
}

impl HandleMarks {
    /// No marks yet, for handles from `first` to `last` inclusive.
    pub(super) fn between(first: u64, last: u64) -> Self {
        let span = (last >> PAGE_BITS) - (first >> PAGE_BITS) + 1;
        Self {
            first,
            last,
            pages: (0..span).map(|_| None).collect(),
            marked: 0,
        }
    }

    /// Where a handle of the range keeps its bit: page, word and bit.
    fn place(&self, handle: u64) -> Option<(usize, usize, u64)> {
        if handle < self.first || handle > self.last {
            return None;
        }
        let page = (handle >> PAGE_BITS) - (self.first >> PAGE_BITS);
        let word = (handle >> 6) as usize & (WORDS - 1);
        Some((page as usize, word, 1 << (handle & 63)))
    }

    /// Marks a handle, or returns false for one outside the range.
    pub(super) fn mark(&mut self, handle: u64) -> bool {
        let Some((page, word, bit)) = self.place(handle) else {
            return false;
        };
        let held = self.pages[page].get_or_insert_with(|| Box::new([0; WORDS]));
        self.marked += usize::from(held[word] & bit == 0);
        held[word] |= bit;
        true
    }

    pub(super) fn contains(&self, handle: u64) -> bool {
        self.place(handle).is_some_and(|(page, word, bit)| {
            self.pages[page]
                .as_ref()
                .is_some_and(|held| held[word] & bit != 0)
        })
    }

    /// How many distinct handles are marked.
    pub(super) fn count(&self) -> usize {
        self.marked
    }

    /// The marked handles, ascending.
    pub(super) fn ascending(&self) -> impl Iterator<Item = u64> + '_ {
        let base = self.first >> PAGE_BITS;
        self.pages
            .iter()
            .enumerate()
            .filter_map(move |(at, page)| Some((base + at as u64, page.as_ref()?)))
            .flat_map(|(page, words)| {
                words.iter().enumerate().flat_map(move |(word, &bits)| {
                    let at = (page << PAGE_BITS) | ((word as u64) << 6);
                    (0..64)
                        .filter(move |bit| bits & (1 << bit) != 0)
                        .map(move |bit| at | bit)
                })
            })
    }
}
