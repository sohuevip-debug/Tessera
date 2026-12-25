//! Sandboxed project file tools (`read_file`, `edit_file`, `create_file`, `delete_file`,
//! `list_directory`, `grep`, `glob_search`). Every path is resolved inside a single root
//! directory; absolute paths, `..` traversal and symlink escapes are rejected.
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

pub const MAX_READ_BYTES: u64 = 512 * 1024;
pub const MAX_WRITE_BYTES: usize = 1024 * 1024;
pub const MAX_LIST_ENTRIES: usize = 1000;
pub const MAX_SEARCH_RESULTS: usize = 200;
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", ".workbuddy-ai"];

#[derive(Clone, Debug)]
pub struct FileSandbox {
    root: PathBuf,
}

impl FileSandbox {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, String> {
        let root = root.as_ref().canonicalize().map_err(|e| format!("Project root unavailable: {e}"))?;
        if !root.is_dir() {
            return Err("Project root is not a directory".into());
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves a project-relative path, rejecting absolute paths, parent components and any
    /// existing component that escapes the root (including symlinks).
    pub fn resolve(&self, relative: &str) -> Result<PathBuf, String> {
        if relative.contains('\0') {
            return Err("Path contains a NUL byte".into());
        }
        let candidate = Path::new(relative);
        if candidate.is_absolute() || relative.starts_with('/') || relative.starts_with('\\') {
            return Err("Path must be project-relative".into());
        }
        let mut depth = 0usize;
        for component in candidate.components() {
            match component {
                Component::Normal(_) => depth += 1,
                Component::CurDir => {}
                Component::ParentDir => {
                    if depth == 0 {
                        return Err("Path escapes the project root".into());
                    }
                    depth -= 1;
                }
                Component::RootDir | Component::Prefix(_) => return Err("Path must be project-relative".into()),
            }
        }
        let joined = self.root.join(candidate);
        // Canonicalize the longest existing ancestor to catch symlink escapes.
        let mut existing = joined.as_path();
        while !existing.exists() {
            existing = existing.parent().ok_or("Path escapes the project root")?;
        }
        let canonical = existing.canonicalize().map_err(|e| format!("Cannot resolve path: {e}"))?;
        if !canonical.starts_with(&self.root) {
            return Err("Path escapes the project root".into());
        }
        Ok(joined)
    }

    fn resolve_dir(&self, relative: &str) -> Result<PathBuf, String> {
        let path = self.resolve(relative)?;
        if !path.is_dir() {
            return Err(format!("Not a directory: {relative}"));
        }
        Ok(path)
    }

    pub fn read_file(&self, relative: &str, start_line: Option<u32>, end_line: Option<u32>) -> Result<String, String> {
        let path = self.resolve(relative)?;
        let metadata = fs::metadata(&path).map_err(|e| format!("Cannot read {relative}: {e}"))?;
        if !metadata.is_file() {
            return Err(format!("Not a file: {relative}"));
        }
        if metadata.len() > MAX_READ_BYTES {
            return Err(format!("File exceeds {MAX_READ_BYTES} bytes"));
        }
        let text = fs::read_to_string(&path).map_err(|e| format!("Cannot read {relative}: {e}"))?;
        match (start_line, end_line) {
            (None, None) => Ok(text),
            (start, end) => {
                let start = start.unwrap_or(1).max(1) as usize;
                let end = end.unwrap_or(u32::MAX) as usize;
                if end < start {
                    return Err("end_line must be >= start_line".into());
                }
                let lines: Vec<&str> = text.lines().collect();
                if start > lines.len().max(1) {
                    return Err(format!("start_line {start} is past the end of the file"));
                }
                let slice = &lines[(start - 1).min(lines.len())..end.min(lines.len())];
                let mut out = String::new();
                for (index, line) in slice.iter().enumerate() {
                    out.push_str(&format!("{}: {}\n", start + index, line));
                }
                Ok(out)
            }
        }
    }

    pub fn create_file(&self, relative: &str, content: &str) -> Result<String, String> {
        if content.len() > MAX_WRITE_BYTES {
            return Err(format!("Content exceeds {MAX_WRITE_BYTES} bytes"));
        }
        let path = self.resolve(relative)?;
        if path.exists() {
            return Err(format!("File already exists: {relative}"));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Cannot create directory: {e}"))?;
            let canonical = parent.canonicalize().map_err(|e| format!("Cannot resolve directory: {e}"))?;
            if !canonical.starts_with(&self.root) {
                return Err("Path escapes the project root".into());
            }
        }
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| format!("Cannot create {relative}: {e}"))?;
        file.write_all(content.as_bytes()).map_err(|e| format!("Cannot write {relative}: {e}"))?;
        Ok(format!("Created {relative} ({} bytes)", content.len()))
    }

    pub fn edit_file(&self, relative: &str, old_text: &str, new_text: &str) -> Result<String, String> {
        if old_text.is_empty() {
            return Err("old_text must not be empty".into());
        }
        let path = self.resolve(relative)?;
        let text = self.read_file(relative, None, None)?;
        let matches = text.matches(old_text).count();
        if matches == 0 {
            return Err("old_text was not found".into());
        }
        if matches > 1 {
            return Err(format!("old_text matched {matches} times; include more context"));
        }
        let updated = text.replacen(old_text, new_text, 1);
        if updated.len() > MAX_WRITE_BYTES {
            return Err(format!("Result exceeds {MAX_WRITE_BYTES} bytes"));
        }
        fs::write(&path, updated).map_err(|e| format!("Cannot write {relative}: {e}"))?;
        Ok(format!("Edited {relative}"))
    }

    pub fn delete_file(&self, relative: &str) -> Result<String, String> {
        let path = self.resolve(relative)?;
        let metadata = fs::metadata(&path).map_err(|e| format!("Cannot delete {relative}: {e}"))?;
        if !metadata.is_file() {
            return Err(format!("Not a file: {relative}"));
        }
        fs::remove_file(&path).map_err(|e| format!("Cannot delete {relative}: {e}"))?;
        Ok(format!("Deleted {relative}"))
    }

    pub fn list_directory(&self, relative: &str) -> Result<String, String> {
        let path = self.resolve_dir(relative)?;
        let mut entries = Vec::new();
        for entry in fs::read_dir(&path).map_err(|e| format!("Cannot list {relative}: {e}"))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            entries.push(if is_dir { format!("{name}/") } else { name });
            if entries.len() >= MAX_LIST_ENTRIES {
                break;
            }
        }
        entries.sort();
        if entries.is_empty() {
            return Ok("(empty directory)".into());
        }
        Ok(entries.join("\n"))
    }

    /// Literal text search across project files, optionally filtered by a glob.
    pub fn grep(&self, pattern: &str, relative: &str, glob: Option<&str>) -> Result<String, String> {
        if pattern.is_empty() {
            return Err("pattern must not be empty".into());
        }
        let base = if relative.is_empty() { self.root.clone() } else { self.resolve_dir(relative)? };
        let mut files = Vec::new();
        walk(&base, &mut files);
        let mut hits = Vec::new();
        for file in files {
            let rel = file.strip_prefix(&self.root).unwrap_or(&file).to_string_lossy().replace('\\', "/");
            if let Some(glob) = glob {
                if !glob_match(glob, &rel) {
                    continue;
                }
            }
            let Ok(text) = fs::read_to_string(&file) else { continue };
            for (index, line) in text.lines().enumerate() {
                if line.contains(pattern) {
                    hits.push(format!("{rel}:{}: {}", index + 1, line.trim_end()));
                    if hits.len() >= MAX_SEARCH_RESULTS {
                        return Ok(hits.join("\n"));
                    }
                }
            }
        }
        if hits.is_empty() {
            Ok("No matches".into())
        } else {
            Ok(hits.join("\n"))
        }
    }

    pub fn glob_search(&self, pattern: &str) -> Result<String, String> {
        if pattern.is_empty() {
            return Err("pattern must not be empty".into());
        }
        let mut files = Vec::new();
        walk(&self.root, &mut files);
        let mut matches = Vec::new();
        for file in files {
            let rel = file.strip_prefix(&self.root).unwrap_or(&file).to_string_lossy().replace('\\', "/");
            if glob_match(pattern, &rel) {
                matches.push(rel);
                if matches.len() >= MAX_SEARCH_RESULTS {
                    break;
                }
            }
        }
        matches.sort();
        if matches.is_empty() {
            Ok("No files match".into())
        } else {
            Ok(matches.join("\n"))
        }
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut children: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    children.sort_by_key(|e| e.file_name());
    for entry in children {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if let Some(name) = entry.file_name().to_str() {
                if SKIP_DIRS.contains(&name) {
                    continue;
                }
            }
            walk(&path, out);
        } else if kind.is_file() {
            out.push(path);
            if out.len() >= 10_000 {
                return;
            }
        }
    }
}

/// Glob matcher: `**` crosses `/`, `*` matches within a segment, `?` matches one non-separator
/// character. `*.rs` matches root-level files only; use `**/*.rs` for any depth.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pattern = pattern.replace('\\', "/");
    let path = path.replace('\\', "/");
    let p: Vec<&str> = pattern.split('/').collect();
    let s: Vec<&str> = path.split('/').collect();
    match_segments_lists(&p, &s)
}

fn match_segments_lists(pattern: &[&str], path: &[&str]) -> bool {
    match (pattern.first(), path.first()) {
        (None, None) => true,
        (Some(&"**"), _) => {
            match_segments_lists(&pattern[1..], path) || (!path.is_empty() && match_segments_lists(pattern, &path[1..]))
        }
        (None, _) | (_, None) => false,
        (Some(p), Some(s)) => match_segments(p, s) && match_segments_lists(&pattern[1..], &path[1..]),
    }
}

fn match_segments(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let mut dp = vec![vec![false; t.len() + 1]; p.len() + 1];
    dp[0][0] = true;
    for i in 0..p.len() {
        if p[i] == '*' {
            dp[i + 1][0] = dp[i][0];
        }
    }
    for i in 0..p.len() {
        for j in 0..t.len() {
            dp[i + 1][j + 1] = match p[i] {
                '*' => dp[i][j + 1] || dp[i + 1][j],
                '?' => dp[i][j] && t[j] != '/',
                c => dp[i][j] && c == t[j],
            };
        }
    }
    dp[p.len()][t.len()]
}

fn arg_str<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, String> {
    arguments[key].as_str().ok_or_else(|| format!("Missing string argument: {key}"))
}

/// Dispatches the seven filesystem tools; returns `None` when `name` is not a file tool.
pub fn execute_file_tool(sandbox: &FileSandbox, name: &str, arguments: &Value) -> Option<Result<String, String>> {
    let result = match name {
        "read_file" => (|| {
            let path = arg_str(arguments, "path")?;
            let start = arguments["start_line"].as_u64().map(|v| v as u32);
            let end = arguments["end_line"].as_u64().map(|v| v as u32);
            sandbox.read_file(path, start, end)
        })(),
        "create_file" => (|| sandbox.create_file(arg_str(arguments, "path")?, arg_str(arguments, "content")?))(),
        "edit_file" => (|| sandbox.edit_file(arg_str(arguments, "path")?, arg_str(arguments, "old_text")?, arg_str(arguments, "new_text")?))(),
        "delete_file" => (|| sandbox.delete_file(arg_str(arguments, "path")?))(),
        "list_directory" => (|| sandbox.list_directory(arguments["path"].as_str().unwrap_or("")))(),
        "grep" => (|| sandbox.grep(arg_str(arguments, "pattern")?, arguments["path"].as_str().unwrap_or(""), arguments["glob"].as_str()))(),
        "glob_search" => (|| sandbox.glob_search(arg_str(arguments, "pattern")?))(),
        _ => return None,
    };
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_project() -> FileSandbox {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("tessera-agent-files-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/main.rs"), "fn main() {\n    let size = 10.0;\n    println!(\"{size}\");\n}\n").unwrap();
        fs::write(dir.join("README.md"), "# demo\nTessera project\n").unwrap();
        FileSandbox::new(&dir).unwrap()
    }

    #[test]
    fn rejects_absolute_and_traversal_paths() {
        let sandbox = temp_project();
        assert!(sandbox.resolve("../outside").unwrap_err().contains("escapes"));
        assert!(sandbox.resolve("src/../../outside").unwrap_err().contains("escapes"));
        assert!(sandbox.resolve("/etc/passwd").unwrap_err().contains("project-relative"));
        assert!(sandbox.resolve("C:\\Windows\\win.ini").is_err());
        assert!(sandbox.read_file("../secret", None, None).is_err());
        assert!(sandbox.resolve("src/./main.rs").is_ok());
    }

    #[test]
    fn reads_ranges_and_rejects_large_files() {
        let sandbox = temp_project();
        let full = sandbox.read_file("src/main.rs", None, None).unwrap();
        assert!(full.contains("let size"));
        let range = sandbox.read_file("src/main.rs", Some(2), Some(3)).unwrap();
        assert_eq!(range, "2:     let size = 10.0;\n3:     println!(\"{size}\");\n");
        assert!(sandbox.read_file("src/main.rs", Some(9), None).is_err());
        assert!(sandbox.read_file("src/main.rs", Some(3), Some(2)).is_err());
        let big = sandbox.create_file("big.txt", &"x".repeat(MAX_WRITE_BYTES + 1)).unwrap_err();
        assert!(big.contains("exceeds"));
    }

    #[test]
    fn create_edit_delete_round_trip() {
        let sandbox = temp_project();
        sandbox.create_file("notes/todo.txt", "alpha\nbeta\n").unwrap();
        assert!(sandbox.create_file("notes/todo.txt", "again").unwrap_err().contains("already exists"));
        assert!(sandbox.edit_file("notes/todo.txt", "beta", "gamma").unwrap().contains("Edited"));
        assert_eq!(sandbox.read_file("notes/todo.txt", None, None).unwrap(), "alpha\ngamma\n");
        assert!(sandbox.edit_file("notes/todo.txt", "missing", "x").unwrap_err().contains("not found"));
        assert!(sandbox.edit_file("notes/todo.txt", "a", "x").unwrap_err().contains("matched"));
        sandbox.delete_file("notes/todo.txt").unwrap();
        assert!(sandbox.delete_file("notes/todo.txt").is_err());
        assert!(sandbox.delete_file("notes").is_err());
    }

    #[test]
    fn lists_directories_sorted_with_markers() {
        let sandbox = temp_project();
        let listing = sandbox.list_directory("").unwrap();
        assert_eq!(listing, "README.md\nsrc/");
        assert_eq!(sandbox.list_directory("src").unwrap(), "main.rs");
        assert!(sandbox.list_directory("missing").is_err());
    }

    #[test]
    fn grep_and_glob_search_files() {
        let sandbox = temp_project();
        let hits = sandbox.grep("size", "", None).unwrap();
        assert!(hits.contains("src/main.rs:2:"));
        assert!(hits.contains("src/main.rs:3:"));
        let scoped = sandbox.grep("Tessera", "", Some("*.md")).unwrap();
        assert_eq!(scoped, "README.md:2: Tessera project");
        assert_eq!(sandbox.grep("absent", "", None).unwrap(), "No matches");
        assert_eq!(sandbox.glob_search("**/*.rs").unwrap(), "src/main.rs");
        assert_eq!(sandbox.glob_search("*.md").unwrap(), "README.md");
        assert_eq!(sandbox.glob_search("**/*.json").unwrap(), "No files match");
    }

    #[test]
    fn glob_matcher_handles_wildcards() {
        assert!(glob_match("*.rs", "main.rs"));
        assert!(!glob_match("*.rs", "src/main.rs"));
        assert!(glob_match("src/*.rs", "src/main.rs"));
        assert!(glob_match("**/*.rs", "a/b/c/main.rs"));
        assert!(glob_match("**/*.rs", "main.rs"));
        assert!(glob_match("src/?.rs", "src/a.rs"));
        assert!(!glob_match("src/?.rs", "src/ab.rs"));
        assert!(glob_match("a/**/z.txt", "a/b/c/z.txt"));
    }

    #[test]
    fn dispatch_reports_missing_arguments() {
        let sandbox = temp_project();
        assert!(execute_file_tool(&sandbox, "read_file", &json!({})).unwrap().unwrap_err().contains("Missing string argument: path"));
        assert!(execute_file_tool(&sandbox, "not_a_tool", &json!({})).is_none());
        assert!(execute_file_tool(&sandbox, "list_directory", &json!({})).unwrap().is_ok());
    }
}
