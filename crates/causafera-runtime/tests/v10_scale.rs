//! A V10 session is not held to the size the legacy formats were cut for.

use causafera_runtime::{ActiveChunkShape, AuditTap, Runtime, hydrology_benchmark_config};

/// Forty-nine chunks move more water in one tick than a legacy history can
/// hold receipts for.
#[test]
fn a_v10_session_advances_past_the_legacy_transfer_cap() {
    for tap in [AuditTap::None, AuditTap::Full] {
        let config = hydrology_benchmark_config(3, ActiveChunkShape::Area, true, true);
        let mut runtime = Runtime::new_continuation(config, tap).unwrap();
        runtime.advance_tick().unwrap();
        if tap == AuditTap::None {
            // What it keeps is not held to that cap either.
            let pages = runtime.continuation_pages().unwrap();
            let mut resumed = Runtime::from_continuation_pages(&pages).unwrap();
            runtime.advance_tick().unwrap();
            resumed.advance_tick().unwrap();
            assert_eq!(
                resumed.continuation_root().unwrap(),
                runtime.continuation_root().unwrap()
            );
        }
    }
}
