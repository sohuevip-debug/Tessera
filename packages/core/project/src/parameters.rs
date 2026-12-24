//! Deterministic scalar parameter dependency evaluation. No arbitrary code execution.
use std::collections::{BTreeMap,BTreeSet};
use serde::{Deserialize,Serialize};
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(tag="op",rename_all="snake_case")]
pub enum Expr {
    Value { value:f64 },
    Ref { name:String },
    Add { left:Box<Expr>,right:Box<Expr> },
    Sub { left:Box<Expr>,right:Box<Expr> },
    Mul { left:Box<Expr>,right:Box<Expr> },
    Div { left:Box<Expr>,right:Box<Expr> },
}
pub type Parameters=BTreeMap<String,Expr>;
pub fn evaluate(parameters:&Parameters)->Result<BTreeMap<String,f64>,String>{
    if parameters.len()>1024{return Err("Too many parameters".into());}
    let mut e=Evaluator{parameters,values:BTreeMap::new(),active:BTreeSet::new(),budget:100_000};
    for name in parameters.keys(){e.resolve(name,0)?;}
    Ok(e.values)
}
struct Evaluator<'a>{parameters:&'a Parameters,values:BTreeMap<String,f64>,active:BTreeSet<String>,budget:usize}
impl Evaluator<'_>{
    fn resolve(&mut self,name:&str,depth:usize)->Result<f64,String>{
        if depth>128{return Err("Parameter dependency depth exceeded".into());}
        if let Some(v)=self.values.get(name){return Ok(*v);}
        if !self.active.insert(name.to_owned()){return Err(format!("Cyclic parameter dependency: {name}"));}
        let parameters=self.parameters;
        let expr=parameters.get(name).ok_or_else(||format!("Unknown parameter: {name}"))?;
        let value=self.expr(expr,depth+1)?;
        self.active.remove(name);
        self.values.insert(name.to_owned(),value);
        Ok(value)
    }
    fn expr(&mut self,expr:&Expr,depth:usize)->Result<f64,String>{
        if depth>128 || self.budget==0{return Err("Parameter expression complexity exceeded".into());}
        self.budget-=1;
        let value=match expr{
            Expr::Value{value}=>*value,
            Expr::Ref{name}=>self.resolve(name,depth+1)?,
            Expr::Add{left,right}=>self.expr(left,depth+1)?+self.expr(right,depth+1)?,
            Expr::Sub{left,right}=>self.expr(left,depth+1)?-self.expr(right,depth+1)?,
            Expr::Mul{left,right}=>self.expr(left,depth+1)?*self.expr(right,depth+1)?,
            Expr::Div{left,right}=>{let a=self.expr(left,depth+1)?;let b=self.expr(right,depth+1)?;if b==0.0{return Err("Division by zero".into());}a/b},
        };
        if !value.is_finite(){return Err("Nonfinite parameter result".into());}
        Ok(value)
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn val(value:f64)->Box<Expr>{Box::new(Expr::Value{value})}
    fn reference(name:&str)->Box<Expr>{Box::new(Expr::Ref{name:name.into()})}
    #[test]fn dependencies(){let p=Parameters::from([("width".into(),*val(20.0)),("length".into(),Expr::Mul{left:reference("width"),right:val(2.0)})]);assert_eq!(evaluate(&p).unwrap()["length"],40.0);}
    #[test]fn cycle(){let p=Parameters::from([("a".into(),*reference("b")),("b".into(),*reference("a"))]);assert!(evaluate(&p).unwrap_err().contains("Cyclic"));}
    #[test]fn missing(){assert!(evaluate(&Parameters::from([("a".into(),*reference("missing"))])).is_err());}
    #[test]fn zero(){assert!(evaluate(&Parameters::from([("a".into(),Expr::Div{left:val(1.0),right:val(0.0)})])).is_err());}
}
