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
}

impl Default for Project {
    fn default() -> Self { Self { version: PROJECT_VERSION, model: ModelDefinition::starter() } }
}

impl Project {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != PROJECT_VERSION {
            return Err(format!("Unsupported project version {}; expected {}", self.version, PROJECT_VERSION));
        }
        self.model.validate()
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
    fn future_versions_refused() {
        let mut p = Project::default();
        p.version = 2;
        assert!(p.to_json().is_err());
    }
}
