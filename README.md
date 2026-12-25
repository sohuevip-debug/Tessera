# Tessera

**Tessera** is an experimental native Rust AI CAD desktop application. The product follows workbench architecture, with **egui + wgpu** replacing its web UI and **cadrum / OCCT** replacing the geometry backends.

## What actually works

- Cargo workspace organized as Tau-style `apps/` and `packages/`.
- Headless `tessera-cli` builds an **exact OCCT B-Rep** through pinned cadrum 0.9.3 (primitives, extrude/revolve,
  booleans, fillet/chamfer/shell, translate/mirror, loft/sweep, torus/rotate/scale) and exports STEP (plus
  binary STL with `--stl`); `--brep` / `--step` import exact files back, `--geospec` runs GeoSpec checks,
  `--kernel` selects a registered kernel plugin and `--list-kernels` lists them.
- Desktop `Tessera` edits a typed JSON project **or** a native Rust model crate built through the
  `tessera_runtime::build_pipeline` Cargo pipeline (binary cache by source hash, output cache by source +
  parameters hash, incremental rebuilds, structured diagnostics, cancellation, restricted subprocess for
  untrusted source — Windows Job Object limits, scrubbed environment, scratch directory; see
  `docs/sandbox-policy.md` for what is and is not isolated), rebuilds through the **same** cadrum adapter,
  loads `.brep` / `.step` files, shows exact B-Rep metrics (volume, area, bounding box, centre of mass, inertia)
  and exports STEP.
- The viewer is a profile-driven wgpu renderer: Tau's Neutral tone mapping, camera-space softbox environment
  lighting (diffuse SH l<=4 + split-sum specular), headlamp/ambient, backdrop gradient with dither, light/dark
  colour schemes, per-face material table from the kernel colormap (Tau's default grey/roughness/metalness for
  unauthored faces) and exact B-Rep face IDs with topological edge polylines. Ground shadow (baked area +
  contact seam, floor-light halo in the dark scheme), the world-fixed key light with its baked height-atlas
  self-shadow and ground occlusion are ported from Tau's ground modules (golden fixture values tested).
  Post-processing runs off-screen: half-resolution GTAO (XeGTAO smooth falloff) → joint-bilateral denoise →
  depth/normal-guided upsample → Neutral tone mapping with AO stage/display modes and Tau's page-backdrop
  restore → viewport FXAA (toggleable) → overlay with Tau's infinite grid (decade sizing, Pristine Grid,
  radial fade, theme tint) and 1 CSS px screen-space characteristic edges (selected component edges in
  Tau's yellow) → present blit. Orbit / zoom / Fit / picking work, and the camera follows Tau's
  `camera-domain.ts` (vertical fov, 0 = orthographic, default 60°; perspective/orthographic frame fitting;
  near/far from the camera bounds; shared projection coefficients for shaders, GTAO and picking). Vertex
  and edge streams are uploaded in chunks and rebuilt asynchronously on state changes. The emissive floor
  light pool, authored per-face roughness/metalness, PMREM mip prefiltering, instancing beyond the key
  atlas and screenshot comparison against Tau Windows are **not** done yet; see `docs/RENDER_PARITY.md` —
  no visual parity claim.
- The desktop UI is styled with Tau's `tokens.css` ladder (light/dark OKLCH neutrals, accent,
  primary-action, semantic colours, radii, typography, density), hand-drawn vector icons, a Home window,
  a four-tab Settings window (Appearance / Display / AI Provider / About), icon top bar/panes/status bar
  and collapsible Files (Ctrl+F), Parameters (Ctrl+X) and Export (Ctrl+D) panes with persisted display
  preferences. The rest of Tau's window set and its component library are not ported yet; see
  `docs/ui-parity.json`.
- Versioned project JSON format with parameters/bindings, validation, tessellation quality and project save/open.
- Real errors from the geometry backend are surfaced instead of pretending a build succeeded.
- The AI assistant runs an OpenAI-compatible tool-calling loop through the `tessera-agent` host (Tau's
  30 tool names with shared/exclusive/sequential execution modes, offered only when the desktop can
  serve them): sandboxed project file tools, exact OCCT `evaluate_model` feedback, STEP/STL
  `export_model`, project parameters (`get_parameters` / `apply_parameter_operation`), a GeoSpec test
  subset with validation and auto-repair (`test_model`), skills (`use_skill`), todos/questions shown in
  the panel, and an opt-in shell tool (`TESSERA_AGENT_SHELL=1`). Web, machine, screenshot, history and
  workbench tools are not offered yet; `packages/agent` also contains an MCP stdio server. The panel
  still stages returned Rust source for review and offers a repair prompt.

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

The CLI accepts `--input my-project.json` and `--output my-part.step`, plus `--brep model.brep` or
`--step model.step` to import exact geometry, and
`--build-model examples/native-model/Cargo.toml --model-package tessera-native-model-example [--param name=value]...`
to compile/run a model crate through the build pipeline (sandboxed unless `--trusted`). Desktop source
editing keeps the JSON bootstrap project format and adds the native Rust model path; untrusted builds use the
restricted policy documented in `docs/sandbox-policy.md`, which still does not isolate compile-time code
execution, filesystem or network access.

## Architecture

- `apps/desktop` — egui workbench, project/editor/agent/viewport panels.
- `apps/cli` — headless geometry execution / STEP export.
- `packages/core/geometry` — typed model requests, render data and checks.
- `packages/core/project` — versioned projects and persistence.
- `packages/runtime` — geometry plugin interface and execution lifecycle.
- `packages/plugins/cadrum` — the only actual B-Rep geometry kernel, pinned to OCCT 8.0.2 through cadrum.
- `packages/viewer` — wgpu/WGSL viewport driven by Tau's render profile (`profile.rs`, `environment.rs`,
  `tonemap.rs`, `camera.rs`, `mesh.rs`, `gpu.rs`, `cad.wgsl`, `post.wgsl`).
- `packages/agent` — provider-agnostic agent host: tool registry and execution-mode scheduler, tool
  loop, sandboxed file tools, skills, GeoSpec subset, opt-in shell and an MCP stdio server.

The original `LICENSE` in Tessera is **AGPL-3.0** and remains unchanged. Upstream Tau is Apache-2.0; do not assume all external dependencies share the same obligations. No Tau source files or art assets have yet been copied into Tessera.

See `docs/UPSTREAM_BASELINE.md` for the exact upstream SHA and migration boundaries,
`docs/MIGRATION_STATUS.md` for the phase audit and batch plan, `docs/RENDER_PARITY.md` for renderer status,
and `docs/PERF_BASELINE.md` for measured timings and release artifact smoke results.
