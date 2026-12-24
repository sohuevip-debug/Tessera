//! Native OCCT / cadrum plugin. Holds the precise B-Rep; tessellation is for drawing only.
use std::io::Write;
use cadrum::{DVec3, Solid};
use tessera_geometry::{ModelDefinition, PreviewMesh, ShapeSpec};
use tessera_runtime::GeometryKernel;

#[derive(Default)]
pub struct CadrumKernel {
    solid: Option<Solid>,
}

impl GeometryKernel for CadrumKernel {
    fn id(&self) -> &'static str { "cadrum-occt" }

    fn evaluate(&mut self, request: &ModelDefinition) -> Result<PreviewMesh, String> {
        // A failed build must not leave an old shape eligible for STEP export.
        self.solid = None;
        request.validate()?;
        let shape = match request.shape.clone() {
            ShapeSpec::Box { length, width, height } =>
                Solid::cube(DVec3::ZERO, DVec3::new(length, width, height)),
            ShapeSpec::Cylinder { radius, height } =>
                Solid::cylinder(radius, DVec3::Z * height),
        };
        let tess = Solid::mesh([&shape], Default::default()).map_err(|e| e.to_string())?;
        let indices = tess.indices.into_iter()
            .map(|i| u32::try_from(i).map_err(|_| "Mesh index exceeds u32".to_owned()))
            .collect::<Result<Vec<_>, _>>()?;
        let artifact = PreviewMesh {
            vertices: tess.vertices.into_iter().map(|p| [p.x as f32, p.y as f32, p.z as f32]).collect(),
            normals: tess.normals.into_iter().map(|p| [p.x as f32, p.y as f32, p.z as f32]).collect(),
            indices,
            face_ids: tess.face_ids,
            edges: tess.edges.into_iter().map(|p| if p.is_nan() { None } else { Some([p.x as f32, p.y as f32, p.z as f32]) }).collect(),
            volume_mm3: shape.volume(),
            solid_id: shape.id(),
        };
        artifact.validate()?;
        self.solid = Some(shape);
        Ok(artifact)
    }

    fn export_step(&self, output: &mut dyn Write) -> Result<(), String> {
        let solid = self.solid.as_ref().ok_or("No evaluated B-Rep in kernel")?;
        let mut writer = output;
        Solid::write_step([solid], &mut writer, Default::default()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_occt_box_volume_and_step_export() {
        let mut k = CadrumKernel::default();
        let mesh = k.evaluate(&ModelDefinition::starter()).unwrap();
        assert!((mesh.volume_mm3 - 72000.0).abs() < 1e-5);
        assert_eq!(mesh.face_ids.len(), mesh.indices.len() / 3);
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
}
