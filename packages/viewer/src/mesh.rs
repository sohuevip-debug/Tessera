//! Off-thread build and cache of the GPU vertex streams (`build_solid_vertices` /
//! `build_edge_vertices`) keyed by the mesh content, visibility and selection state.
//!
//! Tau tessellates and expands meshes off the UI thread and keeps the previous mesh on screen until
//! the new one is ready. Tessera keeps the same contract in miniature: the first build is
//! synchronous (so the first frame is never empty), later changes — new artifact, visibility,
//! selection or edge toggle — build on a worker thread while the previous streams keep drawing,
//! and the finished streams are adopted on a later frame.

use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use tessera_geometry::PreviewMesh;

use crate::gpu;
use crate::{build_edge_vertices, build_solid_vertices};

/// Expanded GPU streams for one mesh state.
pub struct BuiltMesh {
    pub vertices: Vec<gpu::Vertex>,
    pub edges: Vec<gpu::EdgeVertex>,
}

struct Inputs {
    mesh: Arc<PreviewMesh>,
    hidden: BTreeSet<u64>,
    selected_face: Option<u64>,
    selected_solids: BTreeSet<u64>,
    show_edges: bool,
}

impl Inputs {
    fn build(&self) -> BuiltMesh {
        BuiltMesh {
            vertices: build_solid_vertices(&self.mesh, &self.hidden, self.selected_face, &self.selected_solids),
            edges: build_edge_vertices(&self.mesh, &self.hidden, self.selected_face, &self.selected_solids, self.show_edges),
        }
    }
}

/// Cheap content fingerprint: identity fields, stream lengths and a few boundary samples. The
/// runtime reuses the artifact slot when a new mesh replaces the old one, so the address is not
/// part of it.
fn mesh_fingerprint(mesh: &PreviewMesh) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    mesh.solid_id.hash(&mut hasher);
    mesh.volume_mm3.to_bits().hash(&mut hasher);
    mesh.vertices.len().hash(&mut hasher);
    mesh.indices.len().hash(&mut hasher);
    mesh.edges.len().hash(&mut hasher);
    for vertex in [mesh.vertices.first(), mesh.vertices.last()].into_iter().flatten() {
        for component in vertex {
            component.to_bits().hash(&mut hasher);
        }
    }
    for normal in [mesh.normals.first(), mesh.normals.last()].into_iter().flatten() {
        for component in normal {
            component.to_bits().hash(&mut hasher);
        }
    }
    mesh.indices.first().hash(&mut hasher);
    mesh.indices.last().hash(&mut hasher);
    mesh.face_ids.first().hash(&mut hasher);
    mesh.face_ids.last().hash(&mut hasher);
    hasher.finish()
}

fn state_key(
    fingerprint: u64,
    hidden: &BTreeSet<u64>,
    selected_face: Option<u64>,
    selected_solids: &BTreeSet<u64>,
    show_edges: bool,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    fingerprint.hash(&mut hasher);
    hidden.hash(&mut hasher);
    selected_face.hash(&mut hasher);
    selected_solids.hash(&mut hasher);
    show_edges.hash(&mut hasher);
    hasher.finish()
}

#[derive(Default)]
pub struct MeshCache {
    source: Option<(u64, Arc<PreviewMesh>)>,
    key: Option<u64>,
    built: Option<Arc<BuiltMesh>>,
    job: Option<(u64, Receiver<(u64, Arc<BuiltMesh>)>)>,
}

impl MeshCache {
    /// Returns the built GPU streams for the current state. While a worker rebuild is in flight the
    /// previous streams are returned; `pending()` is true so the host can request another frame.
    pub fn resolve(
        &mut self,
        mesh: &PreviewMesh,
        hidden: &BTreeSet<u64>,
        selected_face: Option<u64>,
        selected_solids: &BTreeSet<u64>,
        show_edges: bool,
    ) -> Arc<BuiltMesh> {
        let fingerprint = mesh_fingerprint(mesh);
        let key = state_key(fingerprint, hidden, selected_face, selected_solids, show_edges);

        // Adopt a finished worker build only when it still matches the requested state.
        if let Some((_, receiver)) = &self.job {
            match receiver.try_recv() {
                Ok((job_key, built)) => {
                    self.job = None;
                    if job_key == key {
                        self.key = Some(job_key);
                        self.built = Some(built);
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.job = None,
            }
        }
        if self.key == Some(key) {
            if let Some(built) = &self.built {
                return built.clone();
            }
        }

        let source = match &self.source {
            Some((cached, arc)) if *cached == fingerprint => arc.clone(),
            _ => {
                let arc = Arc::new(mesh.clone());
                self.source = Some((fingerprint, arc.clone()));
                arc
            }
        };
        let inputs = Inputs {
            mesh: source,
            hidden: hidden.clone(),
            selected_face,
            selected_solids: selected_solids.clone(),
            show_edges,
        };

        // First build is synchronous so the viewport never shows an empty mesh.
        if self.built.is_none() {
            let built = Arc::new(inputs.build());
            self.key = Some(key);
            self.built = Some(built.clone());
            return built;
        }

        let needs_worker = self.job.as_ref().is_none_or(|(job_key, _)| *job_key != key);
        if needs_worker {
            let (sender, receiver) = mpsc::channel();
            std::thread::spawn(move || {
                let built = Arc::new(inputs.build());
                let _ = sender.send((key, built));
            });
            self.job = Some((key, receiver));
        }
        self.built.clone().expect("a previous build exists")
    }

    /// True while a worker rebuild is in flight.
    pub fn pending(&self) -> bool {
        self.job.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn triangle_mesh() -> PreviewMesh {
        let mut mesh = PreviewMesh {
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            face_ids: vec![7],
            face_materials: Default::default(),
            edges: vec![Some([0.0, 0.0, 0.0]), Some([1.0, 0.0, 0.0]), None],
            solid_wires: vec![],
            volume_mm3: 1.0,
            solid_id: 1,
        };
        mesh.face_ids = vec![7];
        mesh
    }

    #[test]
    fn cache_reuses_streams_and_rebuilds_after_state_changes() {
        let mesh = triangle_mesh();
        let empty = BTreeSet::new();
        let mut cache = MeshCache::default();
        let first = cache.resolve(&mesh, &empty, None, &empty, true);
        assert_eq!(first.vertices.len(), 3);
        assert_eq!(first.edges.len(), 6);
        // Unchanged state returns the same allocation.
        let again = cache.resolve(&mesh, &empty, None, &empty, true);
        assert!(Arc::ptr_eq(&first, &again));

        // Hiding the only face triggers a worker rebuild; the previous streams keep drawing.
        let hidden: BTreeSet<u64> = [7].into_iter().collect();
        let stale = cache.resolve(&mesh, &hidden, None, &empty, true);
        assert!(Arc::ptr_eq(&first, &stale), "previous mesh stays until the worker finishes");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let rebuilt = loop {
            let built = cache.resolve(&mesh, &hidden, None, &empty, true);
            if !Arc::ptr_eq(&first, &built) {
                break built;
            }
            assert!(std::time::Instant::now() < deadline, "worker did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(rebuilt.vertices.is_empty());
        assert!(rebuilt.edges.is_empty());
        assert!(!cache.pending());
    }

    #[test]
    fn fingerprint_changes_with_mesh_content() {
        let a = triangle_mesh();
        let mut b = triangle_mesh();
        assert_eq!(mesh_fingerprint(&a), mesh_fingerprint(&b));
        b.volume_mm3 = 2.0;
        assert_ne!(mesh_fingerprint(&a), mesh_fingerprint(&b));
        b = triangle_mesh();
        b.vertices[2] = [0.0, 2.0, 0.0];
        assert_ne!(mesh_fingerprint(&a), mesh_fingerprint(&b));
    }
}
