//! A page set has no whole-world size bound: it holds more than a legacy
//! envelope may.

use std::fs;
use std::path::PathBuf;

use causafera_persistence::{MAX_PAGE_PAYLOAD, MAX_TOTAL_SIZE, Page, PageKey, PageStore};

struct Directory(PathBuf);

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn page(ordinal: u32) -> Page {
    let mut payload = vec![0; MAX_PAGE_PAYLOAD];
    // No two pages alike, so none stands for another.
    payload[..4].copy_from_slice(&ordinal.to_le_bytes());
    Page {
        key: PageKey {
            domain_schema: 1,
            chart: 0,
            stable_partition: 0,
            page_kind: 0,
            page_ordinal: ordinal,
        },
        schema_version: 1,
        payload,
    }
}

#[test]
fn a_page_set_larger_than_a_legacy_envelope_is_written_and_read_back() {
    let directory = Directory(
        std::env::temp_dir().join(format!("causafera-large-pages-{}", std::process::id())),
    );
    let count = u32::try_from(MAX_TOTAL_SIZE as usize / MAX_PAGE_PAYLOAD + 4).unwrap();
    let pages: Vec<Page> = (0..count).map(page).collect();
    let payload: usize = pages.iter().map(|page| page.payload.len()).sum();
    assert!(payload as u64 > MAX_TOTAL_SIZE);

    let store = PageStore::open(&directory.0).unwrap();
    let written = store.write(&pages).unwrap();
    assert_eq!(written.written_pages, pages.len());
    assert_eq!(store.read(written.root).unwrap(), pages);
}
