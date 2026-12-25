//! Multi-step agent loop: provider completion -> tool calls scheduled by execution mode ->
//! tool results appended as `role: tool` messages -> repeat until the model answers with text.
use crate::provider::{Provider, ToolCall};
use crate::registry::{Batch, Registry, ToolDefinition, schedule};
use serde_json::{Value, json};
use std::sync::Mutex;

/// Executes one tool call. Implementations must be `Sync` because shared calls run concurrently.
pub trait ToolExecutor: Send + Sync {
    fn execute(&self, name: &str, arguments: &Value) -> Result<String, String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostLimits {
    /// Maximum provider rounds per user turn (each round may contain tool calls).
    pub max_rounds: usize,
    /// Maximum tool calls accepted in one assistant message.
    pub max_tool_calls_per_round: usize,
}

impl Default for HostLimits {
    fn default() -> Self {
        Self { max_rounds: 4, max_tool_calls_per_round: 8 }
    }
}

#[derive(Debug, PartialEq)]
pub enum CallOutcome {
    Ok(String),
    Error(String),
}

/// Runs one tool call through the executor and formats the result for the model.
pub fn execute_call(executor: &dyn ToolExecutor, call: &ToolCall) -> CallOutcome {
    match executor.execute(&call.name, &call.arguments) {
        Ok(text) => CallOutcome::Ok(text),
        Err(error) => CallOutcome::Error(error),
    }
}

fn content_of(outcome: &CallOutcome) -> String {
    match outcome {
        CallOutcome::Ok(text) => text.clone(),
        CallOutcome::Error(error) => format!("Error: {error}"),
    }
}

/// Executes the scheduled batches of one assistant message and returns results in call order.
///
/// Shared batches run on scoped threads concurrently; exclusive and sequential calls run alone in
/// order. A panic inside a tool is reported as that call's error instead of aborting the turn.
pub fn execute_batches(executor: &dyn ToolExecutor, batches: &[Batch]) -> Vec<(ToolCall, CallOutcome)> {
    let mut results: Vec<(ToolCall, CallOutcome)> = Vec::new();
    for batch in batches {
        match batch {
            Batch::Shared(calls) => {
                let outcomes: Vec<Mutex<Option<CallOutcome>>> = calls.iter().map(|_| Mutex::new(None)).collect();
                std::thread::scope(|scope| {
                    for (call, slot) in calls.iter().zip(&outcomes) {
                        scope.spawn(move || {
                            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| execute_call(executor, call)))
                                .unwrap_or_else(|_| CallOutcome::Error(format!("Tool {} panicked", call.name)));
                            *slot.lock().unwrap() = Some(outcome);
                        });
                    }
                });
                for (call, slot) in calls.iter().zip(outcomes) {
                    let outcome = slot.into_inner().unwrap().unwrap_or_else(|| CallOutcome::Error("Tool produced no result".into()));
                    results.push((call.clone(), outcome));
                }
            }
            Batch::Exclusive(call) => results.push((call.clone(), execute_call(executor, call))),
            Batch::AfterMessage(calls) => {
                for call in calls {
                    results.push((call.clone(), execute_call(executor, call)));
                }
            }
        }
    }
    results
}

/// Runs one user turn against the provider until it returns a text answer.
///
/// `messages` is mutated in place: the assistant messages and tool results are appended, so the
/// caller keeps a complete transcript. Tool results for unknown tools are returned to the model as
/// errors (the model can recover) rather than aborting the turn.
pub fn run_turn(
    provider: &dyn Provider,
    model: &str,
    messages: &mut Vec<Value>,
    tools: &[ToolDefinition],
    registry: &Registry,
    executor: &dyn ToolExecutor,
    limits: &HostLimits,
) -> Result<String, String> {
    let descriptors: Vec<Value> = tools.iter().map(ToolDefinition::to_openai).collect();
    for _round in 0..limits.max_rounds {
        let response = provider.complete(model, messages, &descriptors)?;
        messages.push(response.assistant_message.clone());
        if response.tool_calls.is_empty() {
            return response.content.ok_or_else(|| "Provider returned no text".into());
        }
        if response.tool_calls.len() > limits.max_tool_calls_per_round {
            return Err("Too many tool calls".into());
        }
        let calls: Vec<_> = response.tool_calls.iter().filter(|call| registry.get(&call.name).is_some()).cloned().collect();
        let batches = schedule(&calls, registry);
        let executed = execute_batches(executor, &batches);
        // Results are appended in the assistant message's call order even though execution follows
        // the scheduled batches (shared concurrently, sequential deferred to the end).
        for call in &response.tool_calls {
            let content = if registry.get(&call.name).is_none() {
                format!("Error: unknown tool {}", call.name)
            } else {
                executed
                    .iter()
                    .find(|(done, _)| done.id == call.id)
                    .map(|(_, outcome)| content_of(outcome))
                    .unwrap_or_else(|| "Error: tool produced no result".into())
            };
            messages.push(json!({ "role": "tool", "tool_call_id": call.id, "content": content }));
        }
    }
    Err("Tool iteration limit reached".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::ScriptedProvider;
    use crate::registry::{Capabilities, Capability, ExecutionMode};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar};
    use std::time::Duration;

    struct RecordingExecutor {
        events: Mutex<Vec<String>>,
        active: AtomicUsize,
        max_active: AtomicUsize,
        barrier: Option<Arc<(Mutex<(usize, bool)>, Condvar)>>,
        fail: Option<&'static str>,
    }

    impl RecordingExecutor {
        fn new() -> Self {
            Self { events: Mutex::new(Vec::new()), active: AtomicUsize::new(0), max_active: AtomicUsize::new(0), barrier: None, fail: None }
        }
    }

    impl ToolExecutor for RecordingExecutor {
        fn execute(&self, name: &str, arguments: &Value) -> Result<String, String> {
            let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(now, Ordering::SeqCst);
            if let Some(barrier) = &self.barrier {
                let (lock, cv) = &**barrier;
                let mut state = lock.lock().unwrap();
                state.0 += 1;
                cv.notify_all();
                let (guard, timeout) = cv.wait_timeout_while(state, Duration::from_secs(2), |s| s.0 < 2).unwrap();
                if timeout.timed_out() {
                    drop(guard);
                    self.active.fetch_sub(1, Ordering::SeqCst);
                    return Err("shared calls did not overlap".into());
                }
            }
            self.events.lock().unwrap().push(format!("start:{name}"));
            std::thread::sleep(Duration::from_millis(5));
            self.events.lock().unwrap().push(format!("end:{name}"));
            self.active.fetch_sub(1, Ordering::SeqCst);
            if self.fail == Some(name) {
                return Err(format!("{name} failed"));
            }
            Ok(format!("{name}:{}", arguments.to_string()))
        }
    }

    fn all_capabilities() -> Capabilities {
        Capabilities::filesystem()
            .with(Capability::Kernel)
            .with(Capability::Graphics)
            .with(Capability::Images)
            .with(Capability::GeoSpec)
            .with(Capability::SkillResolver)
            .with(Capability::Revisions)
            .with(Capability::Parameters)
            .with(Capability::Workbench)
            .with(Capability::Machine)
            .with(Capability::Shell)
            .with(Capability::Web)
    }

    #[test]
    fn multi_step_tool_loop_appends_transcript_and_returns_text() {
        let registry = Registry::tau();
        let tools = registry.servable(Capabilities::filesystem());
        let provider = ScriptedProvider::new(vec![
            Ok(ScriptedProvider::tools(&[("c1", "read_file", json!({"path": "main.rs"}))])),
            Ok(ScriptedProvider::tools(&[("c2", "list_directory", json!({"path": ""}))])),
            Ok(ScriptedProvider::text("Done: the model is a 100 mm box.")),
        ]);
        let executor = RecordingExecutor::new();
        let mut messages = vec![json!({"role": "user", "content": "inspect the project"})];
        let answer = run_turn(&provider, "fake", &mut messages, &tools, &registry, &executor, &HostLimits::default()).unwrap();
        assert_eq!(answer, "Done: the model is a 100 mm box.");
        assert_eq!(messages.len(), 6);
        assert_eq!(messages[1]["tool_calls"][0]["id"], "c1");
        assert_eq!(messages[2]["role"], "tool");
        assert_eq!(messages[2]["tool_call_id"], "c1");
        assert!(messages[2]["content"].as_str().unwrap().starts_with("read_file:"));
        assert_eq!(messages[4]["tool_call_id"], "c2");
        assert_eq!(messages[5]["role"], "assistant");
        assert_eq!(*provider.seen_tools.lock().unwrap(), vec![tools.len(), tools.len(), tools.len()]);
    }

    #[test]
    fn shared_calls_run_concurrently_and_sequential_ones_after_the_message() {
        let registry = Registry::tau();
        let tools = registry.servable(all_capabilities());
        let barrier = Arc::new((Mutex::new((0usize, false)), Condvar::new()));
        let executor = RecordingExecutor { barrier: Some(barrier), ..RecordingExecutor::new() };
        let provider = ScriptedProvider::new(vec![
            Ok(ScriptedProvider::tools(&[
                ("a", "read_file", json!({"path": "a"})),
                ("b", "grep", json!({"pattern": "x"})),
                ("c", "edit_file", json!({"path": "a", "old_text": "1", "new_text": "2"})),
                ("d", "export_model", json!({"path": "out.step"})),
            ])),
            Ok(ScriptedProvider::text("ok")),
        ]);
        let mut messages = vec![json!({"role": "user", "content": "go"})];
        run_turn(&provider, "fake", &mut messages, &tools, &registry, &executor, &HostLimits::default()).unwrap();
        let events = executor.events.lock().unwrap().clone();
        let pos = |event: &str| events.iter().position(|e| e == event).unwrap();
        // Both shared tools started before either finished.
        assert!(pos("start:read_file") < pos("end:grep") && pos("start:grep") < pos("end:read_file"));
        assert_eq!(executor.max_active.load(Ordering::SeqCst), 2);
        // Exclusive and sequential calls ran after the shared batch, one at a time.
        assert!(pos("end:read_file") < pos("start:edit_file"));
        assert!(pos("end:edit_file") < pos("start:export_model"));
        assert_eq!(registry.mode("edit_file"), Some(ExecutionMode::Exclusive));
        // Tool results keep call order.
        let ids: Vec<_> = messages.iter().filter(|m| m["role"] == "tool").map(|m| m["tool_call_id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn tool_errors_and_unknown_tools_are_reported_to_the_model() {
        let registry = Registry::tau();
        let tools = registry.servable(Capabilities::filesystem());
        let provider = ScriptedProvider::new(vec![
            Ok(ScriptedProvider::tools(&[("x", "mystery_tool", json!({})), ("y", "create_file", json!({"path": "a", "content": "b"}))])),
            Ok(ScriptedProvider::text("recovered")),
        ]);
        let executor = RecordingExecutor { fail: Some("create_file"), ..RecordingExecutor::new() };
        let mut messages = vec![json!({"role": "user", "content": "go"})];
        let answer = run_turn(&provider, "fake", &mut messages, &tools, &registry, &executor, &HostLimits::default()).unwrap();
        assert_eq!(answer, "recovered");
        let tool_messages: Vec<_> = messages.iter().filter(|m| m["role"] == "tool").collect();
        assert_eq!(tool_messages[0]["content"], "Error: unknown tool mystery_tool");
        assert_eq!(tool_messages[1]["content"], "Error: create_file failed");
    }

    #[test]
    fn iteration_limit_and_call_limit_are_enforced() {
        let registry = Registry::tau();
        let tools = registry.servable(Capabilities::filesystem());
        let looping = ScriptedProvider::new(vec![
            Ok(ScriptedProvider::tools(&[("a", "read_file", json!({"path": "x"}))])),
            Ok(ScriptedProvider::tools(&[("b", "read_file", json!({"path": "x"}))])),
        ]);
        let executor = RecordingExecutor::new();
        let mut messages = vec![json!({"role": "user", "content": "go"})];
        let limits = HostLimits { max_rounds: 2, max_tool_calls_per_round: 8 };
        assert_eq!(run_turn(&looping, "fake", &mut messages, &tools, &registry, &executor, &limits).unwrap_err(), "Tool iteration limit reached");

        let many = ScriptedProvider::new(vec![Ok(ScriptedProvider::tools(&[
            ("a", "read_file", json!({})),
            ("b", "read_file", json!({})),
            ("c", "read_file", json!({})),
        ]))]);
        let mut messages = vec![json!({"role": "user", "content": "go"})];
        let limits = HostLimits { max_rounds: 4, max_tool_calls_per_round: 2 };
        assert_eq!(run_turn(&many, "fake", &mut messages, &tools, &registry, &executor, &limits).unwrap_err(), "Too many tool calls");
    }

    #[test]
    fn provider_errors_abort_the_turn() {
        let registry = Registry::tau();
        let tools = registry.servable(Capabilities::filesystem());
        let provider = ScriptedProvider::new(vec![Err("Provider HTTP 401".into())]);
        let executor = RecordingExecutor::new();
        let mut messages = vec![json!({"role": "user", "content": "go"})];
        assert_eq!(run_turn(&provider, "fake", &mut messages, &tools, &registry, &executor, &HostLimits::default()).unwrap_err(), "Provider HTTP 401");
    }
}
