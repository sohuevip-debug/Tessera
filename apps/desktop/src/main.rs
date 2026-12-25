//! Tessera native workbench: Tau-style windows (Home, workspace, Settings), dockable panes and
//! the wgpu viewport. AI requests go through an explicit OpenAI-compatible provider only.
use std::{fs::File, path::Path};
use egui::{Color32, RichText};
use tessera_cadrum::CadrumKernel;
use tessera_project::Project;
use tessera_runtime::{DocumentRuntime, EvaluationStatus};
use tessera_viewer::ao::AoDisplayMode;
use tessera_viewer::ViewerState;

mod theme;
mod icons;
mod editor;
mod workbench;
mod history;
mod files;
mod parameter_editor;
mod native_build;
mod rust_editor;
mod lsp;
mod agent;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Appearance,
    Display,
    AiProvider,
    About,
}

struct TesseraApp {
    dark: bool,
    show_home: bool,
    show_settings: bool,
    settings_tab: SettingsTab,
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
    show_files: bool,
    show_export: bool,
    show_grid: bool,
    show_edges: bool,
    ao_enabled: bool,
    fxaa: bool,
    high_contrast: bool,
    ao_display: u8,
    field_of_view: f32,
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
    screenshot: Option<std::path::PathBuf>,
    screenshot_frames: u32,
    screenshot_requested: bool,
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
            show_settings: false,
            settings_tab: SettingsTab::Appearance,
            dragged_tab: None,
            show_project: layout.show_project,
            show_agent: layout.show_agent,
            source_width: layout.source_width,
            show_parameters: layout.show_parameters,
            show_files: layout.show_files,
            show_export: layout.show_export,
            show_grid: layout.show_grid,
            show_edges: layout.show_edges,
            ao_enabled: layout.ao_enabled,
            fxaa: layout.fxaa,
            high_contrast: layout.high_contrast,
            ao_display: layout.ao_display.min(2),
            field_of_view: layout.field_of_view,
            layout,
            layout_path,
            evaluated_source: String::new(),
            saved_project_source: source.clone(),
            history: history::History::new(source.clone()),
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
            screenshot: std::env::var_os("TESSERA_SCREENSHOT").map(std::path::PathBuf::from),
            screenshot_frames: 0,
            screenshot_requested: false,
        };
        app.sync_viewer_settings();
        // Screenshot regression controls (only read when TESSERA_SCREENSHOT is set).
        if app.screenshot.is_some() {
            if let Ok(path) = std::env::var("TESSERA_SCREENSHOT_PROJECT") {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    app.source = text;
                    app.project_path = path;
                }
            }
            if let Ok(view) = std::env::var("TESSERA_SCREENSHOT_VIEW") {
                if let Some((yaw, pitch)) = view.split_once(',') {
                    if let (Ok(y), Ok(p)) = (yaw.trim().parse::<f32>(), pitch.trim().parse::<f32>()) {
                        app.viewer.standard_view(y.to_radians(), p.to_radians());
                    }
                }
            }
            if let Ok(dark) = std::env::var("TESSERA_SCREENSHOT_DARK") {
                app.dark = dark.trim() != "0";
                app.layout.dark = app.dark;
                theme::apply(&ctx.egui_ctx, app.dark);
                app.sync_viewer_settings();
            }
        }
        app.evaluate();
        app
    }

    /// `TESSERA_SCREENSHOT=<file.ppm>` renders the default workbench, saves the window framebuffer
    /// as a binary PPM once the first model is on screen, and closes. Used for render regression
    /// captures without touching the normal interactive path.
    fn capture_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return; };
        if self.screenshot_requested {
            if path.is_file() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                ctx.request_repaint();
            }
            return;
        }
        if self.runtime.artifact.is_none() {
            ctx.request_repaint();
            return;
        }
        self.screenshot_frames += 1;
        if self.screenshot_frames < 8 {
            ctx.request_repaint();
            return;
        }
        let target = path.clone();
        ctx.request_screenshot(move |image| {
            use std::io::Write as _;
            let temp = target.with_extension("tmp");
            let mut file = std::io::BufWriter::new(std::fs::File::create(&temp).expect("create screenshot"));
            write!(file, "P6\n{} {}\n255\n", image.resolution()[0], image.resolution()[1]).expect("write screenshot header");
            let rgb: Vec<u8> = image.pixels().iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
            file.write_all(&rgb).expect("write screenshot pixels");
            file.flush().expect("flush screenshot");
            drop(file);
            std::fs::rename(temp, target).expect("publish screenshot");
        });
        self.screenshot_requested = true;
        ctx.request_repaint();
    }

    /// Pushes the workbench display preferences into the viewer state.
    fn sync_viewer_settings(&mut self) {
        self.viewer.dark = self.dark;
        self.viewer.show_grid = self.show_grid;
        self.viewer.show_edges = self.show_edges;
        self.viewer.set_field_of_view(self.field_of_view);
        self.viewer.post.ao_enabled = self.ao_enabled;
        self.viewer.post.fxaa = self.fxaa;
        self.viewer.post.high_contrast = self.high_contrast;
        self.viewer.post.display_mode = match self.ao_display {
            1 => AoDisplayMode::AoOnly,
            2 => AoDisplayMode::NoAo,
            _ => AoDisplayMode::Combined,
        };
    }

    fn store_layout_settings(&mut self) {
        self.layout.dark = self.dark;
        self.layout.show_project = self.show_project;
        self.layout.show_agent = self.show_agent;
        self.layout.source_width = self.source_width;
        self.layout.show_grid = self.show_grid;
        self.layout.show_edges = self.show_edges;
        self.layout.show_parameters = self.show_parameters;
        self.layout.show_files = self.show_files;
        self.layout.show_export = self.show_export;
        self.layout.ao_enabled = self.ao_enabled;
        self.layout.fxaa = self.fxaa;
        self.layout.high_contrast = self.high_contrast;
        self.layout.ao_display = self.ao_display;
        self.layout.field_of_view = self.field_of_view;
    }

    fn save_layout(&mut self) {
        self.store_layout_settings();
        self.status = match self.layout.save(&self.layout_path) {
            Ok(()) => "Workbench layout and display settings saved".into(),
            Err(e) => format!("Layout save failed: {e}"),
        };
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
        let path=self.native_path.clone();
        let is_step=Path::new(&path).extension().and_then(|e|e.to_str()).is_some_and(|ext|ext.eq_ignore_ascii_case("step")||ext.eq_ignore_ascii_case("stp"));
        let result=File::open(&path).map_err(|e|e.to_string()).and_then(|mut file|{
            if is_step { candidate.import_step(&mut file) } else { candidate.import_brep(&mut file) }
        });
        match result {
            Ok(())=>{
                self.runtime=candidate;
                self.viewer.selected_face=None;self.viewer.selected_solid_faces.clear();self.viewer.hidden_faces.clear();
                self.native_view=true;self.viewer.reset();self.status=format!("Native {}: {}",if is_step{"STEP"}else{"B-Rep"},self.native_path);
            }
            Err(e)=>{self.status=format!("Native model load failed; previous model retained: {e}");}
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

    fn can_switch_project(&self) -> bool {
        !self.native_build.running() && !self.rust_editor.dirty() && self.source == self.saved_project_source
    }

    fn can_export(&self) -> bool {
        !self.native_build.running()
            && self.runtime.status == EvaluationStatus::Ready
            && (self.native_view || self.source == self.evaluated_source)
    }

    fn projection_label(&self) -> String {
        if self.viewer.is_perspective() {
            format!("Perspective {:.0}°", self.field_of_view)
        } else {
            "Orthographic".into()
        }
    }

    /// Tau-style Home / project hub window.
    fn home(&mut self, ui: &mut egui::Ui) {
        let p = theme::Palette::for_scheme(self.dark);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.background)).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let width = ui.available_width().min(760.0);
                let height = ui.available_height();
                ui.allocate_ui_with_layout(egui::vec2(width, height), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.add_space(24.0);
                    ui.horizontal(|ui| {
                        icons::icon(ui, "Box", 28.0);
                        ui.label(RichText::new("Tessera").heading().strong());
                    });
                    ui.label(RichText::new("Tau CAD workspace · exact B-Rep via cadrum / OCCT 8.0.2").color(p.emphasized));
                    ui.add_space(16.0);
                    let can_switch = self.can_switch_project();
                    home_card(ui, &p, "Projects", |ui| {
                        ui.label(RichText::new("Project file").small().color(p.emphasized));
                        ui.text_edit_singleline(&mut self.project_path);
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            let primary = egui::Button::new(
                                RichText::new("New default project").color(p.primary_action_foreground),
                            )
                            .fill(p.primary_action);
                            if ui.add_enabled(can_switch, primary).clicked() {
                                self.new_project();
                                self.show_home = false;
                            }
                            if ui.add_enabled(can_switch, egui::Button::new("Open project")).clicked() {
                                self.open();
                                if !self.status.starts_with("Open failed") { self.show_home = false; }
                            }
                            if ui.button("Return to workspace").clicked() { self.show_home = false; }
                        });
                        if !can_switch {
                            ui.label(RichText::new("Finish the running build and save or discard edits before switching projects.").small().color(p.warning));
                        }
                    });
                    ui.add_space(12.0);
                    home_card(ui, &p, "Recent projects", |ui| {
                        if self.layout.recent_projects.is_empty() {
                            ui.label(RichText::new("No recent projects yet.").small().color(p.emphasized));
                        }
                        for path in self.layout.recent_projects.clone() {
                            let available = can_switch && path.is_file();
                            if ui.add_enabled(available, egui::Button::new(path.display().to_string())).clicked() {
                                let previous = self.project_path.clone();
                                self.project_path = path.to_string_lossy().into_owned();
                                self.open();
                                if self.status.starts_with("Open failed") { self.project_path = previous; } else { self.show_home = false; }
                            }
                        }
                    });
                    ui.add_space(12.0);
                    ui.label(RichText::new(&self.status).small().color(p.emphasized));
                });
            });
        });
    }

    /// Tau-style Settings window: Appearance, Display, AI provider, About.
    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings { return; }
        let p = theme::Palette::for_scheme(self.dark);
        let mut open = self.show_settings;
        egui::Window::new("Settings")
            .open(&mut open)
            .default_width(480.0)
            .default_height(420.0)
            .collapsible(false)
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    for (tab, label) in [
                        (SettingsTab::Appearance, "Appearance"),
                        (SettingsTab::Display, "Display"),
                        (SettingsTab::AiProvider, "AI provider"),
                        (SettingsTab::About, "About"),
                    ] {
                        if ui.selectable_label(self.settings_tab == tab, label).clicked() { self.settings_tab = tab; }
                    }
                });
                ui.separator();
                match self.settings_tab {
                    SettingsTab::Appearance => {
                        ui.label(RichText::new("Theme").strong());
                        ui.horizontal(|ui| {
                            if ui.selectable_label(!self.dark, "Light").clicked() && self.dark {
                                self.dark = false;
                                theme::apply(ui.ctx(), self.dark);
                            }
                            if ui.selectable_label(self.dark, "Dark").clicked() && !self.dark {
                                self.dark = true;
                                theme::apply(ui.ctx(), self.dark);
                            }
                        });
                        ui.checkbox(&mut self.high_contrast, "High-contrast viewport grid and edges");
                        ui.add_space(8.0);
                        ui.label(RichText::new("Colour tokens (Tau tokens.css)").strong());
                        ui.horizontal_wrapped(|ui| {
                            for (name, color) in [
                                ("background", p.background),
                                ("surface", p.surface),
                                ("element", p.element),
                                ("accent", p.accent),
                                ("primary-action", p.primary_action),
                                ("destructive", p.destructive),
                                ("success", p.success),
                                ("warning", p.warning),
                                ("feature", p.feature),
                                ("information", p.information),
                                ("highlighted", p.highlighted),
                                ("verified", p.verified),
                            ] {
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                                ui.painter().rect(
                                    rect,
                                    egui::CornerRadius::same(theme::RADIUS_2XS as u8),
                                    color,
                                    egui::Stroke::new(1.0, p.control_edge),
                                    egui::StrokeKind::Inside,
                                );
                                ui.label(RichText::new(name).small().color(p.emphasized));
                                ui.add_space(4.0);
                            }
                        });
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!(
                                "Typography: row/pane {:.0}px · badge {:.0}px/{:.0}px · radii 2xs {:.0} → 4xl {:.0} px",
                                theme::TEXT_ROW,
                                theme::TEXT_BADGE,
                                theme::TEXT_BADGE_LINE_HEIGHT,
                                theme::RADIUS_2XS,
                                theme::RADIUS_4XL
                            ))
                            .small()
                            .color(p.emphasized),
                        );
                    }
                    SettingsTab::Display => {
                        ui.label(RichText::new("Camera").strong());
                        let mut perspective = self.viewer.is_perspective();
                        if ui.checkbox(&mut perspective, "Perspective (Tau fieldOfView; 0 is orthographic)").changed() {
                            self.field_of_view = if perspective {
                                if self.field_of_view > 0.0 { self.field_of_view } else { tessera_viewer::DEFAULT_FIELD_OF_VIEW }
                            } else {
                                0.0
                            };
                        }
                        ui.add_enabled(
                            self.field_of_view > 0.0,
                            egui::Slider::new(&mut self.field_of_view, 10.0..=120.0).text("Vertical field of view (°)"),
                        );
                        ui.label(RichText::new("Tau default: 60° perspective. Near/far clip planes are derived from the model bounds.").small().color(p.emphasized));
                        ui.separator();
                        ui.label(RichText::new("Viewport").strong());
                        ui.checkbox(&mut self.show_edges, "B-Rep edges (1 CSS px, selected in yellow)");
                        ui.checkbox(&mut self.show_grid, "Infinite grid");
                        ui.separator();
                        ui.label(RichText::new("Post-processing").strong());
                        ui.checkbox(&mut self.ao_enabled, "GTAO ambient occlusion");
                        ui.add_enabled(
                            self.ao_enabled,
                            egui::Slider::new(&mut self.viewer.post.gtao_intensity, 0.0..=2.0).text("GTAO intensity"),
                        );
                        ui.horizontal(|ui| {
                            ui.label("GTAO display");
                            for (code, label) in [(0_u8, "Combined"), (1, "AO only"), (2, "No AO")] {
                                if ui.selectable_label(self.ao_display == code, label).clicked() { self.ao_display = code; }
                            }
                        });
                        ui.checkbox(&mut self.fxaa, "FXAA");
                    }
                    SettingsTab::AiProvider => {
                        ui.label(RichText::new("OpenAI-compatible provider").strong());
                        let editable = self.agent.provider_editable();
                        ui.add_enabled(editable, egui::TextEdit::singleline(self.agent.provider_endpoint()).hint_text("Endpoint URL"));
                        ui.add_enabled(editable, egui::TextEdit::singleline(self.agent.provider_model()).hint_text("Model ID"));
                        ui.label("API key: TESSERA_API_KEY environment variable (not saved)");
                        if !editable {
                            ui.label("Start a new conversation in the Agent pane to change provider or model.");
                        }
                        ui.add_space(8.0);
                        ui.label(RichText::new("The Agent pane sends conversation history and selected context only when you press Send. Phase 5 replaces this single-provider chat with the Tau Agent Host, tool registry and provider abstraction.").small().color(p.emphasized));
                    }
                    SettingsTab::About => {
                        ui.label(RichText::new("Tessera").heading());
                        ui.label("Tau CAD workbench on egui/eframe + wgpu with the exact cadrum / OCCT 8.0.2 B-Rep kernel.");
                        ui.add_space(8.0);
                        ui.label(RichText::new("Baselines: Tau 6b9cfc2f · cadrum b5cf04cd (0.9.3) · OCCT 8.0.2").small().color(p.emphasized));
                        let triangles = self.runtime.artifact.as_ref().map(|m| m.indices.len() / 3).unwrap_or(0);
                        ui.label(RichText::new(format!("Renderer: wgpu · {} · {} triangles", self.projection_label(), triangles)).small().color(p.emphasized));
                        ui.label(RichText::new("Design tokens: packages/ui/src/styles/tokens.css · pane registry: packages/workbench-panes").small().color(p.emphasized));
                    }
                }
            });
        self.show_settings = open;
    }
}

/// Rounded card used by the Home window (Tau `--card` / `--border` / `--radius-xl`).
fn home_card(ui: &mut egui::Ui, p: &theme::Palette, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(p.surface)
        .stroke(egui::Stroke::new(1.0, p.border))
        .corner_radius(egui::CornerRadius::same(theme::RADIUS_XL as u8))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).strong().size(theme::TEXT_ROW + 1.0));
            ui.add_space(6.0);
            body(ui);
        });
}

impl eframe::App for TesseraApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx_owned = ui.ctx().clone();
        let ctx = &ctx_owned;
        let palette = theme::Palette::for_scheme(self.dark);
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
        // Tau pane shortcuts (ignored while a text field has keyboard focus).
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::X)) { self.show_parameters = !self.show_parameters; }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) { self.show_files = !self.show_files; }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::D)) { self.show_export = !self.show_export; }
        }
        if self.show_home {
            self.home(ui);
            self.settings_window(ctx);
            return;
        }
        egui::Panel::top("tessera-top")
            .frame(egui::Frame::new().fill(palette.background).inner_margin(egui::Margin::symmetric(10, 6)))
            .show(ui, |ui| {
            ui.horizontal(|ui| {
                icons::icon(ui, "Box", 18.0);
                ui.label(RichText::new("TESSERA").strong().size(16.0));
                ui.separator();
                if icons::labeled_button(ui, "Home", "Home", false).clicked() { self.show_home = true; }
                ui.label(RichText::new(format!("WORKSPACE / {}", self.project.model.name)).small().color(palette.emphasized));
                ui.separator();
                if icons::labeled_button(ui, "Play", "Build", false).on_hover_text("Build model (F5)").clicked() || ctx.input(|i| i.key_pressed(egui::Key::F5)) { self.evaluate(); }
                if ui.add_enabled_ui(self.history.can_undo(), |ui| icons::labeled_button(ui, "Undo2", "Undo", false)).inner.clicked() {
                    if let Some(source) = self.history.undo() { self.source = source; self.evaluate(); }
                }
                if ui.add_enabled_ui(self.history.can_redo(), |ui| icons::labeled_button(ui, "Redo2", "Redo", false)).inner.clicked() {
                    if let Some(source) = self.history.redo() { self.source = source; self.evaluate(); }
                }
                if icons::labeled_button(ui, "Save", "Save", false).on_hover_text("Save project (Ctrl+S)").clicked() || ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) { self.save(); }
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
                if ui.add_enabled(self.can_export(), egui::Button::new("Export STEP")).clicked() { self.export(); }
                ui.menu_button("View", |ui| {
                    for (name,yaw,pitch) in [("Front",0.0,0.0),("Right",std::f32::consts::FRAC_PI_2,0.0),("Back",std::f32::consts::PI,0.0),("Left",-std::f32::consts::FRAC_PI_2,0.0),("Top",0.0,std::f32::consts::FRAC_PI_2),("Bottom",0.0,-std::f32::consts::FRAC_PI_2),("Isometric",-std::f32::consts::FRAC_PI_4,std::f32::consts::FRAC_PI_6)] {
                        if ui.button(name).clicked() { self.viewer.standard_view(yaw,pitch); ui.close(); }
                    }
                    ui.separator();
                    if ui.button("Fit").clicked() { self.viewer.fit(); ui.close(); }
                    ui.checkbox(&mut self.show_edges, "Edges");
                    ui.checkbox(&mut self.show_grid, "Grid");
                });
                ui.menu_button("Workspace",|ui|{
                    ui.checkbox(&mut self.show_project, "Project pane");
                    ui.checkbox(&mut self.show_agent, "Agent pane");
                    ui.checkbox(&mut self.layout.show_source,"Source editor");
                    ui.checkbox(&mut self.show_parameters, "Parameters (Ctrl+X)");
                    ui.checkbox(&mut self.show_files, "Files (Ctrl+F)");
                    ui.checkbox(&mut self.show_export, "Export (Ctrl+D)");
                    ui.separator();
                    ui.checkbox(&mut self.layout.tabbed_panes,"Group panes into tabs");
                    ui.checkbox(&mut self.layout.source_right,"Source on right");
                    ui.checkbox(&mut self.layout.project_right,"Project on right");
                    ui.checkbox(&mut self.layout.agent_left,"Agent on left");
                    ui.separator();
                    if ui.button("Reset layout").clicked(){
                        let recent=std::mem::take(&mut self.layout.recent_projects);
                        self.layout=workbench::Layout::default();
                        self.layout.recent_projects=recent;
                        self.show_project=self.layout.show_project;
                        self.show_agent=self.layout.show_agent;
                        self.source_width=self.layout.source_width;
                        self.dark=self.layout.dark;
                        self.show_grid=self.layout.show_grid;
                        self.show_edges=self.layout.show_edges;
                        self.show_parameters=self.layout.show_parameters;
                        self.show_files=self.layout.show_files;
                        self.show_export=self.layout.show_export;
                        self.ao_enabled=self.layout.ao_enabled;
                        self.fxaa=self.layout.fxaa;
                        self.high_contrast=self.layout.high_contrast;
                        self.ao_display=self.layout.ao_display;
                        self.field_of_view=self.layout.field_of_view;
                        theme::apply(ctx,self.dark);
                        ui.close();
                    }
                    if ui.button("Model focus").clicked(){self.show_project=false;self.show_agent=false;self.layout.show_source=false;ui.close();}
                    if ui.button("Restore panes").clicked(){self.show_project=true;self.show_agent=true;self.layout.show_source=true;ui.close();}
                });
                if icons::labeled_button(ui, "Settings", "Settings", self.show_settings).clicked() { self.show_settings = !self.show_settings; }
                if ui.button("Save layout").clicked() { self.save_layout(); }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new("cadrum / OCCT 8.0.2 · wgpu").small().color(palette.emphasized));
                });
            });
        });
        egui::Panel::bottom("tessera-status")
            .frame(egui::Frame::new().fill(palette.background).inner_margin(egui::Margin::symmetric(10, 4)))
            .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&self.status).small());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let triangles = self.runtime.artifact.as_ref().map(|m| m.indices.len() / 3).unwrap_or(0);
                    ui.label(
                        RichText::new(format!(
                            "{} · {} triangles · wgpu · cadrum / OCCT 8.0.2",
                            self.projection_label(),
                            triangles
                        ))
                        .small()
                        .color(palette.emphasized),
                    );
                });
            });
        });
        let mut fitted=self.layout.clone();
        fitted.show_project=self.show_project;fitted.show_agent=self.show_agent;fitted.source_width=self.source_width;
        if fitted.tabbed_panes {
            let groups=fitted.groups();
            egui::Panel::top("dock-tabs").show(ui,|ui|{ui.horizontal(|ui|{
                for (side,group) in groups.iter().enumerate(){
                    ui.label(RichText::new(if side==0{"Left"}else{"Right"}).small().color(palette.emphasized));
                    for &id in group{
                        let active=if side==0{self.layout.active_left}else{self.layout.active_right};
                        let info=workbench::pane(id).unwrap_or(workbench::PANES[0]);
                        icons::icon(ui, info.icon, 12.0);
                        let response=ui.add(egui::Button::new(info.title).selected(active==id).sense(egui::Sense::click_and_drag()));
                        if response.clicked(){self.layout.activate(id);}
                        if response.drag_started(){self.dragged_tab=Some(id);}
                        if response.contains_pointer()&&ui.input(|i|i.pointer.any_released()){if let Some(from)=self.dragged_tab.take(){self.layout.dock(from,side==1);self.layout.reorder(from,id);}}
                    }
                    ui.separator();
                }
            });});
            if ctx.input(|i|i.pointer.any_released()){self.dragged_tab=None;}
            fitted=self.layout.clone();fitted.show_project=self.show_project;fitted.show_agent=self.show_agent;fitted.source_width=self.source_width;
        }
        let visible=fitted.active_panes();fitted.show_project=visible[0];fitted.show_source=visible[1];fitted.show_agent=visible[2];
        let pane_widths=fitted.fitted_widths(ctx.content_rect().width());
        if visible[0] { (if self.layout.project_right{egui::Panel::right("tessera-project-right")}else{egui::Panel::left("tessera-project")}).resizable(true).default_size(pane_widths[0]).min_size(120.0).max_size((ctx.content_rect().width()-320.0-pane_widths[1]-pane_widths[2]).max(120.0)).show(ui, |ui| {
            if pane_widths[0]>=fitted.project_width-1.0 {self.layout.project_width = ui.max_rect().width();}
            ui.horizontal(|ui|{
                icons::icon(ui, "FolderOpen", 14.0);
                let handle=ui.add(egui::Label::new("Project").sense(egui::Sense::drag()));
                if handle.drag_stopped(){
                    if let Some(pos)=ctx.pointer_latest_pos(){
                        self.layout.project_right=pos.x>ctx.content_rect().center().x;
                    }
                }
                if ui.button("Move").clicked(){self.layout.dock(0,!self.layout.project_right);}
                let drag=ui.add(egui::Label::new("⠿").sense(egui::Sense::drag())).on_hover_text("Drag to dock left or right");
                if drag.dragged(){if let Some(pos)=ui.ctx().pointer_latest_pos(){let rect=ui.ctx().content_rect();let half=rect.width()*0.25;let x=if pos.x<rect.center().x{rect.left()}else{rect.right()-half};let target=egui::Rect::from_min_size(egui::pos2(x,rect.top()),egui::vec2(half,rect.height()));ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground,egui::Id::unique("dock-preview"))).rect_filled(target,4.0,Color32::from_rgba_unmultiplied(90,140,220,55));}}
                if drag.drag_stopped(){if let Some(pos)=ui.ctx().pointer_latest_pos(){self.layout.dock(0,pos.x > ui.ctx().content_rect().center().x);}}
                if ui.small_button("Hide").clicked(){self.show_project=false;}
            });
            ui.separator();
            ui.label("Project path");
            ui.text_edit_singleline(&mut self.project_path);
            ui.add_space(8.0);
            ui.label(RichText::new(&self.project.model.name).strong());
            if self.show_files {
                ui.collapsing("Files (Ctrl+F)", |ui| {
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
            }
            if self.show_parameters {
                ui.collapsing("Parameters (Ctrl+X)", |ui| {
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
                let build_parameters=Project::from_json(&self.source).ok().and_then(|p|tessera_project::parameters::evaluate(&p.parameters).ok()).unwrap_or_default();
                self.native_build.show(ui,source_check.is_err(),&build_parameters);
                if !was_running&&self.native_build.running(){self.build_snapshot=self.rust_editor.saved_snapshot().ok();}
                if let Some(loc)=self.native_build.take_jump(){self.show_rust=true;self.layout.activate(1);self.rust_editor.navigate(loc.path,loc.line,loc.column);}
                ui.label("OCCT binary B-Rep or STEP file");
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
                    ui.label(format!("Painted faces: {}", mesh.face_materials.len()));
                    ui.label(format!("Volume: {:.2} mm³", mesh.volume_mm3));
                } else { ui.label("No evaluated B-Rep"); }
            });
            if self.show_export {
                ui.collapsing("Export (Ctrl+D)", |ui| {
                    ui.label("STEP file");
                    ui.text_edit_singleline(&mut self.step_path);
                    if ui.add_enabled(self.can_export(), egui::Button::new("Export STEP")).clicked() { self.export(); }
                    ui.label(RichText::new("Only the validated native OCCT B-Rep is exported.").weak().small());
                });
            }
            ui.add_space(12.0);
            ui.label(RichText::new("Layout and display settings are saved from the Workspace menu.").weak().small());
        });
        }
        if visible[2] { (if self.layout.agent_left{egui::Panel::left("tessera-agent-left")}else{egui::Panel::right("tessera-agent")}).resizable(true).default_size(pane_widths[2]).min_size(120.0).max_size((ctx.content_rect().width()-320.0-pane_widths[0]-pane_widths[1]).max(120.0)).show(ui, |ui| {
            if pane_widths[2]>=fitted.agent_width-1.0 {self.layout.agent_width = ui.max_rect().width();}
            ui.horizontal(|ui|{
                icons::icon(ui, "Sparkles", 14.0);
                let handle=ui.add(egui::Label::new("Agent").sense(egui::Sense::drag()));
                if handle.drag_stopped(){
                    if let Some(pos)=ctx.pointer_latest_pos(){
                        self.layout.agent_left=pos.x<ctx.content_rect().center().x;
                    }
                }
                if ui.button("Move").clicked(){self.layout.dock(2,self.layout.agent_left);}
                let drag=ui.add(egui::Label::new("⠿").sense(egui::Sense::drag())).on_hover_text("Drag to dock left or right");
                if drag.dragged(){if let Some(pos)=ui.ctx().pointer_latest_pos(){let rect=ui.ctx().content_rect();let half=rect.width()*0.25;let x=if pos.x<rect.center().x{rect.left()}else{rect.right()-half};let target=egui::Rect::from_min_size(egui::pos2(x,rect.top()),egui::vec2(half,rect.height()));ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground,egui::Id::unique("dock-preview"))).rect_filled(target,4.0,Color32::from_rgba_unmultiplied(90,140,220,55));}}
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
                    ui.label(format!("Bounding box: [{:.3}, {:.3}, {:.3}] .. [{:.3}, {:.3}, {:.3}] mm",
                        g.bounding_box[0][0],g.bounding_box[0][1],g.bounding_box[0][2],
                        g.bounding_box[1][0],g.bounding_box[1][1],g.bounding_box[1][2]));
                    ui.label(format!("Center of mass: [{:.3}, {:.3}, {:.3}] mm",g.center_of_mass[0],g.center_of_mass[1],g.center_of_mass[2]));
                    ui.label(format!("Inertia (world origin, unit density): Ixx {:.3}, Iyy {:.3}, Izz {:.3} mm⁵",
                        g.inertia_mm5[0][0],g.inertia_mm5[1][1],g.inertia_mm5[2][2]));
                    if ui.button("Include geometry in AI draft").clicked(){
                        self.agent_draft.push_str(&format!("\nExact B-Rep properties: volume {:.6} mm³; area {:.6} mm²; {} faces; {} edges; bounding box [{:.3}, {:.3}, {:.3}]..[{:.3}, {:.3}, {:.3}] mm; centre of mass [{:.3}, {:.3}, {:.3}] mm.",
                            g.volume_mm3,g.area_mm2,g.faces,g.edges,
                            g.bounding_box[0][0],g.bounding_box[0][1],g.bounding_box[0][2],
                            g.bounding_box[1][0],g.bounding_box[1][1],g.bounding_box[1][2],
                            g.center_of_mass[0],g.center_of_mass[1],g.center_of_mass[2]));
                    }
                });
            }
            self.agent.set_project_path(&self.project_path);
            self.agent.show(ui,&mut self.agent_draft,self.rust_editor.active_source(),self.rust_editor.active_path(),&self.native_build.diagnostic_context());
            if let Some(source)=self.agent.take_proposal(){
                self.status=match self.rust_editor.stage_agent_source(source){Ok(())=>{self.show_rust=true;self.layout.activate(1);"AI source staged; review before saving".into()},Err(e)=>e};
            }
        });
        }
        if visible[1] {
        let panel=if self.layout.source_right{egui::Panel::right("tessera-source-right")}else{egui::Panel::left("tessera-source")};
        panel.resizable(true).default_size(pane_widths[1]).min_size(120.0).max_size((ctx.content_rect().width()-320.0-pane_widths[0]-pane_widths[2]).max(120.0)).show(ui, |ui| {
                ui.horizontal(|ui|{
                    icons::icon(ui, "FileCode", 14.0);
                    let handle=ui.add(egui::Label::new("Source").sense(egui::Sense::drag()));
                    if handle.drag_stopped(){
                        if let Some(pos)=ctx.pointer_latest_pos(){
                            let screen=ctx.content_rect();
                            self.layout.source_right=pos.x>screen.center().x;
                        }
                    }
                    if ui.button("Move").clicked(){self.layout.dock(1,!self.layout.source_right);}
                let drag=ui.add(egui::Label::new("⠿").sense(egui::Sense::drag())).on_hover_text("Drag to dock left or right");
                if drag.dragged(){if let Some(pos)=ui.ctx().pointer_latest_pos(){let rect=ui.ctx().content_rect();let half=rect.width()*0.25;let x=if pos.x<rect.center().x{rect.left()}else{rect.right()-half};let target=egui::Rect::from_min_size(egui::pos2(x,rect.top()),egui::vec2(half,rect.height()));ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground,egui::Id::unique("dock-preview"))).rect_filled(target,4.0,Color32::from_rgba_unmultiplied(90,140,220,55));}}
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
        egui::CentralPanel::default().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(if self.native_view {"3D View — native Rust output"} else {"3D View — project"});
                ui.label(RichText::new(self.projection_label()).small().color(palette.emphasized));
            });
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
            ui.label(RichText::new("Native mesh preview · actual cadrum B-Rep geometry").weak().small());
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                if ui.button("Fit").clicked(){self.viewer.fit();}
                if ui.button("−").on_hover_text("Zoom out").clicked(){self.viewer.zoom_by(0.8);}
                if ui.button("+").on_hover_text("Zoom in").clicked(){self.viewer.zoom_by(1.25);}
                let mut perspective = self.viewer.is_perspective();
                if ui.checkbox(&mut perspective, "Perspective").changed() {
                    self.field_of_view = if perspective {
                        if self.field_of_view > 0.0 { self.field_of_view } else { tessera_viewer::DEFAULT_FIELD_OF_VIEW }
                    } else {
                        0.0
                    };
                }
                if ui.button("Iso").clicked(){self.viewer.standard_view(tessera_viewer::profile::STAGE_ROTATION_SIDE,tessera_viewer::profile::STAGE_ROTATION_VERTICAL);}
                ui.checkbox(&mut self.show_edges,"Edges");
                ui.checkbox(&mut self.show_grid,"Grid");
                if ui.button("Clear selection").clicked(){self.viewer.selected_face=None;self.viewer.selected_solid_faces.clear();}
                if ui.button("Show all").clicked(){self.viewer.hidden_faces.clear();}
            });
            self.sync_viewer_settings();
            self.viewer.show(ui, self.runtime.artifact.as_ref());
        });
        self.settings_window(ctx);
        self.capture_screenshot(ctx);
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        // The viewport renders into its own single-sample off-screen targets and blits the final
        // image as a full-screen triangle; the egui pass stays single-sample and depth-less so the
        // blit pipeline matches it (egui anti-aliases its own shapes by feathering).
        viewport: egui::ViewportBuilder::default().with_inner_size([1440.0, 860.0]).with_min_inner_size([950.0, 540.0]),
        ..Default::default()
    };
    eframe::run_native("Tessera", options, Box::new(|cc| Ok(Box::new(TesseraApp::new(cc)))))
}
