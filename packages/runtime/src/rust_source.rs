//! Explicitly trusted local Rust source compilation. This is NOT a sandbox.
//! Generated or downloaded source must never be executed automatically.
use std::{path::Path,process::{Command,Stdio},time::{Duration,Instant},thread};
pub fn compile_trusted(source:&Path,output:&Path,timeout:Duration)->Result<(),String>{
    if source.extension().and_then(|x|x.to_str())!=Some("rs"){return Err("Expected Rust source file".into());}
    let source=source.canonicalize().map_err(|e|e.to_string())?;
    if output.exists(){return Err("Compiler output must be a new file".into());}
    let mut child=Command::new("rustc").arg("--edition=2024").arg("--crate-type=bin").arg(&source).arg("-o").arg(output)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().map_err(|e|format!("Rust compiler unavailable: {e}"))?;
    let start=Instant::now();
    loop {
        match child.try_wait(){
            Ok(Some(status)) if status.success()=>return Ok(()),
            Ok(Some(status))=>return Err(format!("Rust compilation failed: {status}")),
            Ok(None) if start.elapsed()<timeout=>thread::sleep(Duration::from_millis(50)),
            Ok(None)=>{let _=child.kill();let _=child.wait();return Err("Rust compilation timed out".into());}
            Err(e)=>{let _=child.kill();let _=child.wait();return Err(e.to_string());}
        }
    }
}
