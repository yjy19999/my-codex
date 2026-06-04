use crate::common::ResponseEvent;
use crate::common::ResponseStream;
use crate::error::ApiError;
use crate::rate_limits::parse_all_rate_limits;
use crate::telemetry::SseTelemetry;
use codex_client::ByteStream;
use codex_client::StreamResponse;
use codex_protocol::models::ContentItem;
use codex_protocol::models::ResponseItem;
use codex_protocol::protocol::TokenUsage;
use eventsource_stream::Eventsource;
use futures::StreamExt;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio::time::timeout;
use tracing::debug;
use tracing::trace;

const OPENAI_MODEL_HEADER: &str = "openai-model";
const REQUEST_ID_HEADER: &str = "x-request-id";

pub fn spawn_chat_completions_stream(
    stream_response: StreamResponse,
    idle_timeout: Duration,
    telemetry: Option<Arc<dyn SseTelemetry>>,
) -> ResponseStream {
    let rate_limit_snapshots = parse_all_rate_limits(&stream_response.headers);
    let server_model = stream_response
        .headers
        .get(OPENAI_MODEL_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);
    let upstream_request_id = stream_response
        .headers
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(ToString::to_string);
    let (tx_event, rx_event) = mpsc::channel::<Result<ResponseEvent, ApiError>>(1600);

    tokio::spawn(async move {
        if let Some(model) = server_model {
            let _ = tx_event.send(Ok(ResponseEvent::ServerModel(model))).await;
        }
        for snapshot in rate_limit_snapshots {
            let _ = tx_event.send(Ok(ResponseEvent::RateLimits(snapshot))).await;
        }
        process_chat_completion_sse(stream_response.bytes, tx_event, idle_timeout, telemetry).await;
    });

    ResponseStream { rx_event, upstream_request_id }
}

#[derive(Debug, Default)]
struct ChatStreamState {
    response_id: Option<String>,
    assistant_started: bool,
    assistant_text: String,
    tool_calls: BTreeMap<usize, ToolCallState>,
    usage: Option<TokenUsage>,
}

#[derive(Debug, Default)]
struct ToolCallState {
    id: String,
    name: String,
    arguments: String,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionChunk {
    #[serde(default)]
    id: String,
    #[serde(default)]
    choices: Vec<ChatCompletionChoice>,
    #[serde(default)]
    usage: Option<ChatCompletionUsage>,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionChoice {
    #[serde(default)]
    delta: ChatCompletionDelta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct ChatCompletionDelta {
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<ChatCompletionToolCallDelta>,
}

#[derive(Debug, Default, Deserialize)]
struct ChatCompletionToolCallDelta {
    index: usize,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<ChatCompletionFunctionDelta>,
}

#[derive(Debug, Default, Deserialize)]
struct ChatCompletionFunctionDelta {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionUsage {
    #[serde(default)]
    prompt_tokens: i64,
    #[serde(default)]
    completion_tokens: i64,
    #[serde(default)]
    total_tokens: i64,
    #[serde(default)]
    prompt_tokens_details: Option<ChatCompletionPromptTokenDetails>,
    #[serde(default)]
    completion_tokens_details: Option<ChatCompletionCompletionTokenDetails>,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionPromptTokenDetails {
    #[serde(default)]
    cached_tokens: i64,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionCompletionTokenDetails {
    #[serde(default)]
    reasoning_tokens: i64,
}

impl From<ChatCompletionUsage> for TokenUsage {
    fn from(value: ChatCompletionUsage) -> Self {
        TokenUsage {
            input_tokens: value.prompt_tokens,
            cached_input_tokens: value
                .prompt_tokens_details
                .map(|details| details.cached_tokens)
                .unwrap_or(0),
            output_tokens: value.completion_tokens,
            reasoning_output_tokens: value
                .completion_tokens_details
                .map(|details| details.reasoning_tokens)
                .unwrap_or(0),
            total_tokens: value.total_tokens,
        }
    }
}

pub async fn process_chat_completion_sse(
    stream: ByteStream,
    tx_event: mpsc::Sender<Result<ResponseEvent, ApiError>>,
    idle_timeout: Duration,
    telemetry: Option<Arc<dyn SseTelemetry>>,
) {
    let mut stream = stream.eventsource();
    let mut state = ChatStreamState::default();

    loop {
        let start = Instant::now();
        let response = timeout(idle_timeout, stream.next()).await;
        if let Some(t) = telemetry.as_ref() {
            t.on_sse_poll(&response, start.elapsed());
        }

        let sse = match response {
            Ok(Some(Ok(sse))) => sse,
            Ok(Some(Err(err))) => {
                debug!("chat completions SSE error: {err:#}");
                let _ = tx_event.send(Err(ApiError::Stream(err.to_string()))).await;
                return;
            }
            Ok(None) => {
                let _ = tx_event
                    .send(Err(ApiError::Stream(
                        "stream closed before chat completion finished".to_string(),
                    )))
                    .await;
                return;
            }
            Err(_) => {
                let _ = tx_event
                    .send(Err(ApiError::Stream(
                        "idle timeout waiting for SSE".to_string(),
                    )))
                    .await;
                return;
            }
        };

        trace!("chat SSE event: {}", &sse.data);
        if sse.data == "[DONE]" {
            if complete_chat_stream(&mut state, &tx_event).await {
                return;
            }
            let _ = tx_event
                .send(Err(ApiError::Stream(
                    "chat completion ended before a response id was received".to_string(),
                )))
                .await;
            return;
        }

        let chunk: ChatCompletionChunk = match serde_json::from_str(&sse.data) {
            Ok(chunk) => chunk,
            Err(err) => {
                debug!(
                    "failed to parse chat completion SSE event: {err}, data: {}",
                    sse.data
                );
                continue;
            }
        };

        if !chunk.id.is_empty() && state.response_id.is_none() {
            state.response_id = Some(chunk.id.clone());
            if tx_event.send(Ok(ResponseEvent::Created)).await.is_err() {
                return;
            }
        }
        if let Some(usage) = chunk.usage {
            state.usage = Some(usage.into());
        }

        for choice in chunk.choices {
            let delta = choice.delta;
            if delta.role.as_deref() == Some("assistant") && !state.assistant_started {
                if tx_event
                    .send(Ok(ResponseEvent::OutputItemAdded(ResponseItem::Message {
                        id: None,
                        role: "assistant".to_string(),
                        content: vec![ContentItem::OutputText {
                            text: String::new(),
                        }],
                        phase: None,
                    })))
                    .await
                    .is_err()
                {
                    return;
                }
                state.assistant_started = true;
            }

            if let Some(content) = delta.content
                && !content.is_empty()
            {
                if !state.assistant_started {
                    if tx_event
                        .send(Ok(ResponseEvent::OutputItemAdded(ResponseItem::Message {
                            id: None,
                            role: "assistant".to_string(),
                            content: vec![ContentItem::OutputText {
                                text: String::new(),
                            }],
                            phase: None,
                        })))
                        .await
                        .is_err()
                    {
                        return;
                    }
                    state.assistant_started = true;
                }
                state.assistant_text.push_str(content.as_str());
                if tx_event
                    .send(Ok(ResponseEvent::OutputTextDelta(content)))
                    .await
                    .is_err()
                {
                    return;
                }
            }

            for tool_call in delta.tool_calls {
                let entry = state.tool_calls.entry(tool_call.index).or_default();
                if let Some(id) = tool_call.id
                    && entry.id.is_empty()
                {
                    entry.id = id;
                }
                if let Some(function) = tool_call.function {
                    if let Some(name) = function.name
                        && entry.name.is_empty()
                    {
                        entry.name = name;
                    }
                    if let Some(arguments) = function.arguments {
                        entry.arguments.push_str(arguments.as_str());
                    }
                }
            }

            if choice.finish_reason.is_some()
                && flush_chat_stream_items(&mut state, &tx_event).await
            {
                return;
            }
        }
    }
}

async fn flush_chat_stream_items(
    state: &mut ChatStreamState,
    tx_event: &mpsc::Sender<Result<ResponseEvent, ApiError>>,
) -> bool {
    if state.assistant_started {
        let message = ResponseItem::Message {
            id: None,
            role: "assistant".to_string(),
            content: vec![ContentItem::OutputText {
                text: std::mem::take(&mut state.assistant_text),
            }],
            phase: None,
        };
        if tx_event
            .send(Ok(ResponseEvent::OutputItemDone(message)))
            .await
            .is_err()
        {
            return true;
        }
        state.assistant_started = false;
    }

    if !state.tool_calls.is_empty() {
        let tool_calls = std::mem::take(&mut state.tool_calls);
        for (_, tool_call) in tool_calls {
            let item = ResponseItem::FunctionCall {
                id: None,
                name: tool_call.name,
                namespace: None,
                arguments: tool_call.arguments,
                call_id: tool_call.id,
            };
            if tx_event
                .send(Ok(ResponseEvent::OutputItemDone(item)))
                .await
                .is_err()
            {
                return true;
            }
        }
    }

    false
}

async fn complete_chat_stream(
    state: &mut ChatStreamState,
    tx_event: &mpsc::Sender<Result<ResponseEvent, ApiError>>,
) -> bool {
    if flush_chat_stream_items(state, tx_event).await {
        return true;
    }

    let Some(response_id) = state.response_id.clone() else {
        return false;
    };

    tx_event
        .send(Ok(ResponseEvent::Completed {
            response_id,
            token_usage: state.usage.take(),
            end_turn: Some(true),
        }))
        .await
        .is_err()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn complete_chat_stream_emits_message_and_completed() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut state = ChatStreamState {
            response_id: Some("chatcmpl-1".to_string()),
            assistant_started: true,
            assistant_text: "hello".to_string(),
            tool_calls: BTreeMap::new(),
            usage: Some(TokenUsage {
                input_tokens: 1,
                cached_input_tokens: 0,
                output_tokens: 2,
                reasoning_output_tokens: 0,
                total_tokens: 3,
            }),
        };

        assert!(!complete_chat_stream(&mut state, &tx).await);

        let first = rx.recv().await.unwrap().unwrap();
        let second = rx.recv().await.unwrap().unwrap();

        assert!(matches!(
            first,
            ResponseEvent::OutputItemDone(ResponseItem::Message { .. })
        ));
        match second {
            ResponseEvent::Completed {
                response_id,
                token_usage,
                end_turn,
            } => {
                assert_eq!(response_id, "chatcmpl-1".to_string());
                assert_eq!(
                    token_usage,
                    Some(TokenUsage {
                        input_tokens: 1,
                        cached_input_tokens: 0,
                        output_tokens: 2,
                        reasoning_output_tokens: 0,
                        total_tokens: 3,
                    })
                );
                assert_eq!(end_turn, Some(true));
            }
            other => panic!("expected completed event, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn complete_chat_stream_emits_tool_calls() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut tool_calls = BTreeMap::new();
        tool_calls.insert(
            0,
            ToolCallState {
                id: "call_1".to_string(),
                name: "shell".to_string(),
                arguments: "{\"command\":[\"pwd\"]}".to_string(),
            },
        );
        let mut state = ChatStreamState {
            response_id: Some("chatcmpl-2".to_string()),
            assistant_started: false,
            assistant_text: String::new(),
            tool_calls,
            usage: None,
        };

        assert!(!complete_chat_stream(&mut state, &tx).await);

        let first = rx.recv().await.unwrap().unwrap();
        let second = rx.recv().await.unwrap().unwrap();

        match first {
            ResponseEvent::OutputItemDone(ResponseItem::FunctionCall {
                id,
                name,
                namespace,
                arguments,
                call_id,
            }) => {
                assert_eq!(id, None);
                assert_eq!(name, "shell".to_string());
                assert_eq!(namespace, None);
                assert_eq!(arguments, "{\"command\":[\"pwd\"]}".to_string());
                assert_eq!(call_id, "call_1".to_string());
            }
            other => panic!("expected function call event, got {other:?}"),
        }
        match second {
            ResponseEvent::Completed {
                response_id,
                token_usage,
                end_turn,
            } => {
                assert_eq!(response_id, "chatcmpl-2".to_string());
                assert_eq!(token_usage, None);
                assert_eq!(end_turn, Some(true));
            }
            other => panic!("expected completed event, got {other:?}"),
        }
    }

    #[test]
    fn chat_completion_chunk_allows_empty_usage_object() {
        let chunk: ChatCompletionChunk = serde_json::from_value(json!({
            "id": "chatcmpl-1",
            "choices": [{
                "delta": {
                    "role": "assistant",
                    "content": "OK"
                }
            }],
            "usage": {}
        }))
        .expect("chunk with empty usage should deserialize");

        assert_eq!(chunk.id, "chatcmpl-1".to_string());
        assert_eq!(chunk.choices.len(), 1);
        assert_eq!(
            chunk.usage.map(TokenUsage::from),
            Some(TokenUsage::default())
        );
    }

    #[tokio::test]
    async fn flush_then_complete_preserves_late_usage_chunk() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut state = ChatStreamState {
            response_id: Some("chatcmpl-3".to_string()),
            assistant_started: true,
            assistant_text: "ok".to_string(),
            tool_calls: BTreeMap::new(),
            usage: None,
        };

        assert!(!flush_chat_stream_items(&mut state, &tx).await);
        state.usage = Some(TokenUsage {
            input_tokens: 10,
            cached_input_tokens: 0,
            output_tokens: 2,
            reasoning_output_tokens: 0,
            total_tokens: 12,
        });
        assert!(!complete_chat_stream(&mut state, &tx).await);

        let first = rx.recv().await.unwrap().unwrap();
        let second = rx.recv().await.unwrap().unwrap();

        assert!(matches!(
            first,
            ResponseEvent::OutputItemDone(ResponseItem::Message { .. })
        ));
        match second {
            ResponseEvent::Completed {
                response_id,
                token_usage,
                end_turn,
            } => {
                assert_eq!(response_id, "chatcmpl-3".to_string());
                assert_eq!(
                    token_usage,
                    Some(TokenUsage {
                        input_tokens: 10,
                        cached_input_tokens: 0,
                        output_tokens: 2,
                        reasoning_output_tokens: 0,
                        total_tokens: 12,
                    })
                );
                assert_eq!(end_turn, Some(true));
            }
            other => panic!("expected completed event, got {other:?}"),
        }
    }
}
