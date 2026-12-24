//! Explicitly trusted Cargo project build. Not a security sandbox.
use std::{path::PathBuf, sync::mpsc::{self,Receiver},process::{Command,Stdio},time::{Instant,Duration}};
#[derive(Default)]
pub struct Build{manifest:String,package:String,trusted:bool,receiver:Option<Receiver<Result<PathBuf,String>>>}
impl Build{
    pub fn running(&self)->bool{self.receiver.is_some()}
    pub fn poll(&mut self)->Option<Result<PathBuf,String>>{
        let result=match self.receiver.as_ref()?.try_recv(){
            Ok(r)=>r,
            Err(mpsc::TryRecvError::Empty)=>return None,
            Err(mpsc::TryRecvError::Disconnected)=>Err("Native build worker stopped".into()),
        };
        self.receiver=None;self.trusted=false;Some(result)
    }
    pub fn show(&mut self,ui:&mut egui::Ui){
        ui.label("Trusted local Cargo model");
        ui.add_enabled_ui(!self.running(),|ui|{
            if ui.text_edit_singleline(&mut self.manifest).changed(){self.trusted=false;}
            if ui.text_edit_singleline(&mut self.package).changed(){self.trusted=false;}
            ui.label("Cargo.toml path and binary name");
            ui.checkbox(&mut self.trusted,"I trust this source and its dependencies (not sandboxed)");
        });
        if ui.add_enabled(self.trusted&&!self.running(),egui::Button::new("Build and run Rust model")).clicked(){
            let manifest=PathBuf::from(&self.manifest);let package=self.package.clone();
            let (tx,rx)=mpsc::channel();self.receiver=Some(rx);
            std::thread::spawn(move||{let _=tx.send(run(manifest,package));});
        }
        if self.running(){ui.spinner();ui.label("Building native model…");}
    }
}
fn run(manifest:PathBuf,package:String)->Result<PathBuf,String>{
    let manifest=manifest.canonicalize().map_err(|e|e.to_string())?;
    if manifest.file_name().and_then(|s|s.to_str())!=Some("Cargo.toml")||package.is_empty()||!package.chars().all(|c|c.is_ascii_alphanumeric()||c=='-'||c=='_'){return Err("Invalid Cargo manifest or binary name".into());}
    let root=manifest.parent().ok_or("Missing manifest directory")?;
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos();
    let dir=std::env::temp_dir().join(format!("tessera-model-{}-{stamp}",std::process::id()));
    std::fs::create_dir(&dir).map_err(|e|e.to_string())?;
    let output=dir.join("native-model.brep");
    let mut cmd=Command::new("cargo");
    cmd.current_dir(root).args(["run","--manifest-path"]).arg(&manifest).args(["--bin",&package,"--"]).arg(&output);
    let mut child=cmd.stdin(Stdio::null()).stdout(Stdio::inherit()).stderr(Stdio::inherit()).spawn().map_err(|e|e.to_string())?;
    let start=Instant::now();
    loop{
        match child.try_wait(){
            Ok(Some(status)) if status.success()=>break,
            Ok(Some(status))=>return Err(format!("Native model failed: {status}")),
            Ok(None) if start.elapsed()<Duration::from_secs(1800)=>std::thread::sleep(Duration::from_millis(100)),
            Ok(None)=>{let _=child.kill();let _=child.wait();return Err("Cargo timed out; descendant processes may remain".into());}
            Err(e)=>{let _=child.kill();let _=child.wait();return Err(e.to_string());}
        }
    }
    let meta=std::fs::metadata(&output).map_err(|e|format!("Model did not produce B-Rep: {e}"))?;
    if !meta.is_file()||meta.len()==0||meta.len()>512*1024*1024{return Err("Invalid native model output size".into());}
    Ok(output)
}
