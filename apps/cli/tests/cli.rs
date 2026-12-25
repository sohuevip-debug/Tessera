//! Headless CLI integration tests: real process invocations of the exact OCCT kernel.
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tessera-cli"))
}

fn temp_dir(tag: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("tessera-cli-{tag}-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst)));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn lists_registered_kernels() {
    let output = cli().arg("--list-kernels").output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("cadrum-occt"), "{stdout}");
    assert!(stdout.contains("OCCT 8.0.2"), "{stdout}");
}

#[test]
fn default_project_exports_exact_step_and_binary_stl() {
    let dir = temp_dir("export");
    let step = dir.join("part.step");
    let stl = dir.join("part.stl");
    let output = cli().args(["--output", step.to_str().unwrap(), "--stl", stl.to_str().unwrap()]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("exact B-Rep STEP"), "{stdout}");
    assert!(stdout.contains("binary STL"), "{stdout}");

    let step_text = fs::read_to_string(&step).unwrap();
    assert!(step_text.contains("ISO-10303-21"), "STEP header missing");
    assert!(step_text.contains("END-ISO-10303-21"), "STEP trailer missing");

    let bytes = fs::read(&stl).unwrap();
    assert_eq!(&bytes[..7], b"Tessera");
    let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
    assert!(count >= 12, "expected at least 12 triangles for a box, got {count}");
    assert_eq!(bytes.len(), 84 + count * 50);
}

#[test]
fn project_input_with_new_shapes_exports_and_rejects_invalid() {
    let dir = temp_dir("shapes");
    let project = dir.join("project.json");
    fs::write(
        &project,
        r#"{
          "version": 1,
          "model": { "name": "ring", "shape": { "kind": "torus", "major_radius": 10, "minor_radius": 2 } },
          "parameters": { "r": { "op": "value", "value": 2 } },
          "bindings": { "minor_radius": "r" }
        }"#,
    )
    .unwrap();
    let step = dir.join("ring.step");
    let output = cli().args(["--input", project.to_str().unwrap(), "--output", step.to_str().unwrap()]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("ring"), "{stdout}");
    assert!(stdout.contains("volume: 789.568"), "{stdout}");
    assert!(step.is_file());

    let invalid = dir.join("bad.json");
    fs::write(&invalid, r#"{"version":1,"model":{"name":"bad","shape":{"kind":"box","length":-1,"width":1,"height":1}}}"#).unwrap();
    let output = cli().args(["--input", invalid.to_str().unwrap(), "--output", step.to_str().unwrap()]).output().unwrap();
    assert!(!output.status.success(), "invalid project must fail");
}

#[test]
fn geospec_subset_repairs_reports_and_fails_correctly() {
    let dir = temp_dir("geospec");
    let passing = dir.join("passing.json");
    fs::write(
        &passing,
        r#"{
          "cases": [
            { "shape": { "kind": " Box ", "length": "10", "width": 10, "height": 10 }, "expect": { "volume": "1000", "faces": 6, "edges": 12 } },
            { "name": "ring", "shape": { "kind": "torus", "major_radius": 10, "minor_radius": 2 }, "expect": { "volume": 789.568, "faces": 1 } }
          ]
        }"#,
    )
    .unwrap();
    let output = cli().args(["--geospec", passing.to_str().unwrap()]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("repair:"), "{stdout}");
    assert!(stdout.contains("PASS case-1"), "{stdout}");
    assert!(stdout.contains("PASS ring"), "{stdout}");
    assert!(stdout.contains("2 cases passed"), "{stdout}");

    let failing = dir.join("failing.json");
    fs::write(
        &failing,
        r#"{ "version": 1, "name": "bad", "cases": [ { "name": "box", "shape": { "kind": "box", "length": 10, "width": 10, "height": 10 }, "expect": { "volume": 2000 } } ] }"#,
    )
    .unwrap();
    let output = cli().args(["--geospec", failing.to_str().unwrap()]).output().unwrap();
    assert!(!output.status.success(), "failing case must exit non-zero");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("FAIL box: volume: expected 2000"), "{stdout}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("1 of 1 GeoSpec cases failed"));
}

#[test]
fn unknown_arguments_and_help_behave() {
    let help = cli().arg("--help").output().unwrap();
    assert!(help.status.success());
    let stdout = String::from_utf8_lossy(&help.stdout);
    assert!(stdout.contains("--stl"), "{stdout}");
    assert!(stdout.contains("--geospec"), "{stdout}");
    let bad = cli().arg("--not-a-flag").output().unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("Unknown argument"));
}
