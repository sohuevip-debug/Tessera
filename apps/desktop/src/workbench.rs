//! Versioned native workbench preferences. Not a Tau layout.json interchange format.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Pane metadata shown in tab strips and pane headers (title, icon and the Tau pane shortcut the
/// pane hosts; `None` when Tau has no shortcut or the Tessera pane has no Tau counterpart).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneInfo {
    pub id: usize,
    pub title: &'static str,
    pub icon: &'static str,
    pub shortcut: Option<&'static str>,
}

/// Pane order matches the layout's tab order (`0` Project / `1` Source / `2` Agent).
pub const PANES: [PaneInfo; 3] = [
    PaneInfo { id: 0, title: "Project", icon: "FolderOpen", shortcut: Some("Ctrl+F") },
    PaneInfo { id: 1, title: "Source", icon: "FileCode", shortcut: None },
    PaneInfo { id: 2, title: "Agent", icon: "Sparkles", shortcut: None },
];

pub fn pane(id: usize) -> Option<PaneInfo> {
    PANES.get(id).copied()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    version: u32,
    pub dark: bool,
    pub show_project: bool,
    pub show_agent: bool,
    pub source_width: f32,
    pub project_width: f32,
    pub agent_width: f32,
    #[serde(default)]
    pub source_right: bool,
    #[serde(default)]
    pub project_right: bool,
    #[serde(default)]
    pub agent_left: bool,
    #[serde(default = "default_true")]
    pub show_source: bool,
    #[serde(default)]
    pub recent_projects: Vec<PathBuf>,
    #[serde(default)]
    pub tabbed_panes: bool,
    #[serde(default)]
    pub active_left: usize,
    #[serde(default)]
    pub active_right: usize,
    #[serde(default = "default_order")]
    pub tab_order: [usize;3],
    /// Display preferences (Tau `viewerViewFieldDefaults` and viewer post-processing settings).
    #[serde(default = "default_true")]
    pub show_grid: bool,
    #[serde(default = "default_true")]
    pub show_edges: bool,
    #[serde(default = "default_true")]
    pub show_parameters: bool,
    #[serde(default = "default_true")]
    pub show_files: bool,
    #[serde(default = "default_true")]
    pub show_export: bool,
    #[serde(default = "default_true")]
    pub ao_enabled: bool,
    #[serde(default = "default_true")]
    pub fxaa: bool,
    #[serde(default)]
    pub high_contrast: bool,
    /// GTAO display mode code: 0 combined, 1 AO only, 2 no AO.
    #[serde(default)]
    pub ao_display: u8,
    /// Vertical field of view in degrees; 0 is orthographic (Tau `fieldOfView`).
    #[serde(default = "default_field_of_view")]
    pub field_of_view: f32,
}
fn default_order()->[usize;3]{[0,1,2]}
fn default_true()->bool{true}
fn default_field_of_view()->f32{60.0}
impl Default for Layout {
    fn default() -> Self { Self { version: 1, dark: true, show_project: true, show_agent: true, source_width: 420.0, project_width: 210.0, agent_width: 280.0, source_right:false, project_right:false, agent_left:false, show_source:true, recent_projects:Vec::new(), tabbed_panes:false, active_left:0, active_right:2, tab_order:default_order(), show_grid:true, show_edges:true, show_parameters:true, show_files:true, show_export:true, ao_enabled:true, fxaa:true, high_contrast:false, ao_display:0, field_of_view:default_field_of_view() } }
}
pub fn path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("Tessera").join("workbench").join("layout.json")
}
impl Layout {
    pub fn reorder(&mut self,id:usize,target:usize){
        if let (Some(from),Some(to))=(self.tab_order.iter().position(|x|*x==id),self.tab_order.iter().position(|x|*x==target)){if from<to{self.tab_order[from..=to].rotate_left(1);}else if from>to{self.tab_order[to..=from].rotate_right(1);}}
    }
    pub fn activate(&mut self,id:usize){
        let right=match id{0=>{self.show_project=true;self.project_right},1=>{self.show_source=true;self.source_right},2=>{self.show_agent=true;!self.agent_left},_=>return};
        if right{self.active_right=id;}else{self.active_left=id;}
    }
    pub fn dock(&mut self,id:usize,right:bool){
        match id{0=>self.project_right=right,1=>self.source_right=right,2=>self.agent_left=!right,_=>return};self.activate(id);
    }
    pub fn groups(&self)->[Vec<usize>;2]{
        let mut groups=[Vec::new(),Vec::new()];
        for (id,visible,right) in [(0,self.show_project,self.project_right),(1,self.show_source,self.source_right),(2,self.show_agent,!self.agent_left)]{if visible{groups[right as usize].push(id);}}
        for group in &mut groups{group.sort_by_key(|id|self.tab_order.iter().position(|x|x==id).unwrap_or(3));}
        groups
    }
    pub fn active_panes(&self)->[bool;3]{
        if !self.tabbed_panes{return [self.show_project,self.show_source,self.show_agent];}
        let mut visible=[false;3];
        for (group,active) in self.groups().iter().zip([self.active_left,self.active_right]){if let Some(id)=group.iter().find(|id|**id==active).or_else(||group.first()){visible[*id]=true;}}
        visible
    }
    pub fn remember_project(&mut self,path:&Path){
        if let Ok(path)=path.canonicalize(){
            self.recent_projects.retain(|p|p!=&path);
            self.recent_projects.insert(0,path);
            self.recent_projects.truncate(12);
        }
    }
    /// Fit visible side panes while reserving room for the native viewport.
    pub fn fitted_widths(&self, available:f32)->[f32;3]{
        let mut widths=[if self.show_project{self.project_width}else{0.0},if self.show_source{self.source_width}else{0.0},if self.show_agent{self.agent_width}else{0.0}];
        let budget=(available-320.0).max(0.0);
        let total: f32=widths.iter().sum();
        if total>budget&&total>0.0{for width in &mut widths{*width*=budget/total;}}
        widths
    }
    fn decode(bytes: &[u8]) -> Result<Self,String> {
        if bytes.len()>65536 { return Err("Layout exceeds 64 KiB".into()); }
        let mut v: Self = serde_json::from_slice(bytes).map_err(|e|e.to_string())?;
        if v.version != 1 { return Err("Unsupported layout version".into()); }
        for width in [&mut v.source_width,&mut v.project_width,&mut v.agent_width] {
            if !width.is_finite() { return Err("Invalid pane width".into()); }
            *width = width.clamp(120.0,1200.0);
        }
        let mut order=v.tab_order;order.sort();if order!=default_order(){return Err("Invalid tab order".into());}
        if !v.field_of_view.is_finite() || !(0.0..=179.0).contains(&v.field_of_view) { return Err("Invalid field of view".into()); }
        if v.ao_display > 2 { v.ao_display = 0; }
        v.recent_projects.truncate(12);
        Ok(v)
    }
    pub fn load(path: &Path) -> Result<Self,String> {
        let file = std::fs::File::open(path).map_err(|e|e.to_string())?;
        use std::io::Read;
        let mut bytes = Vec::new();
        file.take(65537).read_to_end(&mut bytes).map_err(|e|e.to_string())?;
        Self::decode(&bytes)
    }
    pub fn save(&self,path: &Path) -> Result<(),String> {
        if path.exists() { Self::load(path)?; } // preserve invalid or newer files
        if let Some(parent)=path.parent() { std::fs::create_dir_all(parent).map_err(|e|e.to_string())?; }
        let bytes=serde_json::to_vec_pretty(self).map_err(|e|e.to_string())?;
        Self::decode(&bytes)?;
        use std::io::Write;
        // Stage on the same filesystem, then replace only after a complete write.
        let parent=path.parent().unwrap_or_else(||Path::new("."));
        let mut staged=None;
        for i in 0..32 {
            let candidate=parent.join(format!(".layout-{}-{i}.tmp",std::process::id()));
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&candidate){
                Ok(file)=>{staged=Some((candidate,file));break;}
                Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,
                Err(e)=>return Err(e.to_string()),
            }
        }
        let (candidate,mut file)=staged.ok_or("Cannot allocate layout temporary file")?;
        let written=file.write_all(&bytes).and_then(|_|file.sync_all());
        drop(file);
        let result=written.and_then(|_|std::fs::rename(&candidate,path));
        if result.is_err(){let _=std::fs::remove_file(&candidate);}
        result.map_err(|e|e.to_string())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn docking_activates_destination(){let mut v=Layout::default();v.tabbed_panes=true;v.dock(1,true);assert_eq!(v.active_panes(),[true,true,false]);v.activate(2);assert_eq!(v.active_panes(),[true,false,true]);}
    #[test] fn tab_reorder(){let mut v=Layout::default();v.reorder(1,0);assert_eq!(v.groups()[0],vec![1,0]);let decoded=Layout::decode(&serde_json::to_vec(&v).unwrap()).unwrap();assert_eq!(decoded.tab_order,[1,0,2]);}
    #[test] fn grouped_tabs(){let mut v=Layout::default();v.tabbed_panes=true;v.active_left=1;assert_eq!(v.active_panes(),[false,true,true]);v.show_source=false;assert_eq!(v.active_panes(),[true,false,true]);}
    #[test] fn viewport_budget(){let v=Layout::default();let w=v.fitted_widths(950.0);assert!(w.iter().sum::<f32>()<=630.01);}
    #[test] fn hidden_panes_use_no_budget(){let mut v=Layout::default();v.show_agent=false;assert_eq!(v.fitted_widths(1440.0)[2],0.0);}
    #[test] fn roundtrip() { let v=Layout::default(); assert_eq!(Layout::decode(&serde_json::to_vec(&v).unwrap()).unwrap().source_width,420.0); }
    #[test] fn legacy_layout_defaults(){
        let bytes=br#"{"version":1,"dark":true,"show_project":true,"show_agent":true,"source_width":420.0,"project_width":210.0,"agent_width":280.0}"#;
        let layout=Layout::decode(bytes).unwrap();
        assert!(layout.show_source);assert!(!layout.source_right);
    }
    #[test] fn placement_roundtrip(){
        let mut layout=Layout::default();layout.source_right=true;layout.show_source=false;
        let decoded=Layout::decode(&serde_json::to_vec(&layout).unwrap()).unwrap();
        assert!(decoded.source_right);assert!(!decoded.show_source);
    }
    #[test] fn side_placement_roundtrip(){
        let mut v=Layout::default();v.project_right=true;v.agent_left=true;
        let decoded=Layout::decode(&serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(decoded.project_right&&decoded.agent_left);
    }
    #[test] fn rejects_newer_version() { let mut v=Layout::default(); v.version=2; assert!(Layout::decode(&serde_json::to_vec(&v).unwrap()).is_err()); }
    #[test] fn rejects_oversized() { assert!(Layout::decode(&vec![0;65537]).is_err()); }
    #[test] fn display_preferences_roundtrip_and_validate(){
        let mut v=Layout::default();v.show_grid=false;v.fxaa=false;v.ao_display=1;v.field_of_view=35.0;v.high_contrast=true;
        let decoded=Layout::decode(&serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(!decoded.show_grid&&!decoded.fxaa&&decoded.ao_display==1&&decoded.field_of_view==35.0&&decoded.high_contrast);
        v.field_of_view=180.0;assert!(Layout::decode(&serde_json::to_vec(&v).unwrap()).is_err());
        let bytes=br#"{"version":1,"dark":true,"show_project":true,"show_agent":true,"source_width":420.0,"project_width":210.0,"agent_width":280.0}"#;
        let legacy=Layout::decode(bytes).unwrap();
        assert!(legacy.show_grid&&legacy.show_edges&&legacy.fxaa&&legacy.ao_enabled&&legacy.field_of_view==60.0&&legacy.ao_display==0);
    }
    #[test] fn pane_registry_lists_titles_icons_and_shortcuts(){
        assert_eq!(PANES.len(),3);
        for (index,pane) in PANES.iter().enumerate(){assert_eq!(pane.id,index);assert!(!pane.title.is_empty());assert!(crate::icons::PANE_ICONS.contains(&pane.icon)||crate::icons::CHROME_ICONS.contains(&pane.icon));}
        assert_eq!(pane(0).unwrap().shortcut,Some("Ctrl+F"));
        assert!(pane(3).is_none());
    }
}
