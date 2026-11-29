use std::{path::PathBuf, sync::Arc};

use color_eyre::eyre::{bail, eyre};
use eggplant_agent::{AgentProvider, RetryPolicy, RunStatus};
use eggplant_agent_editor::{AgentScenario, ToolRegistry};
use eggplant_agent_openai::{OpenAiConfig, OpenAiProvider};

const MAX_ANSWER_CHARS: usize = 4096;

#[tokio::main]
async fn main() -> color_eyre::Result<()> {
    let (workspace, prompt) = arguments()?;
    let provider = provider()?;
    let mut scenario = AgentScenario::new(workspace).map_err(|error| eyre!(error))?;
    scenario.set_retry_executor(tui::agent::retry_executor(RetryPolicy::default()));
    let report = scenario
        .run(prompt, provider)
        .await
        .map_err(|error| eyre!(error))?;

    let status = report.run.as_ref().map(|run| run.status.clone());
    println!(
        "Run: {}",
        status.as_ref().map_or("missing", RunStatus::label)
    );
    println!(
        "Events: {} · tools: {} · changes: {}",
        report.events.len(),
        report.tool_events.len(),
        report.changes.len()
    );
    for event in &report.tool_events {
        let status = event
            .result()
            .map_or("pending", |result| match result.status {
                eggplant_agent::ToolResultStatus::Success => "success",
                eggplant_agent::ToolResultStatus::Error => "error",
                eggplant_agent::ToolResultStatus::Rejected => "rejected",
                eggplant_agent::ToolResultStatus::Cancelled => "cancelled",
            });
        println!("Tool {}: {status}", event.name);
    }
    for change in &report.changes {
        println!(
            "Changed {} · revision {}",
            change.path.display(),
            change.revision
        );
    }
    for warning in &report.warnings {
        println!("Warning: {warning}");
    }
    if let Some(answer) = report
        .messages
        .iter()
        .rev()
        .find(|message| message.role == eggplant_agent::MessageRole::Assistant)
    {
        println!(
            "Assistant:\n{}",
            answer
                .text
                .chars()
                .take(MAX_ANSWER_CHARS)
                .collect::<String>()
        );
    }

    if status != Some(RunStatus::Complete) {
        bail!("agent run did not complete");
    }
    if report.tool_events.is_empty() {
        bail!("agent completed without invoking a tool");
    }
    if report.tool_events.iter().any(|event| {
        event
            .result()
            .is_some_and(|result| result.status != eggplant_agent::ToolResultStatus::Success)
    }) {
        bail!("a tool did not succeed");
    }
    if !report.warnings.is_empty() {
        bail!("scenario produced warnings");
    }
    Ok(())
}

fn arguments() -> color_eyre::Result<(PathBuf, String)> {
    let mut arguments = std::env::args_os().skip(1);
    let workspace = arguments.next().map(PathBuf::from).ok_or_else(|| {
        eyre!("usage: cargo run -p eggplant --bin agent-debug -- WORKSPACE PROMPT")
    })?;
    let prompt = arguments
        .map(|argument| {
            argument
                .into_string()
                .map_err(|_| eyre!("prompt must be valid UTF-8"))
        })
        .collect::<Result<Vec<_>, _>>()?
        .join(" ");
    if prompt.trim().is_empty() {
        bail!("a non-empty prompt is required");
    }
    Ok((workspace, prompt))
}

fn provider() -> color_eyre::Result<Arc<dyn AgentProvider>> {
    let key = std::env::var("EGGPLANT_AGENT_API_KEY")
        .map_err(|_| eyre!("EGGPLANT_AGENT_API_KEY is required"))?;
    let base_url = std::env::var("EGGPLANT_AGENT_BASE_URL")
        .unwrap_or_else(|_| "https://api.openai.com/v1".to_string());
    let model = std::env::var("EGGPLANT_AGENT_MODEL").unwrap_or_else(|_| "gpt-4o-mini".to_string());
    let tools = ToolRegistry::standard().descriptors();
    let config = OpenAiConfig {
        base_url,
        model: Some(model),
        tools,
        ..OpenAiConfig::default()
    }
    .with_api_key(key);
    let provider = OpenAiProvider::new(config).map_err(|error| eyre!(error.into_message()))?;
    Ok(Arc::new(provider))
}
