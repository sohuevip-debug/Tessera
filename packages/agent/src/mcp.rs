//! Minimal MCP (Model Context Protocol) server over stdio: line-delimited JSON-RPC 2.0 with
//! `initialize`, `ping`, `tools/list` and `tools/call`. The tool list is the same capability-derived
//! registry listing the agent host offers, so an external MCP client sees exactly the tools the
//! host can serve.
use crate::host::ToolExecutor;
use crate::registry::{Capabilities, Registry};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

#[derive(Clone, Debug)]
pub struct McpServer {
    registry: Registry,
    capabilities: Capabilities,
    server_name: String,
    server_version: String,
}

impl McpServer {
    pub fn new(registry: Registry, capabilities: Capabilities, server_name: impl Into<String>, server_version: impl Into<String>) -> Self {
        Self { registry, capabilities, server_name: server_name.into(), server_version: server_version.into() }
    }

    fn tool_list(&self) -> Vec<Value> {
        self.registry
            .servable(self.capabilities)
            .into_iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "inputSchema": tool.parameters,
                })
            })
            .collect()
    }

    /// Handles one JSON-RPC message. Returns `None` for notifications (messages without an `id`).
    pub fn handle(&self, request: &Value, executor: &dyn ToolExecutor) -> Option<Value> {
        let id = request.get("id").cloned();
        let method = request["method"].as_str().unwrap_or("");
        let params = &request["params"];
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": params["protocolVersion"].as_str().unwrap_or(MCP_PROTOCOL_VERSION),
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": self.server_name, "version": self.server_version },
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": self.tool_list() })),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or("");
                if self.registry.servable(self.capabilities).iter().all(|tool| tool.name != name) {
                    Err((-32602, format!("Unknown or unavailable tool: {name}")))
                } else {
                    let arguments = if params["arguments"].is_null() { json!({}) } else { params["arguments"].clone() };
                    match executor.execute(name, &arguments) {
                        Ok(text) => Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": false })),
                        Err(error) => Ok(json!({ "content": [{ "type": "text", "text": error }], "isError": true })),
                    }
                }
            }
            _ => Err((-32601, format!("Method not found: {method}"))),
        };
        let id = id?;
        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
        })
    }

    /// Serves line-delimited JSON-RPC on any reader/writer pair until EOF.
    pub fn serve<R: BufRead, W: Write>(&self, reader: R, mut writer: W, executor: &dyn ToolExecutor) -> std::io::Result<()> {
        for line in reader.lines() {
            let line = line?;
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let response = match serde_json::from_str::<Value>(line) {
                Ok(request) => self.handle(&request, executor).unwrap_or(Value::Null),
                Err(error) => json!({ "jsonrpc": "2.0", "id": Value::Null, "error": { "code": -32700, "message": format!("Parse error: {error}") } }),
            };
            if response.is_null() {
                continue;
            }
            writeln!(writer, "{response}")?;
            writer.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;

    struct Echo;
    impl ToolExecutor for Echo {
        fn execute(&self, name: &str, arguments: &Value) -> Result<String, String> {
            if name == "read_file" && arguments["path"] == "missing" {
                return Err("Cannot read missing".into());
            }
            Ok(format!("{name}:{arguments}"))
        }
    }

    fn server() -> McpServer {
        McpServer::new(Registry::tau(), Capabilities::filesystem(), "tessera", "0.1.0")
    }

    #[test]
    fn initialize_and_ping() {
        let init = server().handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}), &Echo).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(init["result"]["serverInfo"]["name"], "tessera");
        assert!(init["result"]["capabilities"]["tools"].is_object());
        let ping = server().handle(&json!({"jsonrpc":"2.0","id":2,"method":"ping"}), &Echo).unwrap();
        assert_eq!(ping["result"], json!({}));
        assert!(server().handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}), &Echo).is_none());
    }

    #[test]
    fn tools_list_matches_servable_registry() {
        let response = server().handle(&json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}), &Echo).unwrap();
        let tools = response["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "read_file"));
        assert!(tools.iter().all(|t| t["name"] != "evaluate_model"));
        assert_eq!(tools.len(), Registry::tau().servable(Capabilities::filesystem()).len());
        let read = tools.iter().find(|t| t["name"] == "read_file").unwrap();
        assert_eq!(read["inputSchema"]["required"][0], "path");
    }

    #[test]
    fn tools_call_reports_results_and_errors() {
        let ok = server().handle(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"read_file","arguments":{"path":"main.rs"}}}), &Echo).unwrap();
        assert_eq!(ok["result"]["isError"], false);
        assert!(ok["result"]["content"][0]["text"].as_str().unwrap().contains("read_file"));
        let failed = server().handle(&json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"read_file","arguments":{"path":"missing"}}}), &Echo).unwrap();
        assert_eq!(failed["result"]["isError"], true);
        let unknown = server().handle(&json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"evaluate_model","arguments":{}}}), &Echo).unwrap();
        assert_eq!(unknown["error"]["code"], -32602);
        let method = server().handle(&json!({"jsonrpc":"2.0","id":7,"method":"resources/list"}), &Echo).unwrap();
        assert_eq!(method["error"]["code"], -32601);
    }

    #[test]
    fn stdio_transport_handles_lines_and_parse_errors() {
        let input = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\nnot json\n";
        let mut output = Vec::new();
        server().serve(Cursor::new(input), &mut output, &Echo).unwrap();
        let lines: Vec<Value> = String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["result"], json!({}));
        assert_eq!(lines[1]["error"]["code"], -32700);
    }
}
