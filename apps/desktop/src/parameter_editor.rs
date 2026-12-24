//! Transactional parameter edits: only valid expressions and bindings replace project source.
use tessera_project::{Project,parameters::{self,Expr}};
#[derive(Default)]
pub struct Editor { name:String, expression:String, dimension:String, error:Option<String> }
impl Editor {
    pub fn show(&mut self,ui:&mut egui::Ui,project:&mut Project)->bool {
        let mut changed=false;
        ui.separator();
        ui.label("Named parameters");
        let values=parameters::evaluate(&project.parameters).unwrap_or_default();
        let mut candidate=project.clone();
        for (name,expr) in &mut candidate.parameters {
            ui.horizontal(|ui|{
                ui.label(name.as_str());
                match expr {
                    Expr::Value{value}=>{changed |= ui.add(egui::DragValue::new(value).speed(0.1)).changed();}
                    _=>{ui.label(format!("= {}",values.get(name).copied().unwrap_or_default()));}
                }
            });
        }
        if changed {
            if let Err(e)=candidate.validate(){self.error=Some(e);changed=false;}
            else {*project=candidate;self.error=None;}
        }
        ui.horizontal(|ui|{ui.label("Name");ui.text_edit_singleline(&mut self.name);});
        ui.horizontal(|ui|{ui.label("Expression");ui.text_edit_singleline(&mut self.expression);});
        ui.label("Number, parameter name, or expression JSON");
        if ui.button("Set parameter").clicked(){
            let result=(||{
                let name=self.name.trim();
                if name.is_empty() || !name.chars().all(|c|c.is_ascii_alphanumeric()||c=='_') {return Err("Use a nonempty alphanumeric parameter name".to_owned());}
                let text=self.expression.trim();
                let expr=if let Ok(value)=text.parse::<f64>(){Expr::Value{value}}
                else if text.starts_with('{'){serde_json::from_str(text).map_err(|e|e.to_string())?}
                else {Expr::Ref{name:text.into()}};
                let mut next=project.clone();next.parameters.insert(name.into(),expr);next.validate()?;Ok(next)
            })();
            match result{Ok(next)=>{*project=next;changed=true;self.error=None;},Err(e)=>self.error=Some(e)}
        }
        ui.horizontal(|ui|{ui.label("Dimension");ui.text_edit_singleline(&mut self.dimension);});
        if ui.button("Bind dimension to named parameter").clicked(){
            let mut next=project.clone();next.bindings.insert(self.dimension.trim().into(),self.name.trim().into());
            match next.validate(){Ok(())=>{*project=next;changed=true;self.error=None;},Err(e)=>self.error=Some(e)}
        }
        if ui.button("Remove dimension binding").clicked(){
            let mut next=project.clone();
            if next.bindings.remove(self.dimension.trim()).is_some(){
                match next.validate(){Ok(())=>{*project=next;changed=true;self.error=None;},Err(e)=>self.error=Some(e)}
            }
        }
        if let Some(e)=&self.error{ui.colored_label(egui::Color32::LIGHT_RED,e);}
        changed
    }
}
