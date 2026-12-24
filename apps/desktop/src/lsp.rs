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
