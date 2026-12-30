//! Diagnostic SQL counters for catalog connections. Never an execution input.

use causafera_core::cost_profile;
use rusqlite::{
    Connection,
    trace::{TraceEvent, TraceEventCodes},
};

/// Count every statement started and row returned on `connection`. The counters
/// are no-ops outside a capture on the calling thread.
pub(crate) fn observe(connection: &mut Connection) -> rusqlite::Result<()> {
    connection.trace_v2(
        TraceEventCodes::SQLITE_TRACE_STMT | TraceEventCodes::SQLITE_TRACE_ROW,
        Some(count),
    )
}

fn count(event: TraceEvent<'_>) {
    match event {
        TraceEvent::Stmt(..) => cost_profile::count("sql.statements", 1),
        TraceEvent::Row(_) => cost_profile::count("sql.returned_rows", 1),
        _ => {}
    }
}
