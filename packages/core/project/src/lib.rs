//! Versioned local project model. Supports native Tessera JSON documents.
use std::{fs, path::Path};
use serde::{Deserialize, Serialize};
use tessera_geometry::ModelDefinition;

pub mod parameters;

pub const PROJECT_VERSION: u32 = 1;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub version: u32,
    pub model: ModelDefinition,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub parameters: parameters::Parameters,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub bindings: std::collections::BTreeMap<String, String>,
}

impl Default for Project {
    fn default() -> Self { Self { version: PROJECT_VERSION, model: ModelDefinition::starter(), parameters: Default::default(), bindings: Default::default() } }
}

impl Project {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != PROJECT_VERSION {
            return Err(format!("Unsupported project version {}; expected {}", self.version, PROJECT_VERSION));
        }
        self.resolved_model().map(|_| ())
    }

    pub fn resolved_model(&self) -> Result<ModelDefinition, String> {
        let values = parameters::evaluate(&self.parameters)?;
        let mut model = self.model.clone();
        for (field, parameter) in &self.bindings {
            let value = *values.get(parameter).ok_or_else(|| format!("Unknown bound parameter: {parameter}"))?;
            // Binding keys are dotted paths: `width`, `base.radius`, `shapes.0.height`, `tools.1.distance`.
            let target = model
                .shape
                .dimension_mut(field)
                .ok_or_else(|| format!("Unknown dimension binding: {field}"))?;
            *target = value;
        }
        model.validate()?;
        Ok(model)
    }

    pub fn from_json(content: &str) -> Result<Self, String> {
        let project: Self = serde_json::from_str(content).map_err(|e| e.to_string())?;
        project.validate()?;
        Ok(project)
    }

    pub fn to_json(&self) -> Result<String, String> {
        self.validate()?;
        serde_json::to_string_pretty(self).map(|mut s| { s.push('\n'); s }).map_err(|e| e.to_string())
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        Self::from_json(&fs::read_to_string(path).map_err(|e| e.to_string())?)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        // Keep original intact on invalid project. First batch does not implement atomic replacement.
        let json = self.to_json()?;
        fs::write(path, json).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_preserves_project() {
        let p = Project::default();
        let q = Project::from_json(&p.to_json().unwrap()).unwrap();
        assert_eq!(p.model, q.model);
    }
    #[test]
    fn bound_dimensions_resolve_without_mutating_source() {
        let mut p = Project::default();
        p.parameters.insert("w".into(), parameters::Expr::Value { value: 25.0 });
        p.bindings.insert("width".into(), "w".into());
        let model = p.resolved_model().unwrap();
        assert!(matches!(model.shape, tessera_geometry::ShapeSpec::Box { width, .. } if width == 25.0));
        assert_ne!(model, p.model);
        p.bindings.insert("radius".into(), "w".into());
        assert!(p.validate().is_err());
    }
    #[test]
    fn future_versions_refused() {
        let mut p = Project::default();
        p.version = 2;
        assert!(p.to_json().is_err());
    }
    #[test]
    fn nested_bindings_resolve_through_paths() {
        use tessera_geometry::ShapeSpec;
        let mut p = Project::default();
        p.model.shape = ShapeSpec::Union {
            shapes: vec![
                ShapeSpec::Box { length: 10.0, width: 10.0, height: 10.0 },
                ShapeSpec::Fillet {
                    base: Box::new(ShapeSpec::Sphere { radius: 2.0 }),
                    radius: 0.5,
                    edge_indices: vec![0],
                },
            ],
        };
        p.parameters.insert("h".into(), parameters::Expr::Value { value: 33.0 });
        p.parameters.insert("r".into(), parameters::Expr::Value { value: 4.0 });
        p.bindings.insert("shapes.0.height".into(), "h".into());
        p.bindings.insert("shapes.1.base.radius".into(), "r".into());
        let model = p.resolved_model().unwrap();
        let ShapeSpec::Union { shapes } = model.shape else { unreachable!() };
        assert!(matches!(shapes[0], ShapeSpec::Box { height: 33.0, .. }));
        assert!(matches!(&shapes[1], ShapeSpec::Fillet { base, .. } if matches!(**base, ShapeSpec::Sphere { radius: 4.0 })));
    }
    #[test]
    fn composite_shape_json_roundtrip() {
        let json = r#"{
          "version": 1,
          "model": { "name": "bracket", "shape": { "kind": "difference",
            "base": { "kind": "box", "length": 40, "width": 30, "height": 10 },
            "tools": [ { "kind": "cylinder", "radius": 5, "height": 20 } ] } }
        }"#;
        let p = Project::from_json(json).unwrap();
        let model = p.resolved_model().unwrap();
        assert!(matches!(model.shape, tessera_geometry::ShapeSpec::Difference { .. }));
        let q = Project::from_json(&p.to_json().unwrap()).unwrap();
        assert_eq!(q.model, p.model);
    }
}
