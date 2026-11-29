use std::{collections::BTreeMap, path::Path};

use eggplant_agent::{
    AgentRun, AgentSession, CancellationToken, ChatMessage, MessageRole, RunId, SessionId,
    SessionSnapshot, ToolEvent,
};
use eggplant_agent_storage::{
    CompactionStore, FinalizedRun, MAX_PAGE_LIMIT, MessageRecord, RunRecord, SessionRecord,
    SessionStore, StorageError, ToolCallRecord, TranscriptQuery,
};
use futures_util::{TryStreamExt, stream};

use super::{AgentRuntime, EditorContext};

#[derive(Debug)]
pub enum Finalization {
    NotFinalized,
    Ready(Box<FinalizedRun>),
    Invalid(FinalizationError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinalizationError {
    MissingRunStartedAt(RunId),
    MissingSessionCreatedAt,
}

impl std::fmt::Display for FinalizationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingRunStartedAt(run_id) => {
                write!(formatter, "missing start timestamp for run {}", run_id.0)
            }
            Self::MissingSessionCreatedAt => {
                formatter.write_str("missing session creation timestamp")
            }
        }
    }
}

/// Project the current finalized run into backend-neutral records without UI state.
pub fn finalized_run(runtime: &AgentRuntime, workspace: Option<&Path>, now: i64) -> Finalization {
    let session = runtime.session();
    let Some(run) = session.run() else {
        return Finalization::NotFinalized;
    };
    if run.status.is_running() {
        return Finalization::NotFinalized;
    }
    let run_id = run.id;
    let Some(started) = runtime.run_started_at(run_id) else {
        return Finalization::Invalid(FinalizationError::MissingRunStartedAt(run_id));
    };
    let Some(session_created) = runtime.session_created_at() else {
        return Finalization::Invalid(FinalizationError::MissingSessionCreatedAt);
    };
    let session_id = session.id().clone();
    let title = runtime.session_title().map(str::to_string);
    Finalization::Ready(Box::new(FinalizedRun {
        session: SessionRecord {
            id: session_id.clone(),
            created_at: session_created,
            updated_at: now,
            workspace: workspace.map(|root| root.to_string_lossy().into_owned()),
            title,
        },
        run: RunRecord {
            id: run_id,
            session_id: session_id.clone(),
            status: run.status.clone(),
            created_at: started,
            completed_at: Some(now),
            provider: runtime.provider_name().to_string(),
            model: runtime.model().map(str::to_string),
            editor_context: editor_context_record(runtime.run_context(run_id)),
        },
        messages: message_records(session, &session_id, run_id, started, now),
        tool_calls: tool_call_records(session, &session_id, run_id, started, now),
    }))
}

fn editor_context_record(context: Option<&EditorContext>) -> Option<String> {
    context.map(|context| {
        serde_json::json!({
            "buffer_id": context.buffer.as_raw(),
            "path": context.path,
            "revision": context.revision,
            "line": context.line,
        })
        .to_string()
    })
}

fn message_records(
    session: &AgentSession,
    session_id: &SessionId,
    run_id: RunId,
    started: i64,
    now: i64,
) -> Vec<MessageRecord> {
    session
        .messages()
        .iter()
        .filter(|message| message.run_id == run_id)
        .enumerate()
        .map(|(sequence, message)| MessageRecord {
            session_id: session_id.clone(),
            run_id,
            sequence: sequence as u64,
            role: message.role,
            text: message.text.clone(),
            error: message.error().map(str::to_string),
            created_at: match message.role {
                MessageRole::User => started,
                MessageRole::Assistant => now,
            },
        })
        .collect()
}

fn tool_call_records(
    session: &AgentSession,
    session_id: &SessionId,
    run_id: RunId,
    started: i64,
    now: i64,
) -> Vec<ToolCallRecord> {
    session
        .tool_events()
        .iter()
        .filter(|event| event.run_id == run_id)
        .enumerate()
        .map(|(sequence, event)| ToolCallRecord {
            session_id: session_id.clone(),
            run_id,
            sequence: sequence as u64,
            call_id: event.call_id.clone(),
            name: event.name.clone(),
            arguments: event.arguments.clone(),
            result: event.result().cloned(),
            created_at: started,
            completed_at: event.result().map(|_| now),
        })
        .collect()
}

#[derive(Debug)]
pub struct LoadedSession {
    pub snapshot: SessionSnapshot,
    pub created_at: i64,
    pub title: Option<String>,
}

/// Load all finalized transcript pages through the storage port without UI state.
pub async fn load_session(
    store: &dyn SessionStore,
    session_id: SessionId,
    cancellation: CancellationToken,
) -> Result<LoadedSession, StorageError> {
    load_session_page(store, session_id, cancellation, MAX_PAGE_LIMIT).await
}

/// Compose transcript loading with an optional compaction checkpoint reader.
pub async fn load_session_with_compactions(
    store: &dyn SessionStore,
    compactions: Option<&dyn CompactionStore>,
    session_id: SessionId,
    cancellation: CancellationToken,
) -> Result<LoadedSession, StorageError> {
    let mut loaded = load_session(store, session_id.clone(), cancellation.clone()).await?;
    if let Some(compactions) = compactions {
        loaded.snapshot.compaction = compactions
            .latest_compaction(session_id, cancellation)
            .await?
            .map(|record| record.summary);
    }
    Ok(loaded)
}

/// Page-sized loader used by deterministic pagination tests.
pub async fn load_session_page(
    store: &dyn SessionStore,
    session_id: SessionId,
    cancellation: CancellationToken,
    page_limit: usize,
) -> Result<LoadedSession, StorageError> {
    let page_session_id = session_id.clone();
    let page_cancellation = cancellation.clone();
    let pages = stream::try_unfold((None, false), move |(after, done)| {
        let session_id = page_session_id.clone();
        let cancellation = page_cancellation.clone();
        async move {
            if done {
                return Ok(None);
            }
            if cancellation.is_cancelled() {
                return Err(StorageError::Cancelled);
            }
            let page = store
                .transcript(
                    session_id,
                    TranscriptQuery {
                        after,
                        limit: page_limit,
                    },
                )
                .await?;
            let next = page.next;
            Ok(Some((page, (next, next.is_none()))))
        }
    })
    .try_collect::<Vec<_>>()
    .await?;

    let (stored_id, created_at, title) = pages
        .last()
        .map(|page| {
            (
                page.session.id.clone(),
                page.session.created_at,
                page.session.title.clone(),
            )
        })
        .ok_or(StorageError::SessionNotFound(session_id))?;
    let runs = pages
        .iter()
        .flat_map(|page| &page.runs)
        .map(|run| {
            (
                run.id,
                AgentRun {
                    id: run.id,
                    status: run.status.clone(),
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    let tool_events = pages
        .iter()
        .flat_map(|page| &page.tool_calls)
        .map(|call| {
            (
                (call.run_id, call.sequence),
                ToolEvent::restored(
                    call.run_id,
                    call.call_id.clone(),
                    call.name.clone(),
                    call.arguments.clone(),
                    call.result.clone(),
                ),
            )
        })
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .collect();
    let messages = pages
        .into_iter()
        .flat_map(|page| page.messages)
        .map(|message| {
            ChatMessage::restored_with_error(
                message.role,
                message.run_id,
                message.text,
                message.error,
            )
        })
        .collect();
    Ok(LoadedSession {
        snapshot: SessionSnapshot {
            id: stored_id,
            run: runs.into_values().next_back(),
            messages,
            tool_events,
            compaction: None,
        },
        created_at,
        title,
    })
}
