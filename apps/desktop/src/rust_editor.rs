//! Multi-file local Rust editor. Opening a file never executes it.
use std::{path::PathBuf,io::Read};
#[derive(Default)]
pub struct Workspace { path:String, tabs:Vec<Tab>, active:usize, status:String, jump:Option<(usize,usize)>, lsp:Option<crate::lsp::Session>, lsp_root:String, lsp_trust:bool, cursor:usize }
struct Tab { path:PathBuf, source:String, saved:String, agent_backup:Option<String> }
impl Workspace {
    pub fn stage_agent_source(&mut self,source:String)->Result<(),String>{
        let tab=self.tabs.get_mut(self.active).ok_or("Open a Rust source file first")?;
        if tab.source!=tab.saved{return Err("Save or discard existing edits before staging AI code".into());}
        if source.len()>2_097_152||source.trim().is_empty(){return Err("Invalid AI source size".into());}
        if tab.agent_backup.is_none(){tab.agent_backup=Some(tab.source.clone());}tab.source=source;self.status="AI source staged; review and save before building".into();Ok(())
    }
    pub fn saved_snapshot(&self)->Result<Vec<(PathBuf,String)>,String>{
        self.verify_saved()?;
        let mut files:Vec<_>=self.tabs.iter().map(|t|(t.path.clone(),t.saved.clone())).collect();
        files.sort_by(|a,b|a.0.cmp(&b.0));
        Ok(files)
    }
    pub fn verify_saved(&self)->Result<(),String>{
        for tab in &self.tabs{
            if tab.source!=tab.saved{return Err("Save all Rust source edits before building".into());}
            let disk=std::fs::read_to_string(&tab.path).map_err(|e|e.to_string())?;
            if disk!=tab.saved{return Err(format!("Source changed externally: {}",tab.path.display()));}
        }
        Ok(())
    }
    pub fn active_path(&self)->Option<&std::path::Path>{self.tabs.get(self.active).map(|t|t.path.as_path())}
    pub fn active_source(&self)->Option<&str>{self.tabs.get(self.active).map(|t|t.source.as_str())}
    pub fn dirty(&self)->bool{self.tabs.iter().any(|t|t.source!=t.saved)}
    pub fn navigate(&mut self,path:PathBuf,line:usize,column:usize){self.path=path.to_string_lossy().into_owned();match self.open(){Ok(())=>{self.jump=Some((line,column));self.status=format!("Line {line}, column {column}");},Err(e)=>self.status=e}}
    fn open(&mut self)->Result<(),String>{
        let path=PathBuf::from(&self.path).canonicalize().map_err(|e|e.to_string())?;
        if path.extension().and_then(|s|s.to_str())!=Some("rs"){return Err("Choose a Rust source file".into());}
        if let Some(i)=self.tabs.iter().position(|t|t.path==path){self.active=i;return Ok(());}
        if self.tabs.len()>=32{return Err("Close a tab before opening more than 32 files".into());}
        let mut source=String::new();
        std::fs::File::open(&path).map_err(|e|e.to_string())?.take(2_097_153).read_to_string(&mut source).map_err(|e|e.to_string())?;
        if source.len()>2_097_152{return Err("Source exceeds 2 MiB".into());}
        self.tabs.push(Tab{path,saved:source.clone(),source,agent_backup:None});self.active=self.tabs.len()-1;Ok(())
    }
    pub fn show(&mut self,ui:&mut egui::Ui){
        if let Some(session)=&mut self.lsp{
            if let Err(e)=session.poll(){self.status=e;self.lsp=None;}
        }
        ui.collapsing("Rust language server",|ui|{
            if let Some(session)=&self.lsp{
                ui.label(if session.ready{"rust-analyzer initialized"}else{"Initializing rust-analyzer…"});
                if ui.button("Stop").clicked(){self.lsp=None;self.lsp_trust=false;}
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }else{
                ui.label("Trusted Cargo workspace directory");
                if ui.text_edit_singleline(&mut self.lsp_root).changed(){self.lsp_trust=false;}
                ui.checkbox(&mut self.lsp_trust,"Trust workspace (not sandboxed)");
                if ui.add_enabled(self.lsp_trust,egui::Button::new("Start rust-analyzer")).clicked(){
                    match crate::lsp::Session::start(std::path::Path::new(&self.lsp_root)){Ok(s)=>self.lsp=Some(s),Err(e)=>self.status=e}
                }
            }
        });
        ui.horizontal(|ui|{ui.text_edit_singleline(&mut self.path);if ui.button("Open .rs").clicked(){self.status=self.open().err().unwrap_or_default();}});
        egui::ScrollArea::horizontal().show(ui,|ui|{ui.horizontal(|ui|{
            for (i,t) in self.tabs.iter().enumerate(){
                let name=t.path.file_name().unwrap_or_default().to_string_lossy();
                if ui.selectable_label(self.active==i,format!("{name}{}",if t.source!=t.saved{" *"}else{""})).clicked(){self.active=i;}
            }
        });});
        let mut close=false;
        if let Some(tab)=self.tabs.get_mut(self.active){
            ui.label(tab.path.display().to_string());
            if let Some(previous)=&tab.agent_backup{
                ui.collapsing("AI revision review",|ui|{
                    let (removed,added)=changed_lines(previous,&tab.source);
                    ui.label(format!("Changed region: {removed} old lines / {added} new lines"));
                    egui::ScrollArea::vertical().max_height(180.).show(ui,|ui|{ui.monospace(previous);});
                });
                if ui.button("Restore pre-AI source (unsaved)").clicked(){
                    if let Some(previous)=tab.agent_backup.take(){tab.source=previous;self.status="Previous source restored; save to apply".into();}
                }
            }
            ui.horizontal(|ui|{
                if ui.button("Save source").clicked(){
                    let result=(||{
                        let disk=std::fs::read_to_string(&tab.path).map_err(|e|e.to_string())?;
                        if disk!=tab.saved{return Err("File changed externally; refusing overwrite".to_owned());}
                        std::fs::write(&tab.path,&tab.source).map_err(|e|e.to_string())?;
                        tab.saved=tab.source.clone();Ok(())
                    })();
                    self.status=match result{
                        Ok(())=>{if let Some(session)=&mut self.lsp{match session.saved(&tab.path){Ok(())=>"Source saved".into(),Err(e)=>format!("Saved; LSP notification failed: {e}")}}else{"Source saved".into()}},
                        Err(e)=>e
                    };
                }
                close=ui.add_enabled(tab.source==tab.saved,egui::Button::new("Close")).clicked();
            });
            let jump=self.jump.take();
            let mut hover_requested=false;
            let mut definition_requested=ui.add_enabled(self.lsp.as_ref().is_some_and(|s|s.ready),egui::Button::new("Definition (F12)")).clicked();
            let mut signature_requested=ui.add_enabled(self.lsp.as_ref().is_some_and(|s|s.ready),egui::Button::new("Parameters (Ctrl+Shift+Space)")).clicked();
            let mut completion_requested=false;
            if ui.add_enabled(self.lsp.as_ref().is_some_and(|s|s.ready),egui::Button::new("Completion (Ctrl+Space)")).clicked(){completion_requested=true;}
            if ui.add_enabled(self.lsp.as_ref().is_some_and(|s|s.ready),egui::Button::new("Documentation (Ctrl+K)")).clicked(){hover_requested=true;}
            let dark=ui.visuals().dark_mode;
            let mut layouter=|ui:&egui::Ui,text:&dyn egui::TextBuffer,width:f32|{
                let mut job=highlight(text.as_str(),dark);job.wrap.max_width=width;ui.fonts_mut(|f|f.layout_job(job))
            };
            egui::ScrollArea::both().show(ui,|ui|{let mut output=egui::TextEdit::multiline(&mut tab.source).code_editor().desired_width(f32::INFINITY).layouter(&mut layouter).show(ui);
                if let Some(range)=output.cursor_range{self.cursor=range.primary.index.into();}
                if output.response.has_focus(){
                    ui.input_mut(|input|{
                        completion_requested|=input.consume_key(egui::Modifiers::CTRL,egui::Key::Space);
                        definition_requested|=input.consume_key(egui::Modifiers::NONE,egui::Key::F12);
                        signature_requested|=input.consume_key(egui::Modifiers{ctrl:true,shift:true,..Default::default()},egui::Key::Space);
                        hover_requested|=input.consume_key(egui::Modifiers::CTRL,egui::Key::K);
                    });
                }
                if let Some((line,column))=jump{
                    let index=tab.source.split_inclusive('\n').take(line.saturating_sub(1)).map(|s|s.chars().count()).sum::<usize>()+column.saturating_sub(1);
                    let cursor=egui::text::CCursor::new(index.min(tab.source.chars().count()));
                    output.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
                    output.state.store(ui.ctx(),output.response.id);
                    output.response.request_focus();
                }});
            if completion_requested||signature_requested||definition_requested||hover_requested{
                if let Some(session)=&mut self.lsp{
                    // Synchronize the active edit before issuing position-based requests.
                    let tabs=std::iter::once((tab.path.as_path(),tab.source.as_str())).collect::<Vec<_>>();
                    if let Err(e)=session.sync_active(&tabs){self.status=e;}
                }
            }
            if completion_requested{if let Some(session)=&mut self.lsp{if let Err(e)=session.request_completion(&tab.path,&tab.source,self.cursor){self.status=e;}}}
            if signature_requested{if let Some(session)=&mut self.lsp{if let Err(e)=session.request_signature(&tab.path,&tab.source,self.cursor){self.status=e;}}}
            if definition_requested{if let Some(session)=&mut self.lsp{if let Err(e)=session.request_definition(&tab.path,&tab.source,self.cursor){self.status=e;}}}
            if hover_requested{if let Some(session)=&mut self.lsp{if let Err(e)=session.request_hover(&tab.path,&tab.source,self.cursor){self.status=e;}}}
        }
        if close{self.tabs.remove(self.active);self.active=self.active.min(self.tabs.len().saturating_sub(1));}
        if let Some(session)=&mut self.lsp{
            let tabs:Vec<_>=self.tabs.iter().map(|t|(t.path.as_path(),t.source.as_str())).collect();
            if let Err(e)=session.sync(&tabs){self.status=e;self.lsp=None;}
        }
        let mut selected_completion=None;
        let mut definition_jump=None;
        if let Some(session)=&self.lsp{
            if !session.completions.is_empty(){
                ui.collapsing("Completion candidates",|ui|{
                    egui::ScrollArea::vertical().max_height(220.).show(ui,|ui|{
                        for (i,item) in session.completions.iter().enumerate(){if ui.button(item["label"].as_str().unwrap_or("")).clicked(){selected_completion=Some(i);}}
                    });
                });
            }
            if !session.definitions.is_empty(){ui.collapsing("Definitions",|ui|{
                for (path,line,column) in &session.definitions{
                    if ui.button(format!("{}:{}",path.display(),line+1)).clicked(){definition_jump=Some((path.clone(),*line,*column));}
                }
            });}
            if !session.signatures.is_empty(){ui.collapsing("Function signatures",|ui|{for signature in &session.signatures{ui.monospace(signature);}});}
            if let Some(doc)=&session.hover{ui.collapsing("Rust documentation",|ui|{egui::ScrollArea::vertical().max_height(220.).show(ui,|ui|{ui.label(doc);});});}
            let errors=session.diagnostics.values().flatten().filter(|d|d.severity==1).count();
            let warnings=session.diagnostics.values().flatten().filter(|d|d.severity==2).count();
            ui.collapsing(format!("Language diagnostics — {errors} errors, {warnings} warnings"),|ui|{
                egui::ScrollArea::vertical().max_height(180.).show(ui,|ui|{
                    for (uri,items) in &session.diagnostics{
                        if !items.is_empty(){
                            ui.label(uri);
                            for item in items{
                                let (kind,color)=match item.severity{1=>("Error",egui::Color32::LIGHT_RED),2=>("Warning",egui::Color32::from_rgb(210,150,50)),_=>("Info",ui.visuals().text_color())};
                                let label=egui::RichText::new(format!("{kind} {}:{} {}",item.line.saturating_add(1),item.column.saturating_add(1),item.message)).color(color);
                                if ui.selectable_label(false,label).clicked(){
                                    if let Some(path)=crate::lsp::uri_path(uri){definition_jump=Some((path,item.line,item.column));}
                                }
                            }
                        }
                    }
                });
            });
        }
        if let Some((path,line,column))=definition_jump{
            self.path=path.to_string_lossy().into_owned();
            match self.open(){
                Ok(())=>{
                    if let Some(tab)=self.tabs.get(self.active){
                        let text=tab.source.lines().nth(line).unwrap_or("");
                        let(mut units,mut chars)=(0,0);
                        for ch in text.chars(){if units+ch.len_utf16()>column{break;}units+=ch.len_utf16();chars+=1;}
                        self.jump=Some((line.saturating_add(1),chars+1));
                    }
                },Err(e)=>self.status=e
            }
        }
        if let Some(i)=selected_completion{
            if let (Some(session),Some(tab))=(&mut self.lsp,self.tabs.get_mut(self.active)){
                match session.apply_completion(&tab.path,&tab.source,self.cursor,i){Ok(source)=>{tab.source=source;self.status="Completion applied; save source before building".into();},Err(e)=>self.status=e}
            }
        }
        ui.label(&self.status);
    }
}
fn highlight(source:&str,dark:bool)->egui::text::LayoutJob{
    let mut job=egui::text::LayoutJob::default();
    let colors=if dark{[egui::Color32::LIGHT_GRAY,egui::Color32::from_rgb(190,155,240),egui::Color32::from_rgb(125,190,145),egui::Color32::from_rgb(140,150,155),egui::Color32::from_rgb(225,175,110)]}else{[egui::Color32::DARK_GRAY,egui::Color32::from_rgb(100,45,150),egui::Color32::from_rgb(30,115,65),egui::Color32::from_rgb(105,110,115),egui::Color32::from_rgb(155,80,20)]};
    let mut pos=0;
    while pos<source.len(){
        let (len,kind)=token(&source[pos..]);
        job.append(&source[pos..pos+len],0.,egui::TextFormat{font_id:egui::FontId::monospace(13.),color:colors[kind],..Default::default()});
        pos+=len;
    }
    job
}
// Return UTF-8 byte length and token category; never split a character.
fn token(s:&str)->(usize,usize){
    let b=s.as_bytes();
    if s.starts_with("//"){return (s.find('\n').unwrap_or(s.len()),3);}
    if s.starts_with("/*"){
        let(mut i,mut depth)=(2,1usize);
        while i<b.len(){
            if b[i..].starts_with(b"/*"){depth+=1;i+=2;}
            else if b[i..].starts_with(b"*/"){depth-=1;i+=2;if depth==0{break;}}
            else{i+=1;}
        }
        return(i,3);
    }
    let raw=if s.starts_with("br"){2}else if s.starts_with('r'){1}else{0};
    if raw>0{
        let hashes=b[raw..].iter().take_while(|&&c|c==b'#').count();
        let start=raw+hashes;
        if b.get(start)==Some(&b'"'){
            let end=format!("\"{}","#".repeat(hashes));
            return(s[start+1..].find(&end).map_or(s.len(),|i|start+1+i+end.len()),2);
        }
    }
    if s.starts_with('"')||s.starts_with("b\""){
        let mut i=if s.starts_with('b'){2}else{1};
        while i<b.len(){if b[i]==b'\\'{i=(i+2).min(b.len());}else if b[i]==b'"'{i+=1;break;}else{i+=1;}}
        return(i,2);
    }
    let c=s.chars().next().unwrap();
    if c.is_ascii_digit(){
        let n=s.char_indices().find(|&(_,x)|!x.is_ascii_alphanumeric()&&x!='_').map_or(s.len(),|(i,_)|i);
        return(n,4);
    }
    if c.is_alphabetic()||c=='_'{
        let n=s.char_indices().find(|&(_,x)|!x.is_alphanumeric()&&x!='_').map_or(s.len(),|(i,_)|i);
        let k=matches!(&s[..n],"fn"|"let"|"mut"|"pub"|"use"|"impl"|"struct"|"enum"|"match"|"if"|"else"|"return"|"mod"|"crate"|"self"|"Self"|"super"|"for"|"in"|"while"|"loop"|"const"|"trait"|"where"|"move"|"async"|"await"|"unsafe"|"extern"|"type"|"static"|"ref"|"dyn"|"as"|"break"|"continue"|"true"|"false");
        return(n,if k{1}else{0});
    }
    (c.len_utf8(),0)
}
#[cfg(test)]
mod tests{use super::*;#[test]fn preserves_unicode(){let s="fn main() { let 零件 = 1; }";assert_eq!(highlight(s,true).text,s);}}

#[cfg(test)]
mod lexer_tests{use super::*;#[test]fn nested_comments(){assert_eq!(token("/* a /* b */ c */ fn"),(17,3));}#[test]fn raw_strings(){let s="r#\"中文\"#";assert_eq!(token(s),(s.len(),2));}#[test]fn escaped_string(){let s="\"a\\\"b\"";assert_eq!(token(s),(s.len(),2));}}

fn changed_lines(before:&str,after:&str)->(usize,usize){
    let a:Vec<_>=before.lines().collect();let b:Vec<_>=after.lines().collect();
    let prefix=a.iter().zip(&b).take_while(|(x,y)|x==y).count();
    let suffix=a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(x,y)|x==y).count();
    (a.len()-prefix-suffix,b.len()-prefix-suffix)
}
#[cfg(test)]mod agent_revision_tests{use super::*;#[test]fn changed_region(){assert_eq!(changed_lines("a\nb\nc","a\nx\ny\nc"),(1,2));assert_eq!(changed_lines("a","a"),(0,0));}}
