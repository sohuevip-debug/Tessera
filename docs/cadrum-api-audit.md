# cadrum API audit

cadrum baseline: `b5cf04cddd86205dc74a472d78957ff711dfcd3b` (0.9.3, OCCT 8.0.2).
Tessera's only kernel adapter is `packages/plugins/cadrum` (`lib.rs`, `sdk.rs`).
Source inspected: `D:/navifuse/cadrum/src/{inherent.rs,traits.rs,common/mesh.rs,common/color.rs}`.

## Used by Tessera today

| cadrum API | Where |
| --- | --- |
| `Solid::cube`, `Solid::cylinder`, `Solid::sphere`, `Solid::cone` | `sdk.rs` primitive constructors; all reachable from `ShapeSpec` |
| `Solid::extrude`, `Solid::revolve` | `sdk.rs`; reachable from `ShapeSpec::Extrude` / `Revolve` |
| `Solid::fillet_edges`, `Solid::chamfer_edges` | `sdk.rs` by exact edge ID selection; reachable via `ShapeSpec::Fillet` / `Chamfer` |
| `Solid::boolean_build` | `sdk.rs` union / difference / intersection clause tables; reachable via `ShapeSpec::Union` / `Difference` / `Intersection` |
| `Solid::loft`, `Solid::sweep`, `Solid::shell` | `sdk.rs`; reachable via `ShapeSpec::Loft` / `Sweep` / `Shell` |
| `Solid::translate`, `Solid::mirror` | `sdk.rs`; reachable via `ShapeSpec::Translate` / `Mirror` |
| `Solid::torus`, `Solid::rotate`, `Solid::scale` | `sdk.rs` (`torus`, `rotate`, `scale`); reachable via `ShapeSpec::Torus` / `Rotate` / `Scale` (batch 6.1) |
| `Solid::mesh` | `sdk.rs::preview_many` — once per solid with the request's `Tessellation`; streams merged, no double meshing |
| `Tessellation { deflection_linear, deflection_angular, relative_linear }` | `sdk::tessellation`; exposed as `tessera_geometry::TessellationQuality` on `ModelDefinition` (validated, fingerprinted) |
| `Solid::volume`, `Solid::area`, `Solid::id` | `geometry_summary`, `solid_summaries` |
| `Solid::bounding_box`, `Solid::center`, `Solid::inertia` | `geometry_summary`: aggregate bbox, volume-weighted COM, world-origin inertia tensor sum |
| `Solid::iter_face`, `Solid::iter_edge` | exact face/edge IDs for summaries and selection |
| `Solid::write_step`, `Solid::write_brep`, `Solid::read_brep`, `Solid::read_step` | CLI/desktop export and import (BREP + STEP), snapshot cache, tests |
| `Solid::color`, `Solid::colormap_mut`, `Solid::colormap` | tests and imported coloured solids; `Mesh::colormap` carried into `PreviewMesh.face_materials` |
| `Edge::line` | `sdk::polygon` |
| `Frame` | `sdk::sweep` signature |
| `Mesh` fields `vertices`, `normals`, `indices`, `face_ids`, `edges`, `colormap` | `PreviewMesh` (colormap → per-face `FaceMaterial` with `Color::to_linear`) |
| `DVec3`, `Color`, `Color::to_linear` | coordinates and sRGB → linear material colours |

## Not used yet (available in cadrum)

- Solid: `half_space`, `sew`, `offset`, `bspline`, `clean`, `color_clear`, `contains`,
  `rotate_x/y/z`, `align_x/y/z`, `shallow`, `iter_history`, `write_multiview_png`,
  `write_step` with non-default `Step` options, `read_step_assembly`, `boolean_build` with more than
  two operands, `Solid::mesh` on the whole set at once.
- Edge: `circle`, `ellipse_arc`, `arc_3pts`, `bspline`, `helix`, `polygon`, `shallow`, `translate`,
  `rotate`, `rotate_x/y/z`, `align_x/y/z`, `scale`, `mirror`, `start_point`, `end_point`,
  `start_tangent`, `end_tangent`, `approximation_segments`, `project`, `precision_distance`, `is_loop`.
- Face: `Face::face(surface, profile)`, `area`, `surface`, `center`, `project`, `iter_edge`.

## Gaps and follow-ups

1. cadrum's colormap stores colour only; per-face roughness/metalness authored in a model need either a
   cadrum material API or a Tessera-side material table in the project. Until then painted faces use
   Tau's default roughness 0.5 / metalness 0.0.
2. Torus/rotate/scale and binary STL export landed in batch 6.1. Still unused: half_space, `contains`,
   `clean`, align, sew/offset/bspline, STEP assembly import, GLB export — wire them when a parity batch
   needs them.
3. No missing OCCT capability has been confirmed yet. When one appears, add a minimal wrapper in
   cadrum first (no OCCT calls in Tessera crates, no STEP as an internal bus).
