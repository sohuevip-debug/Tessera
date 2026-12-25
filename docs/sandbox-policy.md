# Sandbox policy (batch 2.4)

Tessera compiles and runs user/AI-authored Rust model crates through
`tessera_runtime::build_pipeline::ModelBuildPipeline`. Because generated code is executed as a
native binary, the pipeline separates **trusted** local source from **untrusted** source and
applies a documented, fail-closed policy to the latter.

Source of truth for the numbers below: `packages/runtime/src/build_pipeline.rs`
(`SandboxPolicy::for_trust`, `UNTRUSTED_ENV_ALLOWLIST`). Tests: `cargo test -p tessera-runtime`
(`untrusted_model_runs_in_restricted_subprocess`,
`untrusted_model_output_is_size_checked_and_timeout_is_enforced`,
`cancellation_stops_a_running_model_without_caching`).

## Trust levels

| | `TrustLevel::Trusted` | `TrustLevel::Untrusted` |
| --- | --- | --- |
| Intended for | Source the user wrote/reviewed | AI-generated or pasted source, third-party crates |
| Compile wall-clock timeout | 1800 s | 600 s |
| Run wall-clock timeout | 1800 s | 60 s |
| Per-process CPU time | unlimited | 20 s (`PerProcessUserTimeLimit`, 100 ns ticks) |
| Process + job memory | unlimited | 512 MiB (`ProcessMemoryLimit` + `JobMemoryLimit`) |
| Active processes in job | unlimited | 1 (`ActiveProcessLimit` = 1, i.e. no child processes) |
| Max output artifact | 512 MiB | 64 MiB |
| Environment (compile) | inherited | allow-list only, `CARGO_NET_OFFLINE=true` |
| Environment (run) | inherited + `TESSERA_PARAM_*` | only `SYSTEMROOT`/`WINDIR` + `TEMP`/`TMP` pointing at scratch + `TESSERA_PARAM_*` |
| Working directory (run) | crate root | fresh scratch directory, removed afterwards |
| Child process console | default | `CREATE_NO_WINDOW` |
| Output cache key suffix | `-trusted` | `-untrusted` |

The trust tag is part of the artifact cache key (`<source>-<parameters>-<trust>`), so an
untrusted run can never satisfy or poison a trusted request (and vice versa).

## What "restricted subprocess" actually enforces (Windows)

1. **Job Object.** After spawning the model binary the process is assigned to a Job Object
   created with `CreateJobObjectW` and configured via `SetInformationJobObject`
   (`JobObjectExtendedLimitInformation`) with:
   - `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` — closing the job handle (or the app exiting) kills
     the whole job;
   - `JOB_OBJECT_LIMIT_ACTIVE_PROCESS` with `ActiveProcessLimit = 1` — a child process creation
     is refused by the kernel;
   - `JOB_OBJECT_LIMIT_PROCESS_MEMORY` and `JOB_OBJECT_LIMIT_JOB_MEMORY` = 512 MiB;
   - `JOB_OBJECT_LIMIT_PROCESS_TIME` = 20 s of user-mode CPU per process.
   Termination on timeout or user cancel uses `TerminateJobObject`, so grandchildren (if any
   existed) die with the job.
2. **Fail closed.** If the Job Object cannot be created/configured or the process cannot be
   assigned (e.g. it already exited, or a platform without Job Objects), the child is killed and
   the build fails with `"Sandbox unavailable: …"`. Untrusted code is never run unrestricted as a
   fallback.
3. **Environment scrubbing.** `Command::env_clear()` removes everything; for untrusted runs only
   `SYSTEMROOT`/`WINDIR` (loader/runtime requirements) are kept and `TEMP`/`TMP` are redirected
   to the scratch directory. No API keys, tokens, paths or `CARGO_*` variables leak to the model.
4. **Scratch directory and output validation.** The model writes its B-Rep to `argv[1]` inside a
   fresh `tmp/run-<pid>-<nanos>` directory under the build cache, with that directory as its
   working directory. After exit the output must exist, be a regular file, be non-empty and not
   exceed `max_output_bytes`; otherwise the run fails with `OutputInvalid`. The scratch directory
   is removed on drop (success or failure), and the artifact is copied into the cache with an
   atomic write (temp file + rename) only after validation.
5. **Cancellation.** A `CancelToken` is polled every 25 ms; cancelling terminates the job (or
   kills the child) and no cache entry is written. Cancellation also stops compilation.

### Compilation of untrusted crates

`cargo build --offline --manifest-path <Cargo.toml> --message-format=json --bin <package>` is
run with `env_clear()`, then the variables in `UNTRUSTED_ENV_ALLOWLIST` are restored **only if
present in the parent environment** (toolchain and linker needs: `PATH`, `SYSTEMROOT`, `WINDIR`,
`COMSPEC`, `TEMP`/`TMP`, `USERPROFILE`, `CARGO_HOME`, `RUSTUP_HOME`, `RUSTUP_TOOLCHAIN`, `LIB`,
`INCLUDE`, `LIBPATH`, `VCINSTALLDIR`, `WINDOWS_SDK_DIR`, `OCCT_ROOT`, etc.), plus
`CARGO_NET_OFFLINE=true`. The compiler's stdout/stderr are parsed line-by-line into structured
diagnostics (level, code, message, file, line, column) and bounded logs; stdout is not a TTY and
stdin is null.

## Not covered (known limitations)

- **Compile-time code execution is not isolated.** `build.rs` build scripts and proc macros run
  with the compiling user's full privileges (only the environment is reduced and the network is
  disabled for Cargo itself). Only build crates whose dependency tree contains no untrusted
  build scripts/proc macros, or pre-vet dependencies.
- **Filesystem access is not restricted.** The model binary runs as the current user with the
  same file permissions; it can read/write anywhere that user can. The scratch directory and
  scrubbed environment reduce accidental leakage, not deliberate access.
- **Network access is not blocked.** There is no network namespace/firewall rule; `--offline`
  only stops Cargo from fetching crates.
- **No OS-level privilege drop.** No AppContainer, restricted token, low-integrity token or
  separate user account is used yet.
- **Small spawn-to-assign race.** A Job Object can only be assigned after `CreateProcess`
  returns; a child that spawns a grandchild in the first microseconds before assignment could
  escape the process-count/memory limits (the job's kill-on-close still applies to the main
  process). Mitigation for the future: `CREATE_SUSPENDED` + assign + resume.
- **Non-Windows platforms** (`#[cfg(not(windows))]`) have no Job Object: the policy still
  enforces timeouts, cancellation, environment scrubbing and the scratch directory, but not
  memory/CPU/process limits or kill-on-close.
- **Trusted builds have no limits** other than timeouts and the output size cap; they are meant
  for local source only.

## Parameter passing and caching

- Model parameters are passed as `TESSERA_PARAM_<name>=<value>` environment variables
  (`PARAMETER_ENV_PREFIX`); names must match `[A-Za-z_][A-Za-z0-9_]*` (max 64, max 64 parameters)
  and values must be finite. Parameter names/values are never placed on the command line.
- Source hash = SHA-256 over `Cargo.toml` + every file under `src/` (path + length + bytes;
  `Cargo.lock` excluded because Cargo rewrites it on first build). Changing any source file
  recompiles; changing only a parameter reuses the cached binary (`bin/model-<source_hash>[.exe]`)
  and only re-runs it (`out/<key>.brep`). Unchanged requests return `from_cache = true` without
  starting a process. At most `DEFAULT_CACHE_ENTRIES` (32) outputs are kept; the oldest are
  pruned.

## Exposure

- Desktop: `apps/desktop/src/native_build.rs` — "Build trusted" (requires ticking "I trust this
  source and its dependencies"), "Build sandboxed", "Cancel build"; diagnostics with file/line
  jump and a log pane; built B-Rep is loaded through the exact `import_brep` path.
- CLI: `--build-model <Cargo.toml> --model-package <name> [--trusted] [--param name=value]...`
  runs the pipeline (sandboxed unless `--trusted`), imports the resulting exact B-Rep through
  `DocumentRuntime::import_brep` and exports STEP; `--compile-rust` still uses the legacy
  single-file `rust_source::compile_trusted` (requires `--trust-local-source`, compile only,
  never executed).

## Verification summary

| Property | Test |
| --- | --- |
| Untrusted model cannot spawn child processes, see secrets or the crate directory | `build_pipeline::tests::untrusted_model_runs_in_restricted_subprocess` |
| Untrusted output size cap and run timeout | `build_pipeline::tests::untrusted_model_output_is_size_checked_and_timeout_is_enforced` |
| Cancel terminates a running model and caches nothing | `build_pipeline::tests::cancellation_stops_a_running_model_without_caching` |
| Cache hit / incremental rebuild / parameter re-run / diagnostics mapping | `build_pipeline::tests::build_cache_incremental_rebuild_and_diagnostics` |
| Output pruning and explicit invalidation | `build_pipeline::tests::cache_prunes_old_outputs_and_invalidates` |
| Parameter hash order independence and validation | `build_pipeline::tests::parameters_hash_is_order_independent_and_validated` |
