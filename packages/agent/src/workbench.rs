//! Validation/formatting for workbench tools that need no geometry: `update_todos`,
//! `ask_questions` and `apply_parameter_operation` payloads.
use serde_json::Value;

pub const MAX_TODOS: usize = 50;
pub const MAX_TODO_CHARS: usize = 500;
pub const MAX_QUESTIONS: usize = 5;
pub const MAX_OPTIONS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
}

impl TodoStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            TodoStatus::Pending => "pending",
            TodoStatus::InProgress => "in_progress",
            TodoStatus::Completed => "completed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoItem {
    pub content: String,
    pub status: TodoStatus,
}

/// Parses and validates `update_todos` arguments: 0..=MAX_TODOS items, non-empty content, known
/// status and at most one item in progress.
pub fn parse_todos(arguments: &Value) -> Result<Vec<TodoItem>, String> {
    let list = arguments["todos"].as_array().ok_or("todos must be an array")?;
    if list.len() > MAX_TODOS {
        return Err(format!("At most {MAX_TODOS} todos are allowed"));
    }
    let mut todos = Vec::with_capacity(list.len());
    let mut in_progress = 0;
    for (index, item) in list.iter().enumerate() {
        let content = item["content"].as_str().map(str::trim).ok_or_else(|| format!("todos[{index}].content must be a string"))?;
        if content.is_empty() || content.chars().count() > MAX_TODO_CHARS {
            return Err(format!("todos[{index}].content must be 1..={MAX_TODO_CHARS} characters"));
        }
        let status = match item["status"].as_str() {
            Some("pending") => TodoStatus::Pending,
            Some("in_progress") => {
                in_progress += 1;
                TodoStatus::InProgress
            }
            Some("completed") => TodoStatus::Completed,
            _ => return Err(format!("todos[{index}].status must be pending, in_progress or completed")),
        };
        todos.push(TodoItem { content: content.to_owned(), status });
    }
    if in_progress > 1 {
        return Err("At most one todo may be in_progress".into());
    }
    Ok(todos)
}

pub fn format_todos(todos: &[TodoItem]) -> String {
    if todos.is_empty() {
        return "Todo list cleared".into();
    }
    todos
        .iter()
        .map(|todo| {
            let mark = match todo.status {
                TodoStatus::Pending => "[ ]",
                TodoStatus::InProgress => "[~]",
                TodoStatus::Completed => "[x]",
            };
            format!("{mark} {}", todo.content)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub question: String,
    pub options: Vec<String>,
}

/// Parses and validates `ask_questions` arguments.
pub fn parse_questions(arguments: &Value) -> Result<Vec<Question>, String> {
    let list = arguments["questions"].as_array().ok_or("questions must be an array")?;
    if list.is_empty() || list.len() > MAX_QUESTIONS {
        return Err(format!("Ask between 1 and {MAX_QUESTIONS} questions"));
    }
    let mut questions = Vec::with_capacity(list.len());
    for (index, item) in list.iter().enumerate() {
        let question = item["question"].as_str().map(str::trim).ok_or_else(|| format!("questions[{index}].question must be a string"))?;
        if question.is_empty() || question.chars().count() > MAX_TODO_CHARS {
            return Err(format!("questions[{index}].question must be 1..={MAX_TODO_CHARS} characters"));
        }
        let options = match &item["options"] {
            Value::Null => Vec::new(),
            Value::Array(values) => {
                if values.is_empty() || values.len() > MAX_OPTIONS {
                    return Err(format!("questions[{index}].options must have 1..={MAX_OPTIONS} entries"));
                }
                values
                    .iter()
                    .map(|v| {
                        let option = v.as_str().map(str::trim).ok_or_else(|| format!("questions[{index}].options must be strings"))?;
                        if option.is_empty() {
                            return Err(format!("questions[{index}].options must not be empty"));
                        }
                        Ok(option.to_owned())
                    })
                    .collect::<Result<Vec<_>, String>>()?
            }
            _ => return Err(format!("questions[{index}].options must be an array")),
        };
        questions.push(Question { question: question.to_owned(), options });
    }
    Ok(questions)
}

#[derive(Clone, Debug, PartialEq)]
pub enum ParameterOp {
    Set { name: String, value: f64 },
    Delete { name: String },
}

/// Parses `apply_parameter_operation` operations: `[{"op":"set","name":"w","value":25}]` or
/// `[{"op":"delete","name":"w"}]` (each entry may be a JSON string or an object).
pub fn parse_parameter_operations(arguments: &Value) -> Result<Vec<ParameterOp>, String> {
    let list = arguments["operations"].as_array().ok_or("operations must be an array")?;
    if list.is_empty() || list.len() > 32 {
        return Err("Provide 1..=32 parameter operations".into());
    }
    let mut operations = Vec::with_capacity(list.len());
    for (index, raw) in list.iter().enumerate() {
        let value: std::borrow::Cow<'_, Value> = match raw {
            Value::String(text) => std::borrow::Cow::Owned(serde_json::from_str(text).map_err(|_| format!("operations[{index}] is not valid JSON"))?),
            other => std::borrow::Cow::Borrowed(other),
        };
        let name = value["name"].as_str().ok_or_else(|| format!("operations[{index}].name must be a string"))?;
        if !valid_parameter_name(name) {
            return Err(format!("operations[{index}].name is not a valid parameter name"));
        }
        match value["op"].as_str() {
            Some("set") => {
                let number = value["value"].as_f64().ok_or_else(|| format!("operations[{index}].value must be a number"))?;
                if !number.is_finite() {
                    return Err(format!("operations[{index}].value must be finite"));
                }
                operations.push(ParameterOp::Set { name: name.to_owned(), value: number });
            }
            Some("delete") => operations.push(ParameterOp::Delete { name: name.to_owned() }),
            _ => return Err(format!("operations[{index}].op must be set or delete")),
        }
    }
    Ok(operations)
}

pub fn valid_parameter_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    name.len() <= 64 && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn todos_validate_status_and_single_in_progress() {
        let todos = parse_todos(&json!({"todos": [
            {"content": "Model the bracket", "status": "completed"},
            {"content": "Add fillets", "status": "in_progress"},
            {"content": "Export STEP", "status": "pending"}
        ]}))
        .unwrap();
        assert_eq!(todos.len(), 3);
        assert_eq!(format_todos(&todos), "[x] Model the bracket\n[~] Add fillets\n[ ] Export STEP");
        assert!(parse_todos(&json!({"todos": [{"content": "a", "status": "in_progress"}, {"content": "b", "status": "in_progress"}]})).is_err());
        assert!(parse_todos(&json!({"todos": [{"content": "", "status": "pending"}]})).is_err());
        assert!(parse_todos(&json!({"todos": [{"content": "a", "status": "done"}]})).is_err());
        assert!(parse_todos(&json!({})).is_err());
        assert_eq!(format_todos(&[]), "Todo list cleared");
    }

    #[test]
    fn questions_validate_counts_and_options() {
        let questions = parse_questions(&json!({"questions": [
            {"question": "Which units?", "options": ["mm", "inch"]},
            {"question": "Add lid?"}
        ]}))
        .unwrap();
        assert_eq!(questions[0].options, vec!["mm", "inch"]);
        assert!(questions[1].options.is_empty());
        assert!(parse_questions(&json!({"questions": []})).is_err());
        assert!(parse_questions(&json!({"questions": [{"question": "x", "options": []}]})).is_err());
        assert!(parse_questions(&json!({"questions": [{"question": ""}]})).is_err());
        let many: Vec<_> = (0..MAX_QUESTIONS + 1).map(|i| json!({"question": format!("q{i}")})).collect();
        assert!(parse_questions(&json!({"questions": many})).is_err());
    }

    #[test]
    fn parameter_operations_parse_strings_and_objects() {
        let ops = parse_parameter_operations(&json!({"operations": [
            "{\"op\":\"set\",\"name\":\"width\",\"value\":25.0}",
            {"op": "delete", "name": "old"}
        ]}))
        .unwrap();
        assert_eq!(ops, vec![ParameterOp::Set { name: "width".into(), value: 25.0 }, ParameterOp::Delete { name: "old".into() }]);
        assert!(parse_parameter_operations(&json!({"operations": [{"op": "set", "name": "1bad", "value": 1}]})).is_err());
        assert!(parse_parameter_operations(&json!({"operations": [{"op": "set", "name": "w", "value": "x"}]})).is_err());
        assert!(parse_parameter_operations(&json!({"operations": [{"op": "rename", "name": "w"}]})).is_err());
        assert!(parse_parameter_operations(&json!({"operations": []})).is_err());
    }
}
