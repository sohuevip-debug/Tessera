# Tessera

**Tessera** is an experimental native Rust AI CAD desktop application. The product follows [Tau](https://github.com/taucad/tau)'s application/workbench architecture, with **egui + wgpu** replacing its web UI and **cadrum / OCCT** replacing the geometry backends.

> Status: Phase 0 development bootstrap. The existing viewer is a wgpu-backed egui software-projected mesh preview, **not** a reproduction of Tau's PBR/Three.js rendering. AI Agent, code compilation, GeoSpec and MCP are not implemented.

## What actually works

- Cargo workspace organized as Tau-style `apps/` and `packages/`.
- Headless `tessera-cli` builds an **exact OCCT B-Rep** for a box or cylinder through pinned cadrum 0.9.3 and exports STEP.
- Desktop `Tessera` edits a typed JSON model definition, rebuilds using the **same** cadrum adapter and exports STEP.
- The viewer draws meshed model triangles with original B-Rep face IDs and topological edge polylines; orbit / zoom and Fit are implemented.
- Versioned project JSON format and source validation; project save/open.
- Real errors from the geometry backend are surfaced instead of pretending a build succeeded.

## Prerequisites

- Rust stable, Windows x64 / MSVC for the primary target.
- Working C++ toolchain for cadrum's minimal OCCT wrapper.
- First cadrum build may download its prebuilt OCCT toolchain archive.

## Run

```sh
cargo run -p tessera-desktop
cargo test --workspace
cargo run -p tessera-cli -- --output demo.step
```

The CLI accepts `--input my-project.json` and `--output my-part.step`. Desktop source editing currently uses **JSON** as a bootstrap input; the Tau-style Rust code editing/isolated compilation path remains **unimplemented**.

## Architecture

- `apps/desktop` — egui workbench, code pane, viewport and disabled Agent entry.
- `apps/cli` — headless geometry execution / STEP export.
- `packages/core/geometry` — typed model requests, render data and checks.
- `packages/core/project` — versioned projects and persistence.
- `packages/runtime` — geometry plugin interface and execution lifecycle.
- `packages/plugins/cadrum` — the only actual B-Rep geometry kernel, pinned to OCCT 8.0.2 through cadrum.
- `packages/viewer` — initial wgpu-backed egui shaded viewport; future native WGSL renderer.

The original `LICENSE` in Tessera is **AGPL-3.0** and remains unchanged. Upstream Tau is Apache-2.0; do not assume all external dependencies share the same obligations. No Tau source files or art assets have yet been copied into Tessera.

See `docs/UPSTREAM_BASELINE.md` for the exact upstream SHA and migration boundaries.
