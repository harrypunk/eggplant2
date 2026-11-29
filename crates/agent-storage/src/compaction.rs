use eggplant_agent::{CancellationToken, CompactionSummary, SessionId};

use crate::StoreFuture;

/// One durable compaction checkpoint. Raw session records are intentionally unrelated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactionRecord {
    pub session_id: SessionId,
    pub created_at: i64,
    pub summary: CompactionSummary,
}

impl CompactionRecord {
    pub fn new(session_id: SessionId, created_at: i64, summary: CompactionSummary) -> Self {
        Self {
            session_id,
            created_at,
            summary,
        }
    }
}

/// Consumer-sized persistence port for compaction checkpoints.
///
/// Implementations do not need to implement session transcript workflows, and session stores
/// do not need to expose compaction records through their existing record types.
pub trait CompactionStore: std::fmt::Debug + Send + Sync {
    fn put_compaction<'a>(
        &'a self,
        record: CompactionRecord,
        cancellation: CancellationToken,
    ) -> StoreFuture<'a, ()>;

    fn latest_compaction<'a>(
        &'a self,
        session_id: SessionId,
        cancellation: CancellationToken,
    ) -> StoreFuture<'a, Option<CompactionRecord>>;
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, sync::Mutex};

    use crate::StorageError;
    use eggplant_agent::{CompactionReason, RunId};

    use super::*;

    #[derive(Debug, Default)]
    struct MemoryCompactionStore {
        records: Mutex<BTreeMap<SessionId, CompactionRecord>>,
    }

    impl CompactionStore for MemoryCompactionStore {
        fn put_compaction<'a>(
            &'a self,
            record: CompactionRecord,
            cancellation: CancellationToken,
        ) -> StoreFuture<'a, ()> {
            Box::pin(async move {
                if cancellation.is_cancelled() {
                    return Err(StorageError::Cancelled);
                }
                self.records
                    .lock()
                    .unwrap()
                    .insert(record.session_id.clone(), record);
                Ok(())
            })
        }

        fn latest_compaction<'a>(
            &'a self,
            session_id: SessionId,
            cancellation: CancellationToken,
        ) -> StoreFuture<'a, Option<CompactionRecord>> {
            Box::pin(async move {
                if cancellation.is_cancelled() {
                    return Err(StorageError::Cancelled);
                }
                Ok(self.records.lock().unwrap().get(&session_id).cloned())
            })
        }
    }

    fn record() -> CompactionRecord {
        CompactionRecord::new(
            SessionId::from("session"),
            10,
            CompactionSummary {
                text: "summary".to_string(),
                reason: CompactionReason::Manual,
                first_kept_run: Some(RunId(2)),
                tokens_before: 100,
                retained_tokens: 20,
            },
        )
    }

    #[tokio::test]
    async fn checkpoint_round_trip_uses_only_the_compaction_port() {
        let store = MemoryCompactionStore::default();
        let record = record();
        store
            .put_compaction(record.clone(), CancellationToken::default())
            .await
            .unwrap();

        let loaded = store
            .latest_compaction(record.session_id.clone(), CancellationToken::default())
            .await
            .unwrap();

        assert_eq!(loaded, Some(record));
        let missing = store
            .latest_compaction(SessionId::from("missing"), CancellationToken::default())
            .await
            .unwrap();
        assert_eq!(missing, None);
    }

    #[tokio::test]
    async fn cancelled_write_preserves_the_existing_checkpoint() {
        let store = MemoryCompactionStore::default();
        store
            .put_compaction(record(), CancellationToken::default())
            .await
            .unwrap();
        let mut newer = record();
        newer.created_at = 20;
        newer.summary.text = "must not replace".to_string();
        let cancellation = CancellationToken::default();
        cancellation.cancel();

        let result = store.put_compaction(newer, cancellation).await;

        assert_eq!(result, Err(StorageError::Cancelled));
        let loaded = store
            .latest_compaction(SessionId::from("session"), CancellationToken::default())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(loaded.summary.text, "summary");
    }
}
