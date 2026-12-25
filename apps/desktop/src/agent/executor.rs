//! Headless desktop tool executor for the agent host. Tools run on the worker thread against the
//! project directory, the project JSON file and a private OCCT kernel; UI-visible state (todos,
//! questions, sent files) is shared with the Assistant panel through `Arc<Mutex<...>>`.
use serde_json::{Value, json};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tessera_agent::files::{FileSandbox, execute_file_tool};
use tessera_agent::geospec::{Metrics, compare, validate_and_repair};
use tessera_agent::registry::{Capabilities, Capability};
use tessera_agent::shell::{ShellPolicy, run_command};
use tessera_agent::skills::SkillStore;
use tessera_agent::workbench::{ParameterOp, Question, TodoItem, format_todos, parse_parameter_operations, parse_questions, parse_todos};
use tessera_agent::{ExecutionMode, ToolDefinition, ToolExecutor};
use tessera_cadrum::CadrumKernel;
use tessera_geometry::{ModelDefinition, ShapeSpec, TessellationQuality};
use tessera_project::{Project, parameters::Expr};
use tessera_runtime::GeometryKernel;

pub struct DesktopTools {
    sandbox: Result<FileSandbox, String>,
    project_file: PathBuf,
    fallback_source: Option<String>,
    skills: SkillStore,
    shell: Option<ShellPolicy>,
    todos: Arc<Mutex<Vec<TodoItem>>>,
    questions: Arc<Mutex<Vec<Question>>>,
    sent_files: Arc<Mutex<Vec<String>>>,
    capabilities: Capabilities,
}

pub fn native_sdk_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_native_sdk",
        description: "Read the actual Tessera native modeling SDK signatures and example",
        execution_mode: ExecutionMode::Shared,
        needs: &[],
        parameters: json!({ "type": "object", "properties": {}, "additionalProperties": false }),
    }
}

impl DesktopTools {
    pub fn new(
        project_path: &str,
        fallback_source: Option<String>,
        todos: Arc<Mutex<Vec<TodoItem>>>,
        questions: Arc<Mutex<Vec<Question>>>,
        sent_files: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        let raw = Path::new(project_path);
        let root = raw
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let sandbox = FileSandbox::new(&root);
        let file_name = raw.file_name().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("tessera-project.json"));
        let project_file = match &sandbox {
            Ok(sandbox) => sandbox.root().join(file_name),
            Err(_) => root.join(file_name),
        };
        let skills = sandbox.as_ref().ok().and_then(|sandbox| SkillStore::load(&sandbox.root().join("skills")).ok()).unwrap_or_else(SkillStore::empty);
        let shell = (std::env::var("TESSERA_AGENT_SHELL").as_deref() == Ok("1")).then(|| ShellPolicy {
            allowed_programs: std::env::var("TESSERA_AGENT_SHELL_ALLOW")
                .map(|list| list.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect())
                .unwrap_or_default(),
            ..ShellPolicy::default()
        });
        let mut capabilities = Capabilities::filesystem()
            .with(Capability::Kernel)
            .with(Capability::Graphics)
            .with(Capability::GeoSpec)
            .with(Capability::SkillResolver)
            .with(Capability::Parameters);
        if shell.is_some() {
            capabilities = capabilities.with(Capability::Shell);
        }
        Self { sandbox, project_file, fallback_source, skills, shell, todos, questions, sent_files, capabilities }
    }

    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn sandbox(&self) -> Result<&FileSandbox, String> {
        self.sandbox.as_ref().map_err(Clone::clone)
    }

    fn project(&self) -> Result<Project, String> {
        if self.project_file.is_file() {
            Project::load(&self.project_file)
        } else if let Some(source) = &self.fallback_source {
            Project::from_json(source)
        } else {
            Err("Project file not found; save the project first".into())
        }
    }

    fn evaluate_shape(&self, name: &str, shape: ShapeSpec) -> Result<(CadrumKernel, Metrics, usize), String> {
        let model = ModelDefinition { name: name.to_owned(), units: "mm".into(), shape, tessellation: TessellationQuality::default() };
        model.validate()?;
        let mut kernel = CadrumKernel::default();
        let mesh = kernel.evaluate(&model)?;
        let summary = kernel.geometry_summary().ok_or("Kernel returned no geometry summary")?;
        let metrics = Metrics {
            volume: summary.volume_mm3,
            area: summary.area_mm2,
            faces: summary.faces,
            edges: summary.edges,
            bbox_min: summary.bounding_box[0],
            bbox_max: summary.bounding_box[1],
        };
        Ok((kernel, metrics, mesh.indices.len() / 3))
    }

    fn evaluate_project(&self) -> Result<String, String> {
        let project = self.project()?;
        let model = project.resolved_model()?;
        let (_, metrics, triangles) = self.evaluate_shape(&model.name, model.shape)?;
        Ok(serde_json::to_string_pretty(&json!({
            "model": model.name,
            "volume_mm3": metrics.volume,
            "area_mm2": metrics.area,
            "faces": metrics.faces,
            "edges": metrics.edges,
            "bounding_box": [metrics.bbox_min, metrics.bbox_max],
            "triangles": triangles,
        }))
        .map_err(|e| e.to_string())?)
    }

    fn export_model(&self, arguments: &Value) -> Result<String, String> {
        let relative = arguments["path"].as_str().ok_or("Missing string argument: path")?;
        let format = arguments["format"].as_str().unwrap_or("step").to_ascii_lowercase();
        if format != "step" && format != "stl" {
            return Err("format must be step or stl".into());
        }
        let sandbox = self.sandbox()?;
        let path = sandbox.resolve(relative)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let project = self.project()?;
        let model = project.resolved_model()?;
        model.validate()?;
        let mut kernel = CadrumKernel::default();
        let mesh = kernel.evaluate(&model)?;
        let mut file = File::create(&path).map_err(|e| e.to_string())?;
        if format == "step" {
            kernel.export_step(&mut file)?;
        } else {
            mesh.write_stl_binary(&mut file)?;
        }
        Ok(format!("Exported {} to {relative}", format.to_uppercase()))
    }

    fn get_parameters(&self) -> Result<String, String> {
        let project = self.project()?;
        let values = tessera_project::parameters::evaluate(&project.parameters)?;
        Ok(serde_json::to_string_pretty(&json!({
            "parameters": values,
            "bindings": project.bindings,
        }))
        .map_err(|e| e.to_string())?)
    }

    fn apply_parameters(&self, arguments: &Value) -> Result<String, String> {
        let operations = parse_parameter_operations(arguments)?;
        if !self.project_file.is_file() {
            return Err("Save the project before changing parameters from the agent".into());
        }
        let mut project = Project::load(&self.project_file)?;
        let mut summary = Vec::new();
        for operation in operations {
            match operation {
                ParameterOp::Set { name, value } => {
                    project.parameters.insert(name.clone(), Expr::Value { value });
                    summary.push(format!("set {name} = {value}"));
                }
                ParameterOp::Delete { name } => {
                    if project.parameters.remove(&name).is_none() {
                        return Err(format!("Unknown parameter: {name}"));
                    }
                    summary.push(format!("deleted {name}"));
                }
            }
        }
        project.validate()?;
        project.save(&self.project_file)?;
        Ok(format!("Applied {} parameter operation(s): {}", summary.len(), summary.join(", ")))
    }

    fn test_model(&self, arguments: &Value) -> Result<String, String> {
        let sandbox = self.sandbox()?;
        let mut files: Vec<String> = arguments["files"]
            .as_array()
            .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        if files.is_empty() {
            if sandbox.resolve("geospec.json").is_ok_and(|p| p.is_file()) {
                files.push("geospec.json".into());
            } else {
                for pattern in ["geospec/*.json", "**/*.geospec.json"] {
                    if let Ok(found) = sandbox.glob_search(pattern) {
                        if found != "No files match" {
                            files.extend(found.lines().map(str::to_owned));
                        }
                    }
                }
            }
        }
        if files.is_empty() {
            return Err("No GeoSpec files found (expected geospec.json or pass files)".into());
        }
        let mut report = String::new();
        let mut failed = 0usize;
        let mut total = 0usize;
        for file in files {
            let text = sandbox.read_file(&file, None, None)?;
            let raw: Value = match serde_json::from_str(&text) {
                Ok(raw) => raw,
                Err(error) => {
                    failed += 1;
                    report.push_str(&format!("FAIL {file}: invalid JSON: {error}\n"));
                    continue;
                }
            };
            let (spec, repairs) = match validate_and_repair(&raw) {
                Ok(result) => result,
                Err(errors) => {
                    failed += 1;
                    report.push_str(&format!("FAIL {file}: {}\n", errors.join("; ")));
                    continue;
                }
            };
            for repair in repairs {
                report.push_str(&format!("repair {file}: {repair}\n"));
            }
            for case in &spec.cases {
                total += 1;
                match self.evaluate_shape(&case.name, case.shape.clone()) {
                    Ok((_, metrics, _)) => {
                        let failures = compare(case, &metrics);
                        if failures.is_empty() {
                            report.push_str(&format!("PASS {file} > {}\n", case.name));
                        } else {
                            failed += 1;
                            report.push_str(&format!("FAIL {file} > {}: {}\n", case.name, failures.join("; ")));
                        }
                    }
                    Err(error) => {
                        failed += 1;
                        report.push_str(&format!("FAIL {file} > {}: {error}\n", case.name));
                    }
                }
            }
        }
        report.push_str(&format!("GeoSpec: {} cases, {} failed", total, failed));
        Ok(report)
    }

    fn send_files(&self, arguments: &Value) -> Result<String, String> {
        let sandbox = self.sandbox()?;
        let paths = arguments["paths"].as_array().ok_or("paths must be an array")?;
        if paths.is_empty() || paths.len() > 32 {
            return Err("Provide 1..=32 paths".into());
        }
        let mut listed = Vec::new();
        for path in paths {
            let relative = path.as_str().ok_or("paths must be strings")?;
            let resolved = sandbox.resolve(relative)?;
            let metadata = std::fs::metadata(&resolved).map_err(|e| format!("Cannot stat {relative}: {e}"))?;
            if !metadata.is_file() {
                return Err(format!("Not a file: {relative}"));
            }
            listed.push(format!("{relative} ({} bytes)", metadata.len()));
        }
        if let Ok(mut sent) = self.sent_files.lock() {
            sent.clear();
            sent.extend(paths.iter().filter_map(|p| p.as_str().map(str::to_owned)));
        }
        Ok(format!("Files shown to the user: {}", listed.join(", ")))
    }
}

impl ToolExecutor for DesktopTools {
    fn execute(&self, name: &str, arguments: &Value) -> Result<String, String> {
        if name == "get_native_sdk" {
            return Ok(include_str!("../agent_sdk.txt").to_owned());
        }
        if matches!(
            name,
            "read_file" | "edit_file" | "create_file" | "delete_file" | "list_directory" | "grep" | "glob_search"
        ) {
            return execute_file_tool(self.sandbox()?, name, arguments).unwrap_or_else(|| Err(format!("Unknown tool: {name}")));
        }
        match name {
            "evaluate_model" => self.evaluate_project(),
            "export_model" => self.export_model(arguments),
            "get_parameters" => self.get_parameters(),
            "apply_parameter_operation" => self.apply_parameters(arguments),
            "test_model" => self.test_model(arguments),
            "use_skill" => {
                let name = arguments["name"].as_str().ok_or("Missing string argument: name")?;
                self.skills.resolve(name)
            }
            "update_todos" => {
                let todos = parse_todos(arguments)?;
                let formatted = format_todos(&todos);
                if let Ok(mut slot) = self.todos.lock() {
                    *slot = todos;
                }
                Ok(formatted)
            }
            "ask_questions" => {
                let questions = parse_questions(arguments)?;
                let mut text = String::new();
                for (index, question) in questions.iter().enumerate() {
                    text.push_str(&format!("{}. {}", index + 1, question.question));
                    if !question.options.is_empty() {
                        text.push_str(&format!(" ({})", question.options.join(" / ")));
                    }
                    text.push('\n');
                }
                if let Ok(mut slot) = self.questions.lock() {
                    *slot = questions;
                }
                Ok(format!("Questions shown to the user; wait for the next message.\n{text}"))
            }
            "send_files" => self.send_files(arguments),
            "shell" => {
                let policy = self.shell.as_ref().ok_or("shell tool is disabled (set TESSERA_AGENT_SHELL=1)")?;
                let program = arguments["program"].as_str().ok_or("Missing string argument: program")?;
                let args: Vec<String> = arguments["args"]
                    .as_array()
                    .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
                    .unwrap_or_default();
                let root = self.sandbox()?.root().to_path_buf();
                let output = run_command(&root, policy, program, &args)?;
                Ok(output.render())
            }
            "history" => Err("history is not available in the agent host".into()),
            "install_packages" => Err("install_packages is not supported by Tessera".into()),
            "arrange_workbench" => Err("arrange_workbench is not available in the agent host".into()),
            other => Err(format!("Unknown tool: {other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_project() -> (PathBuf, DesktopTools, Arc<Mutex<Vec<TodoItem>>>, Arc<Mutex<Vec<Question>>>) {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("tessera-desktop-tools-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("skills/box")).unwrap();
        std::fs::write(dir.join("skills/box/SKILL.md"), "---\nname: box\ndescription: Box helper\n---\nUse box_solid.\n").unwrap();
        let project_path = dir.join("project.json");
        Project::default().save(&project_path).unwrap();
        std::fs::write(
            dir.join("geospec.json"),
            serde_json::to_string(&json!({
                "version": 1,
                "name": "box checks",
                "cases": [{ "name": "box", "shape": { "kind": "box", "length": 100, "width": 60, "height": 12 }, "expect": { "volume": 72000, "faces": 6, "edges": 12 } }]
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(dir.join("notes.txt"), "hello agent").unwrap();
        let todos = Arc::new(Mutex::new(Vec::new()));
        let questions = Arc::new(Mutex::new(Vec::new()));
        let sent = Arc::new(Mutex::new(Vec::new()));
        let tools = DesktopTools::new(project_path.to_string_lossy().as_ref(), None, todos.clone(), questions.clone(), sent);
        (dir, tools, todos, questions)
    }

    #[test]
    fn capabilities_expose_project_tools_without_shell_by_default() {
        let (_dir, tools, _, _) = temp_project();
        let capabilities = tools.capabilities();
        let registry = tessera_agent::Registry::tau();
        let names: Vec<_> = registry.servable(capabilities).into_iter().map(|t| t.name).collect();
        assert!(names.contains(&"read_file"));
        assert!(names.contains(&"evaluate_model"));
        assert!(names.contains(&"export_model"));
        assert!(names.contains(&"test_model"));
        assert!(names.contains(&"use_skill"));
        assert!(names.contains(&"get_parameters"));
        assert!(names.contains(&"update_todos"));
        assert!(!names.contains(&"shell"));
        assert!(!names.contains(&"screenshot"));
        assert!(!names.contains(&"web_search"));
        assert!(!names.contains(&"list_machines"));
        assert!(!names.contains(&"history"));
    }

    #[test]
    fn file_parameter_and_evaluate_tools_work_on_the_project() {
        let (dir, tools, _, _) = temp_project();
        assert_eq!(tools.execute("read_file", &json!({"path": "notes.txt"})).unwrap(), "hello agent");
        let params = tools.execute("get_parameters", &json!({})).unwrap();
        assert!(params.contains("\"parameters\": {}"));
        tools.execute("apply_parameter_operation", &json!({"operations": [{"op": "set", "name": "w", "value": 25.0}]})).unwrap();
        let reloaded = Project::load(&dir.join("project.json")).unwrap();
        assert!(reloaded.parameters.contains_key("w"));
        let params = tools.execute("get_parameters", &json!({})).unwrap();
        assert!(params.contains("\"w\": 25.0"));
        let evaluation = tools.execute("evaluate_model", &json!({})).unwrap();
        assert!(evaluation.contains("\"volume_mm3\": 72000.0"), "{evaluation}");
        assert!(evaluation.contains("\"faces\": 6"));
        assert!(tools.execute("read_file", &json!({"path": "../escape"})).unwrap_err().contains("escapes"));
    }

    #[test]
    fn export_stl_and_step_are_written_inside_the_project() {
        let (dir, tools, _, _) = temp_project();
        let result = tools.execute("export_model", &json!({"path": "out/part.stl", "format": "stl"})).unwrap();
        assert!(result.contains("STL"));
        let bytes = std::fs::read(dir.join("out/part.stl")).unwrap();
        assert_eq!(&bytes[..7], b"Tessera");
        let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
        assert_eq!(bytes.len(), 84 + count * 50);
        assert!(count > 0);
        tools.execute("export_model", &json!({"path": "part.step"})).unwrap();
        let step = std::fs::read_to_string(dir.join("part.step")).unwrap();
        assert!(step.contains("ISO-10303-21"));
        assert!(tools.execute("export_model", &json!({"path": "x.obj", "format": "obj"})).is_err());
    }

    #[test]
    fn geospec_skill_todos_and_questions_tools_work() {
        let (_dir, tools, todos, questions) = temp_project();
        let report = tools.execute("test_model", &json!({})).unwrap();
        assert!(report.contains("PASS geospec.json > box"), "{report}");
        assert!(report.contains("1 cases, 0 failed"));
        let skill = tools.execute("use_skill", &json!({"name": "box"})).unwrap();
        assert!(skill.contains("Use box_solid."));
        assert!(tools.execute("use_skill", &json!({"name": "missing"})).unwrap_err().contains("Unknown skill"));
        let formatted = tools.execute("update_todos", &json!({"todos": [{"content": "a", "status": "pending"}]})).unwrap();
        assert_eq!(formatted, "[ ] a");
        assert_eq!(todos.lock().unwrap().len(), 1);
        let answer = tools.execute("ask_questions", &json!({"questions": [{"question": "Units?", "options": ["mm"]}]})).unwrap();
        assert!(answer.contains("Units? (mm)"));
        assert_eq!(questions.lock().unwrap().len(), 1);
        assert!(tools.execute("shell", &json!({"program": "cmd"})).is_err());
    }
}
