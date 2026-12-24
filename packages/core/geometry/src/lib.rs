//! Kernel-neutral typed requests and preview geometry; an OCCT B-Rep is NOT reconstructed from triangles.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelDefinition {
    pub name: String,
    #[serde(default = "default_units")]
    pub units: String,
    pub shape: ShapeSpec,
}

fn default_units() -> String { "mm".to_owned() }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShapeSpec {
    Box { length: f64, width: f64, height: f64 },
    Cylinder { radius: f64, height: f64 },
}

impl ModelDefinition {
    pub fn starter() -> Self {
        Self {
            name: "Mounting blank".into(),
            units: "mm".into(),
            shape: ShapeSpec::Box { length: 100.0, width: 60.0, height: 12.0 },
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Model name must not be empty".into());
        }
        if self.units != "mm" {
            return Err("Only millimeters are currently supported".into());
        }
        let values: Vec<f64> = match self.shape.clone() {
            ShapeSpec::Box { length, width, height } => vec![length, width, height],
            ShapeSpec::Cylinder { radius, height } => vec![radius, height],
        };
        if values.iter().any(|v| !v.is_finite() || *v <= 0.0 || *v > 1_000_000.0) {
            return Err("All dimensions must be finite, positive, and <= 1,000,000 mm".into());
        }
        Ok(())
    }
}

/// CPU-side cache for visualization. Geometry validity comes from the original B-Rep.
#[derive(Debug, Clone, Default)]
pub struct PreviewMesh {
    pub vertices: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub face_ids: Vec<u64>,
    /// None separates two OCCT topological edge polylines.
    pub edges: Vec<Option<[f32; 3]>>,
    /// Per-solid wire streams and exact face membership.
    pub solid_wires: Vec<SolidWire>,
    pub volume_mm3: f64,
    pub solid_id: u64,
}

#[derive(Debug,Clone,Default)]
pub struct SolidWire {pub face_ids:Vec<u64>,pub points:Vec<Option<[f32;3]>>}

impl PreviewMesh {
    pub fn validate(&self) -> Result<(), String> {
        if self.vertices.is_empty() || self.indices.is_empty() {
            return Err("B-Rep tessellation produced an empty mesh".into());
        }
        if self.normals.len() != self.vertices.len()
            || self.indices.len() % 3 != 0
            || self.face_ids.len() != self.indices.len() / 3
        {
            return Err("B-Rep mesh streams are inconsistent".into());
        }
        if self.indices.iter().any(|&i| i as usize >= self.vertices.len())
            || self.vertices.iter().flatten().any(|x| !x.is_finite())
            || self.normals.iter().flatten().any(|x| !x.is_finite())
        {
            return Err("B-Rep mesh contains invalid vertex, normal, or index data".into());
        }
        if !self.volume_mm3.is_finite() || self.volume_mm3 <= 0.0 {
            return Err("OCCT returned invalid solid volume".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn starter_is_valid() { ModelDefinition::starter().validate().unwrap(); }
    #[test]
    fn nonfinite_dimensions_are_rejected() {
        let mut d = ModelDefinition::starter();
        d.shape = ShapeSpec::Cylinder { radius: f64::NAN, height: 3.0 };
        assert!(d.validate().is_err());
    }
    #[test]
    fn unknown_units_are_rejected() {
        let mut d = ModelDefinition::starter();
        d.units = "inch".into();
        assert!(d.validate().is_err());
    }
}
