//! Native OCCT / cadrum plugin. Holds the precise B-Rep; tessellation is for drawing only.
pub mod sdk;
use std::io::Write;
use cadrum::Solid;
use tessera_geometry::{ModelDefinition, PreviewMesh, ShapeSpec};
use tessera_runtime::GeometryKernel;

#[derive(Default)]
pub struct CadrumKernel {
    solids: Vec<Solid>,
}

impl CadrumKernel {
    /// Adopt an exact native solid without STEP conversion.
    pub fn adopt(&mut self, shape: Solid) -> Result<PreviewMesh,String> {
        self.solids.clear();
        self.adopt_many(vec![shape])
    }
    pub fn adopt_many(&mut self,shapes:Vec<Solid>)->Result<PreviewMesh,String>{
        self.solids.clear();let mesh=sdk::preview_many(&shapes)?;self.solids=shapes;Ok(mesh)
    }
    pub fn load_brep(&mut self, reader:&mut impl std::io::Read)->Result<PreviewMesh,String>{
        self.solids.clear();
        let solids=Solid::read_brep(reader).map_err(|e|e.to_string())?;
        self.adopt_many(solids)
    }
}
impl GeometryKernel for CadrumKernel {
    fn solid_summaries(&self)->Vec<tessera_runtime::SolidSummary>{
        self.solids.iter().map(|s|tessera_runtime::SolidSummary{id:s.id(),volume_mm3:s.volume(),face_ids:s.iter_face().map(|f|f.id()).collect(),edge_ids:s.iter_edge().map(|e|e.id()).collect()}).collect()
    }
    fn geometry_summary(&self)->Option<tessera_runtime::GeometrySummary>{
        if self.solids.is_empty(){return None;}
        Some(tessera_runtime::GeometrySummary{solids:self.solids.len(),volume_mm3:self.solids.iter().map(Solid::volume).sum(),area_mm2:self.solids.iter().map(Solid::area).sum(),faces:self.solids.iter().map(|s|s.iter_face().count()).sum(),edges:self.solids.iter().map(|s|s.iter_edge().count()).sum()})
    }
    fn id(&self) -> &'static str { "cadrum-occt" }

    fn evaluate(&mut self, request: &ModelDefinition) -> Result<PreviewMesh, String> {
        // A failed build must not leave an old shape eligible for STEP export.
        self.solids.clear();
        request.validate()?;
        let shape = match request.shape.clone() {
            ShapeSpec::Box { length, width, height } =>
                sdk::box_solid(length, width, height)?,
            ShapeSpec::Cylinder { radius, height } =>
                sdk::cylinder(radius, height)?,
        };
        let artifact = sdk::preview(&shape)?;
        self.solids.push(shape);
        Ok(artifact)
    }

    fn export_step(&self, output: &mut dyn Write) -> Result<(), String> {
        if self.solids.is_empty(){return Err("No evaluated B-Rep in kernel".into());}
        let mut writer = output;
        Solid::write_step(self.solids.iter(), &mut writer, Default::default()).map_err(|e| e.to_string())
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

#[cfg(test)]mod multi_tests{use super::*;#[test]fn disconnected_brep_roundtrip(){let a=sdk::box_solid(10.,10.,10.).unwrap();let b=sdk::translate(sdk::box_solid(10.,10.,10.).unwrap(),sdk::DVec3::X*30.).unwrap();let mut bytes=Vec::new();sdk::write_brep_many(&[a,b],&mut bytes).unwrap();let mut k=CadrumKernel::default();let mesh=k.load_brep(&mut bytes.as_slice()).unwrap();assert!((mesh.volume_mm3-2000.).abs()<1e-5);assert_eq!(k.geometry_summary().unwrap().solids,2);assert!(k.export_step(&mut Vec::new()).is_ok());}}
