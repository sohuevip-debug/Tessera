use serde_json::{json,Value};
pub fn definitions()->Value{json!([{"type":"function","function":{"name":"get_native_sdk","description":"Read the actual Tessera native modeling SDK signatures and example","parameters":{"type":"object","properties":{},"additionalProperties":false}}}])}
pub fn dispatch(function:&Value)->String{
    let args=function["arguments"].as_str().and_then(|s|serde_json::from_str::<Value>(s).ok());
    if !args.as_ref().and_then(Value::as_object).is_some_and(|o|o.is_empty()){return "Error: expected empty argument object".into();}
    match function["name"].as_str(){Some("get_native_sdk")=>include_str!("../agent_sdk.txt").into(),_=>"Error: unknown tool".into()}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn sdk(){assert!(dispatch(&json!({"name":"get_native_sdk","arguments":"{}"})).contains("box_solid"));}
    #[test]fn unknown(){assert!(dispatch(&json!({"name":"execute","arguments":"{}"})).starts_with("Error"));}
    #[test]fn invalid(){assert!(dispatch(&json!({"name":"get_native_sdk","arguments":"[]"})).starts_with("Error"));}
}
