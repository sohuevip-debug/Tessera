//! Sandboxed `shell` tool: runs one bare program with an argument vector (no shell interpolation),
//! inside the project directory, with a timeout, output caps and an optional program allowlist.
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const MAX_ARGS: usize = 64;
pub const MAX_ARG_CHARS: usize = 4096;
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellPolicy {
    pub timeout: Duration,
    pub max_output_bytes: usize,
    /// When non-empty, only these program names (case-insensitive on Windows) may run.
    pub allowed_programs: Vec<String>,
}

impl Default for ShellPolicy {
    fn default() -> Self {
        Self { timeout: Duration::from_secs(30), max_output_bytes: MAX_OUTPUT_BYTES, allowed_programs: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellOutput {
    pub stdout: String,
    pub stderr: String,
    pub code: Option<i32>,
    pub timed_out: bool,
    pub truncated: bool,
}

impl ShellOutput {
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("exit: {}\n", self.code.map(|c| c.to_string()).unwrap_or_else(|| "none".into())));
        if self.timed_out {
            out.push_str("timed out: true\n");
        }
        if self.truncated {
            out.push_str("output truncated: true\n");
        }
        if !self.stdout.is_empty() {
            out.push_str("stdout:\n");
            out.push_str(&self.stdout);
        }
        if !self.stderr.is_empty() {
            out.push_str("\nstderr:\n");
            out.push_str(&self.stderr);
        }
        out
    }
}

pub fn validate_command(program: &str, args: &[String], policy: &ShellPolicy) -> Result<(), String> {
    if program.is_empty() || program.len() > 128 {
        return Err("program must be 1..=128 characters".into());
    }
    if program.contains('/') || program.contains('\\') || program.contains('\0') || program.contains("..") {
        return Err("program must be a bare executable name".into());
    }
    if args.len() > MAX_ARGS {
        return Err(format!("At most {MAX_ARGS} arguments are allowed"));
    }
    for arg in args {
        if arg.len() > MAX_ARG_CHARS || arg.contains('\0') {
            return Err(format!("Each argument must be <= {MAX_ARG_CHARS} characters without NUL bytes"));
        }
    }
    if !policy.allowed_programs.is_empty() {
        let allowed = policy.allowed_programs.iter().any(|candidate| {
            if cfg!(windows) { candidate.eq_ignore_ascii_case(program) } else { candidate == program }
        });
        if !allowed {
            return Err(format!("Program not allowed: {program}"));
        }
    }
    Ok(())
}

fn read_limited<R: Read + Send + 'static>(mut reader: R, limit: usize, truncated: std::sync::Arc<std::sync::atomic::AtomicBool>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut collected = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let remaining = limit.saturating_sub(collected.len());
                    if n > remaining {
                        collected.extend_from_slice(&buffer[..remaining]);
                        truncated.store(true, std::sync::atomic::Ordering::SeqCst);
                        // Keep draining so the child never blocks on a full pipe.
                    } else {
                        collected.extend_from_slice(&buffer[..n]);
                    }
                }
            }
        }
        String::from_utf8_lossy(&collected).into_owned()
    })
}

/// Runs the command in `root` and waits up to `policy.timeout`.
pub fn run_command(root: &Path, policy: &ShellPolicy, program: &str, args: &[String]) -> Result<ShellOutput, String> {
    validate_command(program, args, policy)?;
    let mut command = Command::new(program);
    command.args(args).current_dir(root).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("Cannot start {program}: {e}"))?;
    let truncated = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stdout = child.stdout.take().map(|s| read_limited(s, policy.max_output_bytes, truncated.clone()));
    let stderr = child.stderr.take().map(|s| read_limited(s, policy.max_output_bytes, truncated.clone()));
    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait().map_err(|e| format!("Cannot wait for {program}: {e}"))? {
            Some(status) => break Some(status),
            None => {
                if started.elapsed() >= policy.timeout {
                    timed_out = true;
                    let _ = child.kill();
                    break child.wait().ok();
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    };
    let stdout = stdout.and_then(|h| h.join().ok()).unwrap_or_default();
    let stderr = stderr.and_then(|h| h.join().ok()).unwrap_or_default();
    Ok(ShellOutput {
        stdout,
        stderr,
        code: status.and_then(|s| s.code()),
        timed_out,
        truncated: truncated.load(std::sync::atomic::Ordering::SeqCst),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        std::env::temp_dir()
    }

    #[test]
    fn rejects_unsafe_commands() {
        let policy = ShellPolicy::default();
        assert!(validate_command("", &[], &policy).is_err());
        assert!(validate_command("C:/Windows/System32/cmd.exe", &[], &policy).is_err());
        assert!(validate_command("..\\cmd", &[], &policy).is_err());
        let args = vec!["x".to_string(); MAX_ARGS + 1];
        assert!(validate_command("cargo", &args, &policy).is_err());
        let policy = ShellPolicy { allowed_programs: vec!["cargo".into()], ..ShellPolicy::default() };
        assert!(validate_command("cmd", &[], &policy).unwrap_err().contains("not allowed"));
        assert!(validate_command("cargo", &["--version".into()], &policy).is_ok());
    }

    #[test]
    fn runs_echo_and_reports_exit_code() {
        let (program, args) = if cfg!(windows) {
            ("cmd", vec!["/C".to_string(), "echo hello-shell".to_string()])
        } else {
            ("sh", vec!["-c".to_string(), "echo hello-shell".to_string()])
        };
        let output = run_command(&root(), &ShellPolicy::default(), program, &args).unwrap();
        assert!(!output.timed_out);
        assert_eq!(output.code, Some(0));
        assert!(output.stdout.contains("hello-shell"), "{output:?}");
        assert!(output.render().contains("exit: 0"));
    }

    #[test]
    fn enforces_timeout_and_output_cap() {
        let (program, args) = if cfg!(windows) {
            ("cmd", vec!["/C".to_string(), "ping -n 6 127.0.0.1 > nul".to_string()])
        } else {
            ("sh", vec!["-c".to_string(), "sleep 5".to_string()])
        };
        let policy = ShellPolicy { timeout: Duration::from_millis(200), ..ShellPolicy::default() };
        let output = run_command(&root(), &policy, program, &args).unwrap();
        assert!(output.timed_out);

        let (program, args) = if cfg!(windows) {
            ("cmd", vec!["/C".to_string(), "for /L %i in (1,1,2000) do @echo 0123456789012345678901234567890123456789".to_string()])
        } else {
            ("sh", vec!["-c".to_string(), "yes 0123456789 | head -n 2000".to_string()])
        };
        let policy = ShellPolicy { timeout: Duration::from_secs(10), max_output_bytes: 128, allowed_programs: Vec::new() };
        let output = run_command(&root(), &policy, program, &args).unwrap();
        assert!(output.truncated);
        assert!(output.stdout.len() <= 128);
    }
}
