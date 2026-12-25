//! Headless exact B-Rep generation. No UI and no extra geometry kernel.
use std::{collections::BTreeMap, env, fs, fs::File, io::Cursor, path::Path, path::PathBuf};
use tessera_cadrum::plugin as cadrum_plugin;
use tessera_project::Project;
use tessera_runtime::build_pipeline::{BuildRequest, CancelToken, ModelBuildPipeline, TrustLevel};
use tessera_runtime::{DocumentRuntime, GeometryKernel, KernelRegistry};

fn kernel_registry() -> Result<KernelRegistry, String> {
    let mut registry = KernelRegistry::new();
    registry.register(cadrum_plugin())?;
    Ok(registry)
}

fn run() -> Result<(), String> {
    let mut input: Option<String> = None;
    let mut brep: Option<String> = None;
    let mut step_input: Option<String> = None;
    let mut compile_source: Option<String> = None;
    let mut executable: Option<String> = None;
    let mut trusted = false;
    let mut model_manifest: Option<String> = None;
    let mut model_package: Option<String> = None;
    let mut model_trusted = false;
    let mut model_parameters = BTreeMap::new();
    let mut output = "tessera-demo.step".to_owned();
    let mut stl_output: Option<String> = None;
    let mut geospec: Option<String> = None;
    let mut kernel_id = "cadrum-occt".to_owned();
    let mut list_kernels = false;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--compile-rust" => compile_source = Some(args.next().ok_or("--compile-rust requires a path")?),
            "--executable" => executable = Some(args.next().ok_or("--executable requires a path")?),
            "--trust-local-source" => trusted = true,
            "--build-model" => model_manifest = Some(args.next().ok_or("--build-model requires a Cargo.toml path")?),
            "--model-package" => model_package = Some(args.next().ok_or("--model-package requires a binary name")?),
            "--trusted" => model_trusted = true,
            "--param" => {
                let pair = args.next().ok_or("--param requires name=value")?;
                let (name, value) = pair.split_once('=').ok_or("--param requires name=value")?;
                let value: f64 = value.parse().map_err(|_| format!("Invalid parameter value: {pair}"))?;
                if model_parameters.insert(name.to_owned(), value).is_some() {
                    return Err(format!("Duplicate parameter: {name}"));
                }
            }
            "--brep" => brep = Some(args.next().ok_or("--brep requires a path")?),
            "--step" | "--import-step" => step_input = Some(args.next().ok_or("--step requires a path")?),
            "--input" => input = Some(args.next().ok_or("--input requires a path")?),
            "--output" => output = args.next().ok_or("--output requires a path")?,
            "--stl" => stl_output = Some(args.next().ok_or("--stl requires a path")?),
            "--geospec" => geospec = Some(args.next().ok_or("--geospec requires a GeoSpec JSON path")?),
            "--kernel" => kernel_id = args.next().ok_or("--kernel requires an id")?,
            "--list-kernels" => list_kernels = true,
            "--help" | "-h" => {
                println!("tessera-cli [--input path.json] [--output path.step] [--kernel id]");
                println!("tessera-cli --list-kernels");
                println!("tessera-cli --brep model.brep [--output path.step] [--kernel id]");
                println!("tessera-cli --step model.step [--output path.step] [--kernel id]");
                println!("tessera-cli --compile-rust model.rs --executable model.exe --trust-local-source (compile only; not sandboxed)");
                println!("tessera-cli --build-model Cargo.toml --model-package name [--trusted] [--param name=value]... [--output model.step] [--kernel id]");
                println!("  (model binary writes exact B-Rep to argv[1], reads TESSERA_PARAM_<name>; sandboxed unless --trusted)");
                println!("tessera-cli --geospec checks.json [--kernel id]   (validate/repair the GeoSpec subset and compare metrics)");
                println!("  --stl path.stl writes a binary STL of the display tessellation alongside the STEP export");
                return Ok(());
            }
            other => return Err(format!("Unknown argument: {other}")),
        }
    }
    let registry = kernel_registry()?;
    if list_kernels {
        for plugin in registry.plugins() {
            println!("{} — {}", plugin.id, plugin.name);
        }
        return Ok(());
    }
    if let Some(path) = geospec {
        if input.is_some() || brep.is_some() || step_input.is_some() || compile_source.is_some() || model_manifest.is_some() || stl_output.is_some() {
            return Err("--geospec cannot be combined with model inputs".into());
        }
        return run_geospec(&path);
    }
    if model_manifest.is_some() || model_package.is_some() || !model_parameters.is_empty() {
        if input.is_some() || brep.is_some() || step_input.is_some() || compile_source.is_some() {
            return Err("--build-model cannot be combined with --input, --brep, --step or --compile-rust".into());
        }
        let manifest = model_manifest.ok_or("--model-package requires --build-model")?;
        let package = model_package.ok_or("--build-model requires --model-package")?;
        let trust = if model_trusted { TrustLevel::Trusted } else { TrustLevel::Untrusted };
        let request = BuildRequest { manifest: PathBuf::from(&manifest), package, parameters: model_parameters, trust };
        let cache = env::temp_dir().join("tessera-build-cache");
        let artifact = ModelBuildPipeline::new(&cache)
            .build(&request, &CancelToken::new(), &mut |_| {})
            .map_err(|e| e.to_string())?;
        let mut runtime = DocumentRuntime::new(registry.create(&kernel_id)?);
        runtime.import_brep(&mut Cursor::new(&artifact.bytes))?;
        let volume = runtime.artifact.as_ref().ok_or("Imported model returned no geometry")?.volume_mm3;
        let mut file = File::create(&output).map_err(|e| e.to_string())?;
        runtime.export_step(&mut file)?;
        write_optional_stl(&runtime, &stl_output)?;
        let origin = if artifact.from_cache { "cache hit" } else if artifact.compiled { "compiled" } else { "reused binary" };
        println!(
            "Tessera | model {manifest} ({}) | {origin} | key {} | kernel: {kernel_id} | exact B-Rep STEP: {output} | volume: {volume:.3} mm^3",
            if trust == TrustLevel::Trusted { "trusted" } else { "sandboxed" },
            artifact.key
        );
        return Ok(());
    }
    if model_trusted {
        return Err("--trusted requires --build-model".into());
    }
    if let Some(source) = compile_source {
        if !trusted {
            return Err("Explicit --trust-local-source is required; compilation is not sandboxed".into());
        }
        if input.is_some() {
            return Err("Compile mode cannot be combined with project input".into());
        }
        let executable = executable.ok_or("--executable is required")?;
        tessera_runtime::rust_source::compile_trusted(
            Path::new(&source),
            Path::new(&executable),
            std::time::Duration::from_secs(120),
        )?;
        println!("Compiled local Rust source to {executable}; executable was not run.");
        return Ok(());
    }
    if executable.is_some() || trusted {
        return Err("Compiler options require --compile-rust".into());
    }
    if let Some(path) = brep {
        if input.is_some() || step_input.is_some() {
            return Err("Choose either --input, --brep or --step".into());
        }
        let mut file = File::open(&path).map_err(|e| e.to_string())?;
        let mut runtime = DocumentRuntime::new(registry.create(&kernel_id)?);
        runtime.import_brep(&mut file)?;
        let volume = runtime.artifact.as_ref().ok_or("Import returned no model")?.volume_mm3;
        let mut file = File::create(&output).map_err(|e| e.to_string())?;
        runtime.export_step(&mut file)?;
        write_optional_stl(&runtime, &stl_output)?;
        println!("Tessera | imported BREP {path} | kernel: {kernel_id} | exact B-Rep STEP: {output} | volume: {volume:.3} mm^3");
        return Ok(());
    }
    if let Some(path) = step_input {
        if input.is_some() {
            return Err("Choose either --input, --brep or --step".into());
        }
        let mut file = File::open(&path).map_err(|e| e.to_string())?;
        let mut runtime = DocumentRuntime::new(registry.create(&kernel_id)?);
        runtime.import_step(&mut file)?;
        let volume = runtime.artifact.as_ref().ok_or("Import returned no model")?.volume_mm3;
        let mut file = File::create(&output).map_err(|e| e.to_string())?;
        runtime.export_step(&mut file)?;
        write_optional_stl(&runtime, &stl_output)?;
        println!("Tessera | imported STEP {path} | kernel: {kernel_id} | exact B-Rep STEP: {output} | volume: {volume:.3} mm^3");
        return Ok(());
    }
    let project = match input {
        Some(path) => Project::load(Path::new(&path))?,
        None => Project::default(),
    };
    let mut runtime = DocumentRuntime::new(registry.create(&kernel_id)?);
    runtime.evaluate(&project.resolved_model()?)?;
    let volume = runtime.artifact.as_ref().ok_or("Evaluation returned no model")?.volume_mm3;
    let mut file = File::create(&output).map_err(|e| e.to_string())?;
    runtime.export_step(&mut file)?;
    write_optional_stl(&runtime, &stl_output)?;
    println!(
        "Tessera | {} | kernel: {} | exact B-Rep STEP: {} | volume: {:.3} mm^3",
        project.model.name, kernel_id, output, volume
    );
    Ok(())
}
fn write_optional_stl(runtime: &DocumentRuntime<Box<dyn GeometryKernel>>, path: &Option<String>) -> Result<(), String> {
    let Some(path) = path else { return Ok(()) };
    let mesh = runtime.artifact.as_ref().ok_or("No tessellated mesh available for STL export")?;
    let mut file = File::create(path).map_err(|e| e.to_string())?;
    mesh.write_stl_binary(&mut file)?;
    println!("Tessera | binary STL (display tessellation): {path}");
    Ok(())
}

fn run_geospec(path: &str) -> Result<(), String> {
    use tessera_agent::geospec::{Metrics, compare, validate_and_repair};
    let text = fs::read_to_string(path).map_err(|e| format!("Cannot read GeoSpec {path}: {e}"))?;
    let raw: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("GeoSpec is not valid JSON: {e}"))?;
    let (spec, repairs) = validate_and_repair(&raw).map_err(|errors| format!("GeoSpec validation failed: {}", errors.join("; ")))?;
    for repair in &repairs {
        println!("repair: {repair}");
    }
    let mut failed = 0usize;
    for case in &spec.cases {
        let model = tessera_geometry::ModelDefinition {
            name: case.name.clone(),
            units: "mm".into(),
            shape: case.shape.clone(),
            tessellation: Default::default(),
        };
        let mut kernel = tessera_cadrum::CadrumKernel::default();
        let outcome = kernel.evaluate(&model).map_err(|e| format!("{}: {e}", case.name)).and_then(|_| {
            let summary = kernel.geometry_summary().ok_or("Kernel returned no geometry summary")?;
            Ok(Metrics {
                volume: summary.volume_mm3,
                area: summary.area_mm2,
                faces: summary.faces,
                edges: summary.edges,
                bbox_min: summary.bounding_box[0],
                bbox_max: summary.bounding_box[1],
            })
        });
        match outcome {
            Ok(metrics) => {
                let failures = compare(case, &metrics);
                if failures.is_empty() {
                    println!("PASS {} (volume {:.3} mm^3, area {:.3} mm^2, {} faces, {} edges)", case.name, metrics.volume, metrics.area, metrics.faces, metrics.edges);
                } else {
                    failed += 1;
                    println!("FAIL {}: {}", case.name, failures.join("; "));
                }
            }
            Err(error) => {
                failed += 1;
                println!("FAIL {error}");
            }
        }
    }
    if failed > 0 {
        return Err(format!("{failed} of {} GeoSpec cases failed", spec.cases.len()));
    }
    println!("GeoSpec {} | {} cases passed", spec.name, spec.cases.len());
    Ok(())
}

fn main() {
    if let Err(message) = run() {
        eprintln!("Tessera failed: {message}");
        std::process::exit(1);
    }
}
