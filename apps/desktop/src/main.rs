//! Tessera's first functioning Tau-style native workbench. No AI claims until an Agent is wired.
use std::{fs::File, path::Path};
use egui::{Color32, RichText};
use tessera_cadrum::CadrumKernel;
use tessera_project::Project;
use tessera_runtime::{DocumentRuntime, EvaluationStatus};
use tessera_viewer::ViewerState;

mod theme;
mod editor;
mod workbench;
mod history;
mod files;
mod parameter_editor;
mod native_build;
mod rust_editor;
mod lsp;
mod agent;

struct TesseraApp {
    dark: bool,
    show_home: bool,
    dragged_tab: Option<usize>,
    show_project: bool,
    show_agent: bool,
    source_width: f32,
    layout: workbench::Layout,
    layout_path: std::path::PathBuf,
    evaluated_source: String,
    saved_project_source: String,
    history: history::History,
    show_parameters: bool,
    files: files::WorkspaceFiles,
    parameter_editor: parameter_editor::Editor,
    project: Project,
    source: String,
    project_path: String,
    step_path: String,
    runtime: DocumentRuntime<CadrumKernel>,
    viewer: ViewerState,
    status: String,
    agent_draft: String,
    agent: agent::Assistant,
    native_path: String,
    native_view: bool,
    native_build: native_build::Build,
    build_snapshot: Option<Vec<(std::path::PathBuf,String)>>,
    rust_editor: rust_editor::Workspace,
    show_rust: bool,
}

impl TesseraApp {
    fn new(ctx: &eframe::CreationContext<'_>) -> Self {
        let layout_path = workbench::path();
        let layout = workbench::Layout::load(&layout_path).unwrap_or_default();
        theme::apply(&ctx.egui_ctx, layout.dark);
        if let Some(state) = &ctx.wgpu_render_state { tessera_viewer::initialize(state); }
        let project = Project::default();
        let source = project.to_json().expect("valid built-in project");
        let mut app = Self {
            dark: layout.dark,
            show_home: false,
            dragged_tab: None,
            show_project: layout.show_project,
            show_agent: layout.show_agent,
            source_width: layout.source_width,
            layout,
            layout_path,
            evaluated_source: String::new(),
            saved_project_source: source.clone(),
            history: history::History::new(source.clone()),
            show_parameters: true,
            files: files::WorkspaceFiles::default(),
            parameter_editor: parameter_editor::Editor::default(),
            project,
            source,
            project_path: "tessera-project.json".into(),
            step_path: "tessera-part.step".into(),
            runtime: DocumentRuntime::new(CadrumKernel::default()),
            viewer: ViewerState::default(),
            status: "Initializing exact OCCT geometry...".into(),
            agent_draft: String::new(),
            agent: agent::Assistant::default(),
            native_path: String::new(),
            native_view: false,
            native_build: native_build::Build::default(),
            build_snapshot: None,
            rust_editor: rust_editor::Workspace::default(),
            show_rust: false,
        };
        app.evaluate();
        app
    }

    fn evaluate(&mut self) {
        self.native_view=false;
        match Project::from_json(&self.source) {
            Ok(project) => {
                self.project = project;
                self.viewer.selected_face=None;self.viewer.selected_solid_faces.clear();self.viewer.hidden_faces.clear();
                match self.project.resolved_model().and_then(|model| self.runtime.evaluate(&model)) {
                    Ok(()) => {
                        self.evaluated_source = self.source.clone();
                        self.history.record(&self.source);
                        let mesh = self.runtime.artifact.as_ref().expect("Ready guarantees mesh");
                        self.status = format!("OCCT: solid {} | {} triangles | {:.2} mm³",
                            mesh.solid_id, mesh.indices.len() / 3, mesh.volume_mm3);
                    }
                    Err(e) => self.status = format!("Build failed: {e}"),
                }
            }
            Err(e) => {
                // Invalid editor text does not authorize exporting stale geometry.
                self.runtime = DocumentRuntime::new(CadrumKernel::default());
                self.status = format!("Project source error: {e}");
            }
        }
    }

    fn persist_recent_projects(&mut self) {
        let mut persisted=if self.layout_path.exists(){match workbench::Layout::load(&self.layout_path){Ok(v)=>v,Err(e)=>{self.status.push_str(&format!("; recent projects not saved: {e}"));return;}}}else{workbench::Layout::default()};
        persisted.recent_projects=self.layout.recent_projects.clone();
        if let Err(e)=persisted.save(&self.layout_path){self.status.push_str(&format!("; recent projects not saved: {e}"));}
    }
    fn save(&mut self) {
        match Project::from_json(&self.source).and_then(|p| p.save(Path::new(&self.project_path))) {
            Ok(()) => {
                self.saved_project_source=self.source.clone();
                self.layout.remember_project(Path::new(&self.project_path));
                let path=history::History::sidecar(Path::new(&self.project_path));
                self.status=if self.source==self.evaluated_source && self.runtime.status==EvaluationStatus::Ready {
                    match self.history.save(&path) { Ok(())=>format!("Saved {} and revision history",self.project_path), Err(e)=>format!("Project saved; history save failed: {e}") }
                } else { format!("Saved {} (unbuilt source; history not saved)",self.project_path) };
                self.persist_recent_projects();
            },
            Err(e) => self.status = format!("Save failed: {e}"),
        }
    }

    fn new_project(&mut self) {
        if self.native_build.running() || self.rust_editor.dirty() || self.source!=self.saved_project_source {
            self.status="Finish the build and resolve unsaved edits before creating a project".into();return;
        }
        let project=Project::default();
        self.source=project.to_json().expect("valid built-in project");
        self.project=project;
        self.saved_project_source=self.source.clone();
        self.history=history::History::new(self.source.clone());
        self.project_path="tessera-project.json".into();
        self.native_path.clear();self.viewer.reset();self.evaluate();
    }
    fn open(&mut self) {
        if self.native_build.running() || self.rust_editor.dirty() || self.source!=self.saved_project_source {
            self.status="Finish the build and save edits before opening another project".into();return;
        }
        match Project::load(Path::new(&self.project_path)) {
            Ok(project) => {
                self.source = project.to_json().expect("validated project");
                self.project = project;
                self.saved_project_source=self.source.clone();
                self.layout.remember_project(Path::new(&self.project_path));
                self.history = history::History::load(&history::History::sidecar(Path::new(&self.project_path)), &self.source).unwrap_or_else(|_| history::History::new(self.source.clone()));
                self.evaluate();
                self.persist_recent_projects();
            }
            Err(e) => self.status = format!("Open failed: {e}"),
        }
    }

    fn open_native(&mut self) {
        // Commit the new native model only after exact geometry and mesh evaluation succeed.
        let mut candidate=DocumentRuntime::new(CadrumKernel::default());
        let result=File::open(&self.native_path).map_err(|e|e.to_string()).and_then(|mut file|{
            candidate.evaluate_native(|k|k.load_brep(&mut file))
        });
        match result {
            Ok(())=>{
                self.runtime=candidate;
                self.viewer.selected_face=None;self.viewer.selected_solid_faces.clear();self.viewer.hidden_faces.clear();
                self.native_view=true;self.viewer.reset();self.status=format!("Native B-Rep: {}",self.native_path);
            }
            Err(e)=>{self.status=format!("Native B-Rep load failed; previous model retained: {e}");}
        }
    }
    fn export(&mut self) {
        match File::create(&self.step_path)
            .map_err(|e| e.to_string())
            .and_then(|mut file| self.runtime.export_step(&mut file)) {
            Ok(()) => self.status = format!("Exported exact B-Rep to {}", self.step_path),
            Err(e) => self.status = format!("STEP export failed: {e}"),
        }
    }
}

impl eframe::App for TesseraApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(result)=self.native_build.poll() {
            let snapshot=self.build_snapshot.take();
            let current=self.rust_editor.saved_snapshot();
            if snapshot.as_ref()!=current.as_ref().ok() || snapshot.is_none(){
                self.status="Build source changed; previous model retained".into();
            }else{match result {
                Ok(path)=>{match self.rust_editor.verify_saved(){Ok(())=>{self.native_path=path.to_string_lossy().into_owned();self.open_native();},Err(e)=>{self.status=format!("Build output not applied: {e}");}}}
                Err(e)=>{self.status=format!("{e}; previous model retained");},
            }}
        }
        if self.native_build.running(){ctx.request_repaint_after(std::time::Duration::from_millis(100));}
        if self.show_home {
            egui::CentralPanel::default().show(ctx,|ui|{
                ui.heading("Tessera");ui.label("Projects");ui.separator();
                if ui.button("Return to workspace").clicked(){self.show_home=false;}
                let can_switch=!self.native_build.running()&&!self.rust_editor.dirty()&&self.source==self.saved_project_source;
                if ui.add_enabled(can_switch,egui::Button::new("New default project")).clicked(){self.new_project();self.show_home=false;}
                ui.text_edit_singleline(&mut self.project_path);
                if ui.add_enabled(can_switch,egui::Button::new("Open project")).clicked(){self.open();if !self.status.starts_with("Open failed"){self.show_home=false;}}
                ui.separator();ui.heading("Recent projects");
                egui::ScrollArea::vertical().show(ui,|ui|{
                    for path in self.layout.recent_projects.clone(){
                        if ui.add_enabled(can_switch&&path.is_file(),egui::Button::new(path.display().to_string())).clicked(){
                            let previous=self.project_path.clone();self.project_path=path.to_string_lossy().into_owned();self.open();
                            if self.status.starts_with("Open failed"){self.project_path=previous;}else{self.show_home=false;}
                        }
                    }
                });ui.label(&self.status);
            });return;
        }
        egui::TopBottomPanel::top("tessera-top").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("TESSERA").strong().size(18.0).color(Color32::from_rgb(199, 216, 236)));
                ui.separator();
                if ui.button("Home").clicked(){self.show_home=true;}
                ui.label(RichText::new("WORKSPACE").small().color(Color32::GRAY));
                ui.separator();
                if ui.button("Build").clicked() || ctx.input(|i| i.key_pressed(egui::Key::F5)) { self.evaluate(); }
                if ui.add_enabled(self.history.can_undo(), egui::Button::new("Undo")).clicked() {
                    if let Some(source) = self.history.undo() { self.source = source; self.evaluate(); }
                }
                if ui.add_enabled(self.history.can_redo(), egui::Button::new("Redo")).clicked() {
                    if let Some(source) = self.history.redo() { self.source = source; self.evaluate(); }
                }
                ui.checkbox(&mut self.show_parameters, "Parameters");
                if ui.button("Save").clicked() || ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) { self.save(); }
                ui.menu_button("Project",|ui|{
                    if ui.button("New default project").clicked(){self.new_project();ui.close();}
                    if ui.button("Open project").clicked(){self.open();ui.close();}
                    ui.separator();ui.label("Recent projects");
                    let recent=self.layout.recent_projects.clone();
                    for path in recent {
                        if ui.button(path.display().to_string()).clicked(){
                            let previous=self.project_path.clone();
                            self.project_path=path.to_string_lossy().into_owned();
                            if self.native_build.running()||self.rust_editor.dirty()||self.source!=self.saved_project_source||!path.is_file(){self.project_path=previous;self.status="Cannot switch project: missing file or pending edits/build".into();}else{self.open();}
                            ui.close();
                        }
                    }
                    ui.label("Project file");ui.text_edit_singleline(&mut self.project_path);
                });
                if ui.add_enabled(!self.native_build.running() && self.runtime.status == EvaluationStatus::Ready && (self.native_view || self.source == self.evaluated_source),
                    egui::Button::new("Export STEP")).clicked() { self.export(); }
                if ui.button("Fit").clicked() { self.viewer.fit(); }
                ui.menu_button("View", |ui| {
                    for (name,yaw,pitch) in [("Front",0.0,0.0),("Right",std::f32::consts::FRAC_PI_2,0.0),("Back",std::f32::consts::PI,0.0),("Left",-std::f32::consts::FRAC_PI_2,0.0),("Top",0.0,std::f32::consts::FRAC_PI_2),("Bottom",0.0,-std::f32::consts::FRAC_PI_2),("Isometric",-std::f32::consts::FRAC_PI_4,std::f32::consts::FRAC_PI_6)] {
                        if ui.button(name).clicked() { self.viewer.standard_view(yaw,pitch); ui.close(); }
                    }
                });
                ui.separator();
                ui.checkbox(&mut self.viewer.show_edges, "Edges");
                ui.checkbox(&mut self.show_project, "Project");
                ui.checkbox(&mut self.show_agent, "Agent");
                ui.menu_button("Workspace",|ui|{
                    ui.checkbox(&mut self.layout.show_source,"Source editor");
                    ui.checkbox(&mut self.layout.tabbed_panes,"Group panes into tabs");
                    ui.checkbox(&mut self.layout.source_right,"Source on right");
                    ui.checkbox(&mut self.layout.project_right,"Project on right");
                    ui.checkbox(&mut self.layout.agent_left,"Agent on left");
                    if ui.button("Reset layout").clicked(){
                        let recent=std::mem::take(&mut self.layout.recent_projects);
                        self.layout=workbench::Layout::default();
                        self.layout.recent_projects=recent;
                        self.show_project=self.layout.show_project;
                        self.show_agent=self.layout.show_agent;
                        self.source_width=self.layout.source_width;
                        self.dark=self.layout.dark;
                        theme::apply(ctx,self.dark);
                        ui.close();
                    }
                    if ui.button("Model focus").clicked(){self.show_project=false;self.show_agent=false;self.layout.show_source=false;ui.close();}
                    if ui.button("Restore panes").clicked(){self.show_project=true;self.show_agent=true;self.layout.show_source=true;ui.close();}
                });
                if ui.button("Save layout").clicked() {
                    self.layout.dark = self.dark;
                    self.layout.show_project = self.show_project;
                    self.layout.show_agent = self.show_agent;
                    self.layout.source_width = self.source_width;
                    self.status = match self.layout.save(&self.layout_path) { Ok(()) => "Workbench layout saved".into(), Err(e) => format!("Layout save failed: {e}") };
                }
                if ui.checkbox(&mut self.dark, "Dark").changed() { theme::apply(ctx, self.dark); }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new("cadrum / OCCT 8.0.2  •  wgpu").small().color(Color32::GRAY));
                });
            });
        });
        egui::TopBottomPanel::bottom("tessera-status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&self.status).small());
                ui.separator();
                ui.label("Phase 3  •  AI provider configurable  •  GPU shading (parity pending)");
            });
        });
        let mut fitted=self.layout.clone();
        fitted.show_project=self.show_project;fitted.show_agent=self.show_agent;fitted.source_width=self.source_width;
        if fitted.tabbed_panes {
            let groups=fitted.groups();
            egui::TopBottomPanel::top("dock-tabs").show(ctx,|ui|{ui.horizontal(|ui|{
                for (side,group) in groups.iter().enumerate(){ui.label(if side==0{"Left"}else{"Right"});for &id in group{let active=if side==0{self.layout.active_left}else{self.layout.active_right};let response=ui.add(egui::Button::new(["Project","Source","Agent"][id]).selected(active==id).sense(egui::Sense::click_and_drag()));if response.clicked(){self.layout.activate(id);}if response.drag_started(){self.dragged_tab=Some(id);}if response.contains_pointer()&&ui.input(|i|i.pointer.any_released()){if let Some(from)=self.dragged_tab.take(){self.layout.dock(from,side==1);self.layout.reorder(from,id);}}}ui.separator();}
            });});
            if ctx.input(|i|i.pointer.any_released()){self.dragged_tab=None;}
            fitted=self.layout.clone();fitted.show_project=self.show_project;fitted.show_agent=self.show_agent;fitted.source_width=self.source_width;
        }
        let visible=fitted.active_panes();fitted.show_project=visible[0];fitted.show_source=visible[1];fitted.show_agent=visible[2];
        let pane_widths=fitted.fitted_widths(ctx.content_rect().width());
        if visible[0] { (if self.layout.project_right{egui::SidePanel::right("tessera-project-right")}else{egui::SidePanel::left("tessera-project")}).resizable(true).default_width(pane_widths[0]).min_width(120.0).max_width((ctx.content_rect().width()-320.0-pane_widths[1]-pane_widths[2]).max(120.0)).show(ctx, |ui| {
            if pane_widths[0]>=fitted.project_width-1.0 {self.layout.project_width = ui.max_rect().width();}
            ui.horizontal(|ui|{
                let handle=ui.add(egui::Label::new("⠿ Project").sense(egui::Sense::drag()));
                if handle.drag_stopped(){
                    if let Some(pos)=ctx.pointer_latest_pos(){
                        self.layout.project_right=pos.x>ctx.content_rect().center().x;
                    }
                }
                if ui.button("Move").clicked(){self.layout.dock(0,!self.layout.project_right);}
                let drag=ui.add(egui::Label::new("⠿").sense(egui::Sense::drag())).on_hover_text("Drag to dock left or right");
                if drag.dragged(){if let Some(pos)=ui.ctx().pointer_latest_pos(){let rect=ui.ctx().content_rect();let half=rect.width()*0.25;let x=if pos.x<rect.center().x{rect.left()}else{rect.right()-half};let target=egui::Rect::from_min_size(egui::pos2(x,rect.top()),egui::vec2(half,rect.height()));ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground,egui::Id::new("dock-preview"))).rect_filled(target,4.0,Color32::from_rgba_unmultiplied(90,140,220,55));}}
                if drag.drag_stopped(){if let Some(pos)=ui.ctx().pointer_latest_pos(){self.layout.dock(0,pos.x > ui.ctx().content_rect().center().x);}}
                if ui.small_button("Hide").clicked(){self.show_project=false;}
            });
            ui.separator();
            ui.label("Project path");
            ui.text_edit_singleline(&mut self.project_path);
            ui.add_space(8.0);
            ui.label(RichText::new(&self.project.model.name).strong());
            ui.collapsing("Source", |ui| {
                ui.label("project.json — active model");
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut self.files.root_text);
                    if ui.button("Scan").clicked() { self.files.scan(); }
                });
                if let Some(error)=&self.files.error { ui.label(error); }
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    self.files.show_tree(ui,self.rust_editor.active_path());
                });
                if ui.button("Open selected Rust source").clicked(){
                    match self.files.selected_file(){Ok(path) if path.extension().and_then(|x|x.to_str())==Some("rs")=>{self.show_rust=true;self.layout.activate(1);self.rust_editor.navigate(path,1,1);},Ok(_)=>self.status="Select a Rust source file".into(),Err(e)=>self.status=e}
                }
                if ui.button("Open selected project").clicked() {
                    match self.files.selected_project() {
                        Ok(path) => {
                            if self.source!=self.saved_project_source||self.rust_editor.dirty()||self.native_build.running() { self.status="Save pending edits and finish builds before opening another project".into(); }
                            else { self.project_path=path.to_string_lossy().into_owned(); self.open(); }
                        }
                        Err(e)=>self.status=e,
                    }
                }
            });
            if self.show_parameters {
                ui.collapsing("Parameters", |ui| {
                    if let Ok(mut project) = Project::from_json(&self.source) {
                        let mut changed = false;
                        if let Ok(mut value) = serde_json::to_value(&project) {
                            if let Some(shape) = value.get_mut("model").and_then(|m| m.get_mut("shape")).and_then(|s| s.as_object_mut()) {
                                for (name, field) in shape.iter_mut() {
                                    if let Some(mut n) = field.as_f64() {
                                        if let Some(parameter) = project.bindings.get(name) {
                                            ui.label(format!("{name} ← {parameter} (bound)"));
                                            continue;
                                        }
                                        ui.horizontal(|ui| {
                                            ui.label(name.as_str());
                                            if ui.add(egui::DragValue::new(&mut n).range(0.001..=1_000_000.0).speed(0.1).suffix(" mm")).changed() {
                                                *field = serde_json::Value::from(n);
                                                changed = true;
                                            }
                                        });
                                    }
                                }
                            }
                            if changed {
                                if let Ok(next) = serde_json::from_value::<Project>(value) {
                                    project = next;
                                    if let Ok(source) = project.to_json() { self.source = source; }
                                }
                            }
                        }
                        if self.parameter_editor.show(ui, &mut project) {
                            match project.to_json() {
                                Ok(source) => self.source = source,
                                Err(e) => self.status = e,
                            }
                        }
                        if ui.button("Apply parameters").clicked() { self.evaluate(); }
                    } else { ui.label("Fix source diagnostics before editing parameters."); }
                });
            }
            ui.collapsing("Native Rust model output", |ui| {
                let source_check=self.rust_editor.verify_saved();
                if let Err(error)=&source_check{ui.label(error);}
                let was_running=self.native_build.running();
                self.native_build.show(ui,source_check.is_err());
                if !was_running&&self.native_build.running(){self.build_snapshot=self.rust_editor.saved_snapshot().ok();}
                if let Some(loc)=self.native_build.take_jump(){self.show_rust=true;self.layout.activate(1);self.rust_editor.navigate(loc.path,loc.line,loc.column);}
                ui.label("OCCT binary B-Rep file");
                ui.text_edit_singleline(&mut self.native_path);
                if ui.add_enabled(!self.native_build.running(),egui::Button::new("Load native model")).clicked(){self.open_native();}
                if self.native_view {
                    ui.label("Viewing native model, separate from JSON project.");
                    if ui.button("Return to project model").clicked(){self.evaluate();}
                }
            });
            ui.collapsing("Geometry", |ui| {
                if let Some(mesh) = &self.runtime.artifact {
                    ui.label(format!("B-Rep shape: {}", mesh.solid_id));
                    ui.label(format!("Triangles: {}", mesh.indices.len() / 3));
                    ui.label(format!("OCCT faces: {}", mesh.face_ids.iter().copied().collect::<std::collections::HashSet<_>>().len()));
                    ui.label(format!("Volume: {:.2} mm³", mesh.volume_mm3));
                } else { ui.label("No evaluated B-Rep"); }
            });
            ui.add_space(15.0);
            ui.label(RichText::new("Native workbench").weak().small());
            ui.label(RichText::new("Docking parity pending; build history enabled").weak().small());
        });
        }
        if visible[2] { (if self.layout.agent_left{egui::SidePanel::left("tessera-agent-left")}else{egui::SidePanel::right("tessera-agent")}).resizable(true).default_width(pane_widths[2]).min_width(120.0).max_width((ctx.content_rect().width()-320.0-pane_widths[0]-pane_widths[1]).max(120.0)).show(ctx, |ui| {
            if pane_widths[2]>=fitted.agent_width-1.0 {self.layout.agent_width = ui.max_rect().width();}
            ui.horizontal(|ui|{
                let handle=ui.add(egui::Label::new("⠿ AI Assistant").sense(egui::Sense::drag()));
                if handle.drag_stopped(){
                    if let Some(pos)=ctx.pointer_latest_pos(){
                        self.layout.agent_left=pos.x<ctx.content_rect().center().x;
                    }
                }
                if ui.button("Move").clicked(){self.layout.dock(2,self.layout.agent_left);}
                let drag=ui.add(egui::Label::new("⠿").sense(egui::Sense::drag())).on_hover_text("Drag to dock left or right");
                if drag.dragged(){if let Some(pos)=ui.ctx().pointer_latest_pos(){let rect=ui.ctx().content_rect();let half=rect.width()*0.25;let x=if pos.x<rect.center().x{rect.left()}else{rect.right()-half};let target=egui::Rect::from_min_size(egui::pos2(x,rect.top()),egui::vec2(half,rect.height()));ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground,egui::Id::new("dock-preview"))).rect_filled(target,4.0,Color32::from_rgba_unmultiplied(90,140,220,55));}}
                if drag.drag_stopped(){if let Some(pos)=ui.ctx().pointer_latest_pos(){self.layout.dock(2,pos.x > ui.ctx().content_rect().center().x);}}
                if ui.small_button("Hide").clicked(){self.show_agent=false;}
            });
            ui.separator();
            if ui.add_enabled(self.agent.can_repair()&&self.native_build.failed()&&!self.native_build.running()&&self.rust_editor.active_source().is_some()&&!self.native_build.diagnostic_context().is_empty(),egui::Button::new("Prepare AI build repair")).clicked(){
                self.agent.request_repair(&mut self.agent_draft);
            }
            if let Some(g)=self.runtime.geometry_summary(){
                ui.collapsing("Exact B-Rep properties",|ui|{
                    ui.label(format!("Volume: {:.6} mm³",g.volume_mm3));
                    ui.label(format!("Area: {:.6} mm²",g.area_mm2));
                    ui.label(format!("Solids: {} / Faces: {} / Edges: {}",g.solids,g.faces,g.edges));
                    if ui.button("Include geometry in AI draft").clicked(){
                        self.agent_draft.push_str(&format!("\nExact B-Rep properties: volume {:.6} mm³; area {:.6} mm²; {} faces; {} edges.",g.volume_mm3,g.area_mm2,g.faces,g.edges));
                    }
                });
            }
            self.agent.show(ui,&mut self.agent_draft,self.rust_editor.active_source(),self.rust_editor.active_path(),&self.native_build.diagnostic_context());
            if let Some(source)=self.agent.take_proposal(){
                self.status=match self.rust_editor.stage_agent_source(source){Ok(())=>{self.show_rust=true;self.layout.activate(1);"AI source staged; review before saving".into()},Err(e)=>e};
            }
            ui.separator();
            ui.heading("STEP export");
            ui.text_edit_singleline(&mut self.step_path);
            ui.label(RichText::new("Only the validated native OCCT B-Rep is exported.").weak().small());
        });
        }
        if visible[1] {
        let panel=if self.layout.source_right{egui::SidePanel::right("tessera-source-right")}else{egui::SidePanel::left("tessera-source")};
        panel.resizable(true).default_width(pane_widths[1]).min_width(120.0).max_width((ctx.content_rect().width()-320.0-pane_widths[0]-pane_widths[2]).max(120.0)).show(ctx, |ui| {
                ui.horizontal(|ui|{
                    let handle=ui.add(egui::Label::new("⠿ Model source").sense(egui::Sense::drag()));
                    if handle.drag_stopped(){
                        if let Some(pos)=ctx.pointer_latest_pos(){
                            let screen=ctx.content_rect();
                            self.layout.source_right=pos.x>screen.center().x;
                        }
                    }
                    if ui.button("Move").clicked(){self.layout.dock(1,!self.layout.source_right);}
                let drag=ui.add(egui::Label::new("⠿").sense(egui::Sense::drag())).on_hover_text("Drag to dock left or right");
                if drag.dragged(){if let Some(pos)=ui.ctx().pointer_latest_pos(){let rect=ui.ctx().content_rect();let half=rect.width()*0.25;let x=if pos.x<rect.center().x{rect.left()}else{rect.right()-half};let target=egui::Rect::from_min_size(egui::pos2(x,rect.top()),egui::vec2(half,rect.height()));ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground,egui::Id::new("dock-preview"))).rect_filled(target,4.0,Color32::from_rgba_unmultiplied(90,140,220,55));}}
                if drag.drag_stopped(){if let Some(pos)=ui.ctx().pointer_latest_pos(){self.layout.dock(1,pos.x > ui.ctx().content_rect().center().x);}}
                    if ui.button("Hide").clicked(){self.layout.show_source=false;}
                });
                ui.label(RichText::new("Project parameters / native Rust source").weak().small());
                ui.separator();
                if self.source != self.evaluated_source { ui.label("Unbuilt changes"); }
                ui.horizontal(|ui|{
                    ui.selectable_value(&mut self.show_rust,false,"Project");
                    ui.selectable_value(&mut self.show_rust,true,"Rust");
                });
                if self.show_rust { self.rust_editor.show(ui); }
                else { editor::show(ui, &mut self.source); }
                if pane_widths[1]>=fitted.source_width-1.0 {self.source_width = ui.max_rect().width();}
        });
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(if self.native_view {"3D View — native Rust output"} else {"3D View — project"});
            if let Some(id) = self.viewer.selected_face { ui.label(format!("Selected B-Rep face: {id}"));
                if ui.button("Add selected face to AI draft").clicked(){self.agent_draft.push_str(&format!("\nSelected exact face ID {id} (current evaluation only; do not hardcode across rebuilds)."));}
            }
            ui.collapsing("Native solids",|ui|{
                if ui.button("Show all solids").clicked(){self.viewer.hidden_faces.clear();}
                for (i,solid) in self.runtime.solid_summaries().iter().enumerate(){
                    let selected=self.viewer.selected_face.is_some_and(|id|solid.face_ids.contains(&id))||solid.face_ids.iter().any(|id|self.viewer.selected_solid_faces.contains(id));
                    ui.collapsing(format!("{}Solid {} — {:.3} mm³",if selected{"● "}else{""},i+1,solid.volume_mm3),|ui|{
                        ui.label(format!("Kernel ID: {}",solid.id));
                        let mut visible=!solid.face_ids.iter().all(|id|self.viewer.hidden_faces.contains(id));
                        if ui.checkbox(&mut visible,"Visible").changed(){
                            if visible{for id in &solid.face_ids{self.viewer.hidden_faces.remove(id);}}
                            else{self.viewer.hidden_faces.extend(solid.face_ids.iter().copied());self.viewer.selected_face=None;self.viewer.selected_solid_faces.clear();}
                        }
                        if ui.button("Isolate solid").clicked(){
                            self.viewer.hidden_faces=self.runtime.solid_summaries().iter().flat_map(|s|s.face_ids.iter().copied()).filter(|id|!solid.face_ids.contains(id)).collect();
                            self.viewer.selected_face=None;self.viewer.selected_solid_faces.clear();
                        }
                        if ui.button("Highlight entire solid").clicked(){
                            self.viewer.selected_face=None;
                            self.viewer.selected_solid_faces=solid.face_ids.iter().copied().collect();
                        }
                        if ui.button("Clear highlight").clicked(){self.viewer.selected_face=None;self.viewer.selected_solid_faces.clear();}
                        ui.label(format!("{} faces / {} edges",solid.face_ids.len(),solid.edge_ids.len()));
                        if ui.button("Add solid properties to AI draft").clicked(){
                            self.agent_draft.push_str(&format!("\nCurrent model solid {}: volume {:.6} mm³, {} faces, {} edges. Kernel ID {} is valid only for this evaluation.",i+1,solid.volume_mm3,solid.face_ids.len(),solid.edge_ids.len(),solid.id));
                        }
                        ui.collapsing("Exact edge IDs",|ui|{
                            egui::ScrollArea::vertical().id_salt(("solid-edges",i)).max_height(120.).show(ui,|ui|{
                                for id in &solid.edge_ids{ui.monospace(format!("Edge {id}"));}
                            });
                        });
                        egui::ScrollArea::vertical().id_salt(("solid-faces",i)).max_height(150.).show(ui,|ui|{
                            for id in &solid.face_ids{
                                if ui.selectable_label(self.viewer.selected_face==Some(*id),format!("Face {id}")).clicked(){self.viewer.selected_solid_faces.clear();self.viewer.selected_face=Some(*id);}
                            }
                        });
                    });
                }
            });
            ui.label(RichText::new("Native mesh preview • actual cadrum B-Rep geometry").weak().small());
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                if ui.button("Fit").clicked(){self.viewer.fit();}
                if ui.button("−").on_hover_text("Zoom out").clicked(){self.viewer.zoom_by(0.8);}
                if ui.button("+").on_hover_text("Zoom in").clicked(){self.viewer.zoom_by(1.25);}
                ui.checkbox(&mut self.viewer.perspective,"Perspective");
                if ui.button("Iso").clicked(){self.viewer.standard_view(-std::f32::consts::FRAC_PI_4,std::f32::consts::FRAC_PI_6);}
                ui.checkbox(&mut self.viewer.show_edges,"Edges");
                if ui.button("Clear selection").clicked(){self.viewer.selected_face=None;self.viewer.selected_solid_faces.clear();}
                if ui.button("Show all").clicked(){self.viewer.hidden_faces.clear();}
            });
            self.viewer.show(ui, self.runtime.artifact.as_ref());
        });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        depth_buffer: 32,
        multisampling: 4,
        viewport: egui::ViewportBuilder::default().with_inner_size([1440.0, 860.0]).with_min_inner_size([950.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native("Tessera", options, Box::new(|cc| Ok(Box::new(TesseraApp::new(cc)))))
}
