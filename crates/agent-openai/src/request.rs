use std::borrow::Cow;

use eggplant_agent::{
    AgentRequest, ProviderMessage, ProviderMessageRole, ToolCall, ToolDescriptor,
};
use serde::Serialize;
use serde_json::Value;

use crate::ThinkingRequestPolicy;

/// Build the typed OpenAI request from provider-neutral inputs and policy decisions.
pub(crate) fn request_body<'a>(
    model: &'a str,
    request: &'a AgentRequest,
    thinking: &'a dyn ThinkingRequestPolicy,
    tools: &'a [ToolDescriptor],
) -> Request<'a> {
    let tools = match request.allow_tools {
        true => tools,
        false => &[],
    };
    Request {
        model,
        messages: messages(request, tools),
        tools: tools.iter().map(ToolDeclaration::from).collect(),
        stream: true,
        stream_options: StreamOptions {
            include_usage: true,
        },
        reasoning_effort: request
            .thinking_id
            .as_ref()
            .and_then(|id| thinking.reasoning_effort(id)),
    }
}

#[cfg(test)]
pub(crate) fn request_messages(request: &AgentRequest) -> Value {
    serde_json::to_value(messages(request, &[])).expect("typed OpenAI messages must serialize")
}

#[derive(Serialize)]
pub(crate) struct Request<'a> {
    model: &'a str,
    messages: Vec<Message<'a>>,
    tools: Vec<ToolDeclaration<'a>>,
    stream: bool,
    stream_options: StreamOptions,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
}

#[derive(Serialize)]
struct StreamOptions {
    include_usage: bool,
}

#[derive(Serialize)]
struct Message<'a> {
    role: Role,
    content: Cow<'a, str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<FunctionCall<'a>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<&'a str>,
}

impl<'a> Message<'a> {
    fn new(role: Role, content: impl Into<Cow<'a, str>>) -> Self {
        Self {
            role,
            content: content.into(),
            tool_calls: None,
            tool_call_id: None,
        }
    }
}

impl<'a> From<&'a ProviderMessage> for Message<'a> {
    fn from(message: &'a ProviderMessage) -> Self {
        Self {
            role: message.role.into(),
            content: Cow::Borrowed(message.content.as_str()),
            tool_calls: (!message.tool_calls.is_empty())
                .then(|| message.tool_calls.iter().map(FunctionCall::from).collect()),
            tool_call_id: message.tool_call_id.as_deref(),
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    System,
    User,
    Assistant,
    Tool,
}

impl From<ProviderMessageRole> for Role {
    fn from(role: ProviderMessageRole) -> Self {
        match role {
            ProviderMessageRole::System => Self::System,
            ProviderMessageRole::User => Self::User,
            ProviderMessageRole::Assistant => Self::Assistant,
            ProviderMessageRole::Tool => Self::Tool,
        }
    }
}

#[derive(Serialize)]
struct FunctionCall<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    function: FunctionReference<'a>,
}

impl<'a> From<&'a ToolCall> for FunctionCall<'a> {
    fn from(call: &'a ToolCall) -> Self {
        Self {
            id: &call.id,
            kind: "function",
            function: FunctionReference {
                name: &call.name,
                arguments: &call.arguments,
            },
        }
    }
}

#[derive(Serialize)]
struct FunctionReference<'a> {
    name: &'a str,
    arguments: &'a str,
}

#[derive(Serialize)]
struct ToolDeclaration<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    function: ToolFunction<'a>,
}

impl<'a> From<&'a ToolDescriptor> for ToolDeclaration<'a> {
    fn from(tool: &'a ToolDescriptor) -> Self {
        Self {
            kind: "function",
            function: ToolFunction {
                name: tool.id.as_str(),
                description: &tool.description,
                parameters: &tool.parameters,
            },
        }
    }
}

#[derive(Serialize)]
struct ToolFunction<'a> {
    name: &'a str,
    description: &'a str,
    /// Tool schemas are intentionally arbitrary JSON supplied through the agent interface.
    parameters: &'a Value,
}

fn messages<'a>(request: &'a AgentRequest, tools: &'a [ToolDescriptor]) -> Vec<Message<'a>> {
    let instructions = system_instructions(request, tools)
        .map(|instructions| Message::new(Role::System, instructions));
    let prompt =
        (!request.prompt.is_empty()).then(|| Message::new(Role::User, request.prompt.as_str()));
    instructions
        .into_iter()
        .chain(request.history.iter().map(Message::from))
        .chain(prompt)
        .collect()
}

fn system_instructions(request: &AgentRequest, tools: &[ToolDescriptor]) -> Option<String> {
    let mut sections = Vec::new();
    if !request.instructions.trim().is_empty() {
        sections.push(request.instructions.clone());
    }
    let summaries = tools
        .iter()
        .filter_map(|tool| {
            tool.prompt_summary
                .as_ref()
                .map(|summary| format!("- {}: {summary}", tool.id.as_str()))
        })
        .collect::<Vec<_>>();
    if !summaries.is_empty() {
        sections.push(format!("Available tools:\n{}", summaries.join("\n")));
    }
    let guidelines = tools
        .iter()
        .flat_map(|tool| &tool.prompt_guidelines)
        .map(|guideline| guideline.trim())
        .filter(|guideline| !guideline.is_empty())
        .map(|guideline| format!("- {guideline}"))
        .collect::<Vec<_>>();
    if !guidelines.is_empty() {
        sections.push(format!("Tool guidelines:\n{}", guidelines.join("\n")));
    }
    (!sections.is_empty()).then(|| sections.join("\n\n"))
}
