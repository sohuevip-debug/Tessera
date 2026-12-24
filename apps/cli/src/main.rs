//! Headless exact B-Rep generation. No UI and no extra geometry kernel.
use std::{env, fs::File, path::Path};
use tessera_cadrum::CadrumKernel;
use tessera_project::Project;
use tessera_runtime::DocumentRuntime;

fn run() -> Result<(), String> {
    let mut input: Option<String> = None;
    let mut output = "tessera-demo.step".to_owned();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--input" => input = Some(args.next().ok_or("--input requires a path")?),
            "--output" => output = args.next().ok_or("--output requires a path")?,
            "--help" | "-h" => {
                println!("tessera-cli [--input path.json] [--output path.step]");
                return Ok(());
            }
            other => return Err(format!("Unknown argument: {other}")),
        }
    }
    let project = match input {
        Some(path) => Project::load(Path::new(&path))?,
        None => Project::default(),
    };
    let mut runtime = DocumentRuntime::new(CadrumKernel::default());
    runtime.evaluate(&project.resolved_model()?)?;
    let volume = runtime.artifact.as_ref().ok_or("Evaluation returned no model")?.volume_mm3;
    let mut file = File::create(&output).map_err(|e| e.to_string())?;
    runtime.export_step(&mut file)?;
    println!("Tessera | {} | exact B-Rep STEP: {} | volume: {:.3} mm^3",
        project.model.name, output, volume);
    Ok(())
}
fn main() {
    if let Err(message) = run() {
        eprintln!("Tessera failed: {message}");
        std::process::exit(1);
    }
}
