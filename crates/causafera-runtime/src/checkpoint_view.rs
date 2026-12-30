//! The checkpoint an experiment takes of a V10 session that keeps its records.
//!
//! It is the legacy snapshot with the identities a V10 state has. The physical
//! one covers values alone, so a V9 and a V10 session of one world agree on it.
//! The history one is the digest of the stored records, which only an audited
//! session holds, and the trace fields number those records. The canonical one
//! is the continuation root.

use causafera_core::{HistoryRecord, StateFingerprint};
use causafera_persistence::LogicalHistoryDigest;
use causafera_types::TraceId;

use crate::{
    CURRENT_DIGEST_SCHEMA_VERSION, DigestSchemaVersion, ExperimentDigest, HistoryDigest,
    PhysicalStateDigest, Runtime, RuntimeError, RuntimeSnapshot,
};

/// Under this schema the physical fingerprint of a snapshot is the physical
/// root and its canonical fingerprint is the continuation root.
pub const CONTINUATION_DIGEST_SCHEMA_VERSION: DigestSchemaVersion = DigestSchemaVersion::new(10);

/// How far the records of one session have been folded into its history
/// digest, so that a checkpoint reads only those committed since the last one.
#[derive(Clone, Default)]
pub struct RecordCursor {
    next: u64,
    digest: LogicalHistoryDigest,
}

impl Runtime {
    /// The state at the last completed tick. It reads every value and encodes
    /// the whole continuation, so it is for checkpoints, not for every tick of a
    /// large world. A session without records is refused. `records` belongs to
    /// this session from its first checkpoint on.
    pub fn audited_checkpoint(
        &self,
        records: &mut RecordCursor,
    ) -> Result<RuntimeSnapshot, RuntimeError> {
        let physical = self.physical_roots()?.root;
        let continuation = self.continuation_root()?;
        let time = self.current_time();
        let mut state = self.lock_state()?;
        if let Some(error) = state.failure.clone() {
            return Err(error);
        }
        if !state.traces.is_audited_continuation() {
            return Err(RuntimeError::InvalidSnapshot(
                "a checkpoint needs a V10 session that keeps its records",
            ));
        }
        let store = &state.traces;
        let committed = store.next_trace_id();
        if records.next > committed {
            return Err(RuntimeError::InvalidSnapshot(
                "a record cursor of another session",
            ));
        }
        while records.next < committed {
            let record =
                store
                    .event(TraceId::new(records.next))?
                    .ok_or(RuntimeError::InvalidSnapshot(
                        "an audited session is missing a record",
                    ))?;
            records.digest.append(&HistoryRecord::Causal(record))?;
            records.next += 1;
        }
        let history = HistoryDigest {
            schema_version: CURRENT_DIGEST_SCHEMA_VERSION,
            fingerprint: StateFingerprint::new(records.digest.finish()),
        };
        let mut snapshot = state.snapshot_with(
            time,
            PhysicalStateDigest {
                schema_version: CONTINUATION_DIGEST_SCHEMA_VERSION,
                fingerprint: StateFingerprint::new(physical),
            },
            history,
        );
        // The legacy numbering these three come from is not fed by a V10
        // session: its records are.
        snapshot.latest_trace = TraceId::new(committed.saturating_sub(1));
        snapshot.causal_trace_count = committed;
        snapshot.canonical_state = ExperimentDigest {
            schema_version: CONTINUATION_DIGEST_SCHEMA_VERSION,
            fingerprint: StateFingerprint::new(continuation),
        };
        Ok(snapshot)
    }
}
