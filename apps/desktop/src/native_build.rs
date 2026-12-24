//! Explicitly trusted Cargo project build. Not a security sandbox.
use std::{path::PathBuf, sync::mpsc::{self,Receiver},process::{Command,Stdio},time::{Instant,Duration}};
#[derive(Clone)]
pub struct Location {pub path:PathBuf,pub line:usize,pub column:usize}
#[derive(Default)]
pub struct Build{manifest:String,package:String,trusted:bool,receiver:Option<Receiver<Result<PathBuf,String>>>, logs:Vec<String>, log_rx:Option<Receiver<String>>, locations:Vec<Location>, jump:Option<Location>,failed:bool}
impl Build{
    pub fn failed(&self)->bool{self.failed}
    pub fn diagnostic_context(&self)->String{let mut lines=Vec::new();let mut size=0;for line in self.logs.iter().rev(){if size+line.len()+1>16000{if lines.is_empty(){let mut start=line.len().saturating_sub(15999);while !line.is_char_boundary(start){start+=1;}lines.push(&line[start..]);}break;}size+=line.len()+1;lines.push(line.as_str());}lines.reverse();lines.join("\n")}
    pub fn start(&mut self,dirty:bool)->Result<(),String>{
        if self.running()||dirty||!self.trusted{return Err("Build requires saved source, explicit trust and an idle worker".into());}
        let manifest=PathBuf::from(&self.manifest);let package=self.package.clone();
        let(tx,rx)=mpsc::channel();self.receiver=Some(rx);
        let(log_tx,log_rx)=mpsc::channel();self.log_rx=Some(log_rx);self.failed=false;self.logs.clear();self.locations.clear();self.jump=None;self.trusted=false;
        std::thread::spawn(move||{let _=tx.send(run(manifest,package,log_tx));});Ok(())
    }
    pub fn running(&self)->bool{self.receiver.is_some()}
    pub fn poll(&mut self)->Option<Result<PathBuf,String>>{
        let finished=match self.receiver.as_ref()?.try_recv(){Ok(r)=>Some(r),Err(mpsc::TryRecvError::Empty)=>None,Err(mpsc::TryRecvError::Disconnected)=>Some(Err("Native build worker stopped".into()))};
        if let Some(rx)=&self.log_rx {
            for line in rx.try_iter().take(if finished.is_some(){usize::MAX}else{256}){
                if let Some(raw)=line.strip_prefix("\u{1e}") {if let Ok(v)=serde_json::from_str::<serde_json::Value>(raw){if let (Some(path),Some(row),Some(col))=(v["path"].as_str(),v["line"].as_u64(),v["column"].as_u64()){if self.locations.len()<1000{self.locations.push(Location{path:PathBuf::from(path),line:row as usize,column:col as usize});}}}}else{self.logs.push(line);}
            }
            if self.logs.len()>1000 {self.logs.drain(..self.logs.len()-1000);}
        }
        let result=finished?;
        self.failed=result.is_err();if let Err(error)=&result{self.logs.push(error.clone());}self.receiver=None;self.trusted=false;self.log_rx=None;Some(result)
    }
    pub fn take_jump(&mut self)->Option<Location>{let mut loc=self.jump.take()?;if loc.path.is_relative(){loc.path=PathBuf::from(&self.manifest).canonicalize().ok()?.parent()?.join(loc.path);}Some(loc)}
    pub fn show(&mut self,ui:&mut egui::Ui,dirty:bool){
        ui.label("Trusted local Cargo model");
        ui.add_enabled_ui(!self.running(),|ui|{
            if ui.text_edit_singleline(&mut self.manifest).changed(){self.trusted=false;}
            if ui.text_edit_singleline(&mut self.package).changed(){self.trusted=false;}
            ui.label("Cargo.toml path and binary name");
            ui.checkbox(&mut self.trusted,"I trust this source and its dependencies (not sandboxed)");
        });
        if ui.add_enabled(self.trusted&&!self.running()&&!dirty,egui::Button::new("Build and run Rust model")).clicked(){
            let _=self.start(dirty);
        }
        if dirty{ui.label("Save all Rust source edits before building.");}
        if self.running(){ui.spinner();ui.label("Building native model…");}
        ui.collapsing("Build diagnostics",|ui|{
            egui::ScrollArea::vertical().max_height(220.).stick_to_bottom(true).show(ui,|ui|{
                for location in &self.locations {
                    if ui.link(format!("{}:{}:{}",location.path.display(),location.line,location.column)).clicked(){self.jump=Some(location.clone());}
                }
                for line in &self.logs {ui.monospace(line);}
            });
        });
    }
}
fn run(manifest:PathBuf,package:String,logs:mpsc::Sender<String>)->Result<PathBuf,String>{
    let manifest=manifest.canonicalize().map_err(|e|e.to_string())?;
    if manifest.file_name().and_then(|s|s.to_str())!=Some("Cargo.toml")||package.is_empty()||!package.chars().all(|c|c.is_ascii_alphanumeric()||c=='-'||c=='_'){return Err("Invalid Cargo manifest or binary name".into());}
    let root=manifest.parent().ok_or("Missing manifest directory")?;
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e|e.to_string())?.as_nanos();
    let dir=std::env::temp_dir().join(format!("tessera-model-{}-{stamp}",std::process::id()));
    std::fs::create_dir(&dir).map_err(|e|e.to_string())?;
    let output=dir.join("native-model.brep");
    let mut cmd=Command::new("cargo");
    // Reuse Cargo target artifacts and dependency fingerprints; do not cache model outputs.
    cmd.env("CARGO_INCREMENTAL","1");
    cmd.current_dir(root).args(["run","--manifest-path"]).arg(&manifest).args(["--message-format=json","--bin",&package,"--"]).arg(&output);
    let mut child=cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e|e.to_string())?;
    let stdout=child.stdout.take().map(|stdout|{let tx=logs.clone();std::thread::spawn(move||read_logs(stdout,tx,true))});
    let stderr=child.stderr.take().map(|stderr|{let tx=logs.clone();std::thread::spawn(move||read_logs(stderr,tx,false))});
    let start=Instant::now();
    let outcome=loop{
        match child.try_wait(){
            Ok(Some(status)) if status.success()=>break Ok(()),
            Ok(Some(status))=>break Err(format!("Native model failed: {status}")),
            Ok(None) if start.elapsed()<Duration::from_secs(1800)=>std::thread::sleep(Duration::from_millis(100)),
            Ok(None)=>{let _=child.kill();let _=child.wait();return Err("Cargo timed out; descendant processes may remain".into());}
            Err(e)=>{let _=child.kill();let _=child.wait();return Err(e.to_string());}
        }
    };
    for reader in [stdout,stderr].into_iter().flatten(){let _=reader.join();}
    outcome?;
    let meta=std::fs::metadata(&output).map_err(|e|format!("Model did not produce B-Rep: {e}"))?;
    if !meta.is_file()||meta.len()==0||meta.len()>512*1024*1024{return Err("Invalid native model output size".into());}
    Ok(output)
}

fn read_logs(reader:impl std::io::Read,tx:mpsc::Sender<String>,json:bool){
    use std::io::BufRead;
    let mut reader=std::io::BufReader::new(reader);
    let mut bytes=Vec::new();
    loop{
        bytes.clear();
        let n=match reader.read_until(b'\n',&mut bytes){Ok(n)=>n,Err(_)=>break};
        if n==0{break;}
        if bytes.len()>65536{bytes.truncate(65536);}
        let line=String::from_utf8_lossy(&bytes);
        if json {
            if let Ok(v)=serde_json::from_str::<serde_json::Value>(&line){
                if v["reason"]=="compiler-message" {
                    let message=&v["message"];
                    if let Some(spans)=message["spans"].as_array(){
                        for span in spans.iter().filter(|s|s["is_primary"]==true){
                            if let Some(file)=span["file_name"].as_str(){
                                let payload=serde_json::json!({"path":file,"line":span["line_start"],"column":span["column_start"]});
                                if tx.send(format!("\u{1e}{payload}")).is_err(){return;}
                            }
                        }
                    }
                    let rendered=message["rendered"].as_str().or_else(||message["message"].as_str()).unwrap_or("Compiler diagnostic");
                    for line in rendered.lines(){if tx.send(line.to_owned()).is_err(){return;}}
                }
                continue;
            }
        }
        if tx.send(line.trim_end().to_owned()).is_err(){return;}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failure_without_compiler_output_is_reported() {
        let mut build=Build::default();
        let (tx,rx)=mpsc::channel();
        build.receiver=Some(rx);
        tx.send(Err("missing manifest".into())).unwrap();
        assert!(build.poll().unwrap().is_err());
        assert!(build.failed());
        assert!(build.diagnostic_context().contains("missing manifest"));
    }
    #[test]
    fn oversized_unicode_diagnostic_is_bounded() {
        let mut build=Build::default();
        build.logs.push("错误".repeat(10000));
        let context=build.diagnostic_context();
        assert!(!context.is_empty());
        assert!(context.len()<=16000);
    }
}
