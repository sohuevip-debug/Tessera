//! Rust model build pipeline: content-addressed caches, cancellation, diagnostics mapping and a
//! restricted subprocess for untrusted models.
//!
//! Model crates are ordinary Cargo binaries that write an exact B-Rep file to `argv[1]` and read
//! parameters from `TESSERA_PARAM_<name>` environment variables. The pipeline separates compilation
//! (cached by a hash of the crate's `Cargo.toml` and `src/` tree) from execution
//! (cached by source hash + parameter hash), so changing a parameter re-runs the cached binary
//! without recompiling, and re-running an unchanged model reads the cached artifact.
//!
//! Security: `TrustLevel::Untrusted` runs the model binary inside a Windows Job Object with a
//! process-memory limit, a per-process CPU-time limit, an active-process limit of one (no child
//! processes), kill-on-close, a scrubbed environment and a scratch working directory. Compilation
//! for untrusted models uses `cargo build --offline` with a toolchain environment allow-list.
//! Compile-time code execution (build scripts, proc macros) and filesystem/network access are not
//! isolated; see `docs/sandbox-policy.md`.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Environment prefix through which model parameters are passed to the model binary.
pub const PARAMETER_ENV_PREFIX: &str = "TESSERA_PARAM_";
/// Default number of cached output artifacts kept on disk.
pub const DEFAULT_CACHE_ENTRIES: usize = 32;
/// Environment variables kept when compiling or running untrusted code.
pub const UNTRUSTED_ENV_ALLOWLIST: &[&str] = &[
    "PATH", "PATHEXT", "SYSTEMROOT", "WINDIR", "COMSPEC", "TEMP", "TMP", "USERPROFILE",
    "HOMEDRIVE", "HOMEPATH", "APPDATA", "LOCALAPPDATA", "PROGRAMFILES", "PROGRAMFILES(X86)",
    "PROGRAMDATA", "COMMONPROGRAMFILES", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE", "OS",
    "CARGO_HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN", "LIB", "INCLUDE", "LIBPATH", "VCINSTALLDIR",
    "WINDOWS_SDK_DIR", "OCCT_ROOT",
];

/// Cooperative cancellation token shared with a running build.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self { Self::default() }
    pub fn cancel(&self) { self.0.store(true, Ordering::SeqCst); }
    pub fn is_cancelled(&self) -> bool { self.0.load(Ordering::SeqCst) }
}

/// How much the pipeline trusts the model crate and its dependencies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustLevel {
    /// Local source reviewed by the user: inherited environment, project working directory,
    /// generous timeout and no memory/CPU/process limits.
    Trusted,
    /// Unreviewed source: restricted subprocess policy (see `SandboxPolicy::for_trust`).
    Untrusted,
}

/// Limits and isolation applied to model compilation and execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SandboxPolicy {
    /// Wall-clock limit for compiling.
    pub compile_timeout: Duration,
    /// Wall-clock limit for running the model binary.
    pub run_timeout: Duration,
    /// Per-process CPU-time limit (zero = unlimited).
    pub cpu_time_limit: Duration,
    /// Per-process and job memory limit in bytes (zero = unlimited).
    pub memory_limit_bytes: usize,
    /// Maximum active processes in the job; `1` forbids child processes (zero = unlimited).
    pub active_process_limit: u32,
    /// Maximum accepted output artifact size in bytes.
    pub max_output_bytes: u64,
    /// Environment variables kept when compiling untrusted code (empty = inherit everything).
    pub env_allowlist: &'static [&'static str],
}

impl SandboxPolicy {
    pub fn for_trust(trust: TrustLevel) -> Self {
        match trust {
            TrustLevel::Trusted => Self {
                compile_timeout: Duration::from_secs(1800),
                run_timeout: Duration::from_secs(1800),
                cpu_time_limit: Duration::ZERO,
                memory_limit_bytes: 0,
                active_process_limit: 0,
                max_output_bytes: 512 * 1024 * 1024,
                env_allowlist: &[],
            },
            TrustLevel::Untrusted => Self {
                compile_timeout: Duration::from_secs(600),
                run_timeout: Duration::from_secs(60),
                cpu_time_limit: Duration::from_secs(20),
                memory_limit_bytes: 512 * 1024 * 1024,
                active_process_limit: 1,
                max_output_bytes: 64 * 1024 * 1024,
                env_allowlist: UNTRUSTED_ENV_ALLOWLIST,
            },
        }
    }
}

/// One structured compiler diagnostic mapped from Cargo's JSON output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildDiagnostic {
    pub level: String,
    pub code: String,
    pub message: String,
    pub file: Option<String>,
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub rendered: String,
}

/// Progress event emitted while compiling/running a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildEvent {
    Log(String),
    Diagnostic(BuildDiagnostic),
}

/// A Cargo JSON line relevant to the pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CargoEvent {
    Diagnostic(BuildDiagnostic),
    Executable(PathBuf),
    Other,
}

/// Parse one Cargo `--message-format=json` line.
pub fn parse_cargo_line(line: &str) -> CargoEvent {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else { return CargoEvent::Other };
    match value["reason"].as_str() {
        Some("compiler-message") => {
            let message = &value["message"];
            let level = message["level"].as_str().unwrap_or("note").to_owned();
            let text = message["message"].as_str().unwrap_or("").to_owned();
            let code = message["code"]["code"].as_str().unwrap_or("").to_owned();
            let rendered = message["rendered"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| text.clone());
            let primary = message["spans"]
                .as_array()
                .and_then(|spans| spans.iter().find(|span| span["is_primary"] == true).or_else(|| spans.first()));
            let file = primary
                .and_then(|span| span["file_name"].as_str())
                .map(|name| name.replace('\\', "/"));
            let line = primary.and_then(|span| span["line_start"].as_u64()).map(|v| v as usize);
            let column = primary.and_then(|span| span["column_start"].as_u64()).map(|v| v as usize);
            CargoEvent::Diagnostic(BuildDiagnostic { level, code, message: text, file, line, column, rendered })
        }
        Some("compiler-artifact") => match value["executable"].as_str() {
            Some(path) if !path.is_empty() => CargoEvent::Executable(PathBuf::from(path)),
            _ => CargoEvent::Other,
        },
        _ => CargoEvent::Other,
    }
}

/// Request to build one Rust model binary.
#[derive(Debug, Clone)]
pub struct BuildRequest {
    /// Path to the model crate's `Cargo.toml`.
    pub manifest: PathBuf,
    /// Binary target name (`cargo build --bin <package>`).
    pub package: String,
    /// Scalar parameters passed as `TESSERA_PARAM_<name>` environment variables.
    pub parameters: BTreeMap<String, f64>,
    pub trust: TrustLevel,
}

/// A successfully built (or cached) exact B-Rep artifact.
#[derive(Debug, Clone)]
pub struct BuildArtifact {
    /// Combined cache key (`<source_hash>-<parameters_hash>`).
    pub key: String,
    pub source_hash: String,
    pub parameters_hash: String,
    /// Exact B-Rep bytes produced by the model binary.
    pub bytes: Vec<u8>,
    /// True when the artifact came from the output cache without compiling or running.
    pub from_cache: bool,
    /// True when this build compiled the model binary.
    pub compiled: bool,
    pub elapsed: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildError {
    InvalidRequest(String),
    CompileFailed { diagnostics: Vec<BuildDiagnostic>, log: String },
    CompileTimedOut,
    Cancelled,
    RunFailed { status: String, log: String },
    RunTimedOut,
    OutputInvalid(String),
    Io(String),
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BuildError::InvalidRequest(m) => write!(f, "Invalid build request: {m}"),
            BuildError::CompileFailed { diagnostics, .. } => {
                let errors = diagnostics.iter().filter(|d| d.level == "error").count();
                match diagnostics.iter().find(|d| d.level == "error") {
                    Some(first) => write!(f, "Rust compilation failed with {errors} error(s): {}", first.message),
                    None => write!(f, "Rust compilation failed"),
                }
            }
            BuildError::CompileTimedOut => write!(f, "Rust compilation timed out"),
            BuildError::Cancelled => write!(f, "Build cancelled"),
            BuildError::RunFailed { status, .. } => write!(f, "Model binary failed: {status}"),
            BuildError::RunTimedOut => write!(f, "Model binary timed out"),
            BuildError::OutputInvalid(m) => write!(f, "Invalid model output: {m}"),
            BuildError::Io(m) => write!(f, "Build I/O error: {m}"),
        }
    }
}

impl std::error::Error for BuildError {}

/// Disk-backed model build pipeline.
pub struct ModelBuildPipeline {
    cache_dir: PathBuf,
    max_entries: usize,
}

impl ModelBuildPipeline {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        Self { cache_dir: cache_dir.into(), max_entries: DEFAULT_CACHE_ENTRIES }
    }

    pub fn cache_dir(&self) -> &Path { &self.cache_dir }
    pub fn max_entries(&self) -> usize { self.max_entries }
    pub fn set_max_entries(&mut self, max_entries: usize) { self.max_entries = max_entries.max(1); }

    /// Remove a cached output artifact (for example after the kernel rejects it on import).
    pub fn invalidate(&self, artifact_key: &str) -> Result<(), String> {
        let path = self.cache_dir.join("out").join(format!("{artifact_key}.brep"));
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Remove cached binaries and outputs.
    pub fn clear(&self) -> Result<(), String> {
        for dir in [self.cache_dir.join("bin"), self.cache_dir.join("out")] {
            if dir.exists() {
                std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    /// Build (or fetch from cache) the model's exact B-Rep artifact.
    pub fn build(
        &mut self,
        request: &BuildRequest,
        cancel: &CancelToken,
        on_event: &mut dyn FnMut(BuildEvent),
    ) -> Result<BuildArtifact, BuildError> {
        let started = Instant::now();
        let policy = SandboxPolicy::for_trust(request.trust);
        let manifest = request
            .manifest
            .canonicalize()
            .map_err(|e| BuildError::InvalidRequest(format!("Manifest not found: {e}")))?;
        if manifest.file_name().and_then(|n| n.to_str()) != Some("Cargo.toml") {
            return Err(BuildError::InvalidRequest("Expected a Cargo.toml manifest".into()));
        }
        let root = manifest.parent().ok_or_else(|| BuildError::InvalidRequest("Manifest has no directory".into()))?.to_path_buf();
        validate_package(&request.package)?;
        validate_parameters(&request.parameters)?;

        let source_hash = hash_project(&manifest).map_err(BuildError::Io)?;
        let parameters_hash = hash_parameters(&request.parameters);
        // The trust level is part of the output key: an untrusted run sees a scrubbed environment
        // and must never reuse (or poison) a trusted artifact.
        let trust_tag = match request.trust {
            TrustLevel::Trusted => "trusted",
            TrustLevel::Untrusted => "untrusted",
        };
        let key = format!("{source_hash}-{parameters_hash}-{trust_tag}");
        let bin_path = self.cache_dir.join("bin").join(binary_name(&source_hash));
        let out_path = self.cache_dir.join("out").join(format!("{key}.brep"));
        std::fs::create_dir_all(self.cache_dir.join("out")).map_err(|e| BuildError::Io(e.to_string()))?;
        std::fs::create_dir_all(self.cache_dir.join("bin")).map_err(|e| BuildError::Io(e.to_string()))?;
        if cancel.is_cancelled() {
            return Err(BuildError::Cancelled);
        }

        // 1. Unchanged source and parameters: reuse the cached artifact.
        if let Some(bytes) = read_cached_artifact(&out_path, policy.max_output_bytes) {
            return Ok(BuildArtifact {
                key,
                source_hash,
                parameters_hash,
                bytes,
                from_cache: true,
                compiled: false,
                elapsed: started.elapsed(),
            });
        }

        // 2. Source changed (or first build): compile into the binary cache.
        let mut compiled = false;
        if !bin_path.is_file() {
            let executable = compile_model(&manifest, &root, &request.package, request.trust, &policy, cancel, on_event)?;
            let temp = bin_path.with_extension(format!("tmp-{}", std::process::id()));
            std::fs::copy(&executable, &temp).map_err(|e| BuildError::Io(format!("Caching model binary failed: {e}")))?;
            if bin_path.exists() {
                let _ = std::fs::remove_file(&bin_path);
            }
            std::fs::rename(&temp, &bin_path).map_err(|e| BuildError::Io(format!("Caching model binary failed: {e}")))?;
            compiled = true;
        }
        if cancel.is_cancelled() {
            return Err(BuildError::Cancelled);
        }

        // 3. Run the cached binary with the requested parameters.
        let bytes = run_model(&bin_path, &root, &self.cache_dir, request, &policy, cancel, on_event)?;

        // 4. Store the artifact atomically and prune old outputs.
        write_atomic(&out_path, &bytes).map_err(BuildError::Io)?;
        prune_outputs(&self.cache_dir.join("out"), self.max_entries);
        Ok(BuildArtifact {
            key,
            source_hash,
            parameters_hash,
            bytes,
            from_cache: false,
            compiled,
            elapsed: started.elapsed(),
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Hashing
// ---------------------------------------------------------------------------------------------

/// SHA-256 of `bytes` as lowercase hex (FIPS 180-4, self-contained).
pub fn sha256_hex(bytes: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut message = bytes.to_vec();
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(value);
        }
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}

/// Hash the crate's `Cargo.toml` and every file under `src/`.
///
/// `Cargo.lock` is deliberately excluded: Cargo creates or updates it during the first build, and
/// it must not invalidate the binary compiled from unchanged authored source.
pub fn hash_project(manifest: &Path) -> Result<String, String> {
    let root = manifest.parent().ok_or("Manifest has no directory")?;
    let mut files = vec![manifest.to_path_buf()];
    collect_files(&root.join("src"), &mut files)?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for file in files {
        let relative = file.strip_prefix(root).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
        let content = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        entries.push((relative, content));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut buffer = Vec::new();
    for (relative, content) in entries {
        buffer.extend_from_slice(relative.as_bytes());
        buffer.push(0);
        buffer.extend_from_slice(&(content.len() as u64).to_le_bytes());
        buffer.extend_from_slice(&content);
    }
    Ok(sha256_hex(&buffer))
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_files(&path, out)?;
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn validate_package(package: &str) -> Result<(), BuildError> {
    if package.is_empty()
        || package.len() > 64
        || !package.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(BuildError::InvalidRequest("Invalid Cargo binary name".into()));
    }
    Ok(())
}

fn validate_parameters(parameters: &BTreeMap<String, f64>) -> Result<(), BuildError> {
    if parameters.len() > 64 {
        return Err(BuildError::InvalidRequest("Too many parameters (limit 64)".into()));
    }
    for (name, value) in parameters {
        let valid_name = !name.is_empty()
            && name.len() <= 64
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !name.starts_with(|c: char| c.is_ascii_digit());
        if !valid_name {
            return Err(BuildError::InvalidRequest(format!("Invalid parameter name: {name:?}")));
        }
        if !value.is_finite() {
            return Err(BuildError::InvalidRequest(format!("Parameter {name} must be finite")));
        }
    }
    Ok(())
}

/// Canonical hash of the parameter map (order-independent, distinguishes equal-looking values).
pub fn hash_parameters(parameters: &BTreeMap<String, f64>) -> String {
    let mut buffer = String::new();
    for (name, value) in parameters {
        // Normalise -0.0 to 0.0 so equivalent requests share a cache entry.
        let value = if *value == 0.0 { 0.0 } else { *value };
        buffer.push_str(name);
        buffer.push('=');
        buffer.push_str(&format!("{:016x}", value.to_bits()));
        buffer.push('\n');
    }
    sha256_hex(buffer.as_bytes())
}

fn binary_name(source_hash: &str) -> String {
    if cfg!(windows) {
        format!("model-{source_hash}.exe")
    } else {
        format!("model-{source_hash}")
    }
}

// ---------------------------------------------------------------------------------------------
// Compilation and execution
// ---------------------------------------------------------------------------------------------

fn spawn_line_reader<R: Read + Send + 'static>(reader: R, tx: mpsc::Sender<String>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(reader);
        let mut buffer = Vec::new();
        loop {
            buffer.clear();
            match reader.read_until(b'\n', &mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            if buffer.len() > 65_536 {
                buffer.truncate(65_536);
            }
            let line = String::from_utf8_lossy(&buffer).trim_end().to_owned();
            if tx.send(line).is_err() {
                break;
            }
        }
    })
}

fn push_log(line: &str, log: &mut String, on_event: &mut dyn FnMut(BuildEvent)) {
    if log.len() < 256 * 1024 {
        log.push_str(line);
        log.push('\n');
    }
    on_event(BuildEvent::Log(line.to_owned()));
}

fn process_line(
    line: String,
    json: bool,
    on_event: &mut dyn FnMut(BuildEvent),
    diagnostics: &mut Vec<BuildDiagnostic>,
    executable: &mut Option<PathBuf>,
    log: &mut String,
) {
    if json && line.trim_start().starts_with('{') {
        match parse_cargo_line(&line) {
            CargoEvent::Diagnostic(diagnostic) => {
                for rendered in diagnostic.rendered.lines() {
                    push_log(rendered, log, on_event);
                }
                on_event(BuildEvent::Diagnostic(diagnostic.clone()));
                diagnostics.push(diagnostic);
                return;
            }
            CargoEvent::Executable(path) => {
                *executable = Some(path);
                return;
            }
            CargoEvent::Other => return,
        }
    }
    push_log(&line, log, on_event);
}

fn drain_channel(
    rx: &mpsc::Receiver<String>,
    json: bool,
    on_event: &mut dyn FnMut(BuildEvent),
    diagnostics: &mut Vec<BuildDiagnostic>,
    executable: &mut Option<PathBuf>,
    log: &mut String,
) {
    for line in rx.try_iter() {
        process_line(line, json, on_event, diagnostics, executable, log);
    }
}

enum WaitResult {
    Exited(ExitStatus),
    Cancelled,
    TimedOut,
}

fn wait_for_child(
    child: &mut Child,
    cancel: &CancelToken,
    timeout: Duration,
    job: Option<&JobHandle>,
    mut pump: impl FnMut(),
) -> Result<WaitResult, String> {
    let started = Instant::now();
    loop {
        pump();
        if cancel.is_cancelled() {
            terminate_child(child, job);
            let _ = child.wait();
            pump();
            return Ok(WaitResult::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                pump();
                return Ok(WaitResult::Exited(status));
            }
            Ok(None) if started.elapsed() >= timeout => {
                terminate_child(child, job);
                let _ = child.wait();
                pump();
                return Ok(WaitResult::TimedOut);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(error) => {
                terminate_child(child, job);
                let _ = child.wait();
                return Err(error.to_string());
            }
        }
    }
}

fn terminate_child(child: &mut Child, job: Option<&JobHandle>) {
    match job {
        Some(job) => job.terminate(),
        None => {
            let _ = child.kill();
        }
    }
}

fn apply_compile_environment(cmd: &mut Command, trust: TrustLevel, policy: &SandboxPolicy) {
    if trust == TrustLevel::Untrusted {
        cmd.env_clear();
        for key in policy.env_allowlist {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd.env("CARGO_NET_OFFLINE", "true");
    }
}

fn compile_model(
    manifest: &Path,
    root: &Path,
    package: &str,
    trust: TrustLevel,
    policy: &SandboxPolicy,
    cancel: &CancelToken,
    on_event: &mut dyn FnMut(BuildEvent),
) -> Result<PathBuf, BuildError> {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(root)
        .arg("build")
        .arg("--offline")
        .arg("--manifest-path")
        .arg(manifest)
        .args(["--message-format=json", "--bin", package])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    apply_compile_environment(&mut cmd, trust, policy);
    #[cfg(windows)]
    if trust == TrustLevel::Untrusted {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| BuildError::Io(format!("Cargo unavailable: {e}")))?;
    let (out_tx, out_rx) = mpsc::channel::<String>();
    let (err_tx, err_rx) = mpsc::channel::<String>();
    let out_thread = child.stdout.take().map(|out| spawn_line_reader(out, out_tx));
    let err_thread = child.stderr.take().map(|err| spawn_line_reader(err, err_tx));
    let mut diagnostics = Vec::new();
    let mut executable = None;
    let mut log = String::new();
    let outcome = wait_for_child(&mut child, cancel, policy.compile_timeout, None, || {
        drain_channel(&out_rx, true, on_event, &mut diagnostics, &mut executable, &mut log);
        drain_channel(&err_rx, false, on_event, &mut diagnostics, &mut executable, &mut log);
    })
    .map_err(BuildError::Io)?;
    for handle in [out_thread, err_thread].into_iter().flatten() {
        let _ = handle.join();
    }
    drain_channel(&out_rx, true, on_event, &mut diagnostics, &mut executable, &mut log);
    drain_channel(&err_rx, false, on_event, &mut diagnostics, &mut executable, &mut log);
    match outcome {
        WaitResult::Cancelled => Err(BuildError::Cancelled),
        WaitResult::TimedOut => Err(BuildError::CompileTimedOut),
        WaitResult::Exited(status) if !status.success() => Err(BuildError::CompileFailed { diagnostics, log }),
        WaitResult::Exited(_) => executable.ok_or_else(|| BuildError::OutputInvalid("Cargo reported success but produced no executable".into())),
    }
}

/// Temporary per-run directory; removed on drop.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn create(base: &Path) -> Result<Self, BuildError> {
        let base = base.join("tmp");
        std::fs::create_dir_all(&base).map_err(|e| BuildError::Io(e.to_string()))?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let path = base.join(format!("run-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&path).map_err(|e| BuildError::Io(e.to_string()))?;
        Ok(Self(path))
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run_model(
    binary: &Path,
    root: &Path,
    cache_dir: &Path,
    request: &BuildRequest,
    policy: &SandboxPolicy,
    cancel: &CancelToken,
    on_event: &mut dyn FnMut(BuildEvent),
) -> Result<Vec<u8>, BuildError> {
    let scratch = ScratchDir::create(cache_dir)?;
    let output = scratch.0.join("model.brep");
    let mut cmd = Command::new(binary);
    cmd.arg(&output)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if request.trust == TrustLevel::Untrusted {
        cmd.current_dir(&scratch.0);
        cmd.env_clear();
        for key in ["SYSTEMROOT", "WINDIR"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd.env("TEMP", &scratch.0).env("TMP", &scratch.0);
    } else {
        cmd.current_dir(root);
    }
    for (name, value) in &request.parameters {
        cmd.env(format!("{PARAMETER_ENV_PREFIX}{name}"), format!("{value}"));
    }
    #[cfg(windows)]
    if request.trust == TrustLevel::Untrusted {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| BuildError::Io(format!("Model binary did not start: {e}")))?;
    // The job is created before the process is assigned; an untrusted model fails closed if the
    // sandbox cannot be applied.
    let job = match JobHandle::create(policy) {
        Ok(job) => match job.assign(&child) {
            Ok(()) => Some(job),
            Err(error) if request.trust == TrustLevel::Untrusted => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(BuildError::Io(format!("Sandbox unavailable: {error}")));
            }
            Err(_) => None,
        },
        Err(error) if request.trust == TrustLevel::Untrusted => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(BuildError::Io(format!("Sandbox unavailable: {error}")));
        }
        Err(_) => None,
    };
    let (out_tx, out_rx) = mpsc::channel::<String>();
    let (err_tx, err_rx) = mpsc::channel::<String>();
    let out_thread = child.stdout.take().map(|out| spawn_line_reader(out, out_tx));
    let err_thread = child.stderr.take().map(|err| spawn_line_reader(err, err_tx));
    let mut diagnostics = Vec::new();
    let mut executable = None;
    let mut log = String::new();
    let outcome = wait_for_child(&mut child, cancel, policy.run_timeout, job.as_ref(), || {
        drain_channel(&out_rx, false, on_event, &mut diagnostics, &mut executable, &mut log);
        drain_channel(&err_rx, false, on_event, &mut diagnostics, &mut executable, &mut log);
    })
    .map_err(BuildError::Io)?;
    for handle in [out_thread, err_thread].into_iter().flatten() {
        let _ = handle.join();
    }
    drain_channel(&out_rx, false, on_event, &mut diagnostics, &mut executable, &mut log);
    drain_channel(&err_rx, false, on_event, &mut diagnostics, &mut executable, &mut log);
    drop(job);
    match outcome {
        WaitResult::Cancelled => Err(BuildError::Cancelled),
        WaitResult::TimedOut => Err(BuildError::RunTimedOut),
        WaitResult::Exited(status) if !status.success() => {
            Err(BuildError::RunFailed { status: format!("{status}"), log })
        }
        WaitResult::Exited(_) => {
            let metadata = std::fs::metadata(&output)
                .map_err(|e| BuildError::OutputInvalid(format!("Model did not produce an output file: {e}")))?;
            if !metadata.is_file() {
                return Err(BuildError::OutputInvalid("Model output is not a regular file".into()));
            }
            if metadata.len() == 0 {
                return Err(BuildError::OutputInvalid("Model output is empty".into()));
            }
            if metadata.len() > policy.max_output_bytes {
                return Err(BuildError::OutputInvalid(format!(
                    "Model output is {} bytes (limit {})",
                    metadata.len(),
                    policy.max_output_bytes
                )));
            }
            std::fs::read(&output).map_err(|e| BuildError::Io(e.to_string()))
        }
    }
}

fn read_cached_artifact(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > max_bytes {
        let _ = std::fs::remove_file(path);
        return None;
    }
    match std::fs::read(path) {
        Ok(bytes) if !bytes.is_empty() => Some(bytes),
        _ => {
            let _ = std::fs::remove_file(path);
            None
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temp = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&temp, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        e.to_string()
    })
}

fn prune_outputs(out_dir: &Path, max_entries: usize) {
    let Ok(entries) = std::fs::read_dir(out_dir) else { return };
    let mut outputs: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("brep"))
        .map(|entry| {
            let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH);
            (modified, entry.path())
        })
        .collect();
    if outputs.len() <= max_entries {
        return;
    }
    outputs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in outputs.into_iter().skip(max_entries) {
        let _ = std::fs::remove_file(path);
    }
}

// ---------------------------------------------------------------------------------------------
// Platform sandbox: Windows Job Object (restricted subprocess)
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
struct JobHandle {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
impl JobHandle {
    fn create(policy: &SandboxPolicy) -> Result<Self, String> {
        use std::ffi::c_void;
        use std::mem::{size_of, zeroed};
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
            JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
            JOB_OBJECT_LIMIT_PROCESS_TIME, JobObjectExtendedLimitInformation, SetInformationJobObject,
        };
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return Err(format!("CreateJobObjectW failed: {}", std::io::Error::last_os_error()));
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        let mut flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if policy.active_process_limit > 0 {
            flags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            info.BasicLimitInformation.ActiveProcessLimit = policy.active_process_limit;
        }
        if policy.memory_limit_bytes > 0 {
            flags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_JOB_MEMORY;
            info.ProcessMemoryLimit = policy.memory_limit_bytes;
            info.JobMemoryLimit = policy.memory_limit_bytes;
        }
        if !policy.cpu_time_limit.is_zero() {
            flags |= JOB_OBJECT_LIMIT_PROCESS_TIME;
            // 100-nanosecond units, saturating at i64::MAX.
            let ticks = (policy.cpu_time_limit.as_nanos() / 100).min(i64::MAX as u128) as i64;
            info.BasicLimitInformation.PerProcessUserTimeLimit = ticks;
        }
        info.BasicLimitInformation.LimitFlags = flags;
        let ok = unsafe {
            SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if ok == 0 {
            let error = std::io::Error::last_os_error();
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
            return Err(format!("SetInformationJobObject failed: {error}"));
        }
        Ok(Self { handle })
    }

    fn assign(&self, child: &Child) -> Result<(), String> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        let ok = unsafe { AssignProcessToJobObject(self.handle, child.as_raw_handle() as HANDLE) };
        if ok == 0 {
            return Err(format!("AssignProcessToJobObject failed: {}", std::io::Error::last_os_error()));
        }
        Ok(())
    }

    fn terminate(&self) {
        unsafe { windows_sys::Win32::System::JobObjects::TerminateJobObject(self.handle, 1) };
    }
}

#[cfg(windows)]
impl Drop for JobHandle {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
    }
}

/// Non-Windows fallback: no Job Object limits are applied; timeouts, cancellation, environment
/// scrubbing and scratch working directory still apply.
#[cfg(not(windows))]
struct JobHandle;

#[cfg(not(windows))]
impl JobHandle {
    fn create(_policy: &SandboxPolicy) -> Result<Self, String> { Ok(Self) }
    fn assign(&self, _child: &Child) -> Result<(), String> { Ok(()) }
    fn terminate(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("tessera-pipeline-{tag}-{}-{stamp}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self { Self(temp_dir(tag)) }
        fn path(&self) -> &Path { &self.0 }
    }
    impl Drop for TempDir {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    fn write_crate(root: &Path, name: &str, main_rs: &str) {
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[[bin]]\nname = \"{name}\"\npath = \"src/main.rs\"\n\n[workspace]\n"
            ),
        )
        .unwrap();
        std::fs::write(root.join("src/main.rs"), main_rs).unwrap();
    }

    fn request(root: &Path, name: &str, trust: TrustLevel, params: &[(&str, f64)]) -> BuildRequest {
        BuildRequest {
            manifest: root.join("Cargo.toml"),
            package: name.to_owned(),
            parameters: params.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
            trust,
        }
    }

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(sha256_hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // Multi-block input (> 64 bytes) with the length in the padding block.
        assert_eq!(sha256_hex(&vec![b'a'; 1000]), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
    }

    #[test]
    fn parameters_hash_is_order_independent_and_validated() {
        let a: BTreeMap<String, f64> = [("height".to_owned(), 10.0), ("width".to_owned(), 20.0)].into_iter().collect();
        let b: BTreeMap<String, f64> = [("width".to_owned(), 20.0), ("height".to_owned(), 10.0)].into_iter().collect();
        assert_eq!(hash_parameters(&a), hash_parameters(&b));
        let c: BTreeMap<String, f64> = [("height".to_owned(), 11.0), ("width".to_owned(), 20.0)].into_iter().collect();
        assert_ne!(hash_parameters(&a), hash_parameters(&c));
        // -0.0 and 0.0 are the same request.
        let zero: BTreeMap<String, f64> = [("x".to_owned(), 0.0)].into_iter().collect();
        let neg_zero: BTreeMap<String, f64> = [("x".to_owned(), -0.0)].into_iter().collect();
        assert_eq!(hash_parameters(&zero), hash_parameters(&neg_zero));

        assert!(validate_parameters(&a).is_ok());
        let bad_name: BTreeMap<String, f64> = [("1bad".to_owned(), 1.0)].into_iter().collect();
        assert!(validate_parameters(&bad_name).is_err());
        let nan: BTreeMap<String, f64> = [("x".to_owned(), f64::NAN)].into_iter().collect();
        assert!(validate_parameters(&nan).is_err());
        assert!(validate_package("model-1").is_ok());
        assert!(validate_package("bad name").is_err());
    }

    #[test]
    fn cargo_json_lines_map_to_diagnostics_and_executables() {
        let error = serde_json::json!({
            "reason": "compiler-message",
            "message": {
                "level": "error",
                "message": "mismatched types",
                "code": { "code": "E0308" },
                "rendered": "error[E0308]: mismatched types\n --> src/main.rs:2:18",
                "spans": [
                    { "is_primary": false, "file_name": "src/other.rs", "line_start": 9, "column_start": 1 },
                    { "is_primary": true, "file_name": "src/main.rs", "line_start": 2, "column_start": 18 }
                ]
            }
        })
        .to_string();
        match parse_cargo_line(&error) {
            CargoEvent::Diagnostic(d) => {
                assert_eq!(d.level, "error");
                assert_eq!(d.code, "E0308");
                assert_eq!(d.message, "mismatched types");
                assert_eq!(d.file.as_deref(), Some("src/main.rs"));
                assert_eq!(d.line, Some(2));
                assert_eq!(d.column, Some(18));
                assert!(d.rendered.contains("src/main.rs:2:18"));
            }
            other => panic!("expected diagnostic, got {other:?}"),
        }
        let warning = serde_json::json!({
            "reason": "compiler-message",
            "message": { "level": "warning", "message": "unused variable", "code": null, "spans": [] }
        })
        .to_string();
        match parse_cargo_line(&warning) {
            CargoEvent::Diagnostic(d) => {
                assert_eq!(d.level, "warning");
                assert_eq!(d.code, "");
                assert_eq!(d.file, None);
                assert_eq!(d.message, "unused variable");
            }
            other => panic!("expected warning, got {other:?}"),
        }
        let artifact = serde_json::json!({
            "reason": "compiler-artifact",
            "executable": "/tmp/model",
            "target": { "kind": ["bin"], "name": "model" }
        })
        .to_string();
        assert_eq!(parse_cargo_line(&artifact), CargoEvent::Executable(PathBuf::from("/tmp/model")));
        assert_eq!(parse_cargo_line(r#"{"reason":"build-finished","success":true}"#), CargoEvent::Other);
        assert_eq!(parse_cargo_line("not json"), CargoEvent::Other);
    }

    #[test]
    fn cache_prunes_old_outputs_and_invalidates() {
        let dir = TempDir::new("prune");
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        for i in 0..5 {
            std::fs::write(out.join(format!("k{i}.brep")), b"data").unwrap();
        }
        prune_outputs(&out, 2);
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2);
        let mut pipeline = ModelBuildPipeline::new(dir.path());
        pipeline.set_max_entries(1);
        std::fs::write(out.join("artifact.brep"), b"data").unwrap();
        pipeline.invalidate("artifact").unwrap();
        assert!(!out.join("artifact.brep").exists());
        pipeline.invalidate("missing").unwrap();
    }

    #[test]
    fn build_cache_incremental_rebuild_and_diagnostics() {
        let root = TempDir::new("model");
        let cache = TempDir::new("cache");
        let name = "tessera-pipeline-model";
        let main_rs = r#"use std::{env, fs};
fn main() {
    let out = env::args().nth(1).expect("output path");
    let size: f64 = env::var("TESSERA_PARAM_size").ok().and_then(|v| v.parse().ok()).unwrap_or(10.0);
    fs::write(out, format!("size={size}")).expect("write output");
}
"#;
        write_crate(root.path(), name, main_rs);
        let mut pipeline = ModelBuildPipeline::new(cache.path());
        let cancel = CancelToken::new();
        let mut events = Vec::new();
        let mut sink = |event: BuildEvent| {
            if let BuildEvent::Log(line) = &event {
                if !line.is_empty() { events.push(line.clone()); }
            }
        };

        let first = pipeline.build(&request(root.path(), name, TrustLevel::Trusted, &[("size", 10.0)]), &cancel, &mut sink).unwrap();
        assert!(first.compiled && !first.from_cache);
        assert_eq!(first.bytes, b"size=10");
        assert_eq!(first.key, format!("{}-{}-trusted", first.source_hash, first.parameters_hash));

        // Same source + same parameters: artifact cache hit, no compile, no run.
        let second = pipeline.build(&request(root.path(), name, TrustLevel::Trusted, &[("size", 10.0)]), &cancel, &mut sink).unwrap();
        assert!(second.from_cache && !second.compiled);
        assert_eq!(second.bytes, b"size=10");

        // Same source + new parameter: cached binary re-run, no compile.
        let third = pipeline.build(&request(root.path(), name, TrustLevel::Trusted, &[("size", 25.0)]), &cancel, &mut sink).unwrap();
        assert!(!third.from_cache && !third.compiled);
        assert_eq!(third.bytes, b"size=25");
        assert_eq!(third.source_hash, first.source_hash);
        assert_ne!(third.key, first.key);

        // Source edit: recompiled and re-run.
        std::fs::write(root.path().join("src/main.rs"), format!("// edited\n{main_rs}")).unwrap();
        let fourth = pipeline.build(&request(root.path(), name, TrustLevel::Trusted, &[("size", 25.0)]), &cancel, &mut sink).unwrap();
        assert!(fourth.compiled && !fourth.from_cache);
        assert_eq!(fourth.bytes, b"size=25");
        assert_ne!(fourth.source_hash, first.source_hash);

        // Compile errors map to structured diagnostics with file/line/code.
        let broken = TempDir::new("broken");
        write_crate(broken.path(), "tessera-pipeline-broken", "fn main() { let x: u32 = \"text\"; let _ = x; }\n");
        let error = pipeline.build(&request(broken.path(), "tessera-pipeline-broken", TrustLevel::Trusted, &[]), &cancel, &mut sink).unwrap_err();
        match error {
            BuildError::CompileFailed { diagnostics, .. } => {
                let error = diagnostics.iter().find(|d| d.level == "error").expect("error diagnostic");
                assert_eq!(error.code, "E0308");
                assert_eq!(error.file.as_deref(), Some("src/main.rs"));
                assert!(error.line.is_some() && error.column.is_some());
            }
            other => panic!("expected compile failure, got {other:?}"),
        }

        // Parameter change on an unchanged source never writes to the binary cache twice.
        let binaries = std::fs::read_dir(cache.path().join("bin")).unwrap().count();
        assert_eq!(binaries, 2, "one binary per source hash (model + broken crate)");
    }

    #[test]
    fn cancellation_stops_a_running_model_without_caching() {
        let root = TempDir::new("slow");
        let cache = TempDir::new("cache");
        write_crate(
            root.path(),
            "tessera-pipeline-slow",
            "fn main() { std::thread::sleep(std::time::Duration::from_secs(30)); }\n",
        );
        let mut pipeline = ModelBuildPipeline::new(cache.path());
        let cancel = CancelToken::new();
        let trigger = cancel.clone();
        let worker = std::thread::spawn(move || {
            let mut sink = |_event: BuildEvent| {};
            pipeline.build(&request(root.path(), "tessera-pipeline-slow", TrustLevel::Trusted, &[]), &cancel, &mut sink)
        });
        // Wait until the binary has been compiled and the model is running, then cancel.
        let started = Instant::now();
        while !cache.path().join("bin").read_dir().map(|mut d| d.next().is_some()).unwrap_or(false) {
            assert!(started.elapsed() < Duration::from_secs(120), "compile did not finish");
            std::thread::sleep(Duration::from_millis(50));
        }
        std::thread::sleep(Duration::from_millis(300));
        let cancelled_at = Instant::now();
        trigger.cancel();
        let result = worker.join().unwrap();
        assert_eq!(result.unwrap_err(), BuildError::Cancelled);
        assert!(cancelled_at.elapsed() < Duration::from_secs(10), "cancel took {:?}", cancelled_at.elapsed());
        let outputs = std::fs::read_dir(cache.path().join("out")).map(|d| d.count()).unwrap_or(0);
        assert_eq!(outputs, 0, "cancelled build must not cache an artifact");
    }

    #[test]
    fn untrusted_model_runs_in_restricted_subprocess() {
        let root = TempDir::new("sandbox");
        let cache = TempDir::new("cache");
        let name = "tessera-pipeline-sandbox";
        // The model reports whether it could spawn a child process and whether a parent secret leaked.
        let main_rs = r#"use std::{env, fs, process::Command};
fn main() {
    let out = env::args().nth(1).expect("output path");
    let child_spawned = Command::new("cmd").args(["/C", "exit", "0"]).status().is_ok();
    let secret_visible = env::var("TESSERA_PIPELINE_SECRET").is_ok();
    let cwd_has_manifest = std::path::Path::new("Cargo.toml").exists();
    fs::write(out, format!("spawned={child_spawned};secret={secret_visible};manifest={cwd_has_manifest}")).unwrap();
}
"#;
        write_crate(root.path(), name, main_rs);
        let mut pipeline = ModelBuildPipeline::new(cache.path());
        let cancel = CancelToken::new();
        let mut sink = |_event: BuildEvent| {};
        // SAFETY: the test sets and removes a process-wide variable; no other test reads it.
        unsafe { std::env::set_var("TESSERA_PIPELINE_SECRET", "top-secret") };

        let untrusted = pipeline.build(&request(root.path(), name, TrustLevel::Untrusted, &[]), &cancel, &mut sink).unwrap();
        let text = String::from_utf8(untrusted.bytes).unwrap();
        assert_eq!(text, "spawned=false;secret=false;manifest=false", "untrusted run leaked isolation");

        let trusted = pipeline.build(&request(root.path(), name, TrustLevel::Trusted, &[]), &cancel, &mut sink).unwrap();
        let text = String::from_utf8(trusted.bytes).unwrap();
        assert_eq!(text, "spawned=true;secret=true;manifest=true", "trusted run should inherit environment and project dir");
        assert!(!trusted.compiled, "the binary compiled for the untrusted run is reused");
        unsafe { std::env::remove_var("TESSERA_PIPELINE_SECRET") };
    }

    #[test]
    fn untrusted_model_output_is_size_checked_and_timeout_is_enforced() {
        let root = TempDir::new("limits");
        let cache = TempDir::new("cache");
        write_crate(root.path(), "tessera-pipeline-big", "fn main() { let out = std::env::args().nth(1).unwrap(); std::fs::write(out, vec![1u8; 4096]).unwrap(); }\n");
        let mut pipeline = ModelBuildPipeline::new(cache.path());
        let cancel = CancelToken::new();
        let mut sink = |_event: BuildEvent| {};
        let req = request(root.path(), "tessera-pipeline-big", TrustLevel::Untrusted, &[]);
        let artifact = pipeline.build(&req, &cancel, &mut sink).unwrap();
        assert_eq!(artifact.bytes.len(), 4096);

        // Output cap enforced by run_model with a restricted policy.
        let bin = std::fs::read_dir(cache.path().join("bin")).unwrap().next().unwrap().unwrap().path();
        let mut policy = SandboxPolicy::for_trust(TrustLevel::Untrusted);
        policy.max_output_bytes = 1024;
        let root_path = root.path().canonicalize().unwrap();
        let error = run_model(&bin, &root_path, cache.path(), &req, &policy, &cancel, &mut sink).unwrap_err();
        assert!(matches!(error, BuildError::OutputInvalid(_)), "{error:?}");

        // A wall-clock timeout kills the sleeping model.
        let slow_root = TempDir::new("timeout");
        write_crate(slow_root.path(), "tessera-pipeline-timeout", "fn main() { std::thread::sleep(std::time::Duration::from_secs(30)); }\n");
        let slow_manifest = slow_root.path().join("Cargo.toml").canonicalize().unwrap();
        let slow_dir = slow_manifest.parent().unwrap().to_path_buf();
        let compile_policy = SandboxPolicy::for_trust(TrustLevel::Trusted);
        let executable = compile_model(&slow_manifest, &slow_dir, "tessera-pipeline-timeout", TrustLevel::Trusted, &compile_policy, &cancel, &mut sink).unwrap();
        let slow_req = request(slow_root.path(), "tessera-pipeline-timeout", TrustLevel::Trusted, &[]);
        let mut timeout_policy = SandboxPolicy::for_trust(TrustLevel::Trusted);
        timeout_policy.run_timeout = Duration::from_millis(200);
        let run_started = Instant::now();
        let error = run_model(&executable, &slow_dir, cache.path(), &slow_req, &timeout_policy, &cancel, &mut sink).unwrap_err();
        assert_eq!(error, BuildError::RunTimedOut);
        assert!(run_started.elapsed() < Duration::from_secs(10), "timeout took {:?}", run_started.elapsed());
    }
}
