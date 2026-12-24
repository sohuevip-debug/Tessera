//! Local workspace browser. No symlink traversal or automatic execution of discovered files.
use std::path::{Path,PathBuf};
pub struct WorkspaceFiles {
    pub root_text:String,
    pub filter:String,
    pub entries:Vec<PathBuf>,
    pub selected:Option<PathBuf>,
    pub error:Option<String>,
    root:Option<PathBuf>,
}
impl Default for WorkspaceFiles {
    fn default()->Self {Self{root_text:".".into(),filter:String::new(),entries:vec![],selected:None,error:None,root:None}}
}
impl WorkspaceFiles {
    pub fn scan(&mut self) {
        self.entries.clear(); self.selected=None; self.root=None; self.error=None;
        match std::fs::canonicalize(&self.root_text) {
            Ok(root) if root.is_dir()=>{
                let mut entries=Vec::new();
                match collect(&root,&root,0,&mut entries) {
                    Ok(())=>{entries.sort();self.entries=entries;self.root=Some(root);}
                    Err(e)=>self.error=Some(e),
                }
            }
            Ok(_)=>self.error=Some("Workspace must be a directory".into()),
            Err(e)=>self.error=Some(e.to_string()),
        }
    }
    pub fn selected_file(&self)->Result<PathBuf,String> {
        let root=self.root.as_ref().ok_or("Scan a workspace first")?;
        let relative=self.selected.as_ref().ok_or("Select a project file")?;
        if !self.entries.contains(relative) {return Err("File is not in workspace listing".into());}
        let path=root.join(relative).canonicalize().map_err(|e|e.to_string())?;
        if !path.starts_with(root) || !path.is_file() {return Err("File is outside workspace".into());}
        Ok(path)
    }
    pub fn selected_project(&self)->Result<PathBuf,String>{
        let path=self.selected_file()?;
        if path.extension().and_then(|x|x.to_str())!=Some("json") {return Err("Only native JSON projects can currently be opened".into());}
        tessera_project::Project::load(&path)?;
        Ok(path)
    }
}
fn collect(root:&Path,dir:&Path,depth:usize,out:&mut Vec<PathBuf>)->Result<(),String>{
    if depth>8 {return Ok(());}
    for entry in std::fs::read_dir(dir).map_err(|e|e.to_string())? {
        let entry=entry.map_err(|e|e.to_string())?;
        let kind=entry.file_type().map_err(|e|e.to_string())?;
        if kind.is_symlink(){continue;}
        let path=entry.path();
        let name=entry.file_name();
        if kind.is_dir() {
            if name!="target" && name!="node_modules" && !name.to_string_lossy().starts_with('.') {collect(root,&path,depth+1,out)?;}
        } else if kind.is_file() && matches!(path.extension().and_then(|x|x.to_str()),Some("json"|"rs"|"toml")) && !name.to_string_lossy().ends_with(".history.json") {
            if out.len()>=2048 {return Err("Workspace exceeds 2048 source candidates; choose a narrower directory".into());}
            out.push(path.strip_prefix(root).map_err(|e|e.to_string())?.to_path_buf());
        }
    }
    Ok(())
}

#[derive(Default)]
struct Directory { folders:std::collections::BTreeMap<String,Directory>, files:Vec<PathBuf> }
impl Directory {
    fn insert(&mut self,path:&Path){let mut node=self; if let Some(parent)=path.parent(){for part in parent.components(){node=node.folders.entry(part.as_os_str().to_string_lossy().into_owned()).or_default();}}node.files.push(path.to_path_buf());}
    fn show(&self,ui:&mut egui::Ui,selected:&mut Option<PathBuf>,active:Option<&Path>){
        for (name,folder) in &self.folders{ui.push_id(name,|ui|{ui.collapsing(name,|ui|folder.show(ui,selected,active));});}
        for path in &self.files{let name=path.file_name().unwrap_or_default().to_string_lossy();let label=if active==Some(path.as_path()){format!("● {name}")}else{name.into_owned()};if ui.selectable_label(selected.as_ref()==Some(path),label).clicked(){*selected=Some(path.clone());}}
    }
}
impl WorkspaceFiles {
    pub fn show_tree(&mut self,ui:&mut egui::Ui,active:Option<&Path>){
        ui.text_edit_singleline(&mut self.filter).on_hover_text("Filter workspace paths");
        let filter=self.filter.to_lowercase();let mut tree=Directory::default();
        for path in &self.entries{if path.to_string_lossy().to_lowercase().contains(&filter){tree.insert(path);}}
        let active=active.and_then(|p|p.strip_prefix(self.root.as_ref()?).ok());
        tree.show(ui,&mut self.selected,active);
    }
}
