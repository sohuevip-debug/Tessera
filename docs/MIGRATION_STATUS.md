# Tessera migration status and plan

Audit date: 2026-12-25. Baseline: Tau `6b9cfc2f2b6532649c9c4aa35649d047288e6999`, cadrum `b5cf04cddd86205dc74a472d78957ff711dfcd3b` (0.9.3, OCCT 8.0.2).

This file is the working record of the TauCAD-rs charter (phases 1–7): what actually exists in the
repository, what does not, and the ordered batch plan used to continue. It is updated whenever a batch
lands. Status claims are based on source inspection and `cargo test --workspace` (223 tests passing after
batches 5.1, 5.2, 6.1 and 7.1: agent 38, cadrum 23, cli 6, desktop 52, geometry 11, project 9, runtime 15,
viewer 69), not on intent.

## Verdict

Tessera is **not** in a single phase: phases 1–5 now have working code in place, with runtime/kernel/project,
the renderer parity batches, the Tau token/icon/window foundation and an agent host with a real tool loop.
Against the charter it is roughly **65% complete**:

| Charter phase | Status | Rough completion |
| --- | --- | --- |
| 1. Upstream audit and baseline | Partial: baseline + render profile + parity inventories mined | ~65% |
| 2. Runtime + cadrum kernel | Working core: plugin registry, middleware, cache, project v2 ops, preview v2 (materials/quality/metrics/import), Rust model build pipeline with caches/cancel/diagnostics and restricted subprocess | ~60% |
| 3. wgpu render parity | Near-complete code: profile-driven PBR/IBL/backdrop/tone mapping/material table, ground shadow + floor light, key light + self-shadow, ground occlusion, GTAO + denoise + composite, FXAA, infinite grid, 1 CSS px fat edges, Tau camera domain (fov/near/far, fit/frame/clip), chunked GPU buffers, async mesh cache; screenshot fixtures, PMREM prefiltering and instancing pending | ~85% |
| 4. egui UI replica | Foundation: Tau token ladder (light/dark), OKLCH colours, radii/typography/density, vector icons, pane registry + persisted display preferences, Home window, Settings window (4 tabs), pane shortcuts and collapsible Files/Parameters/Export panes; remaining Tau windows/panes and component library pending | ~40% |
| 5. AI Agent migration | Host + provider abstraction + execution-mode scheduler + 16 of 30 Tau tools servable (files, evaluate/export, parameters, GeoSpec subset, skills, todos, questions, opt-in shell), streaming provider, MCP stdio server; web/machine/screenshot/history/arrange_workbench tools not offered; no UI-thread tool execution or persisted tool transcript | ~55% |
| 6. Feature parity / gap fixes | Torus/rotate/scale in the project model + cadrum SDK, binary STL export (CLI `--stl`, agent `export_model`), project parameters wired into native model builds (`TESSERA_PARAM_*`); many parity areas (rpc, plugins, machines, kinematics, spatial, electrical, warehouse, memory) still missing | ~20% |
| 7. Regression, perf, Windows Release CI | CLI integration + perf tests, local release build and EXE smoke verified; CI workflow updated with release smoke step but not yet run on GitHub; no screenshot fixtures | ~35% |

## Phase 1 — audit and baseline

Exists:

- `docs/UPSTREAM_BASELINE.md`: pinned Tau/cadrum commits, architecture mapping table, non-negotiable boundaries.
- `docs/render-baseline.json` + `packages/viewer/src/{profile,environment,tonemap}.rs`: Tau viewer render
  profile ported value-for-value, with a test keeping the JSON and Rust constants in sync.
- `docs/RENDER_PARITY.md`: renderer migration record, implemented vs pending.
- `docs/feature-parity.json`: Tau modules and Tessera status (implemented/partial/minimal/missing/out_of_scope).
- `docs/ui-parity.json`: Tau windows, workbench panes (titles, groups, shortcuts, icons), token status.
- `docs/agent-tool-mapping.json`: all 30 Tau tool names from `libs/chat/src/constants/tool.constants.ts`
  with registered execution mode (shared/exclusive/sequential) and Tessera status.
- `docs/cadrum-api-audit.md`: cadrum APIs used, unused, dropped data (`colormap`), follow-ups.
- `docs/architecture-mapping.md`: module-by-module Tau → Tessera responsibilities and status.
- `docs/license-audit.md` + root `NOTICE`: license inventory and Tau/cadrum/Three.js attribution.

Still thin: Tau feature inventory is module-level, not yet a per-command/keybinding/menu/settings list;
UI measurements (sizes, spacing, typography) and per-component parity are not itemised.

## Phase 2 — runtime and cadrum kernel

Exists:

- Cargo workspace with Tau-style layout: `apps/desktop`, `apps/cli`, `packages/core/{geometry,project}`,
  `packages/runtime`, `packages/plugins/cadrum`, `packages/viewer`, `examples/native-model`.
- `GeometryKernel` trait and `DocumentRuntime` lifecycle (`Idle/Running/Ready/Failed`, diagnostics,
  no stale artifact on failure, no STEP export after failure).
- `KernelRegistry` / `KernelPlugin` factory registry (duplicate IDs rejected, `cadrum-occt` registered);
  `EvaluationMiddleware` chain (`before` in order, `after` in reverse, rejection aborts before the kernel);
  exact-native snapshot cache keyed by `ModelDefinition::fingerprint()` (16 entries, LRU, never STEP;
  native `evaluate_native`, `import_brep`, `import_step` clear the cache).
- `CadrumKernel`: exact native OCCT B-Rep held in `Vec<cadrum::Solid>`; `adopt`, `adopt_many`,
  `load_brep`, `import_brep`, `import_step`; `solid_summaries`; `geometry_summary` with volume, area,
  faces, edges, bounding box, volume-weighted centre of mass and world-origin inertia tensor (unit
  density, per-solid tensors add directly).
- `packages/plugins/cadrum/src/sdk.rs`: box, cylinder, sphere, cone, polygon, extrude, revolve, fillet,
  chamfer, boolean, loft, sweep, shell, translate, mirror, BREP write, STEP read, single-pass preview.
- `Project` JSON with parameters and bindings; expression evaluator with cycle/depth/budget checks.
- Project model v2 (`ShapeSpec`): Box, Cylinder, Sphere, Cone, Extrude, Revolve, Union, Difference,
  Intersection, Fillet/Chamfer/Shell by index, Translate, Mirror, Loft, Sweep; recursive validation with
  structured errors; dotted parameter binding paths (`base.radius`, `shapes.0.height`, ...).
- Preview data v2: `PreviewMesh.face_materials` from `cadrum::Mesh::colormap` (sRGB → linear RGB,
  Tau face-table defaults for roughness/metalness), `TessellationQuality` on `ModelDefinition`
  (validated, fingerprinted, omitted from JSON at default), `Solid::mesh` called once per solid with
  merged streams, viewer consuming per-vertex face material.
- Rust model build pipeline (`packages/runtime/src/build_pipeline.rs`, batch 2.4):
  `ModelBuildPipeline::build(BuildRequest, CancelToken, on_event)` compiles a Cargo model crate
  (`cargo build --offline --message-format=json --bin <package>`), maps compiler messages to
  structured `BuildDiagnostic`s, caches binaries by SHA-256 of `Cargo.toml` + `src/` and output
  B-Reps by source hash + parameter hash + trust level (atomic writes, LRU pruning at 32 entries,
  `invalidate`/`clear`), passes parameters as `TESSERA_PARAM_<name>`, supports cancellation
  (terminates the job/child, caches nothing) and returns typed errors (`CompileFailed`,
  `CompileTimedOut`, `RunFailed`, `RunTimedOut`, `OutputInvalid`, `Cancelled`, `Io`).
  `TrustLevel::Untrusted` runs the model binary in a Windows Job Object (512 MiB memory, 20 s CPU,
  one active process, kill-on-close), with scrubbed environment, scratch working directory, output
  size cap and fail-closed behaviour; compile-time code execution, filesystem and network are not
  isolated. Policy and limits: `docs/sandbox-policy.md`.
- Desktop native Rust model path (`apps/desktop/src/native_build.rs`): "Build trusted" / "Build
  sandboxed" / "Cancel build", live logs, diagnostics with file:line jump, build-snapshot guard,
  then BREP adoption into the kernel (the project's evaluated parameters are passed as
  `TESSERA_PARAM_<name>`). CLI `--build-model/--model-package/--trusted/--param` runs
  the same pipeline headlessly and imports the result through `DocumentRuntime::import_brep`.
- CLI: `--input`, `--output`, `--kernel`, `--list-kernels`, `--brep`, `--step`, `--compile-rust`,
  `--executable`, `--trust-local-source`.

Missing:

- Tau's Runtime/Client/Worker/Document/Plugin split: no worker process, no document event model.
- Full OS-level isolation for AI-generated Rust: build scripts/proc macros, filesystem and network
  access remain unrestricted in sandboxed mode (no AppContainer/restricted token; spawn-to-assign
  race), and non-Windows builds have no Job Object (see `docs/sandbox-policy.md`).
- The desktop does not create Cargo scaffolding for AI-proposed source automatically (it stages the
  proposed Rust source in the active editor instead).
- Remaining kernel operations not yet in the project model: half-space, `contains`, `clean`,
  align, sew/offset/bspline, STEP assembly import, GLB export.
- Authored per-face roughness/metalness (cadrum colormap is colour-only) and units/parameters RPC parity.

## Phase 3 — wgpu render parity

Exists (batches 3.1, 2.3, 3.2, 3.3 and 3.4, see `docs/RENDER_PARITY.md`):

- Profile literals for lighting, headlamp, softbox, backdrop, colour schemes, edges, stage, AO, ground
  and key light (the latter two recorded only), plus Tau face-table default material (linear grey 0.7,
  roughness 0.5, metalness 0.0), `EDGE_SELECTED_COLOR` 0xffd54a, FXAA and AO-denoise constants.
- Viewport uses the profile: Neutral tone mapping + exposure, camera-space softbox IBL (analytic radiance
  in WGSL, SH l<=4 diffuse irradiance, 16-sample GGX split-sum specular), headlamp, ambient with dark
  scheme boost, backdrop gradient + 1/255 dither, scheme edge tint, stage fit margin and iso rotation.
- Per-face material table: kernel colormap → `PreviewMesh.face_materials` (linear RGB) → per-vertex
  base colour/roughness/metalness in the wgpu pipeline; unauthored faces use the Tau default.
- Ground frame and key-light maths (`packages/viewer/src/ground.rs`): `groundBasis`, bounds projection,
  cone, `resolveGroundFrame`, `groundSamples`, `keyLightShears`, `widenKeyExtent`, `keyAtlasFit`,
  elevation fade, key studio share (`KeyLight.apply`), ground occlusion factor, floor-light sigma,
  composite quad, blur kernel and composite alpha hand-off; validated against Tau's
  `ground-golden.fixture.json` (full and coarse tiers).
- Ground shadow bake and composite (`ground_bake.wgsl`, `ground_blur.wgsl`, `cad.wgsl`, `gpu.rs`):
  off-screen passes recorded in `prepare` when the caster/frame changes — area projection instanced per
  light sample with depth layers and additive `1/samples`, two separable 9-tap Gaussian blur steps,
  contact seam from under the floor with contact blur, key height atlas (12 tiles, highest surface wins).
  The composite floor quad draws the dark-scheme floor-light halo, area shadow and contact seam and
  hands one linear colour + alpha to the scene target; elevation and grazing fades.
- World-fixed key light on solids: 12-sample atlas visibility with penumbra ring taps, `key.intensity *
  share * level`, studio headlamp/environment scaled by the share; ground occlusion on indirect light.
- Post-processing chain (batch 3.3, `post.wgsl`, `gpu.rs`, CPU references `ao.rs`, `fxaa.rs`, `grid.rs`):
  - single-sample off-screen scene MRT: linear `Rgba16Float` colour, `Rgba8Unorm` octahedral view normal
    (zero reserved for cleared background), forward `[0,1]` `Depth32Float`; backdrop/solid/ground
    composite write linear values, `shade` no longer tints selected surfaces.
  - half-res GTAO with XeGTAO smooth distance falloff, 5x5 magic-square noise, 3 directions x 6 steps,
    `pow(ao, intensity)`; half-res joint-bilateral denoise (13 taps, plane-distance + normal weights);
    full-res depth/normal-guided AO upsample with grazing fade.
  - AO radius resolution (model fraction clamped between 4 device px and 4% of the viewport diagonal,
    viewport 1% of diagonal, fixed CSS px), composite stage (scene radiance vs display), display modes
    combined / ao / no-ao, intensity and distance falloff in `PostSettings` / `PostGlobals`.
  - Neutral tone mapping and Tau's page-backdrop restore (background shown un-tonemapped, depth-less
    ground shading kept as an offset), then viewport FXAA (6-step search, Rec.709 luma, 0.75 subpixel
    quality) with an `antialias: false` path that composites straight to the final target.
  - overlay pass on the FXAA result with scene depth: infinite grid (decade sizing, Pristine Grid minor /
    major lines, phases, radial proxy fade, theme/high-contrast tint, sRGB-over-page blend, depth bias)
    and 1 CSS px screen-space expanded characteristic edges (coverage AA, base edges then selected
    component edges in yellow so they win depth ties); `show_edges` still gates the edge stream.
  - present blit of the final linear image into egui's target (hardware sRGB or manual OETF).
- Batch 3.4 camera and pipeline work:
  - `packages/viewer/src/camera.rs` is a value-for-value port of Tau's `camera-domain.ts`: fov validation
    (0 = orthographic, default 60, max 179), `perspectiveVerticalSpan` / `perspectiveDistanceForVerticalSpan`,
    `orthographicFrustumForVerticalSpan`, `orthographicCameraDistance`, `clipPlanesForCameraBounds`
    (diagonal margin, near floor `min(distance*0.01, nearest/2)`), `frameCameraBounds` (orthographic aspect
    fit and perspective per-corner fitting with `perspectiveZoom`), `resolveCameraFrame` and
    `resolveCameraUp`; 7 unit tests.
  - Unified projection coefficients shared by `cad.wgsl`, `post.wgsl`, `ao.rs` and CPU picking:
    `projection = [scale_x, scale_y, depth_constant, 1/distance]`, `depth = [depth_scale, near, far, 0]`,
    forward depth `d = depth_constant - depth_scale * q.z / w` derived from Tau's perspective/orthographic
    depth mapping with near/far from the clip-plane solve; `ViewerState.field_of_view` defaults to 60 and
    `0` is orthographic; `resolve_view` produces the same `ResolvedView` for GPU upload, GTAO
    reconstruction and face picking (perspective-correct barycentrics, smaller depth = nearer).
  - GPU buffers chunked (`GpuChunks`: 65,536 solid vertices / 16,384 edge corners per chunk, power-of-two
    capacity capped by `max_buffer_size`, per-chunk draws for scene, edge overlay and area/contact/key
    bakes) so large meshes no longer rely on a single vertex buffer.
  - Async mesh/stream cache (`mesh.rs`): mesh fingerprint + state key (hidden faces, selected face/solids,
    edges), first build synchronous, later state changes build on a worker thread while keeping the
    previous streams until the matching result arrives; 2 unit tests.
  - `post.wgsl` honours the grid visibility flag (`PostGlobals.depth.w`), and the desktop exposes
    Grid/Edges/AO/FXAA/FOV controls persisted in the layout.
- Persistent vertex/edge/ground buffers, CPU picking by exact B-Rep face ID, hidden-face filtering,
  navigation triad. The desktop host runs eframe's egui pass single-sample without depth so the present
  pipeline matches it.
- WGSL validated by a `naga` test (`cad.wgsl`, `post.wgsl`, `ground_bake.wgsl`, `ground_blur.wgsl`);
  CPU reference tests for profile, environment radiance, SH orthonormal basis, cosine convolution
  factors, SH irradiance quadrature, tone mapping, AO radius/camera/falloff/integral, octahedral normal
  codec, magic-square noise, FXAA and grid sizing/Pristine Grid.

Missing:

- Screenshot regression against Tau Windows captures and recorded pass tolerances; no visual parity
  claim is made (3.3/3.4 passes ran in a local desktop smoke test without wgpu validation errors, but
  pixels were not compared with Tau).
- PMREM-equivalent prefiltering: the analytic softbox + 16-sample GGX split-sum path stays as the
  in-boundary substitute; no equirectangular bake/mip chain.
- Post-processing inputs Tessera does not produce yet: emission MRT (emitted share lifts AO, bloom/glow),
  transmission; matcap, section clip, hover/emphasis channel beyond selected edges.
- Instancing (the 12-sample key atlas is drawn as instanced scissor draws, but solids/edges are plain
  chunked draws); ground caster simplification towards Tau's 16k-triangle budget.
- Ground specifics at parity gaps: `groundBasis('y')` instead of Tau's default `'z'` (Tessera's stage has
  +Y up on screen in the +Z front view), render tier from adapter type rather than pointer type, and the
  emissive "lights on" floor light pool is not drawn (no emitter lights yet).
- Authored per-face roughness/metalness (cadrum colormap carries colour only).

## Phase 4 — egui UI replica

Exists (batch 4.1):

- `apps/desktop/src/theme.rs`: Tau `tokens.css` ported to egui — light/dark neutral lightness ladders
  (`--l-base` … `--l-deepest`, `--l-primary`, `--l-highlighter`), OKLCH → linear sRGB → sRGB conversion
  (`oklch`, `neutral`), accent / primary-action / control-edge / ring / selected-indicator and semantic
  colours (destructive, success, warning, feature, information, highlighted, stable, alert, verified),
  radius ladder (2xs 5 … 4xl 41), typography (`--text-row/pane` 14, `--text-badge` 11, heading 18, mono 13)
  and density tokens (`--control-size` 36, `--chrome-size` 44); `apply()` maps them onto egui `Visuals`
  and text styles; 5 tests keep the ladders/hues in sync with the CSS.
- `apps/desktop/src/icons.rs`: vector line/circle icons for Tau's six pane icons (SlidersHorizontal, Box,
  Rotate3d, Download, Share2, FolderOpen) and ten chrome icons (Home, Play, Save, Undo2, Redo2, Settings,
  FileCode, Sparkles, Eye, Grid), drawn with `egui::Painter` (no icon font); `labeled_button` gives the
  Tau-style icon+label control.
- `apps/desktop/src/workbench.rs`: pane registry (`PaneInfo` id/title/icon/shortcut for Project, Source,
  Agent) checked against the icon sets by a test; persisted display preferences in `Layout` with serde
  defaults and validation (`show_grid`, `show_edges`, `show_parameters`, `show_files`, `show_export`,
  `ao_enabled`, `fxaa`, `high_contrast`, `ao_display`, `field_of_view`), legacy layouts still decode.
- `apps/desktop/src/main.rs`: Tau-style Home window (Box mark, title, Projects card with New/Open/Return,
  recent projects, status), Settings window with Appearance / Display / AI Provider / About tabs (theme
  selector, palette swatches, FOV + perspective toggle, AO/FXAA/edges/grid, provider endpoint/model),
  icon top bar (Home/Build/Undo/Redo/Save, Project/View/Workspace menus, Settings, Save layout), pane
  tabs with icons and registry titles, collapsible Files (Ctrl+F), Parameters (Ctrl+X) and Export (Ctrl+D)
  panes, bottom status bar with projection, triangle count and renderer info, and pane shortcuts.
- Existing: egui 0.38 workbench with project/editor/agent/viewport/status panels, custom pane drag layout,
  tab switching, JSON editor with highlighting, Rust editor pane with diagnostics/completion (`lsp.rs`),
  parameter editor, history undo/redo, file tree.

Missing: remaining Tau windows (`projects_`, `projects_.new`, preview/share, parts, plugins, machines,
welcome, import/convert, full settings sections), remaining panes (Model tree as its own pane, Motion,
Share), the shadcn/Radix-style component library (Tau has ~100 components; Tessera uses plain egui
widgets), Tau layout measurements and screenshot comparison of the UI.

## Phase 5 — AI Agent

Exists (batches 5.1 and 5.2):

- `packages/agent` (`tessera-agent` crate, 38 tests):
  - `registry.rs`: Tau's 30 tool names with the execution modes from `tool-registry.ts` /
    `machine-tool-registry.ts` / `web-tools.ts` / `shell-tool.ts` (shared 18, exclusive 6, sequential 6),
    JSON schemas, OpenAI descriptors, capability-derived `servable()` listing and the scheduler
    (`Batch::Shared` consecutive calls, `Batch::Exclusive` alone, `Batch::AfterMessage` deferred).
  - `provider.rs`: `Provider` trait, `parse_assistant_message` (content + tool calls, JSON-string
    arguments validated as objects), request body builder.
  - `host.rs`: `run_turn` multi-step loop (round limit, call limit, unknown tools reported to the model,
    tool errors as results, shared calls executed concurrently on scoped threads with panic isolation,
    results appended in call order, transcript mutated in place).
  - `files.rs`: sandboxed file tools (`read_file` with line ranges, `edit_file` single-match replace,
    `create_file`, `delete_file`, `list_directory`, literal `grep`, `glob_search` with `**`/`*`/`?`),
    rejecting absolute paths, `..` traversal and symlink escapes, with size caps.
  - `skills.rs`: `SKILL.md` frontmatter discovery under a skills directory, name validation and
    `use_skill` resolution.
  - `geospec.rs`: Tessera-side GeoSpec subset (JSON cases with shape + expected volume/area/faces/edges/
    bbox), strict validation, automatic repair (missing version/name, duplicate names, string numbers,
    shape kind case, `loft.ruled` default, tolerance), metric comparison with relative tolerance.
  - `workbench.rs`: todo list / question / parameter-operation payload validation.
  - `shell.rs`: opt-in command runner (bare program + argv, no shell interpolation, project working
    directory, timeout, 64 KiB output cap, optional allowlist).
  - `mcp.rs`: MCP stdio server (line-delimited JSON-RPC 2.0) with `initialize`, `ping`, `tools/list`
    and `tools/call` over the same capability-derived registry.
- Desktop integration (`apps/desktop/src/agent.rs`, `agent/provider.rs`, `agent/executor.rs`):
  - `OpenAiProvider` implements `Provider` with the existing streaming SSE decoder (or plain JSON),
    URL/HTTPS/size checks, cancellation and progress/preview channels.
  - `DesktopTools` executes tools headlessly on the worker thread against the project directory and a
    private `CadrumKernel`: file tools, `evaluate_model` (exact volume/area/faces/edges/bbox/triangles),
    `export_model` (STEP or binary STL inside the project), `get_parameters`,
    `apply_parameter_operation` (set/delete on the saved project file), `test_model` (GeoSpec files),
    `use_skill`, `update_todos`, `ask_questions`, `send_files`, `get_native_sdk`, opt-in `shell`.
  - Capabilities granted: FileSystem, Kernel, Graphics, GeoSpec, SkillResolver, Parameters (+ Shell when
    `TESSERA_AGENT_SHELL=1`). Tools needing absent capabilities (web, machines, screenshots, history,
    workbench) are not offered to the model.
  - Assistant panel shows agent todos, pending questions (dismissible), sent files, streaming preview,
    repair flow (max 3 attempts), diff review and proposal staging.
- CLI `--geospec` runs the GeoSpec subset headlessly against OCCT and reports PASS/FAIL per case.

Missing:

- Not offered/ported tools: `web_search`, `web_browser` (no web client), `screenshot` (no viewport
  framebuffer capture), `history` (no revision store in the worker), `arrange_workbench`, all machine/job
  tools (`list_machines`, `get_machine`, `machine_action`, `stop_machine`, `get_print_profiles`,
  `request_job`, `check_job`), `install_packages` (registered but returns unsupported).
- `grep` is literal text search (no regular expressions); `send_files` lists/records files without an
  image preview; `ask_questions` shows questions in the panel and relies on the next user message.
- Tool execution is headless rather than on the UI thread: tools do not see unsaved editor state, and
  `apply_parameter_operation` requires a saved project file (the desktop does not auto-reload it).
- Tool-call transcripts are not persisted across turns; no MCP client and no desktop toggle for the MCP
  server yet; no skill catalogue/overlay; GeoSpec is a Tessera subset, not Tau's TypeScript runner.
- No attachments/chat history records; no agent plugin system.

## Phase 6/7 — parity, regression, release

Exists (batches 6.1 and 7.1):

- Batch 6.1: `ShapeSpec::Torus`, `Rotate`, `Scale` (validation, fingerprint, binding paths, cadrum SDK
  `torus`/`rotate`/`scale`, OCCT volume/bbox tests); `PreviewMesh::write_stl_binary`; CLI `--stl`;
  agent `export_model` STEP/STL; desktop native builds receive the project's evaluated parameters as
  `TESSERA_PARAM_<name>`.
- Batch 7.1: `apps/cli/tests/cli.rs` (5 integration tests: kernel listing, default project STEP+STL,
  project input with torus + binding, GeoSpec repair/pass/fail, help/unknown args) and
  `apps/cli/tests/perf.rs` (timed default pipeline, printed `PERF` line recorded in
  `docs/PERF_BASELINE.md`); `.github/workflows/windows.yml` adds a release binary smoke step; local
  Windows release build of desktop + CLI and EXE smoke verified (see `docs/PERF_BASELINE.md`).

Missing: most feature-parity areas in `feature-parity.json` (rpc, plugins, machines/jobs, kinematics,
spatial, electrical, warehouse, memory, agent plugin), screenshot fixtures against Tau, GitHub Actions
run verification, UI automation tests.

## Ordered plan

Batches are sequential unless noted. Each batch ends with compiling code, tests, and a docs update; no
batch is marked done without passing tests.

| Batch | Phase | Scope | Acceptance |
| --- | --- | --- | --- |
| **3.1** (done) | 3 | Profile-driven renderer: profile literals, backdrop gradient/dither, analytic softbox IBL (SH l<=4 + GGX split-sum), headlamp/ambient/scheme scaling, Neutral tone mapping, sRGB/linear targets, edge tint, fit margin/rotation; JSON baseline + naga test | `cargo test --workspace` green; 22 viewer tests; baseline JSON in sync |
| **1.2** (done) | 1 | Write `feature-parity.json`, `ui-parity.json`, `agent-tool-mapping.json`, `cadrum-api-audit.md`, `architecture-mapping.md`, `license-audit.md`, root `NOTICE` from Tau/cadrum sources | Each file lists Tau items with status and source paths; 30 tools mapped with modes |
| 2.1 (done) | 2 | Plugin registry + kernel factory + `GeometryDocument` (source, parameters, revision, artifact, diagnostics) with middleware hooks (validate, cache, metrics) | Runtime tests for registry, cache hit/miss, stale-artifact rejection (7 runtime tests) |
| 2.2 (done) | 2 | Project model v2: sketch/extrude/revolve/boolean/fillet/chamfer/loft/sweep/shell specs mapped to cadrum SDK; validation with structured errors | Project → kernel integration tests for each op (volume/face/edge assertions) |
| 2.3 (done) | 2 | Preview data v2: per-face material table from cadrum colormap, tessellation quality parameters, metrics (bbox, inertia, area), BREP/STEP import | Kernel tests for material/quality/metrics; viewer consumes material table; CLI `--step`/`--brep` smoke-tested |
| 2.4 (done) | 2 | Rust model build pipeline: cache by source+parameters hash, cancellation, incremental rebuild, diagnostics mapping, restricted subprocess sandbox for untrusted code | 15 runtime tests (cache hit/param rerun/rebuild, cancel, diagnostics, sandbox isolation, output cap, timeout); `docs/sandbox-policy.md`; CLI `--build-model` smoke-tested (86400 mm³ box, cache hit on rerun) |
| 3.2 (done) | 3 | Ground shadow + floor light + world-fixed key light using recorded `ground.*`/`key.*` constants; shadow camera fit | 36 viewer tests: golden fixture frames (full/coarse), key shears/fit/share, occlusion, composite alpha, ground/key uniform contents, naga validation of `cad.wgsl` + `ground_bake.wgsl` + `ground_blur.wgsl`; local desktop run without wgpu validation errors; no pixel comparison yet (see RENDER_PARITY.md) |
| 3.3 (code done; pixel acceptance open) | 3 | GTAO pass, FXAA/post chain, edge width 1 CSS px, grid parity, selection/emphasis passes | 58 viewer tests: CPU references for AO radius/camera/falloff/integral/normal codec/noise, FXAA, grid decade/tint/frame/Pristine Grid; `PostGlobals` layout/contents; naga validation of `post.wgsl` + `cad.wgsl`; local desktop run through the full chain without wgpu validation errors. **Not met yet:** screenshot fixtures vs Tau Windows and measured pass tolerances (no Tau capture available) |
| 3.4 (done; pixel acceptance open) | 3 | Perspective camera parity (fov/near/far), PMREM-equivalent prefiltering, buffer chunking/instancing, async meshing | 69 viewer tests: `camera.rs` (7 tests: fov bounds, span/distance round trip, orthographic frustum/distance, clip planes with Tau floor, perspective/orthographic fit, up resolution), forward-depth round trips, view resolution (near/far depth mapping, 60° default / 0 orthographic), chunked buffers, async mesh cache (2 tests); naga validation of all four shaders. **Boundary decision:** PMREM prefiltering stays the analytic softbox + GGX split-sum substitute; instancing is only used by the key-atlas bake; no Tau Windows pixel comparison (same open item as 3.3) |
| 4.1 (code done; UI screenshots open) | 4 | Design tokens, typography, icons, dock system, home/workspace/settings windows per `ui-parity.json` | 50 desktop tests: token ladders/radii/hues match `tokens.css` (5 theme tests), every named icon has geometry, pane registry + display preferences round-trip/validate/legacy defaults; Home, Settings (4 tabs), icon top bar/panes/status bar, Ctrl+X/Ctrl+F/Ctrl+D panes implemented in `main.rs`; local desktop smoke run 20 s without panic. Remaining windows/panes listed under Phase 4 "Missing" |
| 5.1 (done) | 5 | Agent Host + provider abstraction + tool registry with Tau's tool names and execution modes; code editing tools; evaluation/screenshot feedback | 38 agent tests: registry (30 tools/modes, capability filtering), scheduler, scripted-provider tool loop (multi-step, concurrent shared calls, sequential after message, errors/unknown tools, limits), sandboxed file tools, skills, GeoSpec, workbench payloads, shell, MCP; desktop `OpenAiProvider` + `DesktopTools` (4 tests: capability offering, file/parameter/evaluate, STEP/STL export, GeoSpec/skills/todos/questions). **Not done:** screenshot tool, UI-thread tools |
| 5.2 (done; subset noted) | 5 | Skills, MCP, GeoSpec validation/auto-repair, todos/questions/machine/shell tools | Skills discovery/resolve, MCP stdio server (initialize/ping/tools-list/tools-call), GeoSpec subset validation/repair/compare, todos/questions validators, opt-in shell; `agent-tool-mapping.json` updated per tool. **Boundary:** machines/jobs, web, install_packages not offered; GeoSpec is a JSON subset, not Tau's TypeScript runner |
| 6.1 (partial, gaps listed) | 6 | Close remaining feature gaps from parity inventories | Torus/rotate/scale (geometry + project bindings + cadrum/OCCT tests), binary STL export (`PreviewMesh::write_stl_binary`, CLI `--stl`, agent `export_model`), project parameters wired into native builds (`TESSERA_PARAM_*`, desktop test). Remaining gaps stay recorded in `feature-parity.json` / `cadrum-api-audit.md` (not waived) |
| 7.1 (local verified; CI run open) | 7 | Windows Release CI verification, standalone EXE smoke test, perf + regression suites | 6 CLI tests (integration + perf), `docs/PERF_BASELINE.md` with measured release timings, workflow release smoke step, local release build + EXE smoke. **Open:** GitHub Actions run URL, screenshot regression |

Next batch: **4.2 / 6.2** depending on priority — finish the remaining Tau windows/panes and component
library from `ui-parity.json`, or continue gap closure in `feature-parity.json` (rpc, machines/jobs,
kinematics, plugins, half-space/clean/align/offset kernel ops, GLB export, screenshots). The 3.3/3.4
pixel acceptance (screenshot fixtures vs Tau Windows, pass tolerances) and the 4.1 UI screenshot
comparison remain open until Tau captures are available in the workspace.
