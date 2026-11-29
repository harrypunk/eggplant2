//! OpenAI-compatible streaming provider for `eggplant-agent`.

mod thinking;
pub use thinking::{
    NoThinkingPolicy, ReasoningEffort, ReasoningEffortPolicy, ThinkingRequestPolicy,
};

use std::{collections::BTreeSet, fmt, sync::Arc, time::Duration};

use eggplant_agent::{
    AgentError, AgentEvent, AgentProvider, AgentRequest, ProviderMessageRole, ThinkingOption,
    TokenUsage, ToolCall, ToolDescriptor,
};
use futures_util::StreamExt as _;
use serde::Deserialize;
use serde_json::Value;

const MAX_MODELS: usize = 256;
const MAX_MODEL_ID_BYTES: usize = 256;
const USER_AGENT: &str = concat!("eggplant-editor/", env!("CARGO_PKG_VERSION"));

/// API key that is redacted from configuration and provider debug output.
#[derive(Clone, PartialEq, Eq)]
pub struct OpenAiApiKey(String);

impl OpenAiApiKey {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
}

impl fmt::Debug for OpenAiApiKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[redacted]")
    }
}

#[derive(Debug, Clone)]
pub struct OpenAiConfig {
    pub base_url: String,
    pub model: Option<String>,
    /// Optional capacity of the active model, used for context-occupancy reporting.
    pub context_window: Option<u64>,
    pub api_key_env: String,
    pub api_key: Option<OpenAiApiKey>,
    pub thinking: Arc<dyn ThinkingRequestPolicy>,
    pub tools: Vec<ToolDescriptor>,
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.openai.com/v1".to_string(),
            model: Some("gpt-4o-mini".to_string()),
            context_window: None,
            api_key_env: "OPENAI_API_KEY".to_string(),
            api_key: None,
            thinking: Arc::new(ReasoningEffortPolicy::standard()),
            tools: Vec::new(),
        }
    }
}

impl OpenAiConfig {
    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(OpenAiApiKey::new(api_key));
        self
    }

    pub fn with_tools(mut self, tools: Vec<ToolDescriptor>) -> Self {
        self.tools = tools;
        self
    }
}

#[derive(Debug)]
pub struct OpenAiProvider {
    client: reqwest::Client,
    config: OpenAiConfig,
}

impl OpenAiProvider {
    pub fn new(config: OpenAiConfig) -> Result<Self, AgentError> {
        if config.base_url.trim().is_empty()
            || !(config.base_url.starts_with("https://") || config.base_url.starts_with("http://"))
        {
            return Err(AgentError::configuration(
                "OpenAI base URL must use http or https",
            ));
        }
        if config
            .model
            .as_deref()
            .is_some_and(|model| model.trim().is_empty())
        {
            return Err(AgentError::configuration("OpenAI model must not be empty"));
        }
        if config.api_key.is_none() && config.api_key_env.trim().is_empty() {
            return Err(AgentError::configuration(
                "OpenAI API key environment variable must not be empty without a stored key",
            ));
        }
        if config
            .api_key
            .as_ref()
            .is_some_and(|key| key.0.trim().is_empty())
        {
            return Err(AgentError::configuration(
                "OpenAI API key must not be empty",
            ));
        }
        let client = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|_| AgentError::configuration("failed to initialize OpenAI client"))?;
        Ok(Self { client, config })
    }

    fn api_key(&self) -> Result<String, AgentError> {
        if let Some(key) = &self.config.api_key {
            return Ok(key.0.clone());
        }
        std::env::var(&self.config.api_key_env).map_err(|_| {
            AgentError::configuration(format!("{} is not set", self.config.api_key_env))
        })
    }

    /// Fetch the available model IDs from the OpenAI-compatible catalog endpoint.
    pub async fn list_models(&self) -> Result<Vec<String>, AgentError> {
        let response = self
            .client
            .get(self.models_endpoint())
            .bearer_auth(self.api_key()?)
            .send()
            .await
            .map_err(|_| {
                AgentError::transport("OpenAI model catalog request failed: transport error")
            })?;
        let status = response.status();
        if !status.is_success() {
            return Err(http_error("model catalog request", &response));
        }
        let catalog = response.json::<OpenAiModelCatalog>().await.map_err(|_| {
            AgentError::invalid_response("OpenAI model catalog response was invalid")
        })?;
        let models = catalog
            .data
            .into_iter()
            .filter_map(|model| {
                let id = model.id.trim().to_string();
                (!id.is_empty() && id.len() <= MAX_MODEL_ID_BYTES).then_some(id)
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .take(MAX_MODELS)
            .collect::<Vec<_>>();
        if models.is_empty() {
            return Err(AgentError::invalid_response(
                "OpenAI model catalog contained no usable models",
            ));
        }
        Ok(models)
    }

    fn endpoint(&self) -> String {
        format!(
            "{}/chat/completions",
            self.config.base_url.trim_end_matches('/')
        )
    }

    fn models_endpoint(&self) -> String {
        format!("{}/models", self.config.base_url.trim_end_matches('/'))
    }
}

fn http_error(operation: &str, response: &reqwest::Response) -> AgentError {
    let status = response.status();
    let headers = response.headers();
    AgentError::http(
        status.as_u16(),
        format!("OpenAI {operation} failed with status {status}"),
    )
    .with_retry_hint(retry_hint(headers))
    .with_retry_after(retry_after(headers))
}

fn retry_hint(headers: &reqwest::header::HeaderMap) -> Option<bool> {
    header(headers, "x-should-retry").and_then(|value| match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    })
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    header(headers, "retry-after-ms")
        .and_then(|value| value.parse::<u64>().ok())
        .map(Duration::from_millis)
        .or_else(|| {
            header(headers, "retry-after")
                .and_then(|value| value.parse::<u64>().ok())
                .map(Duration::from_secs)
        })
}

fn header<'a>(headers: &'a reqwest::header::HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

#[derive(Debug, Deserialize)]
struct OpenAiModelCatalog {
    data: Vec<OpenAiModel>,
}

#[derive(Debug, Deserialize)]
struct OpenAiModel {
    id: String,
}

impl AgentProvider for OpenAiProvider {
    fn context_window(&self) -> Option<u64> {
        self.config.context_window
    }

    fn thinking_options(&self) -> &[ThinkingOption] {
        self.config.thinking.options()
    }

    fn stream<'a>(
        &'a self,
        request: AgentRequest,
        mut on_event: Box<dyn FnMut(AgentEvent) + Send + 'a>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), AgentError>> + Send + 'a>>
    {
        Box::pin(async move {
            if request.cancellation.is_cancelled() {
                return Ok(());
            }
            let model = self.config.model.as_deref().ok_or_else(|| {
                AgentError::configuration("OpenAI model must be selected before streaming")
            })?;
            let api_key = self.api_key()?;
            let response = self
                .client
                .post(self.endpoint())
                .bearer_auth(api_key)
                .json(&request_body(
                    model,
                    &request,
                    self.config.thinking.as_ref(),
                    &self.config.tools,
                ))
                .send()
                .await
                .map_err(|_| AgentError::transport("OpenAI request failed: transport error"))?;
            let status = response.status();
            if !status.is_success() {
                return Err(http_error("request", &response));
            }

            let mut decoder = SseDecoder::default();
            let mut stream = response.bytes_stream();
            while let Some(chunk) = stream.next().await {
                if request.cancellation.is_cancelled() {
                    return Ok(());
                }
                let chunk = chunk.map_err(|_| {
                    AgentError::transport("OpenAI response stream failed: transport error")
                })?;
                decoder.push(&chunk, &mut on_event);
            }
            Ok(())
        })
    }
}

fn request_body(
    model: &str,
    request: &AgentRequest,
    thinking: &dyn ThinkingRequestPolicy,
    tools: &[ToolDescriptor],
) -> Value {
    let mut body = serde_json::json!({
        "model": model,
        "messages": request_messages(request),
        "tools": OpenAiToolDeclarations { tools }.render(),
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    if let Some(id) = request.thinking_id.as_ref() {
        thinking.apply(id, &mut body);
    }
    body
}

fn request_messages(request: &AgentRequest) -> Value {
    let mut messages = Vec::with_capacity(request.history.len() + 2);
    if !request.instructions.trim().is_empty() {
        messages.push(serde_json::json!({
            "role": "system",
            "content": request.instructions,
        }));
    }
    messages.extend(request.history.iter().map(|message| {
        let mut value = serde_json::json!({
            "role": match message.role {
                ProviderMessageRole::System => "system",
                ProviderMessageRole::User => "user",
                ProviderMessageRole::Assistant => "assistant",
                ProviderMessageRole::Tool => "tool",
            },
            "content": message.content,
        });
        if !message.tool_calls.is_empty() {
            value["tool_calls"] = message
                .tool_calls
                .iter()
                .map(|call| {
                    serde_json::json!({
                        "id": call.id,
                        "type": "function",
                        "function": {"name": call.name, "arguments": call.arguments},
                    })
                    .clone()
                })
                .collect();
        }
        if let Some(call_id) = &message.tool_call_id {
            value["tool_call_id"] = Value::String(call_id.clone());
        }
        value
    }));
    if !request.prompt.is_empty() {
        messages.push(serde_json::json!({"role": "user", "content": request.prompt}));
    }
    Value::Array(messages)
}

struct OpenAiToolDeclarations<'a> {
    tools: &'a [ToolDescriptor],
}

impl OpenAiToolDeclarations<'_> {
    fn render(&self) -> Value {
        self.tools
            .iter()
            .map(|tool| {
                serde_json::json!({
                    "type": "function",
                    "function": {
                        "name": tool.id.as_str(),
                        "description": tool.description,
                        "parameters": tool.parameters,
                    }
                })
            })
            .collect()
    }
}

#[derive(Default)]
struct SseDecoder {
    buffer: Vec<u8>,
    pending: std::collections::BTreeMap<usize, ToolCall>,
}

impl SseDecoder {
    fn push(&mut self, chunk: &[u8], on_event: &mut dyn FnMut(AgentEvent)) {
        self.buffer.extend_from_slice(chunk);
        while let Some(newline) = self.buffer.iter().position(|byte| *byte == b'\n') {
            let mut line = self.buffer.drain(..=newline).collect::<Vec<_>>();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            let Some(data) = line.strip_prefix(b"data:") else {
                continue;
            };
            let data = trim_ascii_start(data);
            for event in decode_events(self, data) {
                on_event(event);
            }
        }
    }
}

fn trim_ascii_start(mut value: &[u8]) -> &[u8] {
    while value.first().is_some_and(u8::is_ascii_whitespace) {
        value = &value[1..];
    }
    value
}

fn decode_events(decoder: &mut SseDecoder, data: &[u8]) -> Vec<AgentEvent> {
    if data == b"[DONE]" {
        return vec![AgentEvent::Complete];
    }
    let Ok(value) = serde_json::from_slice::<Value>(data) else {
        return Vec::new();
    };
    if let Some(message) = value["error"]["message"].as_str() {
        return vec![AgentEvent::Failed(bounded(message))];
    }
    if let Some(usage) = decode_usage(&value) {
        return vec![AgentEvent::Usage(usage)];
    }
    let choice = &value["choices"][0];
    if choice["finish_reason"].as_str() == Some("length") {
        std::mem::take(&mut decoder.pending);
        return vec![AgentEvent::Failed(
            "OpenAI response stopped for length".to_string(),
        )];
    }
    if let Some(calls) = choice["delta"]["tool_calls"].as_array() {
        for (position, call) in calls.iter().enumerate() {
            let index = call["index"].as_u64().unwrap_or(position as u64) as usize;
            let pending = decoder.pending.entry(index).or_default();
            if let Some(id) = call["id"].as_str() {
                pending.id = id.to_string();
            }
            if let Some(name) = call["function"]["name"].as_str() {
                pending.name = name.to_string();
            }
            if let Some(arguments) = call["function"]["arguments"].as_str() {
                pending.arguments.push_str(arguments);
            }
        }
    }
    let finished = choice["finish_reason"].as_str();
    if finished == Some("tool_calls") || (finished == Some("stop") && !decoder.pending.is_empty()) {
        return vec![AgentEvent::ToolCalls(
            std::mem::take(&mut decoder.pending).into_values().collect(),
        )];
    }

    let delta = &choice["delta"];
    let thinking = ["reasoning_content", "reasoning", "reasoning_text"]
        .into_iter()
        .find_map(|field| delta[field].as_str())
        .filter(|content| !content.is_empty());
    thinking
        .map(|content| AgentEvent::ThinkingDelta(content.to_string()))
        .into_iter()
        .chain(
            delta["content"]
                .as_str()
                .filter(|content| !content.is_empty())
                .map(|content| AgentEvent::TextDelta(content.to_string())),
        )
        .collect()
}

fn decode_usage(value: &Value) -> Option<TokenUsage> {
    let value = &value["usage"];
    if !value.is_object() {
        return None;
    }
    let input = value["prompt_tokens"].as_u64();
    let output = value["completion_tokens"].as_u64();
    let total = value["total_tokens"].as_u64();
    if input.is_none() && output.is_none() && total.is_none() {
        return None;
    }
    let input = input.unwrap_or(0);
    let output = output.unwrap_or(0);
    Some(TokenUsage {
        input,
        output,
        total: total.unwrap_or_else(|| input.saturating_add(output)),
    })
}

fn bounded(message: &str) -> String {
    message.chars().take(256).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use eggplant_agent::{
        CancellationToken, DEFAULT_AGENT_INSTRUCTIONS, ProviderMessage, ThinkingId,
    };

    use super::*;

    #[test]
    fn decodes_fragmented_utf8_deltas_and_completion() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hello 界🙂\"}}]}\n\n",
            "data: [DONE]\n\n"
        );
        let mut decoder = SseDecoder::default();
        let mut events = Vec::new();
        for byte in body.as_bytes() {
            decoder.push(&[*byte], &mut |event| events.push(event));
        }
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], AgentEvent::TextDelta("Hello 界🙂".to_string()));
        assert_eq!(events[1], AgentEvent::Complete);
    }

    #[test]
    fn decodes_usage_only_chunks() {
        let body = concat!(
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":40,\"completion_tokens\":2}}\n\n",
            "data: [DONE]\n\n"
        );
        let mut decoder = SseDecoder::default();
        let mut events = Vec::new();

        decoder.push(body.as_bytes(), &mut |event| events.push(event));

        assert_eq!(
            events,
            vec![
                AgentEvent::Usage(TokenUsage {
                    input: 40,
                    output: 2,
                    total: 42,
                }),
                AgentEvent::Complete,
            ]
        );
    }

    #[test]
    fn merges_function_call_deltas_and_serializes_tool_history() {
        let mut decoder = SseDecoder::default();
        let first = br#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","function":{"name":"read","arguments":"{\"path\":\""}}]}}]}
"#;
        let second = br#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"main.rs\"}"}}]},"finish_reason":"tool_calls"}]}
"#;
        let mut events = Vec::new();
        decoder.push(first, &mut |event| events.push(event));
        decoder.push(second, &mut |event| events.push(event));
        let Some(AgentEvent::ToolCalls(calls)) = events.pop() else {
            panic!("tool call should be emitted");
        };
        assert_eq!(calls[0].id, "call-1");
        assert_eq!(calls[0].name, "read");
        assert_eq!(calls[0].arguments, "{\"path\":\"main.rs\"}");

        let request = AgentRequest::follow_up(
            vec![
                ProviderMessage::user("read it".to_string()),
                ProviderMessage::assistant(String::new(), calls),
                ProviderMessage::tool("call-1".to_string(), "1:hello".to_string()),
            ],
            CancellationToken::default(),
        );
        let messages = request_messages(&request).to_string();
        assert!(messages.contains("\"role\":\"tool\""));
        assert!(messages.contains("\"tool_call_id\":\"call-1\""));
    }

    #[test]
    fn new_prompt_follows_prior_history() {
        let request =
            AgentRequest::new("second question".to_string(), CancellationToken::default())
                .with_prior_history(vec![
                    ProviderMessage::user("first question".to_string()),
                    ProviderMessage::assistant("first answer".to_string(), Vec::new()),
                ]);

        assert_eq!(
            request_messages(&request),
            serde_json::json!([
                {"role": "system", "content": DEFAULT_AGENT_INSTRUCTIONS},
                {"role": "user", "content": "first question"},
                {"role": "assistant", "content": "first answer"},
                {"role": "user", "content": "second question"},
            ])
        );
    }

    #[test]
    fn coding_agent_instructions_are_one_system_message_for_initial_and_follow_up_requests() {
        let requests = [
            AgentRequest::new("create a module".to_string(), CancellationToken::default()),
            AgentRequest::follow_up(
                vec![
                    ProviderMessage::user("create a module".to_string()),
                    ProviderMessage::tool("call-1".to_string(), "created".to_string()),
                ],
                CancellationToken::default(),
            ),
        ];

        for request in requests {
            let messages = request_messages(&request);
            let messages = messages.as_array().unwrap();
            assert_eq!(
                messages.first(),
                Some(&serde_json::json!({
                    "role": "system",
                    "content": DEFAULT_AGENT_INSTRUCTIONS,
                }))
            );
            assert_eq!(
                messages
                    .iter()
                    .filter(|message| message["role"] == "system")
                    .count(),
                1
            );
        }
    }

    #[test]
    fn length_stop_discards_pending_function_calls() {
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call-1\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"path\\\":\\\"main.rs\\\"}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let mut decoder = SseDecoder::default();
        let mut events = Vec::new();
        body.as_bytes()
            .chunks(3)
            .for_each(|chunk| decoder.push(chunk, &mut |event| events.push(event)));

        assert_eq!(
            events,
            vec![
                AgentEvent::Failed("OpenAI response stopped for length".to_string()),
                AgentEvent::Complete,
            ]
        );
        assert!(decoder.pending.is_empty());
    }

    #[test]
    fn length_stop_and_server_errors_do_not_execute_or_emit_content() {
        let length = br#"{"choices":[{"delta":{"content":"partial"},"finish_reason":"length"}]}"#;
        let mut decoder = SseDecoder::default();
        assert_eq!(
            decode_events(&mut decoder, length),
            vec![AgentEvent::Failed(
                "OpenAI response stopped for length".to_string()
            )]
        );

        let error = br#"{"error":{"message":"invalid request"}}"#;
        assert_eq!(
            decode_events(&mut decoder, error),
            vec![AgentEvent::Failed("invalid request".to_string())]
        );
    }

    #[test]
    fn selected_thinking_option_adds_reasoning_effort_without_changing_default_requests() {
        let base = AgentRequest::new("question".to_string(), Default::default());
        let policy = ReasoningEffortPolicy::standard();
        let default_body = request_body("model", &base, &policy, &[]);
        assert!(default_body.get("reasoning_effort").is_none());

        let high = base.with_thinking_id(ThinkingId::new("high"));
        let body = request_body("model", &high, &policy, &[]);
        assert_eq!(body["reasoning_effort"], "high");

        let off = AgentRequest::new("question".to_string(), Default::default())
            .with_thinking_id(ThinkingId::new("off"));
        let body = request_body("model", &off, &policy, &[]);
        assert!(body.get("reasoning_effort").is_none());

        assert!(
            !policy
                .options()
                .iter()
                .any(|option| option.id.as_str() == "xhigh")
        );
        let extended = AgentRequest::new("question".to_string(), Default::default())
            .with_thinking_id(ThinkingId::new("xhigh"));
        let body = request_body("model", &extended, &policy, &[]);
        assert!(body.get("reasoning_effort").is_none());
    }

    #[test]
    fn policy_maps_provider_specific_ids_without_core_variants() {
        let policy = ReasoningEffortPolicy::new(vec![ReasoningEffort {
            option: ThinkingOption::new(
                "medium2026",
                "Medium 2026",
                "Provider-specific reasoning mode",
            ),
            wire_value: Some("reason-v1".to_string()),
        }]);
        let request = AgentRequest::new("question".to_string(), Default::default())
            .with_thinking_id(ThinkingId::new("medium2026"));

        let body = request_body("model", &request, &policy, &[]);

        assert_eq!(policy.options()[0].id, ThinkingId::new("medium2026"));
        assert_eq!(body["reasoning_effort"], "reason-v1");
    }

    #[test]
    fn request_uses_only_injected_tool_descriptors() {
        let request = AgentRequest::new("question".to_string(), Default::default());
        let policy = ReasoningEffortPolicy::standard();
        let tools = vec![ToolDescriptor::new(
            "custom",
            "Custom tool",
            serde_json::json!({"type": "object", "additionalProperties": false}),
        )];

        let body = request_body("model", &request, &policy, &tools);

        assert_eq!(body["tools"].as_array().unwrap().len(), 1);
        assert!(body.get("tool_choice").is_none());
        assert_eq!(body["tools"][0]["function"]["name"], "custom");
        assert_eq!(
            body["tools"][0]["function"]["parameters"]["additionalProperties"],
            false
        );
    }

    #[test]
    fn decodes_one_reasoning_field_before_answer_content() {
        let data = br#"{"choices":[{"delta":{"reasoning_content":"plan","reasoning":"duplicate","content":"answer"}}]}"#;
        let mut decoder = SseDecoder::default();
        assert_eq!(
            decode_events(&mut decoder, data),
            vec![
                AgentEvent::ThinkingDelta("plan".to_string()),
                AgentEvent::TextDelta("answer".to_string()),
            ]
        );
    }

    #[test]
    fn ignores_comments_empty_deltas_and_non_data_lines() {
        let mut decoder = SseDecoder::default();
        let mut events = Vec::new();
        decoder.push(
            b": keepalive\n\ndata: {\"choices\":[{\"delta\":{}}]}\n\n",
            &mut |event| events.push(event),
        );
        assert!(events.is_empty());
    }

    static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn spawn_server(status: &str, body: String) -> (String, std::thread::JoinHandle<String>) {
        spawn_server_with_headers(status, body, "")
    }

    fn spawn_server_with_headers(
        status: &str,
        body: String,
        headers: &str,
    ) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{Read as _, Write as _};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let status = status.to_string();
        let headers = headers.to_string();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut bytes = [0; 16_384];
            let count = stream.read(&mut bytes).unwrap();
            let request = String::from_utf8_lossy(&bytes[..count]).into_owned();
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/event-stream\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            request
        });
        (format!("http://{address}/v1"), server)
    }

    #[tokio::test]
    async fn streams_from_a_real_openai_compatible_http_endpoint() {
        let _guard = ENV_LOCK.lock().await;
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"}}]}\n\n",
            "data: [DONE]\n\n"
        )
        .to_string();
        let (base_url, server) = spawn_server("200 OK", body);
        let key_env = "EGGPLANT_TEST_OPENAI_KEY";
        unsafe { std::env::set_var(key_env, "test-key") };
        let provider = OpenAiProvider::new(OpenAiConfig {
            base_url,
            model: Some("gpt-test".to_string()),
            api_key_env: key_env.to_string(),
            api_key: None,
            context_window: None,
            thinking: Arc::new(ReasoningEffortPolicy::standard()),
            tools: vec![ToolDescriptor::new(
                "write",
                "Write text",
                serde_json::json!({"type": "object"}),
            )],
        })
        .unwrap();
        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let output = events.clone();
        let result = provider
            .stream(
                AgentRequest::new("hello".to_string(), CancellationToken::default()),
                Box::new(move |event| output.lock().unwrap().push(event)),
            )
            .await;

        assert!(result.is_ok());
        assert_eq!(events.lock().unwrap().len(), 2);
        assert_eq!(
            events.lock().unwrap()[0],
            AgentEvent::TextDelta("Hello".to_string())
        );
        assert_eq!(events.lock().unwrap()[1], AgentEvent::Complete);
        let request = server.join().unwrap().to_lowercase();
        assert!(request.contains("post /v1/chat/completions"));
        assert!(request.contains("authorization: bearer test-key"));
        assert!(request.contains("user-agent: eggplant-editor/2.0.0"));
        assert!(request.contains("gpt-test"));
        assert!(request.contains("\"stream_options\":{\"include_usage\":true}"));
        assert!(request.contains("hello"));
        assert!(request.contains("\"role\":\"system\""));
        assert!(request.contains("instead of merely describing"));
        assert!(request.contains("write"));
        unsafe { std::env::remove_var(key_env) };
    }

    #[tokio::test]
    async fn stored_key_authenticates_model_catalog_and_redacts_config() {
        let _guard = ENV_LOCK.lock().await;
        let body =
            r#"{"data":[{"id":"gpt-b"},{"id":"gpt-a"},{"id":"gpt-a"},{"id":""}]}"#.to_string();
        let (base_url, server) = spawn_server("200 OK", body);
        let config = OpenAiConfig {
            base_url,
            model: None,
            api_key_env: "EGGPLANT_TEST_MISSING_OPENAI_KEY".to_string(),
            ..OpenAiConfig::default()
        }
        .with_api_key("stored-secret");
        assert!(!format!("{config:?}").contains("stored-secret"));
        let provider = OpenAiProvider::new(config).unwrap();

        let models = provider.list_models().await.unwrap();

        assert_eq!(models, ["gpt-a", "gpt-b"]);
        let request = server.join().unwrap().to_lowercase();
        assert!(request.contains("get /v1/models"));
        assert!(request.contains("authorization: bearer stored-secret"));
        assert!(request.contains("user-agent: eggplant-editor/2.0.0"));
        assert!(!request.contains("chat/completions"));
    }

    #[tokio::test]
    async fn model_catalog_http_failures_are_redacted() {
        let _guard = ENV_LOCK.lock().await;
        let (base_url, server) = spawn_server("401 Unauthorized", "{}".to_string());
        let provider = OpenAiProvider::new(
            OpenAiConfig {
                base_url,
                ..OpenAiConfig::default()
            }
            .with_api_key("stored-secret"),
        )
        .unwrap();

        let error = provider.list_models().await.unwrap_err();
        assert!(matches!(
            error.kind(),
            eggplant_agent::AgentErrorKind::Http { status: 401 }
        ));
        let message = error.to_string();
        assert!(message.contains("401"));
        assert!(!message.contains("stored-secret"));
        server.join().unwrap();
    }

    #[tokio::test]
    async fn http_errors_preserve_structured_retry_metadata() {
        let _guard = ENV_LOCK.lock().await;
        let (base_url, server) = spawn_server_with_headers(
            "503 Service Unavailable",
            "{}".to_string(),
            "X-Should-Retry: true\r\nRetry-After-Ms: 2500\r\n",
        );
        let provider = OpenAiProvider::new(
            OpenAiConfig {
                base_url,
                ..OpenAiConfig::default()
            }
            .with_api_key("stored-secret"),
        )
        .unwrap();

        let error = provider.list_models().await.unwrap_err();

        assert!(matches!(
            error.kind(),
            eggplant_agent::AgentErrorKind::Http { status: 503 }
        ));
        assert_eq!(error.retry_hint(), Some(true));
        assert_eq!(error.retry_after(), Some(Duration::from_millis(2500)));
        server.join().unwrap();
    }

    #[tokio::test]
    async fn http_failures_are_redacted() {
        let _guard = ENV_LOCK.lock().await;
        let (base_url, server) = spawn_server("401 Unauthorized", "{}".to_string());
        let key_env = "EGGPLANT_TEST_OPENAI_KEY";
        unsafe { std::env::set_var(key_env, "test-key") };
        let provider = OpenAiProvider::new(OpenAiConfig {
            base_url,
            model: Some("gpt-test".to_string()),
            api_key_env: key_env.to_string(),
            api_key: None,
            context_window: None,
            thinking: Arc::new(ReasoningEffortPolicy::standard()),
            tools: vec![ToolDescriptor::new(
                "write",
                "Write text",
                serde_json::json!({"type": "object"}),
            )],
        })
        .unwrap();
        let result = provider
            .stream(
                AgentRequest::new("hello".to_string(), CancellationToken::default()),
                Box::new(|_| {}),
            )
            .await;

        let message = result.unwrap_err().to_string();
        assert!(message.contains("401"));
        assert!(!message.contains("test-key"));
        server.join().unwrap();
        unsafe { std::env::remove_var(key_env) };
    }

    #[tokio::test]
    async fn catalog_clients_do_not_need_a_model_but_streaming_does() {
        let provider = OpenAiProvider::new(
            OpenAiConfig {
                model: None,
                ..OpenAiConfig::default()
            }
            .with_api_key("stored-secret"),
        )
        .unwrap();
        let error = provider
            .stream(
                AgentRequest::new("hello".to_string(), CancellationToken::default()),
                Box::new(|_| {}),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("model must be selected"));
    }

    #[test]
    fn config_validation_rejects_invalid_urls_and_models() {
        let config = OpenAiConfig {
            base_url: "file:///tmp/key".to_string(),
            ..OpenAiConfig::default()
        };
        assert!(OpenAiProvider::new(config).is_err());
        let config = OpenAiConfig {
            model: Some(" ".to_string()),
            ..OpenAiConfig::default()
        };
        assert!(OpenAiProvider::new(config).is_err());
    }

    #[test]
    fn cancellation_is_checked_without_contacts() {
        let cancellation = CancellationToken::default();
        cancellation.cancel();
        assert!(cancellation.is_cancelled());
    }
}
