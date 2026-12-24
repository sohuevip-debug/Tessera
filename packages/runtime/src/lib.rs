//! The initial Tau-style kernel boundary. A plugin owns its precise kernel shape handle.
pub mod rust_source;
use std::io::Write;
use tessera_geometry::{ModelDefinition, PreviewMesh};

#[derive(Debug,Clone)]
pub struct GeometrySummary {pub solids:usize,pub volume_mm3:f64,pub area_mm2:f64,pub faces:usize,pub edges:usize}
#[derive(Debug,Clone)]
pub struct SolidSummary {pub id:u64,pub volume_mm3:f64,pub face_ids:Vec<u64>,pub edge_ids:Vec<u64>}
pub trait GeometryKernel {
    fn solid_summaries(&self)->Vec<SolidSummary>{Vec::new()}
    fn geometry_summary(&self)->Option<GeometrySummary>{None}
    fn id(&self) -> &'static str;
    fn evaluate(&mut self, request: &ModelDefinition) -> Result<PreviewMesh, String>;
    fn export_step(&self, output: &mut dyn Write) -> Result<(), String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvaluationStatus { Idle, Running, Ready, Failed }

pub struct DocumentRuntime<K: GeometryKernel> {
    kernel: K,
    pub status: EvaluationStatus,
    pub diagnostics: Vec<String>,
    pub artifact: Option<PreviewMesh>,
}

impl<K: GeometryKernel> DocumentRuntime<K> {
    pub fn new(kernel: K) -> Self {
        Self { kernel, status: EvaluationStatus::Idle, diagnostics: vec![], artifact: None }
    }

    pub fn evaluate(&mut self, request: &ModelDefinition) -> Result<(), String> {
        self.status = EvaluationStatus::Running;
        self.artifact = None;
        self.diagnostics.clear();
        if let Err(message) = request.validate() {
            self.status = EvaluationStatus::Failed;
            self.diagnostics.push(message.clone());
            return Err(message);
        }
        match self.kernel.evaluate(request).and_then(|mesh| { mesh.validate()?; Ok(mesh) }) {
            Ok(mesh) => {
                self.artifact = Some(mesh);
                self.status = EvaluationStatus::Ready;
                Ok(())
            }
            Err(message) => {
                self.status = EvaluationStatus::Failed;
                self.diagnostics.push(message.clone());
                Err(message)
            }
        }
    }

    pub fn export_step(&self, output: &mut dyn Write) -> Result<(), String> {
        if self.status != EvaluationStatus::Ready {
            return Err("No successfully evaluated B-Rep to export".into());
        }
        self.kernel.export_step(output)
    }

    /// Run a native plugin operation through the same document lifecycle.
    pub fn evaluate_native(&mut self, operation: impl FnOnce(&mut K)->Result<PreviewMesh,String>)->Result<(),String>{
        self.status=EvaluationStatus::Running;
        self.artifact=None;
        self.diagnostics.clear();
        match operation(&mut self.kernel).and_then(|mesh|{mesh.validate()?;Ok(mesh)}){
            Ok(mesh)=>{self.artifact=Some(mesh);self.status=EvaluationStatus::Ready;Ok(())}
            Err(e)=>{self.status=EvaluationStatus::Failed;self.diagnostics.push(e.clone());Err(e)}
        }
    }
    pub fn geometry_summary(&self)->Option<GeometrySummary>{if self.status==EvaluationStatus::Ready{self.kernel.geometry_summary()}else{None}}
    pub fn solid_summaries(&self)->Vec<SolidSummary>{if self.status==EvaluationStatus::Ready{self.kernel.solid_summaries()}else{Vec::new()}}
    pub fn kernel_id(&self) -> &'static str { self.kernel.id() }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct BrokenKernel;
    impl GeometryKernel for BrokenKernel {
        fn id(&self) -> &'static str { "broken" }
        fn evaluate(&mut self, _: &ModelDefinition) -> Result<PreviewMesh, String> { Err("failed".into()) }
        fn export_step(&self, _: &mut dyn Write) -> Result<(), String> { Err("failed".into()) }
    }
    #[test]
    fn no_fake_success_after_kernel_failure() {
        let mut rt = DocumentRuntime::new(BrokenKernel);
        assert!(rt.evaluate(&ModelDefinition::starter()).is_err());
        assert_eq!(rt.status, EvaluationStatus::Failed);
        assert!(rt.artifact.is_none());
        assert!(rt.export_step(&mut Vec::new()).is_err());
    }
}
