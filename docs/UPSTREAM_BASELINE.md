# Tessera — upstream and migration baseline

- Product: **Tessera**, independent from Drafton.
- Tau upstream: https://github.com/taucad/tau
- Tau baseline commit: `6b9cfc2f2b6532649c9c4aa35649d047288e6999` (2026-12-24).
- Cadrum implementation: https://github.com/sohuevip-debug/cadrum
- Cadrum baseline commit: `b5cf04cddd86205dc74a472d78957ff711dfcd3b` (0.9.3; OCCT 8.0.2).
- Tessera original license: AGPL-3.0 (preserved). Tau authored source: Apache-2.0.

## Source architecture mapping

| Upstream Tau | Tessera | Current state |
| --- | --- | --- |
| apps/desktop | apps/desktop | Native egui workbench bootstrap |
| packages/core/project | packages/core/project | Versioned local document, partial |
| packages/runtime | packages/runtime | Build lifecycle and kernel trait, partial |
| packages/plugins/opencascade / replicad | packages/plugins/cadrum | Native OCCT via cadrum, two primitives only |
| packages/viewer | packages/viewer | Basic orbit/edges/mesh preview, **not** Tau renderer parity |
| packages/cli | apps/cli | Headless STEP exporter, partial |
| packages/agent-host, libs/agent-tools | not ported | Not implemented |
| packages/workbench | apps/desktop | Basic panels; docking not implemented |
| packages/mcp / GeoSpec | not ported | Not implemented |

## Non-negotiable design boundaries

1. Preserve Tau's module responsibilities; implementation language is Rust.
2. Use native cadrum/OCCT, **not** Replicad, Build123d or OCCT WASM.
3. The native wgpu renderer must ultimately match Tau's Windows visual output using reference screenshots and actual upstream material/light/camera settings. The current egui viewport is only the first functional preview and **does not meet that goal**.
4. Keep exact B-Rep in the kernel and draw only a derived render mesh. STEP is an external file format, not an internal geometry bus.
5. Avoid copying upstream code, prompts, fonts, imagery, textures or shaders until license and NOTICE inventory has been completed.
6. Generate and execute arbitrary Rust only in a future restricted subprocess; do not allow untrusted LLM output to run in the UI process.
7. No claim of building, Windows CI passing or EXE generation without an actual run.

## Next implementation batch

- Read Tau viewer rendering sources, gather Windows screenshots, calibrate camera, lights, grid, material and colors.
- Implement wgpu render pipeline with depth, PBR, edge overlays and picking by B-Rep IDs.
- Replace bootstrap JSON editor with a safe Rust code-based modeling runtime, retaining stable Tau runtime/plugin contracts.
- Port Tau workbench layout records, dock system, theme tokens, editor behavior and Agent tools.
- Add Geometry/GeoSpec validation and unit/visual parity CI.
