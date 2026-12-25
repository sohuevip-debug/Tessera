//! Desktop wrapper around `tessera_runtime::build_pipeline`: Cargo model builds with a binary +
//! artifact cache, cancellation, structured diagnostics and a restricted mode for untrusted source.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use tessera_runtime::build_pipeline::{
    BuildArtifact, BuildError, BuildEvent, BuildRequest, CancelToken, ModelBuildPipeline, TrustLevel,
};

#[derive(Clone)]
pub struct Location {pub path:PathBuf,pub line:usize,pub column:usize,pub level:String,pub message:String,pub code:String}

enum WorkerMessage {
    Event(BuildEvent),
    Finished(Result<BuildArtifact, BuildError>),
}

#[derive(Default)]
pub struct Build{manifest:String,package:String,trusted:bool,receiver:Option<Receiver<WorkerMessage>>,cancel:Option<CancelToken>,logs:Vec<String>,locations:Vec<Location>,jump:Option<Location>,failed:bool,diagnostic_filter:usize,status:String}
impl Build{
    pub fn failed(&self)->bool{self.failed}
    pub fn diagnostic_context(&self)->String{
        let mut context=String::new();
        for location in self.locations.iter().filter(|l|l.level=="error").chain(self.locations.iter().filter(|l|l.level=="warning")){
            let line=format!("{} {} {}:{}:{}: {}\n",location.level,location.code,location.path.display(),location.line,location.column,location.message);
            if context.len()+line.len()>8000{break;}
            context.push_str(&line);
        }
        let remaining=16000usize.saturating_sub(context.len());
        let mut lines=Vec::new();let mut size=0;
        for line in self.logs.iter().rev(){
            if size+line.len()+1>remaining{
                if lines.is_empty()&&remaining>1{let mut start=line.len().saturating_sub(remaining-1);while !line.is_char_boundary(start){start+=1;}lines.push(&line[start..]);}
                break;
            }
            size+=line.len()+1;lines.push(line.as_str());
        }
        lines.reverse();context.push_str(&lines.join("\n"));context
    }
    /// Start a build. `TrustLevel::Trusted` inherits the environment and runs in the project
    /// directory; `TrustLevel::Untrusted` uses the restricted subprocess policy.
    pub fn start(&mut self,dirty:bool,trust:TrustLevel,parameters:BTreeMap<String,f64>)->Result<(),String>{
        if self.running()||dirty{return Err("Build requires saved source and an idle worker".into());}
        if self.manifest.trim().is_empty()||self.package.trim().is_empty(){return Err("Cargo manifest path and binary name are required".into());}
        let request=build_request(&self.manifest,&self.package,trust,parameters);
        let(tx,rx)=mpsc::channel();let cancel=CancelToken::new();
        self.receiver=Some(rx);self.cancel=Some(cancel.clone());self.failed=false;self.logs.clear();self.locations.clear();self.jump=None;
        self.status=if trust==TrustLevel::Untrusted{"Building native model (sandboxed)…".into()}else{"Building native model…".into()};
        std::thread::spawn(move||{
            let mut pipeline=ModelBuildPipeline::new(std::env::temp_dir().join("tessera-build-cache"));
            let mut on_event=|event:BuildEvent|{let _=tx.send(WorkerMessage::Event(event));};
            let result=pipeline.build(&request,&cancel,&mut on_event);
            let _=tx.send(WorkerMessage::Finished(result));
        });
        Ok(())
    }
    pub fn cancel(&self){if let Some(token)=&self.cancel{token.cancel();}}
    pub fn running(&self)->bool{self.receiver.is_some()}
    pub fn poll(&mut self)->Option<Result<PathBuf,String>>{
        let rx=self.receiver.take()?;
        loop{
            match rx.try_recv(){
                Ok(WorkerMessage::Event(BuildEvent::Log(line)))=>{self.logs.push(line);if self.logs.len()>1000{self.logs.drain(..self.logs.len()-1000);}}
                Ok(WorkerMessage::Event(BuildEvent::Diagnostic(diagnostic)))=>{
                    if self.locations.len()<1000{
                        self.locations.push(Location{path:diagnostic.file.map(PathBuf::from).unwrap_or_default(),line:diagnostic.line.unwrap_or(1),column:diagnostic.column.unwrap_or(1),level:diagnostic.level,message:diagnostic.message,code:diagnostic.code});
                    }
                }
                Ok(WorkerMessage::Finished(result))=>{
                    self.cancel=None;
                    let outcome=match result{
                        Ok(artifact)=>{
                            self.status=format!("Native model {} in {:.2}s",if artifact.from_cache{"cache hit"}else if artifact.compiled{"compiled"}else{"rebuilt"},artifact.elapsed.as_secs_f32());
                            write_artifact(&artifact.bytes)
                        }
                        Err(error)=>{self.status=error.to_string();Err(error.to_string())}
                    };
                    self.failed=outcome.is_err();
                    if let Err(error)=&outcome{self.logs.push(error.clone());}
                    return Some(outcome);
                }
                Err(mpsc::TryRecvError::Empty)=>{self.receiver=Some(rx);return None;}
                Err(mpsc::TryRecvError::Disconnected)=>{self.cancel=None;self.failed=true;return Some(Err("Native build worker stopped".into()));}
            }
        }
    }
    pub fn take_jump(&mut self)->Option<Location>{
        let mut loc=self.jump.take()?;
        if loc.path.as_os_str().is_empty(){return None;}
        if loc.path.is_relative(){loc.path=PathBuf::from(&self.manifest).canonicalize().ok()?.parent()?.join(loc.path);}
        Some(loc)
    }
    pub fn show(&mut self,ui:&mut egui::Ui,dirty:bool,parameters:&BTreeMap<String,f64>){
        ui.label("Native Rust model (Cargo)");
        ui.add_enabled_ui(!self.running(),|ui|{
            if ui.text_edit_singleline(&mut self.manifest).changed(){self.trusted=false;}
            if ui.text_edit_singleline(&mut self.package).changed(){self.trusted=false;}
            ui.label("Cargo.toml path and binary name");
            ui.checkbox(&mut self.trusted,"I trust this source and its dependencies");
        });
        if dirty{ui.label("Save all Rust source edits before building.");}
        ui.horizontal(|ui|{
            if ui.add_enabled(self.trusted&&!self.running()&&!dirty,egui::Button::new("Build trusted")).on_hover_text("Inherited environment, project working directory, no resource limits").clicked(){
                let _=self.start(dirty,TrustLevel::Trusted,parameters.clone());
            }
            if ui.add_enabled(!self.running()&&!dirty,egui::Button::new("Build sandboxed")).on_hover_text("Restricted subprocess: no child processes, 512 MiB memory limit, 20 s CPU limit, scrubbed environment, scratch directory").clicked(){
                let _=self.start(dirty,TrustLevel::Untrusted,parameters.clone());
            }
            if self.running()&&ui.button("Cancel build").clicked(){self.cancel();}
        });
        if self.running(){ui.spinner();ui.label(&self.status);}
        else if !self.status.is_empty(){ui.label(egui::RichText::new(&self.status).weak().small());}
        ui.collapsing("Build diagnostics",|ui|{
            let errors=self.locations.iter().filter(|l|l.level=="error").count();let warnings=self.locations.iter().filter(|l|l.level=="warning").count();
            ui.label(format!("{errors} error locations · {warnings} warning locations"));
            ui.horizontal_wrapped(|ui|{ui.selectable_value(&mut self.diagnostic_filter,0,"All");ui.selectable_value(&mut self.diagnostic_filter,1,"Errors");ui.selectable_value(&mut self.diagnostic_filter,2,"Warnings");});
            egui::ScrollArea::vertical().max_height(220.).stick_to_bottom(true).show(ui,|ui|{
                for location in &self.locations {
                    if (self.diagnostic_filter==1&&location.level!="error")||(self.diagnostic_filter==2&&location.level!="warning"){continue;}
                    let color=match location.level.as_str(){"error"=>egui::Color32::from_rgb(230,90,90),"warning"=>egui::Color32::from_rgb(220,170,65),_=>ui.visuals().text_color()};
                    ui.colored_label(color,format!("{} {}: {}",location.level,location.code,location.message));
                    if location.path.as_os_str().is_empty(){ui.label(format!("line {}",location.line));}
                    else if ui.link(format!("{}:{}:{}",location.path.display(),location.line,location.column)).clicked(){self.jump=Some(location.clone());}
                }
                if self.diagnostic_filter==0{for line in &self.logs {ui.monospace(line);}}
            });
        });
    }
}

/// Builds the pipeline request, passing the project's evaluated parameters as `TESSERA_PARAM_<name>`.
fn build_request(manifest:&str,package:&str,trust:TrustLevel,parameters:BTreeMap<String,f64>)->BuildRequest{
    BuildRequest{manifest:PathBuf::from(manifest),package:package.to_owned(),parameters,trust}
}

/// Hand the exact B-Rep bytes to the existing file-based native load path.
fn write_artifact(bytes:&[u8])->Result<PathBuf,String>{
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d|d.as_nanos()).unwrap_or(0);
    let path=std::env::temp_dir().join(format!("tessera-model-{}-{stamp}.brep",std::process::id()));
    std::fs::write(&path,bytes).map_err(|e|format!("Writing native model output failed: {e}"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_runtime::build_pipeline::BuildDiagnostic;
    #[test]
    fn build_request_carries_project_parameters() {
        let parameters=BTreeMap::from([("width".to_string(),25.0)]);
        let request=build_request("Cargo.toml","demo",TrustLevel::Untrusted,parameters);
        assert_eq!(request.parameters["width"],25.0);
        assert_eq!(request.manifest,PathBuf::from("Cargo.toml"));
        assert_eq!(request.package,"demo");
        assert_eq!(request.trust,TrustLevel::Untrusted);
    }
    #[test]
    fn failure_without_compiler_output_is_reported() {
        let mut build=Build::default();
        let (tx,rx)=mpsc::channel();
        build.receiver=Some(rx);
        tx.send(WorkerMessage::Finished(Err(BuildError::InvalidRequest("missing manifest".into())))).unwrap();
        assert!(build.poll().unwrap().is_err());
        assert!(build.failed());
        assert!(build.diagnostic_context().contains("missing manifest"));
        assert!(!build.running());
    }
    #[test]
    fn poll_maps_diagnostics_and_logs(){
        let mut build=Build::default();
        let (tx,rx)=mpsc::channel();
        build.receiver=Some(rx);
        tx.send(WorkerMessage::Event(BuildEvent::Diagnostic(BuildDiagnostic{level:"error".into(),code:"E0308".into(),message:"bad type".into(),file:Some("src/main.rs".into()),line:Some(4),column:Some(2),rendered:"rendered".into()}))).unwrap();
        tx.send(WorkerMessage::Event(BuildEvent::Log("hello".into()))).unwrap();
        tx.send(WorkerMessage::Finished(Err(BuildError::CompileFailed{diagnostics:vec![],log:String::new()}))).unwrap();
        let result=build.poll().unwrap();
        assert!(result.is_err());
        assert!(build.failed());
        assert_eq!(build.locations.len(),1);
        assert_eq!(build.locations[0].code,"E0308");
        assert_eq!(build.locations[0].path,PathBuf::from("src/main.rs"));
        assert_eq!(build.logs.first().map(String::as_str),Some("hello"));
        assert!(build.diagnostic_context().starts_with("error E0308"));
    }
    #[test]
    fn diagnostic_context_prioritizes_errors(){
        let mut build=Build::default();
        build.locations.push(Location{path:PathBuf::from("src/main.rs"),line:4,column:2,level:"error".into(),message:"bad type".into(),code:"E0308".into()});
        build.logs.push("x".repeat(20000));
        let context=build.diagnostic_context();assert!(context.starts_with("error E0308"));assert!(context.len()<=16000);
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
