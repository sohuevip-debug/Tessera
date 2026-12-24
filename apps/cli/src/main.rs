//! Headless exact B-Rep generation. No UI and no extra geometry kernel.
use std::{env, fs::File, path::Path};
use tessera_cadrum::CadrumKernel;
use tessera_project::Project;
use tessera_runtime::DocumentRuntime;

fn run() -> Result<(), String> {
    let mut input: Option<String> = None;
    let mut brep: Option<String> = None;
    let mut compile_source: Option<String> = None;
    let mut executable: Option<String> = None;
    let mut trusted = false;
    let mut output = "tessera-demo.step".to_owned();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--compile-rust" => compile_source = Some(args.next().ok_or("--compile-rust requires a path")?),
            "--executable" => executable = Some(args.next().ok_or("--executable requires a path")?),
            "--trust-local-source" => trusted = true,
            "--brep" => brep = Some(args.next().ok_or("--brep requires a path")?),
            "--input" => input = Some(args.next().ok_or("--input requires a path")?),
            "--output" => output = args.next().ok_or("--output requires a path")?,
            "--help" | "-h" => {
                println!("tessera-cli [--input path.json] [--output path.step]");
                println!("tessera-cli --compile-rust model.rs --executable model.exe --trust-local-source (compile only; not sandboxed)");
                return Ok(());
            }
            other => return Err(format!("Unknown argument: {other}")),
        }
    }
    if let Some(source) = compile_source {
        if !trusted { return Err("Explicit --trust-local-source is required; compilation is not sandboxed".into()); }
        if input.is_some() { return Err("Compile mode cannot be combined with project input".into()); }
        let executable = executable.ok_or("--executable is required")?;
        tessera_runtime::rust_source::compile_trusted(Path::new(&source),Path::new(&executable),std::time::Duration::from_secs(120))?;
        println!("Compiled local Rust source to {executable}; executable was not run.");
        return Ok(());
    }
    if executable.is_some() || trusted {return Err("Compiler options require --compile-rust".into());}
    if let Some(path)=brep {
        if input.is_some(){return Err("Choose either --input or --brep".into());}
        let mut file=File::open(path).map_err(|e|e.to_string())?;
        let mut runtime=DocumentRuntime::new(CadrumKernel::default());
        runtime.evaluate_native(|k|k.load_brep(&mut file))?;
        let mut output=File::create(output).map_err(|e|e.to_string())?;
        runtime.export_step(&mut output)?;
        return Ok(());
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
