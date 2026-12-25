//! Provider abstraction for the agent host. The desktop implements [`Provider`] with its
//! OpenAI-compatible streaming client; tests use scripted providers.
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderResponse {
    /// The assistant message exactly as the provider returned it (pushed back into history so
    /// tool calls stay linked to their IDs).
    pub assistant_message: Value,
    pub content: Option<String>,
    pub tool_calls: Vec<ToolCall>,
}

pub trait Provider: Send + Sync {
    /// Runs one completion round. `tools` is the OpenAI-compatible tool descriptor list.
    fn complete(&self, model: &str, messages: &[Value], tools: &[Value]) -> Result<ProviderResponse, String>;
}

/// Extracts content and tool calls from an OpenAI-compatible assistant message.
///
/// `arguments` arrives as a JSON string; it is parsed into a JSON value and rejected when it is
/// not a JSON object.
pub fn parse_assistant_message(message: &Value) -> Result<ProviderResponse, String> {
    let content = message["content"].as_str().map(str::to_owned);
    let mut tool_calls = Vec::new();
    if let Some(calls) = message["tool_calls"].as_array() {
        for call in calls {
            let id = call["id"].as_str().ok_or("Missing tool call ID")?.to_owned();
            let function = &call["function"];
            let name = function["name"].as_str().ok_or("Missing tool call name")?.to_owned();
            let arguments = match &function["arguments"] {
                Value::String(raw) if raw.trim().is_empty() => json!({}),
                Value::String(raw) => {
                    let parsed: Value = serde_json::from_str(raw).map_err(|_| format!("Invalid arguments for {name}"))?;
                    if !parsed.is_object() {
                        return Err(format!("Arguments for {name} must be a JSON object"));
                    }
                    parsed
                }
                Value::Object(map) => Value::Object(map.clone()),
                _ => return Err(format!("Missing arguments for {name}")),
            };
            tool_calls.push(ToolCall { id, name, arguments });
        }
    }
    Ok(ProviderResponse { assistant_message: message.clone(), content, tool_calls })
}

/// Builds the request body for an OpenAI-compatible chat completion.
pub fn request_body(model: &str, messages: &[Value], tools: &[Value], stream: bool) -> Value {
    json!({ "model": model, "messages": messages, "tools": tools, "stream": stream })
}

/// A scripted provider for tests: yields pre-programmed responses in order.
#[cfg(test)]
pub(crate) struct ScriptedProvider {
    pub responses: std::sync::Mutex<std::collections::VecDeque<Result<ProviderResponse, String>>>,
    pub seen_tools: std::sync::Mutex<Vec<usize>>,
}

#[cfg(test)]
impl ScriptedProvider {
    pub fn new(responses: Vec<Result<ProviderResponse, String>>) -> Self {
        Self {
            responses: std::sync::Mutex::new(responses.into()),
            seen_tools: std::sync::Mutex::new(Vec::new()),
        }
    }

    pub fn text(text: &str) -> ProviderResponse {
        parse_assistant_message(&json!({ "role": "assistant", "content": text })).unwrap()
    }

    pub fn tools(calls: &[(&str, &str, Value)]) -> ProviderResponse {
        let calls: Vec<Value> = calls
            .iter()
            .map(|(id, name, args)| {
                json!({ "id": id, "type": "function", "function": { "name": name, "arguments": args.to_string() } })
            })
            .collect();
        parse_assistant_message(&json!({ "role": "assistant", "content": Value::Null, "tool_calls": calls })).unwrap()
    }
}

#[cfg(test)]
impl Provider for ScriptedProvider {
    fn complete(&self, _model: &str, _messages: &[Value], tools: &[Value]) -> Result<ProviderResponse, String> {
        self.seen_tools.lock().unwrap().push(tools.len());
        self.responses.lock().unwrap().pop_front().unwrap_or_else(|| Err("script exhausted".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_content_and_tool_calls() {
        let message = json!({
            "role": "assistant",
            "content": null,
            "tool_calls": [
                { "id": "a", "type": "function", "function": { "name": "read_file", "arguments": "{\"path\":\"main.rs\"}" } },
                { "id": "b", "type": "function", "function": { "name": "get_parameters", "arguments": "" } }
            ]
        });
        let parsed = parse_assistant_message(&message).unwrap();
        assert_eq!(parsed.content, None);
        assert_eq!(parsed.tool_calls.len(), 2);
        assert_eq!(parsed.tool_calls[0].arguments["path"], "main.rs");
        assert_eq!(parsed.tool_calls[1].arguments, json!({}));
        assert_eq!(parsed.assistant_message, message);
    }

    #[test]
    fn rejects_invalid_arguments() {
        let message = json!({
            "role": "assistant",
            "tool_calls": [{ "id": "a", "function": { "name": "read_file", "arguments": "not json" } }]
        });
        assert!(parse_assistant_message(&message).unwrap_err().contains("Invalid arguments"));
        let message = json!({
            "role": "assistant",
            "tool_calls": [{ "id": "a", "function": { "name": "read_file", "arguments": "[1]" } }]
        });
        assert!(parse_assistant_message(&message).unwrap_err().contains("JSON object"));
    }

    #[test]
    fn request_body_carries_model_messages_tools_and_stream_flag() {
        let body = request_body("m", &[json!({"role":"user","content":"hi"})], &[], true);
        assert_eq!(body["model"], "m");
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["role"], "user");
    }
}
