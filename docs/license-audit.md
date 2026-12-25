# License audit

Audit date: 2026-12-25. Baseline: Tau `6b9cfc2f2b6532649c9c4aa35649d047288e6999`, cadrum `b5cf04cddd86205dc74a472d78957ff711dfcd3b`.

This is an engineering inventory, not legal advice. Re-check before any public binary release.

## Components

| Component | License | How Tessera uses it | Obligations / status |
| --- | --- | --- | --- |
| Tessera | AGPL-3.0-only (`LICENSE` unchanged) | All original Tessera code | Source availability for network use/distribution; keep `LICENSE` |
| Tau (https://github.com/taucad/tau) | Apache-2.0 (`license`, `NOTICE`) | Render profile constants and algorithms re-expressed in Rust (`packages/viewer/src/{profile,environment,tonemap,gpu}.rs`, `cad.wgsl`); tool names/modes and UI inventories in `docs/*.json` | Apache-2.0 §4: keep copyright/attribution notices, state changes, ship a NOTICE copy. Attribution added in root `NOTICE`. No Tau source files, prompts, icons, fonts, textures or shaders have been copied verbatim. |
| cadrum | MIT (`LICENSE`) | Kernel dependency pinned by git rev (`source` feature, OCCT 8.0.2) | Include copyright + permission notice in distributions; also ships OCCT |
| Open CASCADE Technology (OCCT 8.0.2) | LGPL-2.1 with OCCT exception | Prebuilt archive consumed by cadrum build | Ship OCCT license and exception text; keep ability to replace the library; confirm with cadrum's distribution notes |
| Three.js `NeutralToneMapping` | MIT (algorithm from Khronos PBR Neutral) | Formula re-implemented in `tonemap.rs` and `cad.wgsl` | Attribution note in `NOTICE`; formula itself is a Khronos specification |
| Rust crates (egui/eframe/wgpu/winit/serde/reqwest/naga/...) | Mostly MIT or Apache-2.0 (some dual) | Cargo dependencies | Produce third-party license inventory before release (e.g. `cargo about`/`cargo deny`); not yet generated |

## Assets and copied material

- No Tau fonts, icons, textures (including `matcap-*.png`), shaders, prompts or generated corpora exist in Tessera.
- `docs/render-baseline.json` reproduces numeric profile values and colour stops from Tau's Apache-2.0 source
  as data; it is covered by the same Tau attribution.
- `apps/desktop/src/agent_sdk.txt` is Tessera's own SDK reference text; confirm authorship/provenance before
  release if it grows beyond the current handwritten API summary.
- `examples/native-model` and `agent_sdk.txt` describe cadrum APIs; cadrum's own MIT/OCCT notices apply to
  any copied documentation.

## Follow-ups

1. Add the MIT text of cadrum and the OCCT LGPL/exception text to release artifacts (batch 7.1).
2. Generate a third-party Rust dependency license inventory in CI.
3. Keep `NOTICE` in sync whenever a new file is ported from Tau; add a header to each ported file naming the
   Tau source path and commit.
