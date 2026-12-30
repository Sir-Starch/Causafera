//! The checkpoint of an audited V10 session (plan P11).

use causafera_runtime::{AuditTap, RecordCursor, Runtime, RuntimeConfig};

fn world() -> RuntimeConfig {
    RuntimeConfig::new(7)
}

#[test]
fn a_checkpoint_does_not_depend_on_the_checkpoints_before_it() {
    let mut often = Runtime::new_continuation(world(), AuditTap::Full).expect("session");
    let mut once = Runtime::new_continuation(world(), AuditTap::Full).expect("session");
    let mut records = RecordCursor::default();
    let genesis = often.audited_checkpoint(&mut records).expect("genesis");

    let mut last = genesis.clone();
    for _ in 0..6 {
        often.advance_tick().expect("tick");
        once.advance_tick().expect("tick");
        last = often.audited_checkpoint(&mut records).expect("checkpoint");
    }

    let direct = once
        .audited_checkpoint(&mut RecordCursor::default())
        .expect("checkpoint");
    assert_eq!(last, direct);
    assert_ne!(last.history_digest, genesis.history_digest);
    assert!(last.causal_trace_count > genesis.causal_trace_count);
    assert_eq!(last.latest_trace.raw() + 1, last.causal_trace_count);
}

#[test]
fn a_cursor_of_a_longer_history_is_refused() {
    let mut longer = Runtime::new_continuation(world(), AuditTap::Full).expect("session");
    longer.advance_tick().expect("tick");
    let mut records = RecordCursor::default();
    longer.audited_checkpoint(&mut records).expect("checkpoint");

    let shorter = Runtime::new_continuation(world(), AuditTap::Full).expect("session");
    assert!(shorter.audited_checkpoint(&mut records).is_err());
}

#[test]
fn a_session_without_records_has_no_checkpoint() {
    let unaudited = Runtime::new_continuation(world(), AuditTap::None).expect("session");
    let legacy = Runtime::new(world()).expect("session");
    for runtime in [unaudited, legacy] {
        assert!(
            runtime
                .audited_checkpoint(&mut RecordCursor::default())
                .is_err()
        );
    }
}
