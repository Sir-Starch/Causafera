//! The root of a continuation does not encode again what cannot have changed:
//! the pages of the object registry and of each chunk's ground.

use std::fs;
use std::path::PathBuf;

use causafera_core::cost_profile::Capture;
use causafera_runtime::{
    ActiveChunkShape, AuditTap, Runtime, RuntimeConfig, hydrology_benchmark_config,
};

/// Pages whose digests a root took over from the root before it.
const KEPT: &str = "continuation.pages_kept";

struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("causafera-kept-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn config() -> RuntimeConfig {
    hydrology_benchmark_config(1, ActiveChunkShape::Area, true, true)
}

/// The root, and how many pages it did not encode.
fn rooted(runtime: &Runtime) -> ([u8; 32], u64) {
    let capture = Capture::start().unwrap();
    let root = runtime.continuation_root().unwrap();
    let report = capture.finish().unwrap();
    (root, report.counters.get(KEPT).copied().unwrap_or(0))
}

#[test]
fn a_root_keeps_the_digests_of_pages_that_cannot_have_changed() {
    let directory = Directory::new("root");
    let mut runtime = Runtime::new_continuation(config(), AuditTap::None).unwrap();

    let mut kept = Vec::new();
    for tick in 1..=4 {
        runtime.advance_tick().unwrap();
        let (root, pages) = rooted(&runtime);
        // Saving writes every page from the state.
        assert_eq!(
            root,
            runtime.save_continuation(&directory.0).unwrap().root,
            "tick {tick}"
        );
        kept.push(pages);
    }

    // The first root has nothing to take over; each later one takes the
    // registry and the ground of all nine chunks.
    assert_eq!(kept[0], 0);
    assert!(kept[1] > 9, "{kept:?}");
    assert!(
        kept[1..].windows(2).all(|pair| pair[0] == pair[1]),
        "{kept:?}"
    );

    // A resumed session holds nothing to take over, and agrees.
    let root = runtime.continuation_root().unwrap();
    let resumed = Runtime::open_continuation(&directory.0, root).unwrap();
    assert_eq!(rooted(&resumed).0, root);
}

/// Another world's ground is not this one's: what is kept is told by the very
/// thing it was made from.
#[test]
fn kept_digests_do_not_cross_sessions() {
    let mut first = Runtime::new_continuation(config(), AuditTap::None).unwrap();
    let mut other = config();
    other.deterministic.world_seed += 1;
    let mut second = Runtime::new_continuation(other, AuditTap::None).unwrap();
    first.advance_tick().unwrap();
    second.advance_tick().unwrap();
    assert_ne!(rooted(&first).0, rooted(&second).0);
}
