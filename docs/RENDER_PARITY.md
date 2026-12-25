# Tau renderer migration

Source: Tau baseline `6b9cfc2f2b6532649c9c4aa35649d047288e6999`.
Machine-readable baseline: `docs/render-baseline.json` (kept in sync with `packages/viewer/src/profile.rs` by a test).

## Source of truth read from Tau

- `libs/types/src/constants/viewer-render-profile.constants.ts` — profile literals, softbox studio,
  `resolveViewerEnvironmentCards`, `evaluateViewerStudioRadiance`.
- `packages/viewer/src/graphics/three/stage-options.ts` — fit margin 0.1, rotation side -pi/4, vertical pi/6.
- `packages/viewer/src/graphics/three/post-processing-settings.ts` — AO and post-processing settings.
- `packages/viewer/src/graphics/three/utils/lights.utils.ts` — ambient/headlamp/environment wiring,
  `bakeStudioEnvironmentEquirect`, camera-locked environment rotation, headlamp transform.
- `packages/viewer/src/graphics/three/react/lights.tsx` — ambient 0.1, directional headlamp 1.5,
  environment intensity 1.0, dark-mode `lightIntensityScale`/`ambientBoost`, key-light studio share.
- `packages/viewer/src/graphics/three/ground/backdrop.ts` — four-stop display-sRGB gradient, stop
  padding, 1/255 interleaved-gradient-noise dither, screen-space uv.
- `packages/viewer/src/graphics/three/materials/brep-table-presenter.node.ts` — Tau's B-Rep material
  is a table-driven `MeshStandardNodeMaterial` reading per-face colour/roughness/metalness.
- `packages/viewer/src/graphics/three/materials/brep-table-wgsl.ts` — face-table defaults:
  `tau_brep_color` = linear grey 0.7, `tau_brep_surface` = (roughness 0.5, metallic 0.0).
- `packages/viewer/src/graphics/three/ground/ground-frame.ts` + `ground-golden.fixture.json` — floor
  basis, light samples, key shears, cone, frame resolution, atlas fit, elevation fade.
- `packages/viewer/src/graphics/three/ground/ground-shadow-bake.ts`,
  `ground-shadow-composite.ts`, `ground-occlusion.ts` — area/contact bakes, composite floor quad and
  floor-light halo, ground occlusion light.
- `packages/viewer/src/graphics/three/ground/ground-self-shadow.ts` — world-fixed key light, height
  atlas, visibility sampling, studio share (`apply`).
- `packages/viewer/src/graphics/three/utils/lights.utils.ts` — `applyLightingForCamera` studio share
  scaling of headlamp/environment; `react/lights.tsx` — `level` and key wiring.
- `packages/viewer/src/graphics/three/ground/ground-light-pool.ts` + profile
  `emission.lights.maxLights`, `presentations.lightsOn.floorPool` — constants recorded only (no emitter
  lights in Tessera models yet).
- `packages/viewer/src/graphics/three/gtao-node.ts`, `ao-denoise.ts`, `ao-normal.ts`,
  `gtao-depth-camera.ts`, `gtao-log-depth.ts` — GTAO (three r184 with XeGTAO smooth falloff), magic-square
  noise, joint-bilateral denoise, guided upsample, octahedral normal codec, forward depth camera adapter.
- `packages/viewer/src/graphics/three/fxaa.ts` — viewport FXAA 3.11 (pmndrs port, 6 search steps).
- `packages/viewer/src/graphics/three/post-processing-webgpu.tsx`, `page-background-output.ts` —
  composition order (GTAO -> denoise -> upsample -> AO stage/display mode -> Neutral tone map -> page
  backdrop restore -> FXAA -> overlay), `defaultPostProcessingSettings`, AO display modes.
- `packages/viewer/src/graphics/three/grid.tsx`, `utils/infinite-grid-frame.ts`,
  `materials/infinite-grid-material.node.ts`, `overlay-colors.constants.ts`,
  `machines/graphics.machine.ts::calculateGridSizes` — infinite grid decade sizing, phases, proxy fade,
  Pristine Grid, tint/opacity, sRGB-over-page blend.
- `packages/viewer/src/graphics/three/materials/gltf-edges.ts`, `line2.material.ts`,
  `model-component-appearance.ts` — 1 CSS px fat edges, selected/hover colour `0xffd54a`, no surface
  tinting for selection.
- `libs/types/src/constants/viewer-render-profile.constants.ts` — AO radius resolvers
  (`resolveViewerAoRadiusCssPixels` / `resolveViewerAoWorldRadius`), `aoDenoiseDepthTolerance`,
  `gtaoFalloffEndRatio`, `gtaoFalloffRange`, `gtaoSamples`, `aoResolutionScale`.
- `packages/camera/src/camera-domain.ts` — fov bounds (0 = orthographic, default 60, max 179), vertical
  span/distance conversions, orthographic frustum and camera distance, `clipPlanesForCameraBounds`,
  `frameCameraBounds`, `resolveCameraFrame`, `resolveCameraUp`, near-clip fraction 0.01.

## Implemented (batches 3.1, 2.3, 3.2, 3.3 and 3.4)

Rust ports (unit-tested on CPU):

- `packages/viewer/src/profile.rs` — every profile literal: tone mapping, exposure, ambient, environment,
  headlamp, softbox surround and seven cards, backdrop stops and dither, light/dark colour schemes,
  edge width, stage fit margin and rotation, AO, ground and key-light constants, face-table default
  material (`DEFAULT_MATERIAL` = linear grey 0.7, roughness 0.5, metalness 0.0), sRGB helpers, headlamp
  view direction, backdrop interpolation.
- `packages/viewer/src/environment.rs` — card frame resolution (`resolveViewerEnvironmentCards` port),
  analytic softbox radiance (`evaluateViewerStudioRadiance` port), SH l<=4 irradiance projection and
  evaluation, cosine-lobe convolution factors, validated against upstream reference values and direct
  hemisphere quadrature.
- `packages/viewer/src/tonemap.rs` — Khronos PBR Neutral (Three.js `NeutralToneMapping`) with exposure,
  sRGB transfer functions, display encoding; checked against reference values.
- `packages/viewer/src/ground.rs` — port of `ground-frame.ts` (basis, bounds projection, cone, frame
  resolution, `groundSamples`, `keyLightShears`, `widenKeyExtent`, `keyAtlasFit`, `groundElevationFade`),
  `KeyLight.apply` studio share, ground occlusion factor, floor-light sigma / composite quad, blur
  kernel and the composite's linear alpha hand-off. Tested against Tau's `ground-golden.fixture.json`
  (cutterDesktop full, cutterMobile coarse, vaseDesktop full), shear/layer order, key-sample sharing
  (odd samples take key shears), atlas fit containment, occlusion and alpha hand-off.
- `packages/viewer/src/ao.rs` (batch 3.3) — CPU reference for GTAO and post settings: `PostSettings`
  defaults (AO on, radius `'model'`, display stage, intensity 0.75, distance falloff 0.5, combined,
  FXAA on), `AoRadiusSetting` / `AoRadiusFrame` / `AoPass` resolution (model fraction clamped between
  4 device px and 4% of the viewport diagonal; viewport 1% of diagonal; fixed CSS px), forward-depth
  `view_from_depth` / `project_view` round-trip, XeGTAO `falloff_weight`, slice horizon integral,
  octahedral normal encode/decode, 5x5 magic square and noise texels.
- `packages/viewer/src/fxaa.rs` (batch 3.3) — CPU port of Tau's FXAA 3.11 (`LinearImage`, Rec.709
  luminance, 6-step search with qualities 1.5/2/4/8, subpixel term 0.75) with tests on uniform,
  low-contrast, edge and bilinear cases.
- `packages/viewer/src/grid.rs` (batch 3.3) — CPU reference for the infinite grid: decade rule
  (`base = span / 3`, large = 10^e or 5*10^e at mantissa sqrt(10)), `grid_tint` (light 0xb9b9b9, dark
  0x585858, high-contrast 0x000000/0xffffff, opacity 0.3 / 0.7), `GridFrame` (sizes, XZ phases,
  grid distance = 20 spans, centre, plane offset, fade band), Pristine Grid intensity and proxy fade.
- `packages/viewer/src/profile.rs` — added `EDGE_SELECTED_COLOR = 0xffd54a`, `ao_denoise::*`
  (grazing fade 0.03/0.12, 13-tap stencil radius 2, normal power 8, epsilon 1e-4) and `fxaa::*`
  (6 search steps, thresholds 0.0312/0.125, subpixel quality 0.75, Rec.709 luma).
- `packages/viewer/src/camera.rs` (batch 3.4) — port of Tau `camera-domain.ts`: `Bounds`, `Projection`,
  `CameraView`, `CameraFrame`, `Frustum`, `ClipPlanes`, `validate_vertical_field_of_view`,
  `perspective_vertical_span`, `perspective_distance_for_vertical_span`,
  `orthographic_frustum_for_vertical_span`, `orthographic_camera_distance`,
  `clip_planes_for_camera_bounds`, `frame_camera_bounds`, `resolve_camera_frame`, `resolve_camera_up`.
  7 tests cover fov bounds, span/distance round trips, orthographic frustum/distance, clip-plane floor,
  perspective per-corner fit, orthographic aspect fit + frustum, and up-vector fallback.
- `packages/viewer/src/mesh.rs` (batch 3.4) — async mesh/stream cache: `BuiltMesh`, `Inputs`, mesh
  fingerprint (solid id, volume, vertex/index/edge counts, first/last vertex/normal/index/face id),
  `state_key`, `MeshCache::resolve` (synchronous first build, worker-thread rebuild on state change while
  keeping the previous streams until the matching key returns), `pending()`.

wgpu/WGSL (`packages/viewer/src/gpu.rs`, `cad.wgsl`, `post.wgsl`):

- One uniform block: camera, theme-scaled lighting, headlamp direction, default material, scheme edge
  colour, backdrop stops, softbox cards, irradiance SH, ground/key-light state.
- Per-face material table: `PreviewMesh.face_materials` carries the kernel colormap (sRGB converted to
  linear RGB) as `FaceMaterial { base_color, roughness, metalness }`; the viewer expands each visible
  triangle into vertices with that face's material (48-byte vertex: position, normal, selected,
  base colour, roughness, metalness). Faces without an authored material use `FaceMaterial::DEFAULT`
  (Tau's face-table default). cadrum's colormap has colour only, so authored faces currently use the
  default roughness/metalness.
- Scene pass (single-sample MRT, `cad.wgsl`): linear `Rgba16Float` radiance + `Rgba8Unorm` octahedral
  view-space normal (zero reserved for cleared background) + forward `[0,1]` `Depth32Float` (>= 1 is
  background). Backdrop gradient + 1/255 dither is written linear; solids output GGX headlamp + SH
  diffuse IBL + split-sum specular IBL + key light, no selection tint (Tau tints edges, not surfaces);
  ground composite blends linear colour + alpha. `cad.wgsl::shade` returns `SceneOut { color, normal }`.
- Post chain (`post.wgsl`, one group(0) layout; passes bind 1x1 dummies for textures they write):
  - half-res GTAO (`fs_gtao`): 5x5 magic-square noise, 3 directions x 6 steps, XeGTAO smooth
    distance falloff (`falloffEnd` 22, `falloffRange` 0.8), `pow(ao, intensity)`; background -> 1.
  - half-res joint-bilateral denoise (`fs_ao_denoise`): 13 taps on `(x+y)%2==0`, plane-distance
    weight with `depthPhi = radius * 0.1`, normal power 8.
  - full-res composite (`fs_composite`): depth/normal-guided 2x2 AO upsample with nearest fallback and
    grazing fade (0.03..0.12), display modes combined / ao / no-ao, AO stage before or after Neutral
    tone mapping (exposure), and Tau's page-backdrop restore where scene depth is clear (the backdrop
    is shown un-tonemapped; depth-less ground shading survives as the offset from the tone-mapped
    backdrop).
  - FXAA (`fs_fxaa`): 6-step search on the tone-mapped composed image; `PostSettings.fxaa == false`
    skips the pass and composites straight into the final target.
  - overlay pass on the FXAA result with scene depth: infinite grid (`vs_grid`/`fs_grid`, Pristine
    Grid, decade sizes, phases, radial fade, theme tint, sRGB-over-page blend, depth bias) and
    1 CSS px screen-space expanded edges (`vs_edge`/`fs_edge`, coverage AA, base edges then selected
    edges in `0xffd54a` so they win depth ties).
  - present (`fs_present_srgb` / `fs_present_unorm`): full-screen blit of the final linear image into
    egui's target, hardware sRGB or manual OETF.
- Perspective/orthographic projection parity (batch 3.4): `ViewerState.field_of_view` (default 60, `0` =
  orthographic, valid 0..=179) feeds `frame_camera_bounds` + `resolve_camera_frame`; the resolved frame
  yields one coefficient set shared by the shaders, GTAO reconstruction and CPU picking:
  `projection = [scale_x, scale_y, depth_constant, 1/distance]`,
  `depth = [depth_scale, near, far, 0]`, `q = rotate(p - center)`, `w = 1 - q.z * projection.w`,
  `ndc = (q.xy * projection.xy + pan * w) / w`, forward depth `d = depth_constant - depth_scale * q.z / w`
  (derived from Tau's perspective/orthographic depth mapping with near/far from the clip-plane solve);
  `projection.z` is the depth constant and `projection.w` is 1/distance (0 for orthographic). `Globals`
  and `PostGlobals` carry the extra `depth: vec4<f32>` (scale, near, far, grid flag); `ao.rs`
  `view_from_depth`/`project_view` invert the same mapping; CPU picking uses perspective-correct
  barycentrics and compares forward depth (smaller = nearer).
- GPU buffer chunking (batch 3.4): `GpuChunks` uploads solid vertices in 65,536-vertex chunks and edge
  corners in 16,384-corner chunks (power-of-two capacity, capped by `max_buffer_size`), and scene, edge
  overlay and area/contact/key bakes draw per chunk.
- Async mesh/stream building (`mesh.rs`): first build synchronous, later hidden/selection/edge-state
  changes build on a worker thread and are adopted only when the key still matches, keeping the previous
  streams meanwhile.
- Grid visibility flag in `PostGlobals.depth.w` (desktop View menu / Display settings).
- Persistent vertex/edge/ground buffers, CPU face-ID picking, hidden-face filtering, navigation triad,
  egui fallback backdrop for the empty viewport.
- `cad.wgsl`, `post.wgsl`, `ground_bake.wgsl` and `ground_blur.wgsl` are parsed and validated by `naga`
  in a unit test; `PostGlobals` layout and contents are unit-tested.

## Pending (no visual parity claim)

- Screenshot regression against Tau Windows captures (none exists in this workspace). Batch 3.3 has
  CPU reference tests, naga validation and a local desktop smoke run without wgpu validation errors, but
  pixels have not been compared with Tau and pass tolerances are unmeasured.
- PMREM-equivalent prefiltering: Tessera evaluates the analytic softbox directly (16 specular samples with
  a per-pixel rotation) instead of baking an equirectangular map and filtering it; noise/energy differences
  versus Tau must be measured before claiming parity.
- Post-processing inputs Tessera does not produce yet: emission MRT (Tau lifts AO by emitted share and
  screen-blends bloom/glow after the page restore), transmission; no matcap mode; no section clip.
- Hover/emphasis channel: selected component edges are tinted yellow, but hover highlight and any
  per-component emphasis beyond selection are not wired into the viewer UI.
- Authored per-face roughness/metalness: cadrum's colormap carries colour only, so the material table
  currently stores Tau's default roughness (0.5) and metalness (0.0) for every painted face.
- Perspective camera parameters are implemented (batch 3.4); remaining camera gaps are UI-side only
  (no orbit target drag beyond pan/zoom, no per-view saved camera state).
- Instancing: only the key-atlas bake draws instances; solids/edges use chunked draws. No PMREM mip
  prefiltering (analytic softbox + GGX split-sum is the recorded substitute).
- Ground specifics not yet at parity:
  - the caster is the drawn triangles, not simplified towards Tau's 16k-triangle budget
    (`simplifyGroundCaster` clustering is not ported);
  - Tessera's stage has +Y up on screen in the +Z front view, so the ground uses `groundBasis('y')`
    instead of Tau's default `'z'`;
  - render tier is chosen from the adapter (discrete GPU -> full, otherwise coarse) rather than pointer
    type; full tier allocates a 4096x3072 key atlas (Rgba16Float) plus depth;
  - area/contact bakes draw with cull mode none (the depth-layer scheme counts each sample once
    regardless of winding);
  - the emissive "lights on" floor light pool (`ground-light-pool.ts`) is not drawn: Tessera models have
    no emitter lights yet, and only its profile constants are recorded;
  - the key visibility is evaluated for the 12-sample atlas in a single loop per fragment (Tau splits
    tiles across frames only for fields, which Tessera does not have).
- The desktop host now runs eframe's egui pass single-sample without a depth buffer (the viewer's own
  passes are single-sample off-screen targets; egui anti-aliases shapes by feathering). This removed the
  earlier `multisampling: 4` / `depth_buffer: 32` options so the present blit pipeline matches the pass.

## Verification

- `cargo test -p tessera-viewer`: 69 tests (profile literals, baseline JSON sync incl. floorPool/maxLights,
  default material vs `FaceMaterial::DEFAULT`, environment radiance reference values, resolved card frames,
  SH orthonormality, cosine convolution factors, SH irradiance vs direct quadrature, neutral tone mapping
  reference values, sRGB roundtrip, uniform layout incl. ground/key/post fields, ground/key/post uniform
  contents and studio share, vertex/edge layouts and strides, per-face material expansion in GPU vertices,
  ground-frame golden values, key shears/fit/share, occlusion, composite alpha, AO radius resolution and
  defaults, view/projection round-trip, XeGTAO falloff and horizon integral, octahedral normal codec,
  magic-square noise, FXAA CPU reference, grid decade/tint/frame/Pristine-Grid/proxy-fade, WGSL validation
  of `cad.wgsl`, `post.wgsl`, `ground_bake.wgsl` and `ground_blur.wgsl`, camera/navigation, camera domain
  (7), forward-depth view/projection round trips for ortho and perspective, resolved-view depth mapping
  and 60°/0 fov defaults, async mesh cache (2)).
- `cargo test --workspace`: 223 tests passing (agent 38, cadrum 23, cli 6, desktop 52, geometry 11,
  project 9, runtime 15, viewer 69).
- Local desktop smoke run (debug build, 20 s, default project built at start-up): the viewer rendered
  through scene MRT -> GTAO -> denoise -> composite -> FXAA -> overlay -> present with perspective camera
  defaults, chunked buffers and the new Home/Settings UI, without a wgpu validation error or panic; pixels
  were not compared with Tau.
