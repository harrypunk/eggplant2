use eggplant_agent::{CancellationToken, CompactionReason, RunId, SessionId};
use eggplant_agent_storage::{CompactionRecord, CompactionStore, StorageError, StoreFuture};
use sea_orm::{ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder};

use super::{
    SeaOrmSessionStore,
    records::{backend, from_sqlite_u64, sqlite_i64},
};
use crate::entity::agent_compactions;

impl CompactionStore for SeaOrmSessionStore {
    fn put_compaction<'a>(
        &'a self,
        record: CompactionRecord,
        cancellation: CancellationToken,
    ) -> StoreFuture<'a, ()> {
        Box::pin(async move {
            if cancellation.is_cancelled() {
                return Err(StorageError::Cancelled);
            }
            let first_kept_run = record
                .summary
                .first_kept_run
                .map(|run| sqlite_i64(run.0, "first kept run"))
                .transpose()?;
            agent_compactions::Entity::insert(agent_compactions::ActiveModel {
                id: Default::default(),
                session_id: Set(record.session_id.as_str().to_string()),
                created_at: Set(record.created_at),
                reason: Set(reason_name(record.summary.reason).to_string()),
                summary: Set(record.summary.text),
                first_kept_run: Set(first_kept_run),
                tokens_before: Set(sqlite_i64(
                    record.summary.tokens_before,
                    "compaction tokens before",
                )?),
                retained_tokens: Set(sqlite_i64(
                    record.summary.retained_tokens,
                    "compaction retained tokens",
                )?),
            })
            .exec(&self.db)
            .await
            .map_err(backend)?;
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
            agent_compactions::Entity::find()
                .filter(agent_compactions::Column::SessionId.eq(session_id.as_str()))
                .order_by_desc(agent_compactions::Column::Id)
                .one(&self.db)
                .await
                .map_err(backend)?
                .map(record_from_model)
                .transpose()
        })
    }
}

fn reason_name(reason: CompactionReason) -> &'static str {
    match reason {
        CompactionReason::Threshold => "threshold",
        CompactionReason::Manual => "manual",
    }
}

fn parse_reason(reason: &str) -> Result<CompactionReason, StorageError> {
    match reason {
        "threshold" => Ok(CompactionReason::Threshold),
        "manual" => Ok(CompactionReason::Manual),
        _ => Err(backend(format!("unknown compaction reason: {reason}"))),
    }
}

fn record_from_model(model: agent_compactions::Model) -> Result<CompactionRecord, StorageError> {
    let first_kept_run = model
        .first_kept_run
        .map(|run| from_sqlite_u64(run, "first kept run"))
        .transpose()?
        .map(RunId);
    Ok(CompactionRecord::new(
        SessionId::from(model.session_id),
        model.created_at,
        eggplant_agent::CompactionSummary {
            text: model.summary,
            reason: parse_reason(&model.reason)?,
            first_kept_run,
            tokens_before: from_sqlite_u64(model.tokens_before, "compaction tokens before")?,
            retained_tokens: from_sqlite_u64(model.retained_tokens, "compaction retained tokens")?,
        },
    ))
}

#[cfg(test)]
mod tests {
    use eggplant_agent::CompactionSummary;
    use sea_orm::ActiveModelTrait;

    use super::*;
    use crate::entity::agent_sessions;

    fn summary(text: &str) -> CompactionSummary {
        CompactionSummary {
            text: text.to_string(),
            reason: CompactionReason::Manual,
            first_kept_run: Some(RunId(2)),
            tokens_before: 100,
            retained_tokens: 20,
        }
    }

    async fn scenario() -> (SeaOrmSessionStore, tempfile::TempDir) {
        let directory = tempfile::tempdir().unwrap();
        let store = SeaOrmSessionStore::connect(directory.path().join("agent.db"))
            .await
            .unwrap();
        agent_sessions::ActiveModel {
            id: Set("session".to_string()),
            created_at: Set(1),
            updated_at: Set(1),
            ..Default::default()
        }
        .insert(&store.db)
        .await
        .unwrap();
        (store, directory)
    }

    #[tokio::test]
    async fn latest_checkpoint_round_trip_uses_the_isolated_table() {
        let (store, _directory) = scenario().await;
        let record = CompactionRecord::new(SessionId::from("session"), 10, summary("first"));
        store
            .put_compaction(record, CancellationToken::default())
            .await
            .unwrap();
        let newer = CompactionRecord::new(SessionId::from("session"), 20, summary("newer"));
        store
            .put_compaction(newer, CancellationToken::default())
            .await
            .unwrap();

        let latest = store
            .latest_compaction(SessionId::from("session"), CancellationToken::default())
            .await
            .unwrap()
            .unwrap();

        assert_eq!(latest.summary, summary("newer"));
        assert_eq!(latest.created_at, 20);
    }

    #[tokio::test]
    async fn cancelled_write_does_not_change_the_latest_checkpoint() {
        let (store, _directory) = scenario().await;
        store
            .put_compaction(
                CompactionRecord::new(SessionId::from("session"), 10, summary("first")),
                CancellationToken::default(),
            )
            .await
            .unwrap();
        let cancellation = CancellationToken::default();
        cancellation.cancel();

        let result = store
            .put_compaction(
                CompactionRecord::new(SessionId::from("session"), 20, summary("stale")),
                cancellation,
            )
            .await;

        assert_eq!(result, Err(StorageError::Cancelled));
        let latest = store
            .latest_compaction(SessionId::from("session"), CancellationToken::default())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(latest.summary.text, "first");
    }
}
