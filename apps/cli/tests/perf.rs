//! Performance smoke baseline: measures the headless pipeline on the default project and prints
//! timings for `docs/PERF_BASELINE.md`. Bounds are deliberately generous so slow debug runners do
//! not flake; the printed numbers are the regression reference.
use std::fs;
use std::process::Command;
use std::time::{Duration, Instant};

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("tessera-perf-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_timed(args: &[&str]) -> (Duration, bool, String) {
    let started = Instant::now();
    let output = Command::new(env!("CARGO_BIN_EXE_tessera-cli")).args(args).output().unwrap();
    let elapsed = started.elapsed();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    (elapsed, output.status.success(), stdout)
}

#[test]
fn default_project_pipeline_timings_are_bounded() {
    let dir = temp_dir("baseline");
    let step = dir.join("part.step");
    let stl = dir.join("part.stl");
    let args = ["--output", step.to_str().unwrap(), "--stl", stl.to_str().unwrap()];

    // First run includes process start and OCCT initialization.
    let (cold, ok, stdout) = run_timed(&args);
    assert!(ok, "{stdout}");
    let (warm, ok, _) = run_timed(&args);
    assert!(ok);
    let (kernels, ok, _) = run_timed(&["--list-kernels"]);
    assert!(ok);

    println!("PERF default_project_cold={} ms warm={} ms list_kernels={} ms step_bytes={} stl_bytes={}",
        cold.as_millis(),
        warm.as_millis(),
        kernels.as_millis(),
        fs::metadata(&step).unwrap().len(),
        fs::metadata(&stl).unwrap().len(),
    );

    assert!(cold < Duration::from_secs(60), "cold export took {cold:?}");
    assert!(warm < Duration::from_secs(60), "warm export took {warm:?}");
    assert!(kernels < Duration::from_secs(30), "--list-kernels took {kernels:?}");
}
