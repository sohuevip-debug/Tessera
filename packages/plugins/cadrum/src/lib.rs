//! Native OCCT / cadrum plugin. Holds the precise B-Rep; tessellation is for drawing only.
pub mod sdk;
use std::io::Write;
use cadrum::Solid;
use tessera_geometry::{ModelDefinition, PreviewMesh, ShapeSpec};
use tessera_runtime::GeometryKernel;

#[derive(Default)]
pub struct CadrumKernel {
    solid: Option<Solid>,
}

impl CadrumKernel {
    /// Adopt an exact native solid without STEP conversion.
    pub fn adopt(&mut self, shape: Solid) -> Result<PreviewMesh,String> {
        self.solid=None;
        let mesh=sdk::preview(&shape)?;
        self.solid=Some(shape);
        Ok(mesh)
    }
    pub fn load_brep(&mut self, reader:&mut impl std::io::Read)->Result<PreviewMesh,String>{
        self.solid=None;
        let mut solids=Solid::read_brep(reader).map_err(|e|e.to_string())?;
        if solids.len()!=1{return Err(format!("Expected one native solid, got {}",solids.len()));}
        self.adopt(solids.pop().ok_or("Missing solid")?)
    }
}
impl GeometryKernel for CadrumKernel {
    fn geometry_summary(&self)->Option<tessera_runtime::GeometrySummary>{
        let solid=self.solid.as_ref()?;
        Some(tessera_runtime::GeometrySummary{volume_mm3:solid.volume(),area_mm2:solid.area(),faces:solid.iter_face().count(),edges:solid.iter_edge().count()})
    }
    fn id(&self) -> &'static str { "cadrum-occt" }

    fn evaluate(&mut self, request: &ModelDefinition) -> Result<PreviewMesh, String> {
        // A failed build must not leave an old shape eligible for STEP export.
        self.solid = None;
        request.validate()?;
        let shape = match request.shape.clone() {
            ShapeSpec::Box { length, width, height } =>
                sdk::box_solid(length, width, height)?,
            ShapeSpec::Cylinder { radius, height } =>
                sdk::cylinder(radius, height)?,
        };
        let artifact = sdk::preview(&shape)?;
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
        let summary=k.geometry_summary().unwrap();assert_eq!(summary.faces,6);assert_eq!(summary.edges,12);assert!((summary.area_mm2-15840.0).abs()<1e-5);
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
