//! Tau-style runtime boundary: kernel plugin registry, document lifecycle, evaluation middleware and cache.
//!
//! A kernel plugin owns its precise kernel shape handles; the document runtime owns the request lifecycle
//! (`Idle -> Running -> Ready | Failed`), middleware hooks and an exact-native snapshot cache (never STEP).
pub mod build_pipeline;
pub mod rust_source;
use std::collections::VecDeque;
use std::io::Write;
use tessera_geometry::{ModelDefinition, PreviewMesh, TessellationQuality};

#[derive(Debug, Clone, PartialEq)]
pub struct GeometrySummary {
    pub solids: usize,
    pub volume_mm3: f64,
    pub area_mm2: f64,
    pub faces: usize,
    pub edges: usize,
    /// Axis-aligned bounding box `[min, max]` in mm.
    pub bounding_box: [[f64; 3]; 2],
    /// Volume-weighted centre of mass in mm.
    pub center_of_mass: [f64; 3],
    /// Inertia tensor about the world origin, unit density (mass = volume, mm^5), row-major.
    /// Per-solid tensors include the parallel-axis shift, so collections add by matrix sum.
    pub inertia_mm5: [[f64; 3]; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct SolidSummary { pub id: u64, pub volume_mm3: f64, pub face_ids: Vec<u64>, pub edge_ids: Vec<u64> }

pub trait GeometryKernel {
    fn solid_summaries(&self) -> Vec<SolidSummary> { Vec::new() }
    fn geometry_summary(&self) -> Option<GeometrySummary> { None }
    fn id(&self) -> &'static str;
    fn evaluate(&mut self, request: &ModelDefinition) -> Result<PreviewMesh, String>;
    fn export_step(&self, output: &mut dyn Write) -> Result<(), String>;
    /// Exact native snapshot of the current kernel state, used by the document cache.
    fn snapshot(&self) -> Result<Vec<u8>, String> { Err("Kernel does not support native snapshots".into()) }
    /// Replace the kernel state from a snapshot produced by [`Self::snapshot`] and return its preview mesh.
    fn restore(&mut self, _snapshot: &[u8]) -> Result<PreviewMesh, String> {
        Err("Kernel does not support native snapshots".into())
    }
    /// Set the display tessellation quality used when meshing previews (called before evaluate/restore).
    fn set_tessellation(&mut self, _quality: TessellationQuality) {}
    /// Import an exact OCCT binary B-Rep stream into the kernel.
    fn import_brep(&mut self, _reader: &mut dyn std::io::Read) -> Result<PreviewMesh, String> {
        Err("Kernel does not support BREP import".into())
    }
    /// Import an exact STEP stream into the kernel.
    fn import_step(&mut self, _reader: &mut dyn std::io::Read) -> Result<PreviewMesh, String> {
        Err("Kernel does not support STEP import".into())
    }
}

/// A boxed kernel is itself a kernel, so documents can hold a kernel chosen from the registry.
impl GeometryKernel for Box<dyn GeometryKernel> {
    fn solid_summaries(&self) -> Vec<SolidSummary> { (**self).solid_summaries() }
    fn geometry_summary(&self) -> Option<GeometrySummary> { (**self).geometry_summary() }
    fn id(&self) -> &'static str { (**self).id() }
    fn evaluate(&mut self, request: &ModelDefinition) -> Result<PreviewMesh, String> { (**self).evaluate(request) }
    fn export_step(&self, output: &mut dyn Write) -> Result<(), String> { (**self).export_step(output) }
    fn snapshot(&self) -> Result<Vec<u8>, String> { (**self).snapshot() }
    fn restore(&mut self, snapshot: &[u8]) -> Result<PreviewMesh, String> { (**self).restore(snapshot) }
    fn set_tessellation(&mut self, quality: TessellationQuality) { (**self).set_tessellation(quality) }
    fn import_brep(&mut self, reader: &mut dyn std::io::Read) -> Result<PreviewMesh, String> { (**self).import_brep(reader) }
    fn import_step(&mut self, reader: &mut dyn std::io::Read) -> Result<PreviewMesh, String> { (**self).import_step(reader) }
}

/// A registered kernel plugin factory (Tau keeps the same plugin boundary; Tessera registers cadrum first).
#[derive(Clone, Copy)]
pub struct KernelPlugin {
    pub id: &'static str,
    pub name: &'static str,
    pub create: fn() -> Box<dyn GeometryKernel>,
}

#[derive(Default)]
pub struct KernelRegistry {
    plugins: Vec<KernelPlugin>,
}

impl KernelRegistry {
    pub fn new() -> Self { Self::default() }

    pub fn register(&mut self, plugin: KernelPlugin) -> Result<(), String> {
        if self.plugins.iter().any(|existing| existing.id == plugin.id) {
            return Err(format!("Kernel plugin already registered: {}", plugin.id));
        }
        self.plugins.push(plugin);
        Ok(())
    }

    pub fn plugins(&self) -> &[KernelPlugin] { &self.plugins }

    pub fn get(&self, id: &str) -> Option<KernelPlugin> {
        self.plugins.iter().copied().find(|plugin| plugin.id == id)
    }

    pub fn create(&self, id: &str) -> Result<Box<dyn GeometryKernel>, String> {
        self.get(id).map(|plugin| (plugin.create)()).ok_or_else(|| format!("Unknown geometry kernel: {id}"))
    }
}

/// Document middleware: validate/normalise a request before evaluation and observe the outcome after.
///
/// `before` hooks run in registration order and the first error aborts the evaluation (the kernel is not
/// called). `after` hooks run in reverse registration order for every evaluation attempt.
pub trait EvaluationMiddleware {
    fn name(&self) -> &'static str;
    fn before(&mut self, _request: &ModelDefinition) -> Result<(), String> { Ok(()) }
    fn after(&mut self, _request: &ModelDefinition, _outcome: &Result<(), String>) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvaluationStatus { Idle, Running, Ready, Failed }

struct CacheEntry {
    key: u64,
    snapshot: Vec<u8>,
}

/// Maximum number of cached exact-native evaluations per document.
pub const CACHE_CAPACITY: usize = 16;

pub struct DocumentRuntime<K: GeometryKernel> {
    kernel: K,
    pub status: EvaluationStatus,
    pub diagnostics: Vec<String>,
    pub artifact: Option<PreviewMesh>,
    revision: u64,
    cache: VecDeque<CacheEntry>,
    cache_hits: u64,
    middleware: Vec<Box<dyn EvaluationMiddleware>>,
}

impl<K: GeometryKernel> DocumentRuntime<K> {
    pub fn new(kernel: K) -> Self {
        Self {
            kernel,
            status: EvaluationStatus::Idle,
            diagnostics: vec![],
            artifact: None,
            revision: 0,
            cache: VecDeque::new(),
            cache_hits: 0,
            middleware: Vec::new(),
        }
    }

    /// Register an evaluation middleware (runs in registration order before the kernel).
    pub fn add_middleware(&mut self, middleware: Box<dyn EvaluationMiddleware>) {
        self.middleware.push(middleware);
    }

    /// Monotonic evaluation counter; increments on every `evaluate` / `evaluate_native` call.
    pub fn revision(&self) -> u64 { self.revision }
    pub fn cache_len(&self) -> usize { self.cache.len() }
    pub fn cache_hits(&self) -> u64 { self.cache_hits }
    pub fn kernel(&self) -> &K { &self.kernel }

    fn begin(&mut self) {
        self.revision += 1;
        self.status = EvaluationStatus::Running;
        self.artifact = None;
        self.diagnostics.clear();
    }

    fn mark_failed(&mut self, message: String) -> Result<(), String> {
        self.status = EvaluationStatus::Failed;
        self.diagnostics.push(message.clone());
        Err(message)
    }

    pub fn evaluate(&mut self, request: &ModelDefinition) -> Result<(), String> {
        self.begin();
        let mut outcome = Ok(());
        for middleware in &mut self.middleware {
            if let Err(error) = middleware.before(request) {
                outcome = Err(format!("{}: {error}", middleware.name()));
                break;
            }
        }
        if outcome.is_ok() {
            outcome = self.evaluate_inner(request);
        } else if let Err(message) = outcome.clone() {
            self.status = EvaluationStatus::Failed;
            self.diagnostics.push(message);
        }
        for middleware in self.middleware.iter_mut().rev() {
            middleware.after(request, &outcome);
        }
        outcome
    }

    fn evaluate_inner(&mut self, request: &ModelDefinition) -> Result<(), String> {
        if let Err(message) = request.validate() {
            return self.mark_failed(message);
        }
        let key = request.fingerprint();
        // Preview options apply to both the cache-restore and the fresh-evaluation paths.
        self.kernel.set_tessellation(request.tessellation);
        if let Some(index) = self.cache.iter().position(|entry| entry.key == key) {
            let snapshot = self.cache[index].snapshot.clone();
            match self.kernel.restore(&snapshot).and_then(|mesh| { mesh.validate()?; Ok(mesh) }) {
                Ok(mesh) => {
                    if let Some(entry) = self.cache.remove(index) {
                        self.cache.push_back(entry);
                    }
                    self.artifact = Some(mesh);
                    self.status = EvaluationStatus::Ready;
                    self.cache_hits += 1;
                    return Ok(());
                }
                // A snapshot the kernel can no longer restore is discarded and the request is rebuilt.
                Err(_) => { self.cache.remove(index); }
            }
        }
        match self.kernel.evaluate(request).and_then(|mesh| { mesh.validate()?; Ok(mesh) }) {
            Ok(mesh) => {
                if let Ok(snapshot) = self.kernel.snapshot() {
                    if self.cache.len() == CACHE_CAPACITY {
                        self.cache.pop_front();
                    }
                    self.cache.push_back(CacheEntry { key, snapshot });
                }
                self.artifact = Some(mesh);
                self.status = EvaluationStatus::Ready;
                Ok(())
            }
            Err(message) => self.mark_failed(message),
        }
    }

    pub fn export_step(&self, output: &mut dyn Write) -> Result<(), String> {
        if self.status != EvaluationStatus::Ready {
            return Err("No successfully evaluated B-Rep to export".into());
        }
        self.kernel.export_step(output)
    }

    /// Run a native plugin operation through the same document lifecycle.
    pub fn evaluate_native(&mut self, operation: impl FnOnce(&mut K) -> Result<PreviewMesh, String>) -> Result<(), String> {
        self.begin();
        // Native operations replace kernel state wholesale, so cached snapshots no longer describe it.
        self.cache.clear();
        match operation(&mut self.kernel).and_then(|mesh| { mesh.validate()?; Ok(mesh) }) {
            Ok(mesh) => {
                self.artifact = Some(mesh);
                self.status = EvaluationStatus::Ready;
                Ok(())
            }
            Err(error) => self.mark_failed(error),
        }
    }

    /// Import an exact B-Rep file through the kernel; the cache is cleared because state is replaced.
    pub fn import_brep(&mut self, reader: &mut dyn std::io::Read) -> Result<(), String> {
        self.begin();
        self.cache.clear();
        match self.kernel.import_brep(reader).and_then(|mesh| { mesh.validate()?; Ok(mesh) }) {
            Ok(mesh) => {
                self.artifact = Some(mesh);
                self.status = EvaluationStatus::Ready;
                Ok(())
            }
            Err(error) => self.mark_failed(error),
        }
    }

    /// Import an exact STEP file through the kernel; the cache is cleared because state is replaced.
    pub fn import_step(&mut self, reader: &mut dyn std::io::Read) -> Result<(), String> {
        self.begin();
        self.cache.clear();
        match self.kernel.import_step(reader).and_then(|mesh| { mesh.validate()?; Ok(mesh) }) {
            Ok(mesh) => {
                self.artifact = Some(mesh);
                self.status = EvaluationStatus::Ready;
                Ok(())
            }
            Err(error) => self.mark_failed(error),
        }
    }

    pub fn geometry_summary(&self) -> Option<GeometrySummary> {
        if self.status == EvaluationStatus::Ready { self.kernel.geometry_summary() } else { None }
    }

    pub fn solid_summaries(&self) -> Vec<SolidSummary> {
        if self.status == EvaluationStatus::Ready { self.kernel.solid_summaries() } else { Vec::new() }
    }

    pub fn kernel_id(&self) -> &'static str { self.kernel.id() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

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
        assert_eq!(rt.cache_len(), 0);
    }

    fn fake_mesh(volume: f64) -> PreviewMesh {
        PreviewMesh {
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            face_ids: vec![7],
            face_materials: Default::default(),
            edges: vec![Some([0.0, 0.0, 0.0]), Some([1.0, 0.0, 0.0])],
            solid_wires: vec![],
            volume_mm3: volume,
            solid_id: 1,
        }
    }

    struct FakeKernel {
        evaluations: u32,
        restores: u32,
        fail: bool,
        volume: f64,
    }
    impl FakeKernel {
        fn new() -> Self { Self { evaluations: 0, restores: 0, fail: false, volume: 1.0 } }
    }
    impl GeometryKernel for FakeKernel {
        fn id(&self) -> &'static str { "fake" }
        fn evaluate(&mut self, request: &ModelDefinition) -> Result<PreviewMesh, String> {
            self.evaluations += 1;
            if self.fail {
                return Err("kernel failure".into());
            }
            self.volume = if matches!(request.shape, tessera_geometry::ShapeSpec::Box { length, .. } if length == 100.0) { 1.0 } else { 2.0 };
            Ok(fake_mesh(self.volume))
        }
        fn export_step(&self, output: &mut dyn Write) -> Result<(), String> {
            output.write_all(format!("fake:{}", self.volume).as_bytes()).map_err(|e| e.to_string())
        }
        fn snapshot(&self) -> Result<Vec<u8>, String> { Ok(self.volume.to_le_bytes().to_vec()) }
        fn restore(&mut self, snapshot: &[u8]) -> Result<PreviewMesh, String> {
            self.restores += 1;
            let bytes: [u8; 8] = snapshot.try_into().map_err(|_| "bad snapshot".to_string())?;
            self.volume = f64::from_le_bytes(bytes);
            Ok(fake_mesh(self.volume))
        }
        fn import_brep(&mut self, reader: &mut dyn std::io::Read) -> Result<PreviewMesh, String> {
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            if bytes.is_empty() {
                return Err("empty BREP stream".into());
            }
            self.volume = bytes.len() as f64;
            Ok(fake_mesh(self.volume))
        }
    }

    #[test]
    fn registry_creates_kernels_and_rejects_duplicates() {
        let mut registry = KernelRegistry::new();
        fn make() -> Box<dyn GeometryKernel> { Box::new(FakeKernel::new()) }
        registry.register(KernelPlugin { id: "fake", name: "Fake kernel", create: make }).unwrap();
        assert_eq!(registry.plugins().len(), 1);
        assert!(registry.register(KernelPlugin { id: "fake", name: "Again", create: make }).is_err());
        assert_eq!(registry.create("fake").unwrap().id(), "fake");
        assert!(registry.create("missing").is_err());
        assert!(registry.get("fake").is_some());
    }

    #[test]
    fn identical_evaluation_hits_cache_and_restores_kernel_state() {
        let mut rt = DocumentRuntime::new(FakeKernel::new());
        let request = ModelDefinition::starter();
        rt.evaluate(&request).unwrap();
        assert_eq!(rt.revision(), 1);
        assert_eq!(rt.cache_len(), 1);
        assert_eq!(rt.cache_hits(), 0);
        assert_eq!(rt.kernel().evaluations, 1);

        rt.evaluate(&request).unwrap();
        assert_eq!(rt.revision(), 2);
        assert_eq!(rt.cache_hits(), 1);
        assert_eq!(rt.cache_len(), 1);
        assert_eq!(rt.kernel().evaluations, 1, "cache hit must not re-run the kernel");
        assert_eq!(rt.kernel().restores, 1);
        assert_eq!(rt.status, EvaluationStatus::Ready);
        // The restored kernel state is exportable.
        let mut step = Vec::new();
        rt.export_step(&mut step).unwrap();
        assert_eq!(step, b"fake:1");

        // A different request misses the cache.
        let mut other = request.clone();
        other.shape = tessera_geometry::ShapeSpec::Cylinder { radius: 5.0, height: 10.0 };
        rt.evaluate(&other).unwrap();
        assert_eq!(rt.kernel().evaluations, 2);
        assert_eq!(rt.cache_len(), 2);
        assert_eq!(rt.cache_hits(), 1);
        assert!((rt.artifact.as_ref().unwrap().volume_mm3 - 2.0).abs() < 1e-9);

        // Re-evaluating the first request now restores it from the cache again.
        rt.evaluate(&request).unwrap();
        assert_eq!(rt.kernel().evaluations, 2);
        assert_eq!(rt.cache_hits(), 2);
        assert!((rt.artifact.as_ref().unwrap().volume_mm3 - 1.0).abs() < 1e-9);
    }

    #[test]
    fn failed_evaluation_does_not_cache_or_export() {
        let mut rt = DocumentRuntime::new(FakeKernel { evaluations: 0, restores: 0, fail: true, volume: 0.0 });
        let request = ModelDefinition::starter();
        assert!(rt.evaluate(&request).is_err());
        assert_eq!(rt.status, EvaluationStatus::Failed);
        assert!(rt.artifact.is_none());
        assert_eq!(rt.cache_len(), 0);
        assert!(rt.export_step(&mut Vec::new()).is_err());
        // Invalid requests fail before reaching the kernel.
        rt.kernel_mut_for_test().fail = false;
        let mut invalid = request.clone();
        invalid.shape = tessera_geometry::ShapeSpec::Sphere { radius: f64::NAN };
        assert!(rt.evaluate(&invalid).is_err());
        assert_eq!(rt.kernel().evaluations, 1);
    }

    #[test]
    fn evaluate_native_clears_cache_and_invalidates_snapshots() {
        let mut rt = DocumentRuntime::new(FakeKernel::new());
        let request = ModelDefinition::starter();
        rt.evaluate(&request).unwrap();
        assert_eq!(rt.cache_len(), 1);
        rt.evaluate_native(|kernel| { kernel.volume = 5.0; Ok(fake_mesh(5.0)) }).unwrap();
        assert_eq!(rt.cache_len(), 0);
        assert!((rt.artifact.as_ref().unwrap().volume_mm3 - 5.0).abs() < 1e-9);
        // Next project evaluation rebuilds instead of restoring a stale snapshot.
        rt.evaluate(&request).unwrap();
        assert_eq!(rt.kernel().evaluations, 2);
    }

    struct Recorder(Rc<RefCell<Vec<String>>>, &'static str, bool);
    impl EvaluationMiddleware for Recorder {
        fn name(&self) -> &'static str { self.1 }
        fn before(&mut self, _: &ModelDefinition) -> Result<(), String> {
            self.0.borrow_mut().push(format!("{}:before", self.1));
            if self.2 { Err("rejected by middleware".into()) } else { Ok(()) }
        }
        fn after(&mut self, _: &ModelDefinition, outcome: &Result<(), String>) {
            self.0.borrow_mut().push(format!("{}:after:{}", self.1, if outcome.is_ok() { "ok" } else { "err" }));
        }
    }

    #[test]
    fn middleware_runs_in_order_and_can_reject_before_the_kernel() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut rt = DocumentRuntime::new(FakeKernel::new());
        rt.add_middleware(Box::new(Recorder(log.clone(), "a", false)));
        rt.add_middleware(Box::new(Recorder(log.clone(), "b", false)));
        rt.evaluate(&ModelDefinition::starter()).unwrap();
        assert_eq!(
            *log.borrow(),
            vec!["a:before", "b:before", "b:after:ok", "a:after:ok"]
        );
        assert_eq!(rt.kernel().evaluations, 1);

        log.borrow_mut().clear();
        let mut rejecting = DocumentRuntime::new(FakeKernel::new());
        rejecting.add_middleware(Box::new(Recorder(log.clone(), "a", false)));
        rejecting.add_middleware(Box::new(Recorder(log.clone(), "b", true)));
        let error = rejecting.evaluate(&ModelDefinition::starter()).unwrap_err();
        assert!(error.contains("b: rejected by middleware"), "{error}");
        assert_eq!(rejecting.status, EvaluationStatus::Failed);
        assert!(rejecting.artifact.is_none());
        assert!(rejecting.diagnostics[0].contains("rejected by middleware"));
        assert_eq!(rejecting.kernel().evaluations, 0, "rejected request must not reach the kernel");
        assert_eq!(*log.borrow(), vec!["a:before", "b:before", "b:after:err", "a:after:err"]);
    }

    #[test]
    fn import_replaces_state_clears_cache_and_reports_failures() {
        let mut rt = DocumentRuntime::new(FakeKernel::new());
        rt.evaluate(&ModelDefinition::starter()).unwrap();
        assert_eq!(rt.cache_len(), 1);
        let mut input: &[u8] = b"abcd";
        rt.import_brep(&mut input).unwrap();
        assert_eq!(rt.status, EvaluationStatus::Ready);
        assert_eq!(rt.cache_len(), 0);
        assert!((rt.artifact.as_ref().unwrap().volume_mm3 - 4.0).abs() < 1e-9);
        let mut step = Vec::new();
        rt.export_step(&mut step).unwrap();
        assert_eq!(step, b"fake:4");
        // A kernel without STEP import reports a failure and drops the old artifact.
        let mut input: &[u8] = b"x";
        assert!(rt.import_step(&mut input).is_err());
        assert_eq!(rt.status, EvaluationStatus::Failed);
        assert!(rt.artifact.is_none());
        assert!(rt.export_step(&mut Vec::new()).is_err());
        // An empty import stream fails inside the kernel without leaving a stale mesh.
        let mut empty: &[u8] = b"";
        assert!(rt.import_brep(&mut empty).is_err());
        assert_eq!(rt.status, EvaluationStatus::Failed);
    }

    impl<K: GeometryKernel> DocumentRuntime<K> {
        fn kernel_mut_for_test(&mut self) -> &mut K { &mut self.kernel }
    }
}
