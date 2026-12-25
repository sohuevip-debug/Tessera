//! Skill resolution (`use_skill`): Tau ships skills as markdown documents with YAML frontmatter
//! (`name`, `description`). Tessera loads `SKILL.md` files from a skills directory and resolves
//! them by name with size limits.
use std::fs;
use std::path::{Path, PathBuf};

pub const MAX_SKILL_BYTES: usize = 64 * 1024;
pub const MAX_SKILLS: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub struct SkillMetadata {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct SkillStore {
    skills: Vec<SkillMetadata>,
}

impl SkillStore {
    pub fn empty() -> Self {
        Self { skills: Vec::new() }
    }

    /// Scans `root` for `SKILL.md` files (at the root or one or more directories deep).
    pub fn load(root: &Path) -> Result<Self, String> {
        let mut skills = Vec::new();
        if root.is_dir() {
            collect(root, &mut skills);
        }
        skills.sort_by(|a, b| a.name.cmp(&b.name));
        skills.dedup_by(|a, b| a.name == b.name);
        if skills.len() > MAX_SKILLS {
            skills.truncate(MAX_SKILLS);
        }
        Ok(Self { skills })
    }

    pub fn list(&self) -> &[SkillMetadata] {
        &self.skills
    }

    pub fn get(&self, name: &str) -> Option<&SkillMetadata> {
        self.skills.iter().find(|skill| skill.name == name)
    }

    /// Returns the skill's markdown body (frontmatter stripped) for the model.
    pub fn resolve(&self, name: &str) -> Result<String, String> {
        let metadata = self.get(name).ok_or_else(|| format!("Unknown skill: {name}"))?;
        let raw = fs::read_to_string(&metadata.path).map_err(|e| format!("Cannot read skill {name}: {e}"))?;
        if raw.len() > MAX_SKILL_BYTES {
            return Err(format!("Skill {name} exceeds {MAX_SKILL_BYTES} bytes"));
        }
        let body = split_frontmatter(&raw).map(|(_, body)| body).unwrap_or(raw.as_str());
        Ok(format!("# Skill: {}\n{}\n\n{}", metadata.name, metadata.description, body.trim()))
    }
}

fn collect(dir: &Path, out: &mut Vec<SkillMetadata>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out);
            continue;
        }
        if entry.file_name() != "SKILL.md" {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else { continue };
        if raw.len() > MAX_SKILL_BYTES {
            continue;
        }
        let Some((front, _)) = split_frontmatter(&raw) else { continue };
        let Some(name) = front.get("name").cloned() else { continue };
        if !valid_name(&name) {
            continue;
        }
        let description = front.get("description").cloned().unwrap_or_default();
        out.push(SkillMetadata { name, description, path });
    }
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Splits `---\nkey: value\n---\nbody` frontmatter. Values are plain scalars (quotes stripped).
pub fn split_frontmatter(raw: &str) -> Option<(std::collections::BTreeMap<String, String>, &str)> {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let rest = raw.strip_prefix("---\n").or_else(|| raw.strip_prefix("---\r\n"))?;
    let mut fields = std::collections::BTreeMap::new();
    let mut offset = 0usize;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed == "---" {
            let body_start = offset + line.len();
            return Some((fields, &rest[body_start..]));
        }
        if let Some((key, value)) = trimmed.split_once(':') {
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim().trim_matches('"').trim_matches('\'').to_owned();
            if !key.is_empty() {
                fields.insert(key, value);
            }
        }
        offset += line.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir() -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("tessera-skills-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn loads_skill_metadata_and_resolves_body() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("cad-box")).unwrap();
        fs::write(
            dir.join("cad-box/SKILL.md"),
            "---\nname: cad-box\ndescription: \"Build a box with a lid\"\n---\n\nUse `box_solid` then cut the lid.\n",
        )
        .unwrap();
        fs::create_dir_all(dir.join("invalid")).unwrap();
        fs::write(dir.join("invalid/SKILL.md"), "---\nname: Bad Name\ndescription: x\n---\nbody\n").unwrap();
        fs::write(dir.join("plain.md"), "no frontmatter").unwrap();
        let store = SkillStore::load(&dir).unwrap();
        assert_eq!(store.list().len(), 1);
        assert_eq!(store.list()[0].name, "cad-box");
        assert_eq!(store.list()[0].description, "Build a box with a lid");
        let resolved = store.resolve("cad-box").unwrap();
        assert!(resolved.starts_with("# Skill: cad-box\nBuild a box with a lid\n"));
        assert!(resolved.contains("Use `box_solid` then cut the lid."));
        assert!(!resolved.contains("description:"));
        assert!(store.resolve("missing").unwrap_err().contains("Unknown skill"));
    }

    #[test]
    fn missing_directory_yields_empty_store() {
        let store = SkillStore::load(Path::new("Z:/definitely/not/here")).unwrap();
        assert!(store.list().is_empty());
    }

    #[test]
    fn frontmatter_requires_closing_fence() {
        assert!(split_frontmatter("---\nname: x\n").is_none());
        let (fields, body) = split_frontmatter("---\nname: x\n---\nhello").unwrap();
        assert_eq!(fields["name"], "x");
        assert_eq!(body, "hello");
    }
}
