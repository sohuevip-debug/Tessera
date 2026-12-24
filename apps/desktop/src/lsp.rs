//! Bounded LSP wire framing for a future rust-analyzer session.
use std::io::{BufRead,Write};
const MAX_BODY:usize=8*1024*1024;
const MAX_HEADER:usize=8192;
pub fn send(writer:&mut impl Write,value:&serde_json::Value)->Result<(),String>{
    let body=serde_json::to_vec(value).map_err(|e|e.to_string())?;
    if body.len()>MAX_BODY{return Err("LSP message too large".into());}
    write!(writer,"Content-Length: {}\r\n\r\n",body.len()).map_err(|e|e.to_string())?;
    writer.write_all(&body).and_then(|_|writer.flush()).map_err(|e|e.to_string())
}
pub fn receive(reader:&mut impl BufRead)->Result<Option<serde_json::Value>,String>{
    let mut length=None;let mut total=0;
    loop{
        let mut line=Vec::new();
        loop{
            let buf=reader.fill_buf().map_err(|e|e.to_string())?;
            if buf.is_empty(){if total==0&&line.is_empty(){return Ok(None);}return Err("Truncated LSP header".into());}
            let n=buf.iter().position(|&b|b==b'\n').map_or(buf.len(),|i|i+1);
            total+=n;if total>MAX_HEADER{return Err("LSP header too large".into());}
            line.extend_from_slice(&buf[..n]);reader.consume(n);
            if line.ends_with(b"\n"){break;}
        }
        if line==b"\r\n"||line==b"\n"{break;}
        let header=std::str::from_utf8(&line).map_err(|e|e.to_string())?;
        let (key,value)=header.trim_end().split_once(':').ok_or("Invalid LSP header")?;
        if key.eq_ignore_ascii_case("Content-Length"){
            if length.is_some(){return Err("Duplicate Content-Length".into());}
            length=Some(value.trim().parse::<usize>().map_err(|_|"Invalid Content-Length")?);
        }
    }
    let n=length.ok_or("Missing Content-Length")?;
    if n>MAX_BODY{return Err("LSP message too large".into());}
    let mut body=vec![0;n];reader.read_exact(&mut body).map_err(|e|e.to_string())?;
    serde_json::from_slice(&body).map(Some).map_err(|e|e.to_string())
}
/// Convert a UTF-8 character offset into the default LSP UTF-16 position.
pub fn position(source:&str,index:usize)->(usize,usize){
    let(mut line,mut column)=(0,0);
    for c in source.chars().take(index){if c=='\n'{line+=1;column=0;}else{column+=c.len_utf16();}}
    (line,column)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn roundtrip(){let v=serde_json::json!({"jsonrpc":"2.0","id":1,"result":"零件"});let mut bytes=vec![];send(&mut bytes,&v).unwrap();assert_eq!(receive(&mut bytes.as_slice()).unwrap(),Some(v));}
    #[test]fn reject_large(){assert!(receive(&mut b"Content-Length: 99999999\r\n\r\n".as_slice()).is_err());}
    #[test]fn reject_duplicate(){assert!(receive(&mut b"Content-Length: 2\r\nContent-Length: 2\r\n\r\n{}".as_slice()).is_err());}
    #[test]fn utf16(){assert_eq!(position("a😀\n零件",2),(0,3));assert_eq!(position("a😀\n零件",4),(1,1));}
}

use std::{path::Path,process::{Child,ChildStdin,Command,Stdio},sync::mpsc::{self,Receiver}};
use serde_json::{Value,json};
pub struct Diagnostic{pub line:usize,pub column:usize,pub severity:u64,pub message:String}
pub struct Session{child:Child,input:ChildStdin,events:Receiver<Result<Value,String>>,pub ready:bool, sync_kind:u64, next_id:i64, pending:Option<i64>, completion_id:Option<i64>, pub completions:Vec<Value>, completion_context:Option<(String,String,usize)>, pub hover:Option<String>, signature_id:Option<i64>, pub signatures:Vec<String>, definition_id:Option<i64>, pub definitions:Vec<(std::path::PathBuf,usize,usize)>, documents:std::collections::BTreeMap<String,(i64,String)>, pub diagnostics:std::collections::BTreeMap<String,Vec<Diagnostic>>}
impl Session{
    pub fn start(root:&Path)->Result<Self,String>{
        let root=root.canonicalize().map_err(|e|e.to_string())?;
        let uri=file_uri(&root)?;
        let mut child=Command::new("rust-analyzer").current_dir(&root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e|format!("Cannot launch rust-analyzer: {e}"))?;
        let input=child.stdin.take().ok_or("Missing server stdin")?;
        let output=child.stdout.take().ok_or("Missing server stdout")?;
        let(tx,events)=mpsc::sync_channel(64);
        std::thread::spawn(move||{
            let mut reader=std::io::BufReader::new(output);
            loop{match receive(&mut reader){Ok(Some(v))=>{if tx.send(Ok(v)).is_err(){break;}},Ok(None)=>break,Err(e)=>{let _=tx.send(Err(e));break;}}}
        });
        let mut session=Self{child,input,events,ready:false,sync_kind:0,next_id:2,pending:None,completion_id:None,completions:Vec::new(),completion_context:None,hover:None,signature_id:None,signatures:Vec::new(),definition_id:None,definitions:Vec::new(),documents:Default::default(),diagnostics:Default::default()};
        send(&mut session.input,&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":std::process::id(),"rootUri":uri,"capabilities":{"general":{"positionEncodings":["utf-16"]}},"initializationOptions":{"cargo":{"buildScripts":{"enable":false}},"procMacro":{"enable":false}}}}))?;
        Ok(session)
    }
    pub fn sync_active(&mut self,tabs:&[(&Path,&str)])->Result<(),String>{self.sync_impl(tabs,false)}
    pub fn sync(&mut self,tabs:&[(&Path,&str)])->Result<(),String>{self.sync_impl(tabs,true)}
    fn sync_impl(&mut self,tabs:&[(&Path,&str)],close_missing:bool)->Result<(),String>{
        if !self.ready{return Ok(());}
        let mut current=std::collections::BTreeSet::new();
        for &(path,source) in tabs{
            let uri=file_uri(path)?;
            current.insert(uri.clone());
            if let Some((version,old))=self.documents.get_mut(&uri){
                if old!=source{
                    *version+=1;
                    if self.sync_kind!=0{
                        let change=document_change(self.sync_kind,old,source);
                        send(&mut self.input,&json!({"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":uri,"version":*version},"contentChanges":[change]}}))?;
                    }
                    *old=source.to_owned();
                    self.diagnostics.remove(&uri);
                    self.pending=None;self.hover=None;self.signature_id=None;self.signatures.clear();self.definition_id=None;self.definitions.clear();self.completion_id=None;self.completions.clear();self.completion_context=None;
                }
            }else{
                send(&mut self.input,&json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"rust","version":1,"text":source}}}))?;
                self.documents.insert(uri,(1,source.to_owned()));
            }
        }
        if !close_missing{return Ok(());}
        let closed:Vec<_>=self.documents.keys().filter(|uri|!current.contains(*uri)).cloned().collect();
        for uri in closed{
            send(&mut self.input,&json!({"jsonrpc":"2.0","method":"textDocument/didClose","params":{"textDocument":{"uri":uri}}}))?;
            self.documents.remove(&uri);self.diagnostics.remove(&uri);
        }
        Ok(())
    }
    pub fn request_completion(&mut self,path:&Path,source:&str,index:usize)->Result<(),String>{
        if !self.ready{return Err("Language server not ready".into());}
        let uri=file_uri(path)?;
        if !self.documents.get(&uri).is_some_and(|(_,text)|text==source){return Err("Wait for document synchronization".into());}
        let (line,character)=position(source,index);
        let id=self.next_id;self.next_id+=1;
        send(&mut self.input,&json!({"jsonrpc":"2.0","id":id,"method":"textDocument/completion","params":{"textDocument":{"uri":uri},"position":{"line":line,"character":character},"context":{"triggerKind":1}}}))?;
        self.completion_id=Some(id);self.completion_context=Some((uri,source.to_owned(),index));self.completions.clear();Ok(())
    }
    pub fn apply_completion(&mut self,path:&Path,source:&str,index:usize,item:usize)->Result<String,String>{
        let uri=file_uri(path)?;
        if !self.completion_context.as_ref().is_some_and(|(u,s,i)|u==&uri&&s==source&&*i==index){return Err("Completion is stale; request again".into());}
        let value=self.completions.get(item).ok_or("Unknown completion")?;
        if value["insertTextFormat"].as_i64()==Some(2)||value.get("command").is_some(){return Err("Snippet or command completion is not supported".into());}
        let edit=value.get("textEdit").ok_or("Completion has no explicit text edit")?;
        let mut edits=vec![edit];
        if let Some(extra)=value["additionalTextEdits"].as_array(){edits.extend(extra);}
        let result=apply_edits(source,&edits)?;
        self.completions.clear();self.completion_context=None;Ok(result)
    }
    pub fn request_definition(&mut self,path:&Path,source:&str,index:usize)->Result<(),String>{
        if !self.ready{return Err("Language server not ready".into());}
        let uri=file_uri(path)?;
        if !self.documents.get(&uri).is_some_and(|(_,text)|text==source){return Err("Wait for document synchronization".into());}
        let (line,character)=position(source,index);
        let id=self.next_id;self.next_id+=1;
        send(&mut self.input,&json!({"jsonrpc":"2.0","id":id,"method":"textDocument/definition","params":{"textDocument":{"uri":uri},"position":{"line":line,"character":character}}}))?;
        self.definition_id=Some(id);self.definitions.clear();Ok(())
    }
    pub fn request_signature(&mut self,path:&Path,source:&str,index:usize)->Result<(),String>{
        if !self.ready{return Err("Language server not ready".into());}
        let uri=file_uri(path)?;
        if !self.documents.get(&uri).is_some_and(|(_,text)|text==source){return Err("Wait for document synchronization".into());}
        let (line,character)=position(source,index);
        let id=self.next_id;self.next_id+=1;
        send(&mut self.input,&json!({"jsonrpc":"2.0","id":id,"method":"textDocument/signatureHelp","params":{"textDocument":{"uri":uri},"position":{"line":line,"character":character}}}))?;
        self.signature_id=Some(id);self.signatures.clear();Ok(())
    }
    pub fn request_hover(&mut self,path:&Path,source:&str,index:usize)->Result<(),String>{
        if !self.ready{return Err("Language server not ready".into());}
        let uri=file_uri(path)?;
        if !self.documents.get(&uri).is_some_and(|(_,text)|text==source){return Err("Wait for document synchronization".into());}
        let (line,character)=position(source,index);
        let id=self.next_id;self.next_id+=1;
        send(&mut self.input,&json!({"jsonrpc":"2.0","id":id,"method":"textDocument/hover","params":{"textDocument":{"uri":uri},"position":{"line":line,"character":character}}}))?;
        self.pending=Some(id);self.hover=None;Ok(())
    }
    pub fn saved(&mut self,path:&Path)->Result<(),String>{
        let uri=file_uri(path)?;
        if self.ready&&self.documents.contains_key(&uri){send(&mut self.input,&json!({"jsonrpc":"2.0","method":"textDocument/didSave","params":{"textDocument":{"uri":uri}}}))?;}
        Ok(())
    }
    pub fn poll(&mut self)->Result<(),String>{
        for _ in 0..32{
            let v=match self.events.try_recv(){Ok(v)=>v?,Err(mpsc::TryRecvError::Empty)=>break,Err(mpsc::TryRecvError::Disconnected)=>return Err("Language server disconnected".into())};
            if v["id"]==1&&v.get("method").is_none()&&!self.ready{
                if let Some(e)=v.get("error"){return Err(e.to_string());}
                if v.get("result").is_none(){return Err("Invalid initialize response".into());}
                send(&mut self.input,&json!({"jsonrpc":"2.0","method":"initialized","params":{}}))?;
                let sync=&v["result"]["capabilities"]["textDocumentSync"];
                self.sync_kind=sync.as_u64().or_else(||sync["change"].as_u64()).unwrap_or(0);
                self.ready=true;
            }else if self.definition_id.is_some()&&v["id"].as_i64()==self.definition_id&&v.get("method").is_none(){
                self.definition_id=None;
                let result=&v["result"];
                let items=result.as_array().map(|a|a.as_slice()).unwrap_or_else(||std::slice::from_ref(result));
                self.definitions=items.iter().take(64).filter_map(|item|{
                    let uri=item["uri"].as_str().or_else(||item["targetUri"].as_str())?;
                    let range=item.get("range").or_else(||item.get("targetSelectionRange"))?;
                    let line=usize::try_from(range["start"]["line"].as_u64()?).ok()?;
                    let column=usize::try_from(range["start"]["character"].as_u64()?).ok()?;
                    Some((uri_path(uri)?,line,column))
                }).collect();
            }else if self.signature_id.is_some()&&v["id"].as_i64()==self.signature_id&&v.get("method").is_none(){
                self.signature_id=None;
                let result=&v["result"];
                let active=result["activeSignature"].as_u64().unwrap_or(0) as usize;
                self.signatures=result["signatures"].as_array().map(|items|items.iter().take(32).enumerate().filter_map(|(i,item)|item["label"].as_str().map(|label|{
                    let parameter=item["activeParameter"].as_u64().or_else(||result["activeParameter"].as_u64());
                    let hint=if i==active{parameter.map(|p|format!(" [parameter {}]",p+1)).unwrap_or_default()}else{String::new()};
                    format!("{}{}{}",if i==active{"▶ "}else{""},label,hint)
                })).collect()).unwrap_or_default();
            }else if self.completion_id.is_some()&&v["id"].as_i64()==self.completion_id&&v.get("method").is_none(){
                self.completion_id=None;
                let result=&v["result"];
                self.completions=result.as_array().or_else(||result["items"].as_array()).map(|items|items.iter().take(200).filter(|item|item["label"].is_string()).cloned().collect()).unwrap_or_default();
            }else if self.pending.is_some()&&v["id"].as_i64()==self.pending&&v.get("method").is_none(){
                self.pending=None;
                let contents=&v["result"]["contents"];
                let mut parts=Vec::new();
                fn append(v:&Value,parts:&mut Vec<String>){
                    if let Some(s)=v.as_str(){parts.push(s.chars().take(16000).collect());}
                    else if let Some(s)=v["value"].as_str(){parts.push(s.chars().take(16000).collect());}
                }
                if let Some(items)=contents.as_array(){for item in items.iter().take(16){append(item,&mut parts);}}else{append(contents,&mut parts);}
                self.hover=Some(if parts.is_empty(){v["error"]["message"].as_str().unwrap_or("No documentation at this position").to_owned()}else{parts.join("\n\n")});
            }else if v["method"]=="textDocument/publishDiagnostics"{
                if let Some(uri)=v["params"]["uri"].as_str(){
                    if self.documents.get(uri).is_some_and(|(version,_)|v["params"]["version"].as_i64().is_none_or(|n|n==*version)){
                        let entries=v["params"]["diagnostics"].as_array().map(|items|items.iter().take(200).filter_map(|item|Some(Diagnostic{
                            line:usize::try_from(item["range"]["start"]["line"].as_u64()?).ok()?,
                            column:usize::try_from(item["range"]["start"]["character"].as_u64()?).ok()?,
                            severity:item["severity"].as_u64().unwrap_or(3),
                            message:item["message"].as_str().unwrap_or("Diagnostic").chars().take(4000).collect()
                        })).collect()).unwrap_or_default();
                        self.diagnostics.insert(uri.to_owned(),entries);
                    }
                }
            }else if let (Some(id),Some(_))=(v.get("id"),v.get("method")){
                send(&mut self.input,&json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported client request"}}))?;
            }
        }
        if let Some(status)=self.child.try_wait().map_err(|e|e.to_string())?{return Err(format!("Language server exited: {status}"));}
        Ok(())
    }
}
impl Drop for Session{fn drop(&mut self){let _=self.child.kill();let _=self.child.wait();}}
fn file_uri(path:&Path)->Result<String,String>{
    let raw=path.to_str().ok_or("Non-Unicode workspace path")?.replace('\\',"/");
    let raw=raw.strip_prefix("//?/").unwrap_or(&raw);
    if raw.starts_with("UNC/")||raw.starts_with("//"){return Err("UNC workspace paths are not supported yet".into());}
    let mut uri=String::from(if raw.starts_with('/'){"file://"}else{"file:///"});
    for b in raw.bytes(){if b.is_ascii_alphanumeric()||matches!(b,b'/'|b':'|b'-'|b'_'|b'.'|b'~'){uri.push(b as char);}else{uri.push_str(&format!("%{b:02X}"));}}
    Ok(uri)
}

fn byte_offset(source:&str,p:&Value)->Result<usize,String>{
    let line=p["line"].as_u64().ok_or("Missing line")?;
    let column=p["character"].as_u64().ok_or("Missing column")?;
    let(mut l,mut c)=(0u64,0u64);
    for (i,ch) in source.char_indices(){
        if l==line&&c==column{return Ok(i);}
        if ch=='\n'{l+=1;c=0;}else{c+=ch.len_utf16() as u64;}
    }
    if l==line&&c==column{Ok(source.len())}else{Err("Invalid UTF-16 position".into())}
}
fn apply_edits(source:&str,edits:&[&Value])->Result<String,String>{
    let mut ranges=Vec::new();
    for edit in edits{
        let range=edit.get("range").or_else(||edit.get("replace")).ok_or("Missing edit range")?;
        let a=byte_offset(source,&range["start"])?;let b=byte_offset(source,&range["end"])?;
        if a>b{return Err("Reversed edit range".into());}
        ranges.push((a,b,edit["newText"].as_str().ok_or("Missing edit text")?));
    }
    ranges.sort_by_key(|r|(r.0,r.1));
    if ranges.windows(2).any(|w|w[0].1>w[1].0||w[0].0==w[1].0){return Err("Overlapping edits".into());}
    let mut result=source.to_owned();
    for (a,b,text) in ranges.into_iter().rev(){result.replace_range(a..b,text);}
    if result.len()>2_097_152{return Err("Source exceeds 2 MiB".into());}
    Ok(result)
}
#[cfg(test)]
mod edit_tests{use super::*;#[test]fn unicode_edit(){let e=json!({"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":3}},"newText":"x"});assert_eq!(apply_edits("a😀b",&[&e]).unwrap(),"axb");}}

pub fn uri_path(uri:&str)->Option<std::path::PathBuf>{
    let raw=uri.strip_prefix("file:///")?;
    let mut bytes=Vec::new();let mut i=0;let b=raw.as_bytes();
    while i<b.len(){
        if b[i]==b'%'{
            let hex=std::str::from_utf8(b.get(i+1..i+3)?).ok()?;
            bytes.push(u8::from_str_radix(hex,16).ok()?);i+=3;
        }else{bytes.push(b[i]);i+=1;}
    }
    let s=String::from_utf8(bytes).ok()?;
    if s.contains('\0'){return None;}
    #[cfg(windows)]
    let path=std::path::PathBuf::from(s);
    #[cfg(not(windows))]
    let path=std::path::PathBuf::from(format!("/{s}"));
    if path.is_absolute(){Some(path)}else{None}
}

fn document_change(kind:u64,old:&str,new:&str)->Value{
    if kind==2{
        let (line,character)=position(old,old.chars().count());
        json!({"range":{"start":{"line":0,"character":0},"end":{"line":line,"character":character}},"text":new})
    }else{json!({"text":new})}
}
#[cfg(test)]
mod sync_tests{
    use super::*;
    #[test]fn incremental_unicode(){let v=document_change(2,"a\n😀","b");assert_eq!(v["range"]["end"],json!({"line":1,"character":2}));assert_eq!(v["text"],"b");}
    #[test]fn full_sync(){assert_eq!(document_change(1,"a","b"),json!({"text":"b"}));}
}
