//! Bounded OpenAI-compatible SSE decoder.
use serde_json::{json,Value};
use std::{collections::BTreeMap,io::{Read,BufRead,BufReader},sync::atomic::{AtomicBool,Ordering}};
const LIMIT:u64=2_097_152;
#[derive(Default)]
struct Tool { id:String,name:String,args:String }
pub(super) fn read_stream(reader:impl Read,cancel:&AtomicBool,mut preview:impl FnMut(&str))->Result<Value,String>{
    let mut reader=BufReader::new(reader.take(LIMIT+1));
    let(mut line,mut data,mut content)=(String::new(),String::new(),String::new());
    let mut tools=BTreeMap::<u64,Tool>::new();
    let mut finish=None::<String>;
    let mut total=0u64;
    loop {
        if cancel.load(Ordering::Acquire){return Err("Request cancelled".into());}
        line.clear();
        let n=reader.read_line(&mut line).map_err(|e|e.to_string())?;
        if cancel.load(Ordering::Acquire){return Err("Request cancelled".into());}
        total+=n as u64;
        if total>LIMIT{return Err("Stream exceeds 2 MiB".into());}
        if n==0{return Err("Stream ended before [DONE]".into());}
        let l=line.trim_end_matches(['\r','\n']);
        if let Some(v)=l.strip_prefix("data:"){
            if !data.is_empty(){data.push('\n');}
            data.push_str(v.strip_prefix(' ').unwrap_or(v));continue;
        }
        if !l.is_empty()||data.is_empty(){continue;}
        if data.trim()=="[DONE]"{break;}
        let event:Value=serde_json::from_str(&data).map_err(|e|e.to_string())?;
        data.clear();
        if event.get("error").is_some(){return Err("Provider stream error".into());}
        let Some(c)=event["choices"].as_array().and_then(|a|a.first()) else{continue;};
        if let Some(s)=c["finish_reason"].as_str(){finish=Some(s.to_owned());}
        let d=&c["delta"];
        if let Some(s)=d["content"].as_str(){content.push_str(s);preview(s);}
        if let Some(calls)=d["tool_calls"].as_array(){
            for call in calls{
                let i=call["index"].as_u64().filter(|i|*i<8).ok_or("Invalid tool index")?;
                let t=tools.entry(i).or_default();
                if let Some(s)=call["id"].as_str(){t.id.push_str(s);}
                if let Some(s)=call["function"]["name"].as_str(){t.name.push_str(s);}
                if let Some(s)=call["function"]["arguments"].as_str(){t.args.push_str(s);}
            }
        }
    }
    match finish.as_deref(){
        Some("stop") if tools.is_empty()=>{},
        Some("tool_calls") if !tools.is_empty()=>{},
        _=>return Err("Incomplete stream finish".into()),
    }
    let mut message=json!({"role":"assistant","content":content});
    if !tools.is_empty(){
        let mut calls=Vec::new();
        for (_,t) in tools{
            if t.id.is_empty()||t.name.is_empty()||!serde_json::from_str::<Value>(&t.args).is_ok_and(|v|v.is_object()){return Err("Incomplete tool call".into());}
            calls.push(json!({"id":t.id,"type":"function","function":{"name":t.name,"arguments":t.args}}));
        }
        message["tool_calls"]=Value::Array(calls);
    }
    Ok(message)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn text(){
        let input="data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        let mut preview=String::new();
        let m=read_stream(input.as_bytes(),&AtomicBool::new(false),|s|preview.push_str(s)).unwrap();
        assert_eq!(m["content"],"Hi");assert_eq!(preview,"Hi");
    }
    #[test]fn truncated(){assert!(read_stream("data: {}\n\n".as_bytes(),&AtomicBool::new(false),|_|{}).is_err());}
    #[test]fn cancelled(){assert!(read_stream(&b""[..],&AtomicBool::new(true),|_|{}).is_err());}
    #[test]fn tools(){
        let input=concat!("data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"lookup\",\"arguments\":\"{\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n","data: [DONE]\n\n");
        let m=read_stream(input.as_bytes(),&AtomicBool::new(false),|_|{}).unwrap();
        assert_eq!(m["tool_calls"][0]["function"]["arguments"],"{}");
    }
}
