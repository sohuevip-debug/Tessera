//! Tool registry derived from Tau `libs/agent-tools/src/registry/tool-registry.ts` and
//! `libs/chat/src/constants/tool.constants.ts`.
//!
//! A tool is offered to the model iff the host can serve every capability the tool needs. Each
//! tool also declares how its calls may run beside the other calls of the same response:
//!
//! - `shared`: observes no state another call can change (reads, searches, builds, captures);
//!   consecutive shared calls run concurrently.
//! - `exclusive`: changes project state; runs alone, in call order, and may start while the
//!   response is still arriving.
//! - `sequential`: puts something in front of the person or acts outside the project; runs alone
//!   in call order and only after the response message has ended.
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExecutionMode {
    Shared,
    Exclusive,
    Sequential,
}

impl ExecutionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ExecutionMode::Shared => "shared",
            ExecutionMode::Exclusive => "exclusive",
            ExecutionMode::Sequential => "sequential",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Capability {
    FileSystem,
    Kernel,
    Graphics,
    Images,
    GeoSpec,
    SkillResolver,
    Revisions,
    Parameters,
    Workbench,
    Machine,
    Shell,
    Web,
}

/// Set of capabilities the host can actually serve.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities(u32);

impl Capabilities {
    pub const NONE: Capabilities = Capabilities(0);

    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, capability: Capability) -> Self {
        self.0 |= 1 << (capability as u32);
        self
    }

    pub fn has(self, capability: Capability) -> bool {
        self.0 & (1 << (capability as u32)) != 0
    }

    pub fn filesystem() -> Self {
        Self::new().with(Capability::FileSystem)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolDefinition {
    pub name: &'static str,
    pub description: &'static str,
    pub execution_mode: ExecutionMode,
    pub needs: &'static [Capability],
    pub parameters: Value,
}

impl ToolDefinition {
    /// OpenAI-compatible function tool descriptor.
    pub fn to_openai(&self) -> Value {
        json!({
            "type": "function",
            "function": {
                "name": self.name,
                "description": self.description,
                "parameters": self.parameters,
            }
        })
    }
}

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn string(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn integer(description: &str) -> Value {
    json!({ "type": "integer", "description": description })
}

fn string_array(description: &str) -> Value {
    json!({ "type": "array", "items": { "type": "string" }, "description": description })
}

use Capability::{FileSystem as FS, Graphics, Images, Kernel, Machine, Parameters, Revisions, Web, Workbench};

/// Tau's 30 first-party tools with the execution mode and capability requirement from
/// `tool-registry.ts` / `machine-tool-registry.ts` / `web-tools.ts` / `shell-tool.ts`.
pub fn all_tools() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "web_search",
            description: "Search the web for reference material.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Web],
            parameters: schema(json!({ "query": string("Search query") }), &["query"]),
        },
        ToolDefinition {
            name: "web_browser",
            description: "Open a web page and read its contents.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Web],
            parameters: schema(json!({ "url": string("HTTPS URL") }), &["url"]),
        },
        ToolDefinition {
            name: "test_model",
            description: "Run the project's GeoSpec checks against the current model.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Capability::GeoSpec],
            parameters: schema(json!({ "files": string_array("GeoSpec files to run") }), &[]),
        },
        ToolDefinition {
            name: "use_skill",
            description: "Load a skill's instructions by name before doing its kind of work.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Capability::SkillResolver],
            parameters: schema(json!({ "name": string("Skill name") }), &["name"]),
        },
        ToolDefinition {
            name: "read_file",
            description: "Read a text file inside the project.",
            execution_mode: ExecutionMode::Shared,
            needs: &[FS],
            parameters: schema(
                json!({
                    "path": string("Project-relative path"),
                    "start_line": integer("First line (1-based, optional)"),
                    "end_line": integer("Last line (inclusive, optional)"),
                }),
                &["path"],
            ),
        },
        ToolDefinition {
            name: "edit_file",
            description: "Replace text in a project file; the old text must match exactly once.",
            execution_mode: ExecutionMode::Exclusive,
            needs: &[FS],
            parameters: schema(
                json!({
                    "path": string("Project-relative path"),
                    "old_text": string("Exact text to replace"),
                    "new_text": string("Replacement text"),
                }),
                &["path", "old_text", "new_text"],
            ),
        },
        ToolDefinition {
            name: "arrange_workbench",
            description: "Arrange the workbench panes for the next screenshot or review.",
            execution_mode: ExecutionMode::Exclusive,
            needs: &[Workbench],
            parameters: schema(
                json!({
                    "panes": string_array("Visible pane ids"),
                    "focus": string("Pane to focus"),
                }),
                &["panes"],
            ),
        },
        ToolDefinition {
            name: "list_directory",
            description: "List entries of a project directory.",
            execution_mode: ExecutionMode::Shared,
            needs: &[FS],
            parameters: schema(json!({ "path": string("Project-relative directory, empty for root") }), &[]),
        },
        ToolDefinition {
            name: "create_file",
            description: "Create a new text file inside the project.",
            execution_mode: ExecutionMode::Exclusive,
            needs: &[FS],
            parameters: schema(
                json!({ "path": string("Project-relative path"), "content": string("File contents") }),
                &["path", "content"],
            ),
        },
        ToolDefinition {
            name: "delete_file",
            description: "Delete a file inside the project.",
            execution_mode: ExecutionMode::Exclusive,
            needs: &[FS],
            parameters: schema(json!({ "path": string("Project-relative path") }), &["path"]),
        },
        ToolDefinition {
            name: "grep",
            description: "Search project files for a literal string.",
            execution_mode: ExecutionMode::Shared,
            needs: &[FS],
            parameters: schema(
                json!({
                    "pattern": string("Text or regular expression"),
                    "path": string("Project-relative directory, empty for root"),
                    "glob": string("Optional glob filter such as *.rs"),
                }),
                &["pattern"],
            ),
        },
        ToolDefinition {
            name: "glob_search",
            description: "Find project files matching a glob pattern.",
            execution_mode: ExecutionMode::Shared,
            needs: &[FS],
            parameters: schema(json!({ "pattern": string("Glob pattern such as **/*.json") }), &["pattern"]),
        },
        ToolDefinition {
            name: "evaluate_model",
            description: "Build the current model through the geometry kernel and report its metrics.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Kernel],
            parameters: schema(json!({}), &[]),
        },
        ToolDefinition {
            name: "export_model",
            description: "Export the current model to a file (STEP or STL).",
            execution_mode: ExecutionMode::Sequential,
            needs: &[Graphics],
            parameters: schema(
                json!({ "path": string("Project-relative output path"), "format": string("step or stl") }),
                &["path"],
            ),
        },
        ToolDefinition {
            name: "get_parameters",
            description: "Read the project's parameter table and bindings.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Parameters],
            parameters: schema(json!({}), &[]),
        },
        ToolDefinition {
            name: "apply_parameter_operation",
            description: "Apply parameter operations (set, delete) to the project.",
            execution_mode: ExecutionMode::Sequential,
            needs: &[Parameters],
            parameters: schema(
                json!({ "operations": string_array("Parameter operations as JSON strings") }),
                &["operations"],
            ),
        },
        ToolDefinition {
            name: "screenshot",
            description: "Capture an image of the current viewport.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Images],
            parameters: schema(json!({ "label": string("Optional label") }), &[]),
        },
        ToolDefinition {
            name: "send_files",
            description: "Present project files to the user.",
            execution_mode: ExecutionMode::Sequential,
            needs: &[FS],
            parameters: schema(json!({ "paths": string_array("Project-relative paths") }), &["paths"]),
        },
        ToolDefinition {
            name: "history",
            description: "Inspect or restore the project's edit history.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Revisions],
            parameters: schema(json!({ "action": string("status, undo or redo") }), &[]),
        },
        ToolDefinition {
            name: "update_todos",
            description: "Replace the task list shown to the user.",
            execution_mode: ExecutionMode::Exclusive,
            needs: &[FS],
            parameters: schema(
                json!({
                    "todos": {
                        "type": "array",
                        "description": "Tasks in order",
                        "items": {
                            "type": "object",
                            "properties": {
                                "content": { "type": "string" },
                                "status": { "type": "string", "enum": ["pending", "in_progress", "completed"] },
                            },
                            "required": ["content", "status"],
                            "additionalProperties": false,
                        },
                    }
                }),
                &["todos"],
            ),
        },
        ToolDefinition {
            name: "ask_questions",
            description: "Ask the user a small set of clarifying questions.",
            execution_mode: ExecutionMode::Sequential,
            needs: &[FS],
            parameters: schema(
                json!({
                    "questions": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "question": { "type": "string" },
                                "options": { "type": "array", "items": { "type": "string" } },
                            },
                            "required": ["question"],
                            "additionalProperties": false,
                        },
                    }
                }),
                &["questions"],
            ),
        },
        ToolDefinition {
            name: "install_packages",
            description: "Install project packages (not available in Tessera yet).",
            execution_mode: ExecutionMode::Sequential,
            needs: &[FS],
            parameters: schema(json!({ "packages": string_array("Package names") }), &["packages"]),
        },
        ToolDefinition {
            name: "list_machines",
            description: "List configured machines.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Machine],
            parameters: schema(json!({}), &[]),
        },
        ToolDefinition {
            name: "get_machine",
            description: "Read a machine's configuration.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Machine],
            parameters: schema(json!({ "machine": string("Machine id") }), &["machine"]),
        },
        ToolDefinition {
            name: "machine_action",
            description: "Run a machine action.",
            execution_mode: ExecutionMode::Exclusive,
            needs: &[Machine],
            parameters: schema(
                json!({ "machine": string("Machine id"), "action": string("Action name") }),
                &["machine", "action"],
            ),
        },
        ToolDefinition {
            name: "stop_machine",
            description: "Stop a machine.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Machine],
            parameters: schema(json!({ "machine": string("Machine id") }), &["machine"]),
        },
        ToolDefinition {
            name: "get_print_profiles",
            description: "List print profiles.",
            execution_mode: ExecutionMode::Shared,
            needs: &[Machine],
            parameters: schema(json!({}), &[]),
        },
        ToolDefinition {
            name: "request_job",
            description: "Queue a print job.",
            execution_mode: ExecutionMode::Sequential,
            needs: &[Machine],
            parameters: schema(json!({ "machine": string("Machine id") }), &["machine"]),
        },
        ToolDefinition {
            name: "check_job",
            description: "Check a print job's state.",
            execution_mode: ExecutionMode::Exclusive,
            needs: &[Machine],
            parameters: schema(json!({ "job": string("Job id") }), &["job"]),
        },
        ToolDefinition {
            name: "shell",
            description: "Run a single command inside the project directory.",
            execution_mode: ExecutionMode::Sequential,
            needs: &[Capability::Shell],
            parameters: schema(
                json!({
                    "program": string("Executable to run"),
                    "args": string_array("Arguments"),
                }),
                &["program"],
            ),
        },
    ]
}

#[derive(Clone, Debug)]
pub struct Registry {
    tools: Vec<ToolDefinition>,
}

impl Registry {
    pub fn tau() -> Self {
        Self { tools: all_tools() }
    }

    pub fn tools(&self) -> &[ToolDefinition] {
        &self.tools
    }

    pub fn get(&self, name: &str) -> Option<&ToolDefinition> {
        self.tools.iter().find(|tool| tool.name == name)
    }

    pub fn mode(&self, name: &str) -> Option<ExecutionMode> {
        self.get(name).map(|tool| tool.execution_mode)
    }

    /// Tools offered to the model for the given host capabilities (Tau's single rule: offered iff
    /// the dispatcher can serve it).
    pub fn servable(&self, capabilities: Capabilities) -> Vec<ToolDefinition> {
        self.tools
            .iter()
            .filter(|tool| tool.needs.iter().all(|cap| capabilities.has(*cap)))
            .cloned()
            .collect()
    }

    /// Adds or replaces a host-specific tool (for example Tessera's `get_native_sdk`).
    pub fn register(&mut self, tool: ToolDefinition) {
        if let Some(existing) = self.tools.iter_mut().find(|t| t.name == tool.name) {
            *existing = tool;
        } else {
            self.tools.push(tool);
        }
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self::tau()
    }
}

/// One scheduled step of a response's tool calls.
#[derive(Clone, Debug, PartialEq)]
pub enum Batch {
    /// Consecutive shared calls: nothing observes another's effect, so they may run concurrently.
    Shared(Vec<ToolCall>),
    /// A single exclusive call: runs alone in call order.
    Exclusive(ToolCall),
    /// Sequential calls deferred until the response message has ended, in call order.
    AfterMessage(Vec<ToolCall>),
}

use crate::provider::ToolCall;

/// Groups a response's tool calls by execution mode. Unknown tools are treated as `sequential`
/// (the safe default: alone, in order, after the message).
pub fn schedule(calls: &[ToolCall], registry: &Registry) -> Vec<Batch> {
    let mut batches = Vec::new();
    let mut deferred = Vec::new();
    let mut shared: Vec<ToolCall> = Vec::new();
    for call in calls {
        match registry.mode(&call.name).unwrap_or(ExecutionMode::Sequential) {
            ExecutionMode::Shared => shared.push(call.clone()),
            ExecutionMode::Exclusive => {
                if !shared.is_empty() {
                    batches.push(Batch::Shared(std::mem::take(&mut shared)));
                }
                batches.push(Batch::Exclusive(call.clone()));
            }
            ExecutionMode::Sequential => {
                if !shared.is_empty() {
                    batches.push(Batch::Shared(std::mem::take(&mut shared)));
                }
                deferred.push(call.clone());
            }
        }
    }
    if !shared.is_empty() {
        batches.push(Batch::Shared(shared));
    }
    if !deferred.is_empty() {
        batches.push(Batch::AfterMessage(deferred));
    }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str) -> ToolCall {
        ToolCall { id: format!("id-{name}"), name: name.into(), arguments: json!({}) }
    }

    #[test]
    fn tau_registry_lists_thirty_tools_with_modes() {
        let registry = Registry::tau();
        assert_eq!(registry.tools().len(), 30);
        assert_eq!(registry.mode("read_file"), Some(ExecutionMode::Shared));
        assert_eq!(registry.mode("edit_file"), Some(ExecutionMode::Exclusive));
        assert_eq!(registry.mode("export_model"), Some(ExecutionMode::Sequential));
        assert_eq!(registry.mode("shell"), Some(ExecutionMode::Sequential));
        for tool in registry.tools() {
            assert!(!tool.description.is_empty(), "{} needs a description", tool.name);
            assert_eq!(tool.parameters["type"], "object");
        }
    }

    #[test]
    fn servable_is_derived_from_capabilities() {
        let registry = Registry::tau();
        let fs = registry.servable(Capabilities::filesystem());
        let names: Vec<_> = fs.iter().map(|t| t.name).collect();
        assert!(names.contains(&"read_file"));
        assert!(names.contains(&"edit_file"));
        assert!(names.contains(&"update_todos"));
        assert!(!names.contains(&"evaluate_model"));
        assert!(!names.contains(&"web_search"));
        assert!(!names.contains(&"shell"));
        assert!(!names.contains(&"list_machines"));

        let full = Capabilities::filesystem()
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
            .with(Capability::Web);
        assert_eq!(registry.servable(full).len(), 30);
    }

    #[test]
    fn scheduling_groups_shared_exclusive_and_defers_sequential() {
        let registry = Registry::tau();
        let calls = vec![
            call("read_file"),
            call("grep"),
            call("edit_file"),
            call("glob_search"),
            call("export_model"),
            call("read_file"),
        ];
        let batches = schedule(&calls, &registry);
        assert_eq!(
            batches,
            vec![
                Batch::Shared(vec![call("read_file"), call("grep")]),
                Batch::Exclusive(call("edit_file")),
                Batch::Shared(vec![call("glob_search")]),
                Batch::Shared(vec![call("read_file")]),
                Batch::AfterMessage(vec![call("export_model")]),
            ]
        );
    }

    #[test]
    fn unknown_tools_schedule_as_sequential() {
        let registry = Registry::tau();
        let batches = schedule(&[call("mystery")], &registry);
        assert_eq!(batches, vec![Batch::AfterMessage(vec![call("mystery")])]);
    }

    #[test]
    fn openai_descriptor_carries_name_description_and_schema() {
        let tool = Registry::tau().get("read_file").unwrap().to_openai();
        assert_eq!(tool["type"], "function");
        assert_eq!(tool["function"]["name"], "read_file");
        assert_eq!(tool["function"]["parameters"]["required"][0], "path");
    }
}
