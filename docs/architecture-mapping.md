# Tau → Tessera architecture mapping

Tau baseline `6b9cfc2f2b6532649c9c4aa35649d047288e6999`. Status values match `docs/feature-parity.json`.
Tessera keeps Tau's module responsibilities in Rust crates; it does not copy Tau's React/TypeScript runtime.

| Tau module | Responsibility | Tessera location | Status | Notes |
| --- | --- | --- | --- | --- |
| `packages/runtime` | Document lifecycle, kernel/worker orchestration | `packages/runtime/src/lib.rs` | partial | `DocumentRuntime<K>`, `GeometryKernel`; no client/worker/middleware/cache |
| `packages/runtime` (rust source) | Model code execution | `packages/runtime/src/rust_source.rs` | partial | `compile_trusted` runs `rustc` subprocess with timeout; **not sandboxed** |
| `packages/core` | Typed model/document schema | `packages/core/geometry`, `packages/core/project` | partial | Box/Cylinder only; project JSON, parameters, bindings |
| `packages/parameters` | Parameter expressions and operations | `packages/core/project/src/parameters.rs`, `apps/desktop/src/parameter_editor.rs` | partial | AST evaluator with cycle/depth/budget checks |
| `packages/units` | Unit system | `packages/core/geometry` | partial | mm only |
| `packages/plugins/opencascade`, `replicad` | Kernel plugins | `packages/plugins/cadrum` | partial | Native OCCT 8.0.2 through cadrum; one kernel, no registry |
| `packages/viewer` | 3D viewport | `packages/viewer` | partial | Profile-driven wgpu renderer; see `RENDER_PARITY.md` |
| `packages/camera` | Camera and framing | `packages/viewer/src/lib.rs` | partial | Orbit/pan/zoom/fit/iso; no fov/near/far |
| `packages/three` | Three.js renderer layer | `packages/viewer/src/{gpu.rs,cad.wgsl}` | partial | Direct wgpu pipelines instead of node materials |
| `packages/rpc` | Typed RPC between host/worker/clients | — | missing | |
| `packages/filesystem` | Workspace files, watcher, bridge | `apps/desktop/src/files.rs` | partial | Read-only tree listing |
| `packages/workbench`, `packages/workbench-panes` | Pane layout, records, panes | `apps/desktop/src/workbench.rs`, `main.rs` | partial | Custom drag layout; six Tau panes not all present |
| `packages/agent-host`, `packages/agent-plugin` | Agent runtime and host integration | `apps/desktop/src/agent.rs` | minimal | Text chat only |
| `libs/agent-tools` | Tool registry and execution modes | `apps/desktop/src/agent/tools.rs` | minimal | One Tessera tool |
| `libs/chat` | Chat state, tool constants | `apps/desktop/src/agent.rs`, `agent/stream.rs` | minimal | Streaming SSE parser, history |
| `packages/skills`, `packages/mcp` | Skills and MCP | — | missing | |
| `packages/cli` | Headless CLI | `apps/cli/src/main.rs` | partial | STEP export, Rust model build |
| `packages/jobs`, `jobs-solvers`, `packages/electrical`, `kinematics`, `spatial`, `warehouse`, `host`, `revisions` | Domain features | — | missing | Only in-memory undo/redo in `apps/desktop/src/history.rs` |
| `libs/sandbox`, `libs/shell-service` | Isolated execution, shell | — | missing | |
| `libs/types`, `ids`, `json-schema`, `grammars` | Shared schemas, IDs, language grammars | `packages/core/*`, `apps/desktop/src/lsp.rs` | partial | Rust types + small Rust editor helper; no schema registry |
| `apps/desktop` | Desktop shell | `apps/desktop` | partial | egui/eframe 0.38 |
| `apps/ui` | React UI routes, components, tokens | `apps/desktop/src/{main.rs,theme.rs,workbench.rs,...}` | partial | See `ui-parity.json` |
| `apps/api`, `apps/www`, `apps/storage`, cloud apps | Cloud services | — | out_of_scope | Not required for the native desktop port |

## Ported behaviour that lives in Tessera-specific files

- Render profile literals and algorithms: `packages/viewer/src/{profile.rs,environment.rs,tonemap.rs,gpu.rs,cad.wgsl}`
  (derived from Tau `viewer-render-profile.constants.ts`, `lights.utils.ts`, `backdrop.ts`, Three.js
  `NeutralToneMapping`; see `license-audit.md` and `render-baseline.json`).
- Tool list and modes: `docs/agent-tool-mapping.json` (inventory only; no tool runtime yet).
