//! Native OCCT / cadrum plugin. Holds the precise B-Rep; tessellation is for drawing only.
pub mod sdk;
use std::io::Write;
use cadrum::{DVec3, Edge, Solid};
use tessera_geometry::{ModelDefinition, PreviewMesh, ShapeSpec, TessellationQuality};
use tessera_runtime::{GeometryKernel, KernelPlugin};

#[derive(Default)]
pub struct CadrumKernel {
    solids: Vec<Solid>,
    /// Display tessellation quality for previews (never changes the exact B-Rep).
    tessellation: TessellationQuality,
}

/// The cadrum kernel as a runtime plugin (registered first in Tessera's kernel registry).
pub fn plugin() -> KernelPlugin {
    KernelPlugin { id: "cadrum-occt", name: "cadrum / OCCT 8.0.2", create: || Box::new(CadrumKernel::default()) }
}

impl CadrumKernel {
    /// Adopt an exact native solid without STEP conversion.
    pub fn adopt(&mut self, shape: Solid) -> Result<PreviewMesh, String> {
        self.solids.clear();
        self.adopt_many(vec![shape])
    }
    pub fn adopt_many(&mut self, shapes: Vec<Solid>) -> Result<PreviewMesh, String> {
        self.solids.clear();
        let mesh = sdk::preview_many(&shapes, self.tessellation)?;
        self.solids = shapes;
        Ok(mesh)
    }
    pub fn load_brep(&mut self, reader: &mut impl std::io::Read) -> Result<PreviewMesh, String> {
        self.solids.clear();
        let solids = Solid::read_brep(reader).map_err(|e| e.to_string())?;
        self.adopt_many(solids)
    }
}

fn polygon_xy(points: &[[f64; 2]]) -> Result<Vec<Edge>, String> {
    let points: Vec<DVec3> = points.iter().map(|p| DVec3::new(p[0], p[1], 0.0)).collect();
    sdk::polygon(&points)
}

fn polygon_xz(points: &[[f64; 2]]) -> Result<Vec<Edge>, String> {
    let points: Vec<DVec3> = points.iter().map(|p| DVec3::new(p[0], 0.0, p[1])).collect();
    sdk::polygon(&points)
}

fn edge_ids_by_index(solid: &Solid, indices: &[u32]) -> Result<Vec<u64>, String> {
    let ids: Vec<u64> = solid.iter_edge().map(|edge| edge.id()).collect();
    indices
        .iter()
        .map(|&index| ids.get(index as usize).copied().ok_or_else(|| format!("Edge index {index} is out of range (0..{})", ids.len())))
        .collect()
}

fn face_ids_by_index(solid: &Solid, indices: &[u32]) -> Result<Vec<u64>, String> {
    let ids: Vec<u64> = solid.iter_face().map(|face| face.id()).collect();
    indices
        .iter()
        .map(|&index| ids.get(index as usize).copied().ok_or_else(|| format!("Face index {index} is out of range (0..{})", ids.len())))
        .collect()
}

/// Build the solids for a shape spec. Boolean operands must each yield a single solid.
fn build_spec(spec: &ShapeSpec) -> Result<Vec<Solid>, String> {
    match spec {
        ShapeSpec::Box { length, width, height } => Ok(vec![sdk::box_solid(*length, *width, *height)?]),
        ShapeSpec::Cylinder { radius, height } => Ok(vec![sdk::cylinder(*radius, *height)?]),
        ShapeSpec::Sphere { radius } => Ok(vec![sdk::sphere(*radius)?]),
        ShapeSpec::Cone { bottom_radius, top_radius, height } => Ok(vec![sdk::cone(*bottom_radius, *top_radius, *height)?]),
        ShapeSpec::Extrude { points, height } => {
            let profile = polygon_xy(points)?;
            Ok(vec![sdk::extrude(&profile, DVec3::Z * *height)?])
        }
        ShapeSpec::Revolve { points, angle_degrees } => {
            let profile = polygon_xz(points)?;
            Ok(vec![sdk::revolve(&profile, DVec3::ZERO, DVec3::Z, angle_degrees.to_radians())?])
        }
        ShapeSpec::Union { shapes } => fold_boolean(shapes, sdk::BooleanOp::Union),
        ShapeSpec::Intersection { shapes } => fold_boolean(shapes, sdk::BooleanOp::Intersection),
        ShapeSpec::Difference { base, tools } => {
            let base = build_single(base)?;
            let mut result = vec![base];
            for tool in tools {
                let tool = build_single(tool)?;
                let mut next = Vec::new();
                for solid in &result {
                    next.extend(sdk::boolean(solid, &tool, sdk::BooleanOp::Difference)?);
                }
                result = next;
            }
            Ok(result)
        }
        ShapeSpec::Fillet { base, radius, edge_indices } => {
            let solid = build_single(base)?;
            let ids = edge_ids_by_index(&solid, edge_indices)?;
            Ok(vec![sdk::fillet(&solid, *radius, &ids)?])
        }
        ShapeSpec::Chamfer { base, distance, edge_indices } => {
            let solid = build_single(base)?;
            let ids = edge_ids_by_index(&solid, edge_indices)?;
            Ok(vec![sdk::chamfer(&solid, *distance, &ids)?])
        }
        ShapeSpec::Shell { base, thickness, face_indices } => {
            let solid = build_single(base)?;
            let ids = face_ids_by_index(&solid, face_indices)?;
            Ok(vec![sdk::shell(&solid, *thickness, &ids)?])
        }
        ShapeSpec::Translate { base, offset } => {
            let offset = DVec3::new(offset[0], offset[1], offset[2]);
            build_spec(base)?.into_iter().map(|solid| sdk::translate(solid, offset)).collect()
        }
        ShapeSpec::Mirror { base, plane_origin, plane_normal } => {
            let origin = DVec3::new(plane_origin[0], plane_origin[1], plane_origin[2]);
            let normal = DVec3::new(plane_normal[0], plane_normal[1], plane_normal[2]);
            build_spec(base)?.iter().map(|solid| sdk::mirror(solid, origin, normal)).collect()
        }
        ShapeSpec::Loft { sections, ruled } => {
            let mut profiles = Vec::with_capacity(sections.len());
            for section in sections {
                let points: Vec<DVec3> = section.iter().map(|p| DVec3::new(p[0], p[1], p[2])).collect();
                profiles.push(sdk::polygon(&points)?);
            }
            Ok(vec![sdk::loft(&profiles, *ruled)?])
        }
        ShapeSpec::Sweep { profile, spine } => {
            let profile = polygon_xy(profile)?;
            let spine: Vec<Edge> = spine
                .windows(2)
                .map(|pair| Edge::line(DVec3::new(pair[0][0], pair[0][1], pair[0][2]), DVec3::new(pair[1][0], pair[1][1], pair[1][2])).map_err(|e| e.to_string()))
                .collect::<Result<_, String>>()?;
            Ok(vec![sdk::sweep(&profile, &spine, cadrum::Frame::Fixed)?])
        }
        ShapeSpec::Torus { major_radius, minor_radius } => Ok(vec![sdk::torus(*major_radius, *minor_radius)?]),
        ShapeSpec::Rotate { base, axis_origin, axis_direction, angle_degrees } => {
            let origin = DVec3::new(axis_origin[0], axis_origin[1], axis_origin[2]);
            let direction = DVec3::new(axis_direction[0], axis_direction[1], axis_direction[2]);
            let angle = angle_degrees.to_radians();
            build_spec(base)?.into_iter().map(|solid| sdk::rotate(solid, origin, direction, angle)).collect()
        }
        ShapeSpec::Scale { base, center, factor } => {
            let center = DVec3::new(center[0], center[1], center[2]);
            build_spec(base)?.iter().map(|solid| sdk::scale(solid, center, *factor)).collect()
        }
    }
}

fn build_single(spec: &ShapeSpec) -> Result<Solid, String> {
    let mut solids = build_spec(spec)?;
    if solids.len() != 1 {
        return Err("This operation requires an operand that evaluates to a single solid".into());
    }
    Ok(solids.remove(0))
}

fn fold_boolean(shapes: &[ShapeSpec], op: sdk::BooleanOp) -> Result<Vec<Solid>, String> {
    let mut iter = shapes.iter();
    let first = iter.next().ok_or("Boolean requires at least two shapes")?;
    let mut result = build_spec(first)?;
    for shape in iter {
        if result.len() != 1 {
            return Err("Boolean operand set produced disconnected solids; split the operation".into());
        }
        let operand = build_single(shape)?;
        result = sdk::boolean(&result[0], &operand, op)?;
    }
    Ok(result)
}

impl GeometryKernel for CadrumKernel {
    fn solid_summaries(&self) -> Vec<tessera_runtime::SolidSummary> {
        self.solids
            .iter()
            .map(|s| tessera_runtime::SolidSummary {
                id: s.id(),
                volume_mm3: s.volume(),
                face_ids: s.iter_face().map(|f| f.id()).collect(),
                edge_ids: s.iter_edge().map(|e| e.id()).collect(),
            })
            .collect()
    }
    fn geometry_summary(&self) -> Option<tessera_runtime::GeometrySummary> {
        if self.solids.is_empty() {
            return None;
        }
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        let mut moment = [0.0_f64; 3];
        let mut inertia = [[0.0_f64; 3]; 3];
        let mut total_volume = 0.0;
        for solid in &self.solids {
            let volume = solid.volume();
            let [min, max] = solid.bounding_box();
            for axis in 0..3 {
                low[axis] = low[axis].min(min[axis]);
                high[axis] = high[axis].max(max[axis]);
            }
            let center = solid.center();
            for axis in 0..3 {
                moment[axis] += volume * center[axis];
            }
            // cadrum's inertia is about the world origin with unit density, so tensors add directly.
            let m = solid.inertia();
            for (row, values) in inertia.iter_mut().enumerate() {
                values[0] += m.x_axis[row];
                values[1] += m.y_axis[row];
                values[2] += m.z_axis[row];
            }
            total_volume += volume;
        }
        let center_of_mass = if total_volume > 0.0 {
            [moment[0] / total_volume, moment[1] / total_volume, moment[2] / total_volume]
        } else {
            [0.0; 3]
        };
        Some(tessera_runtime::GeometrySummary {
            solids: self.solids.len(),
            volume_mm3: total_volume,
            area_mm2: self.solids.iter().map(Solid::area).sum(),
            faces: self.solids.iter().map(|s| s.iter_face().count()).sum(),
            edges: self.solids.iter().map(|s| s.iter_edge().count()).sum(),
            bounding_box: [low, high],
            center_of_mass,
            inertia_mm5: inertia,
        })
    }
    fn id(&self) -> &'static str { "cadrum-occt" }

    fn evaluate(&mut self, request: &ModelDefinition) -> Result<PreviewMesh, String> {
        // A failed build must not leave an old shape eligible for STEP export.
        self.solids.clear();
        request.validate()?;
        self.tessellation = request.tessellation;
        let solids = build_spec(&request.shape)?;
        self.adopt_many(solids)
    }

    fn export_step(&self, output: &mut dyn Write) -> Result<(), String> {
        if self.solids.is_empty() {
            return Err("No evaluated B-Rep in kernel".into());
        }
        let mut writer = output;
        Solid::write_step(self.solids.iter(), &mut writer, Default::default()).map_err(|e| e.to_string())
    }

    fn snapshot(&self) -> Result<Vec<u8>, String> {
        if self.solids.is_empty() {
            return Err("No evaluated B-Rep in kernel".into());
        }
        let mut bytes = Vec::new();
        sdk::write_brep_many(&self.solids, &mut bytes)?;
        Ok(bytes)
    }

    fn restore(&mut self, snapshot: &[u8]) -> Result<PreviewMesh, String> {
        let mut reader = snapshot;
        self.load_brep(&mut reader)
    }

    fn set_tessellation(&mut self, quality: TessellationQuality) {
        self.tessellation = quality;
    }

    fn import_brep(&mut self, reader: &mut dyn std::io::Read) -> Result<PreviewMesh, String> {
        let mut reader = reader;
        self.load_brep(&mut reader)
    }

    fn import_step(&mut self, reader: &mut dyn std::io::Read) -> Result<PreviewMesh, String> {
        self.solids.clear();
        let mut reader = reader;
        let solids = Solid::read_step(&mut reader, Default::default()).map_err(|e| e.to_string())?;
        if solids.is_empty() {
            return Err("STEP file contains no solids".into());
        }
        self.adopt_many(solids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn rect2d() -> Vec<[f64; 2]> {
        vec![[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]]
    }

    fn eval(shape: ShapeSpec) -> Result<PreviewMesh, String> {
        let mut kernel = CadrumKernel::default();
        let model = ModelDefinition { name: "test".into(), units: "mm".into(), shape, tessellation: TessellationQuality::default() };
        kernel.evaluate(&model)
    }

    #[test]
    fn real_occt_box_volume_and_step_export() {
        let mut k = CadrumKernel::default();
        let mesh = k.evaluate(&ModelDefinition::starter()).unwrap();
        assert!((mesh.volume_mm3 - 72000.0).abs() < 1e-5);
        assert_eq!(mesh.face_ids.len(), mesh.indices.len() / 3);
        let summary = k.geometry_summary().unwrap();
        assert_eq!(summary.faces, 6);
        assert_eq!(summary.edges, 12);
        assert!((summary.area_mm2 - 15840.0).abs() < 1e-5);
        let mut step = Vec::new();
        k.export_step(&mut step).unwrap();
        assert!(step.starts_with(b"ISO-10303-21"));
    }

    #[test]
    fn failed_evaluation_clears_old_brep() {
        let mut k = CadrumKernel::default();
        k.evaluate(&ModelDefinition::starter()).unwrap();
        let mut invalid = ModelDefinition::starter();
        invalid.shape = ShapeSpec::Cylinder { radius: -1.0, height: 5.0 };
        assert!(k.evaluate(&invalid).is_err());
        assert!(k.export_step(&mut Vec::new()).is_err());
    }

    #[test]
    fn primitive_volumes() {
        let sphere = eval(ShapeSpec::Sphere { radius: 2.0 }).unwrap();
        assert!((sphere.volume_mm3 - 4.0 / 3.0 * PI * 8.0).abs() < 1e-3, "sphere {}", sphere.volume_mm3);
        let cone = eval(ShapeSpec::Cone { bottom_radius: 3.0, top_radius: 1.0, height: 6.0 }).unwrap();
        let expected = PI * 6.0 / 3.0 * (9.0 + 3.0 + 1.0);
        assert!((cone.volume_mm3 - expected).abs() < 1e-3, "cone {} vs {expected}", cone.volume_mm3);
    }

    #[test]
    fn extrude_and_revolve() {
        let extrude = eval(ShapeSpec::Extrude { points: rect2d(), height: 5.0 }).unwrap();
        assert!((extrude.volume_mm3 - 1000.0).abs() < 1e-5, "extrude {}", extrude.volume_mm3);
        let revolve = eval(ShapeSpec::Revolve {
            points: vec![[2.0, 0.0], [4.0, 0.0], [4.0, 5.0], [2.0, 5.0]],
            angle_degrees: 360.0,
        })
        .unwrap();
        let expected = 60.0 * PI;
        assert!((revolve.volume_mm3 - expected).abs() < 1e-2, "revolve {} vs {expected}", revolve.volume_mm3);
    }

    #[test]
    fn boolean_union_difference_intersection() {
        let a = || ShapeSpec::Box { length: 10.0, width: 10.0, height: 10.0 };
        let b = || ShapeSpec::Translate {
            base: Box::new(ShapeSpec::Box { length: 10.0, width: 10.0, height: 10.0 }),
            offset: [5.0, 0.0, 0.0],
        };
        let union = eval(ShapeSpec::Union { shapes: vec![a(), b()] }).unwrap();
        assert!((union.volume_mm3 - 1500.0).abs() < 1e-4, "union {}", union.volume_mm3);
        let difference = eval(ShapeSpec::Difference { base: Box::new(a()), tools: vec![b()] }).unwrap();
        assert!((difference.volume_mm3 - 500.0).abs() < 1e-4, "difference {}", difference.volume_mm3);
        let intersection = eval(ShapeSpec::Intersection { shapes: vec![a(), b()] }).unwrap();
        assert!((intersection.volume_mm3 - 500.0).abs() < 1e-4, "intersection {}", intersection.volume_mm3);
        // A three-operand union accumulates left to right.
        let third = ShapeSpec::Translate {
            base: Box::new(ShapeSpec::Box { length: 10.0, width: 10.0, height: 10.0 }),
            offset: [10.0, 0.0, 0.0],
        };
        let triple = eval(ShapeSpec::Union { shapes: vec![a(), b(), third] }).unwrap();
        assert!((triple.volume_mm3 - 2000.0).abs() < 1e-4, "triple {}", triple.volume_mm3);
    }

    #[test]
    fn fillet_chamfer_and_shell_select_by_index() {
        let base = || Box::new(ShapeSpec::Box { length: 10.0, width: 10.0, height: 10.0 });
        let chamfer = eval(ShapeSpec::Chamfer { base: base(), distance: 2.0, edge_indices: vec![0] }).unwrap();
        assert!((chamfer.volume_mm3 - 980.0).abs() < 1e-3, "chamfer {}", chamfer.volume_mm3);
        let fillet = eval(ShapeSpec::Fillet { base: base(), radius: 2.0, edge_indices: vec![0] }).unwrap();
        let expected = 1000.0 - 10.0 * 4.0 * (1.0 - PI / 4.0);
        assert!((fillet.volume_mm3 - expected).abs() < 0.05, "fillet {} vs {expected}", fillet.volume_mm3);
        let shell = eval(ShapeSpec::Shell { base: base(), thickness: 1.0, face_indices: vec![0] }).unwrap();
        assert!(shell.volume_mm3 > 300.0 && shell.volume_mm3 < 600.0, "shell {}", shell.volume_mm3);
        // Out-of-range selections surface a kernel error rather than panicking.
        assert!(eval(ShapeSpec::Fillet { base: base(), radius: 1.0, edge_indices: vec![99] }).is_err());
    }

    #[test]
    fn transform_loft_and_sweep() {
        let moved = eval(ShapeSpec::Translate {
            base: Box::new(ShapeSpec::Box { length: 10.0, width: 10.0, height: 10.0 }),
            offset: [5.0, 0.0, 0.0],
        })
        .unwrap();
        assert!((moved.volume_mm3 - 1000.0).abs() < 1e-5);
        let mirrored = eval(ShapeSpec::Mirror {
            base: Box::new(ShapeSpec::Box { length: 10.0, width: 10.0, height: 10.0 }),
            plane_origin: [0.0, 0.0, 0.0],
            plane_normal: [1.0, 0.0, 0.0],
        })
        .unwrap();
        assert!((mirrored.volume_mm3 - 1000.0).abs() < 1e-5);
        let rect3 = |z: f64| vec![[0.0, 0.0, z], [10.0, 0.0, z], [10.0, 20.0, z], [0.0, 20.0, z]];
        let loft = eval(ShapeSpec::Loft { sections: vec![rect3(0.0), rect3(5.0)], ruled: false }).unwrap();
        assert!((loft.volume_mm3 - 1000.0).abs() < 1e-3, "loft {}", loft.volume_mm3);
        let sweep = eval(ShapeSpec::Sweep {
            profile: rect2d(),
            spine: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 5.0]],
        })
        .unwrap();
        assert!((sweep.volume_mm3 - 1000.0).abs() < 1e-3, "sweep {}", sweep.volume_mm3);
    }

    #[test]
    fn snapshot_restore_and_document_cache_roundtrip_exact_brep() {
        let mut runtime = tessera_runtime::DocumentRuntime::new(CadrumKernel::default());
        let request = ModelDefinition::starter();
        runtime.evaluate(&request).unwrap();
        assert_eq!(runtime.cache_len(), 1);
        runtime.evaluate(&request).unwrap();
        assert_eq!(runtime.cache_hits(), 1);
        assert!((runtime.artifact.as_ref().unwrap().volume_mm3 - 72000.0).abs() < 1e-5);
        let mut step = Vec::new();
        runtime.export_step(&mut step).unwrap();
        assert!(step.starts_with(b"ISO-10303-21"));
        // Cached evaluations of a changed request do not collide.
        let mut changed = request.clone();
        changed.shape = ShapeSpec::Sphere { radius: 3.0 };
        runtime.evaluate(&changed).unwrap();
        assert_eq!(runtime.cache_len(), 2);
        assert!((runtime.artifact.as_ref().unwrap().volume_mm3 - 4.0 / 3.0 * PI * 27.0).abs() < 1e-2);
    }

    #[test]
    fn preview_carries_face_material_table_from_colormap() {
        use tessera_geometry::FaceMaterial;
        let mut k = CadrumKernel::default();
        let solid = sdk::box_solid(10.0, 10.0, 10.0).unwrap().color("#ff8000");
        let mesh = k.adopt(solid).unwrap();
        let faces = k.solid_summaries()[0].face_ids.clone();
        assert_eq!(faces.len(), 6);
        assert_eq!(mesh.face_materials.len(), 6);
        // sRGB #ff8000 -> linear (1.0, ~0.2159, 0.0); Tau defaults for roughness/metalness.
        let expected_g = ((0x80 as f32 / 255.0 + 0.055) / 1.055).powf(2.4);
        for face in &faces {
            let material = mesh.face_materials.get(face).expect("painted face has a material");
            assert!((material.base_color[0] - 1.0).abs() < 1e-5, "{material:?}");
            assert!((material.base_color[1] - expected_g).abs() < 1e-5, "{material:?}");
            assert!(material.base_color[2].abs() < 1e-5, "{material:?}");
            assert_eq!(material.roughness, FaceMaterial::DEFAULT.roughness);
            assert_eq!(material.metalness, FaceMaterial::DEFAULT.metalness);
        }
        // A face colour is more specific than the solid colour and wins for that face only.
        let mut solid = sdk::box_solid(10.0, 10.0, 10.0).unwrap().color("#0000ff");
        let painted = solid.iter_face().next().unwrap().id();
        solid.colormap_mut().insert(painted, cadrum::Color { r: 1.0, g: 0.0, b: 0.0 });
        let mesh = CadrumKernel::default().adopt(solid).unwrap();
        assert_eq!(mesh.face_materials.len(), 6);
        let red = mesh.material(painted);
        assert!((red.base_color[0] - 1.0).abs() < 1e-5 && red.base_color[2].abs() < 1e-5, "{red:?}");
        let other = mesh.face_ids.iter().copied().find(|id| *id != painted).unwrap();
        let blue = mesh.material(other);
        assert!(blue.base_color[0].abs() < 1e-5 && (blue.base_color[2] - 1.0).abs() < 1e-5, "{blue:?}");

        // Unpainted geometry has an empty table and falls back to Tau's grey default.
        let plain = k.evaluate(&ModelDefinition::starter()).unwrap();
        assert!(plain.face_materials.is_empty());
        assert_eq!(plain.material(plain.face_ids[0]), FaceMaterial::DEFAULT);
        assert_eq!(FaceMaterial::DEFAULT.base_color, [0.7, 0.7, 0.7]);
        assert_eq!(FaceMaterial::DEFAULT.roughness, 0.5);
        assert_eq!(FaceMaterial::DEFAULT.metalness, 0.0);
    }

    #[test]
    fn tessellation_quality_changes_preview_density_not_brep() {
        let sphere = |tessellation| ModelDefinition {
            name: "sphere".into(),
            units: "mm".into(),
            shape: ShapeSpec::Sphere { radius: 10.0 },
            tessellation,
        };
        let coarse = CadrumKernel::default()
            .evaluate(&sphere(TessellationQuality { deflection_linear: 0.05, deflection_angular: 0.6, relative_linear: true }))
            .unwrap();
        let fine = CadrumKernel::default()
            .evaluate(&sphere(TessellationQuality { deflection_linear: 0.0005, deflection_angular: 0.1, relative_linear: true }))
            .unwrap();
        assert!(fine.indices.len() > coarse.indices.len() * 2, "coarse {} fine {}", coarse.indices.len(), fine.indices.len());
        assert!((coarse.volume_mm3 - fine.volume_mm3).abs() < 1e-9, "tessellation must not change the exact B-Rep");
        // A restored kernel snapshot uses the quality configured for the request.
        let mut kernel = CadrumKernel::default();
        kernel.set_tessellation(TessellationQuality { deflection_linear: 0.05, deflection_angular: 0.6, relative_linear: true });
        let mut snapshot = Vec::new();
        sdk::write_brep(&sdk::sphere(10.0).unwrap(), &mut snapshot).unwrap();
        let restored = kernel.restore(&snapshot).unwrap();
        assert_eq!(restored.indices.len(), coarse.indices.len());
    }

    #[test]
    fn geometry_summary_reports_bbox_center_and_inertia() {
        let mut k = CadrumKernel::default();
        k.evaluate(&ModelDefinition::starter()).unwrap();
        let s = k.geometry_summary().unwrap();
        // OCCT's Bnd_Box carries a ~1e-7 gap tolerance, so compare with a small tolerance.
        let close = |actual: f64, expected: f64| (actual - expected).abs() < (expected.abs() * 1e-6).max(1e-5);
        for axis in 0..3 {
            assert!(close(s.bounding_box[0][axis], 0.0), "min {axis}: {}", s.bounding_box[0][axis]);
        }
        for (axis, expected) in [100.0, 60.0, 12.0].into_iter().enumerate() {
            assert!(close(s.bounding_box[1][axis], expected), "max {axis}: {}", s.bounding_box[1][axis]);
        }
        assert!(close(s.center_of_mass[0], 50.0));
        assert!(close(s.center_of_mass[1], 30.0));
        assert!(close(s.center_of_mass[2], 6.0));
        let v = 72000.0_f64;
        let ixx = v * (60.0_f64.powi(2) + 12.0_f64.powi(2)) / 12.0 + v * (30.0_f64.powi(2) + 6.0_f64.powi(2));
        let iyy = v * (100.0_f64.powi(2) + 12.0_f64.powi(2)) / 12.0 + v * (50.0_f64.powi(2) + 6.0_f64.powi(2));
        let izz = v * (100.0_f64.powi(2) + 60.0_f64.powi(2)) / 12.0 + v * (50.0_f64.powi(2) + 30.0_f64.powi(2));
        assert!(close(s.inertia_mm5[0][0], ixx), "Ixx {} vs {ixx}", s.inertia_mm5[0][0]);
        assert!(close(s.inertia_mm5[1][1], iyy), "Iyy {} vs {iyy}", s.inertia_mm5[1][1]);
        assert!(close(s.inertia_mm5[2][2], izz), "Izz {} vs {izz}", s.inertia_mm5[2][2]);
        // Off-diagonals are -integral(x y) dV about the origin.
        assert!(close(s.inertia_mm5[0][1], -v * 50.0 * 30.0), "Ixy {}", s.inertia_mm5[0][1]);
        assert!(close(s.inertia_mm5[0][2], -v * 50.0 * 6.0), "Ixz {}", s.inertia_mm5[0][2]);
        assert!(close(s.inertia_mm5[1][2], -v * 30.0 * 6.0), "Iyz {}", s.inertia_mm5[1][2]);
        for row in 0..3 {
            for col in 0..3 {
                assert_eq!(s.inertia_mm5[row][col], s.inertia_mm5[col][row]);
            }
        }

        // Two disjoint 10 mm cubes: the summary adds world-origin tensors and weights the centre by volume.
        let a = sdk::box_solid(10.0, 10.0, 10.0).unwrap();
        let b = sdk::translate(sdk::box_solid(10.0, 10.0, 10.0).unwrap(), DVec3::new(30.0, 0.0, 0.0)).unwrap();
        let mut k2 = CadrumKernel::default();
        k2.adopt_many(vec![a, b]).unwrap();
        let g = k2.geometry_summary().unwrap();
        assert_eq!(g.solids, 2);
        assert!(close(g.volume_mm3, 2000.0));
        assert!(close(g.bounding_box[0][0], 0.0) && close(g.bounding_box[0][1], 0.0) && close(g.bounding_box[0][2], 0.0));
        assert!(close(g.bounding_box[1][0], 40.0) && close(g.bounding_box[1][1], 10.0) && close(g.bounding_box[1][2], 10.0));
        assert!(close(g.center_of_mass[0], 20.0), "COM {:?}", g.center_of_mass);
        assert!(close(g.center_of_mass[1], 5.0));
        assert!(close(g.center_of_mass[2], 5.0));
        let cube_ixx = 1000.0 * (10.0_f64.powi(2) + 10.0_f64.powi(2)) / 12.0 + 1000.0 * 50.0;
        let shifted_iyy = 1000.0 * (10.0_f64.powi(2) + 10.0_f64.powi(2)) / 12.0 + 1000.0 * (35.0_f64.powi(2) + 5.0_f64.powi(2));
        assert!(close(g.inertia_mm5[0][0], 2.0 * cube_ixx), "Ixx {}", g.inertia_mm5[0][0]);
        assert!(close(g.inertia_mm5[1][1], cube_ixx + shifted_iyy), "Iyy {}", g.inertia_mm5[1][1]);
        assert!(close(g.inertia_mm5[0][1], -200_000.0), "Ixy {}", g.inertia_mm5[0][1]);
        assert!(close(g.inertia_mm5[0][2], -200_000.0), "Ixz {}", g.inertia_mm5[0][2]);
        assert!(close(g.inertia_mm5[1][2], -50_000.0), "Iyz {}", g.inertia_mm5[1][2]);
    }

    #[test]
    fn step_roundtrip_imports_exact_brep_and_materials() {
        let solid = sdk::box_solid(10.0, 20.0, 30.0).unwrap().color("#ff0000");
        let mut step = Vec::new();
        Solid::write_step([&solid], &mut step, Default::default()).unwrap();
        let mut k = CadrumKernel::default();
        let mesh = k.import_step(&mut step.as_slice()).unwrap();
        assert!((mesh.volume_mm3 - 6000.0).abs() < 1e-3, "volume {}", mesh.volume_mm3);
        assert_eq!(k.geometry_summary().unwrap().faces, 6);
        assert_eq!(mesh.face_materials.len(), 6, "STEP colours become face materials");
        for material in mesh.face_materials.values() {
            assert!((material.base_color[0] - 1.0).abs() < 1e-3, "{material:?}");
            assert!(material.base_color[1].abs() < 1e-3 && material.base_color[2].abs() < 1e-3, "{material:?}");
        }
        // A failed import must not leave the old B-Rep exportable.
        assert!(k.import_step(&mut &b"not a step file"[..]).is_err());
        assert!(k.export_step(&mut Vec::new()).is_err());
    }

    #[test]
    fn registers_in_kernel_registry() {
        let mut registry = tessera_runtime::KernelRegistry::new();
        registry.register(plugin()).unwrap();
        let mut kernel = registry.create("cadrum-occt").unwrap();
        let mesh = kernel.evaluate(&ModelDefinition::starter()).unwrap();
        assert!((mesh.volume_mm3 - 72000.0).abs() < 1e-5);
        assert_eq!(kernel.id(), "cadrum-occt");
    }
    #[test]
    fn torus_rotate_and_scale_through_occt() {
        let torus = eval(ShapeSpec::Torus { major_radius: 10.0, minor_radius: 2.0 }).unwrap();
        let expected = 2.0 * std::f64::consts::PI * std::f64::consts::PI * 10.0 * 4.0;
        assert!((torus.volume_mm3 - expected).abs() / expected < 1e-4, "{}", torus.volume_mm3);

        let boxy = || Box::new(ShapeSpec::Box { length: 10.0, width: 20.0, height: 30.0 });
        let plain = eval(*boxy()).unwrap();
        let rotated = eval(ShapeSpec::Rotate { base: boxy(), axis_origin: [0.0; 3], axis_direction: [0.0, 0.0, 1.0], angle_degrees: 90.0 }).unwrap();
        assert!((rotated.volume_mm3 - plain.volume_mm3).abs() < 1e-6);
        let mut kernel = CadrumKernel::default();
        kernel.evaluate(&ModelDefinition { name: "r".into(), units: "mm".into(), shape: ShapeSpec::Rotate { base: boxy(), axis_origin: [0.0; 3], axis_direction: [0.0, 0.0, 1.0], angle_degrees: 90.0 }, tessellation: TessellationQuality::default() }).unwrap();
        let bbox = kernel.geometry_summary().unwrap().bounding_box;
        // 10 x 20 footprint rotated 90 degrees about Z becomes 20 x 10.
        assert!((bbox[1][0] - bbox[0][0] - 20.0).abs() < 1e-3, "{bbox:?}");
        assert!((bbox[1][1] - bbox[0][1] - 10.0).abs() < 1e-3, "{bbox:?}");

        let sphere = eval(ShapeSpec::Scale { base: Box::new(ShapeSpec::Sphere { radius: 2.0 }), center: [0.0; 3], factor: 2.0 }).unwrap();
        let sphere_volume = 4.0 / 3.0 * std::f64::consts::PI * 4.0f64.powi(3);
        assert!((sphere.volume_mm3 - sphere_volume).abs() / sphere_volume < 1e-4, "{}", sphere.volume_mm3);
    }

}

#[cfg(test)]
mod multi_tests {
    use super::*;
    #[test]
    fn disconnected_brep_roundtrip() {
        let a = sdk::box_solid(10., 10., 10.).unwrap();
        let b = sdk::translate(sdk::box_solid(10., 10., 10.).unwrap(), sdk::DVec3::X * 30.).unwrap();
        let mut bytes = Vec::new();
        sdk::write_brep_many(&[a, b], &mut bytes).unwrap();
        let mut k = CadrumKernel::default();
        let mesh = k.load_brep(&mut bytes.as_slice()).unwrap();
        assert!((mesh.volume_mm3 - 2000.).abs() < 1e-5);
        assert_eq!(k.geometry_summary().unwrap().solids, 2);
        assert!(k.export_step(&mut Vec::new()).is_ok());
    }
}
