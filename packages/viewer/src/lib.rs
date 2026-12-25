//! Depth-tested wgpu CAD viewport with Tau camera framing, GPU projection and CPU picking.
use egui::{Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use tessera_geometry::PreviewMesh;
pub mod ao;
pub mod camera;
pub mod environment;
pub mod fxaa;
pub mod grid;
pub mod ground;
mod gpu;
pub mod mesh;
pub mod profile;
pub mod tonemap;
pub use gpu::initialize;

/// Tau viewer default vertical field of view in degrees (`viewerViewFieldDefaults.fieldOfView`).
pub const DEFAULT_FIELD_OF_VIEW: f32 = 60.0;

pub struct ViewerState {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub pan: Vec2,
    pub show_edges: bool,
    /// Vertical field of view in degrees (Tau `fieldOfView`); 0 is orthographic.
    pub field_of_view: f32,
    /// Selects the profile's dark colour scheme (backdrop, edge tint, ambient boost).
    pub dark: bool,
    /// Draws the infinite ground grid in the overlay pass (`display.grid`).
    pub show_grid: bool,
    pub selected_face: Option<u64>,
    pub selected_solid_faces: std::collections::BTreeSet<u64>,
    pub hidden_faces: std::collections::BTreeSet<u64>,
    /// Post-processing settings: GTAO, its composite stage/display mode and FXAA.
    pub post: ao::PostSettings,
    /// Off-thread cache of the expanded solid/edge GPU streams.
    mesh: mesh::MeshCache,
}

impl Default for ViewerState {
    fn default() -> Self {
        Self {
            yaw: profile::STAGE_ROTATION_SIDE,
            pitch: profile::STAGE_ROTATION_VERTICAL,
            zoom: 1.0,
            pan: Vec2::ZERO,
            show_edges: true,
            field_of_view: DEFAULT_FIELD_OF_VIEW,
            dark: false,
            show_grid: true,
            selected_face: None,
            selected_solid_faces: Default::default(),
            hidden_faces: Default::default(),
            post: ao::PostSettings::default(),
            mesh: mesh::MeshCache::default(),
        }
    }
}

/// Stage view basis. `camera()` / the shaders rotate world offsets into view space with
/// `q = R * (p - center)`; `direction` is the world direction from target toward the eye, `up` the
/// world direction of screen up (front view from +Y with +Z up).
struct StageBasis {
    direction: [f32; 3],
    up: [f32; 3],
    rotation: [f32; 4],
}

fn stage_basis(yaw: f32, pitch: f32) -> StageBasis {
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    // Z-up orbit: yaw turns about +Z (yaw 0 faces the model from +Y), positive pitch lifts the camera
    // above the XY plane (Tau's `vertical` 30° is above the model, not below it).
    StageBasis {
        direction: [cp * sy, cp * cy, sp],
        up: [-sp * sy, -sp * cy, cp],
        rotation: [sy, cy, sp, cp],
    }
}

/// Rotate a world offset into view space (right, up, toward viewer): `direction` maps to `(0, 0, 1)`
/// and `up` to `(0, 1, 0)`. Mirrored by `rotate` in `cad.wgsl` and `post.wgsl`.
fn rotate(p: [f32; 3], r: [f32; 4]) -> [f32; 3] {
    let x = p[1] * r[0] - p[0] * r[1];
    let y = p[0] * r[0] + p[1] * r[1];
    [x, p[2] * r[3] - y * r[2], y * r[3] + p[2] * r[2]]
}

/// Native camera resolved for one frame from the stage rotation, bounds and viewport.
struct ResolvedView {
    center: [f32; 3],
    rotation: [f32; 4],
    /// `[scale_x, scale_y, depth_constant, 1/distance]` (`projection.w` is 0 for orthographic).
    projection: [f32; 4],
    /// `[depth_scale, near, far, 0]`.
    depth: [f32; 4],
    /// Clip-space pan offset (`pan.x` in NDC x, `pan.y` in NDC y).
    pan: [f32; 2],
    eye: [f32; 3],
    direction: [f32; 3],
    /// Target-plane visible vertical span after fit and user zoom.
    vertical_span: f32,
    perspective: bool,
}

impl ResolvedView {
    fn view_position(&self, p: [f32; 3]) -> [f32; 3] {
        rotate([p[0] - self.center[0], p[1] - self.center[1], p[2] - self.center[2]], self.rotation)
    }

    /// Project a world point to NDC and forward `[0, 1]` depth (`project` in `cad.wgsl`).
    fn project(&self, p: [f32; 3]) -> ([f32; 2], f32) {
        let q = self.view_position(p);
        let w = 1.0 - q[2] * self.projection[3];
        let x = q[0] * self.projection[0] + self.pan[0] * w;
        let y = q[1] * self.projection[1] + self.pan[1] * w;
        let z = self.projection[2] * w - q[2] * self.depth[0];
        ([x / w, y / w], z / w)
    }

    fn on_screen(&self, p: [f32; 3], rect: Rect) -> Pos2 {
        let (ndc, _) = self.project(p);
        Pos2::new(rect.center().x + ndc[0] * rect.width() * 0.5, rect.center().y - ndc[1] * rect.height() * 0.5)
    }
}

impl ViewerState {
    pub fn reset(&mut self) { *self = Self::default(); }
    /// Fit the current orientation without changing selection or visibility.
    pub fn fit(&mut self){self.pan=Vec2::ZERO;self.zoom=1.0;}
    pub fn zoom_by(&mut self,factor:f32){if factor.is_finite()&&factor>0.0{self.zoom=(self.zoom*factor).clamp(0.05,30.0);}}

    pub fn standard_view(&mut self, yaw: f32, pitch: f32) {
        self.yaw = yaw; self.pitch = pitch; self.pan = Vec2::ZERO; self.zoom = 1.0;
    }

    pub fn is_perspective(&self) -> bool {
        self.field_of_view > 0.0
    }

    /// Tau's projection switch: perspective uses the current (or default 60°) field of view,
    /// orthographic is field of view 0.
    pub fn set_perspective(&mut self, perspective: bool) {
        self.field_of_view = if perspective {
            if self.field_of_view > 0.0 { self.field_of_view } else { DEFAULT_FIELD_OF_VIEW }
        } else {
            0.0
        };
    }

    /// Sets the vertical field of view in degrees (0 = orthographic, 0..=179 valid).
    pub fn set_field_of_view(&mut self, field_of_view: f32) {
        if let Ok(valid) = camera::validate_vertical_field_of_view(field_of_view) {
            self.field_of_view = valid;
        }
    }

    #[cfg(test)]
    fn camera(&self, p: [f32; 3], center: [f32; 3]) -> [f32; 3] {
        rotate([p[0] - center[0], p[1] - center[1], p[2] - center[2]], stage_basis(self.yaw, self.pitch).rotation)
    }

    /// Resolves the Tau camera frame (`frameCameraBounds` → `resolveCameraFrame`) and the clip-space
    /// coefficients shared by the shaders and the CPU picker.
    fn resolve_view(&self, bounds: &camera::Bounds, width: f32, height: f32) -> ResolvedView {
        let width = width.max(1.0);
        let height = height.max(1.0);
        let basis = stage_basis(self.yaw, self.pitch);
        let diagonal = camera::bounds_diagonal(bounds);
        let view = camera::CameraView {
            requested_vertical_field_of_view: self.field_of_view,
            perspective_zoom: 1.0,
            target: camera::bounds_center(bounds),
            direction: basis.direction,
            up: basis.up,
            vertical_span: if diagonal > 1e-6 { diagonal } else { 1.0 },
            viewport: camera::Viewport { width, height },
            bounds: *bounds,
        };
        let framed = camera::frame_camera_bounds(&view, bounds, profile::STAGE_FIT_MARGIN);
        let aspect = width / height;
        let user_zoom = self.zoom.clamp(0.05, 30.0);
        let pan = [2.0 * self.pan.x / width, -2.0 * self.pan.y / height];
        let target = framed.target;

        let (frame, projection, depth, vertical_span, perspective) = match framed.requested_vertical_field_of_view {
            fov if fov > 0.0 => {
                // Distance is independent of zoom: the user zoom scales the effective field of view.
                let frame = camera::resolve_camera_frame(&framed, None);
                let zoom = framed.perspective_zoom * user_zoom;
                let distance = frame.distance;
                let focal = zoom / (fov.to_radians() * 0.5).tan();
                let py = focal / distance;
                let px = py / aspect;
                let pw = 1.0 / distance;
                // Forward depth `far/(far-near) - near*far/((far-near) * d)` expressed as
                // `c0 - c1 * q.z / w` with `w = 1 - q.z / distance` and `d = distance - q.z`.
                let (near, far) = (frame.clipping.near, frame.clipping.far);
                let a = far / (far - near);
                let b = near * far / (far - near);
                let c1 = b / (distance * distance);
                let c0 = a - b / distance;
                let span = camera::perspective_vertical_span(distance, fov, zoom);
                (frame, [px, py, c0, pw], [c1, near, far, 0.0], span, true)
            }
            _ => {
                let span = framed.vertical_span / user_zoom;
                let ortho_view = camera::CameraView { vertical_span: span, ..framed };
                let frame = camera::resolve_camera_frame(&ortho_view, Some(0.0));
                let distance = frame.distance;
                let (near, far) = (frame.clipping.near, frame.clipping.far);
                let py = 2.0 / span;
                let px = py / aspect;
                let c0 = (distance - near) / (far - near);
                let c1 = 1.0 / (far - near);
                (frame, [px, py, c0, 0.0], [c1, near, far, 0.0], span, false)
            }
        };
        let direction = basis.direction;
        let distance = frame.distance;
        ResolvedView {
            center: target,
            rotation: basis.rotation,
            projection,
            depth,
            pan,
            eye: [
                target[0] + direction[0] * distance,
                target[1] + direction[1] * distance,
                target[2] + direction[2] * distance,
            ],
            direction,
            vertical_span,
            perspective,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, mesh: Option<&PreviewMesh>) {
        let size = ui.available_size().max(Vec2::new(200.0, 180.0));
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        // egui fallback behind the wgpu callback (and the whole background when nothing is built).
        paint_backdrop(&painter, rect, self.dark);
        let (ink, muted) = if self.dark {
            (Color32::from_rgb(174, 186, 200), Color32::from_rgb(149, 159, 173))
        } else {
            (Color32::from_rgb(70, 80, 94), Color32::from_rgb(100, 110, 124))
        };
        if response.dragged_by(egui::PointerButton::Middle) || response.dragged_by(egui::PointerButton::Secondary) {
            self.pan += ui.input(|i| i.pointer.delta());
        } else if response.dragged_by(egui::PointerButton::Primary) {
            let delta = ui.input(|i| i.pointer.delta());
            self.yaw += delta.x * 0.008;
            self.pitch = (self.pitch + delta.y * 0.008).clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > f32::EPSILON {
                self.zoom_by((scroll * 0.0015).exp());
            }
        }
        let Some(mesh) = mesh else {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "No geometry built",
                egui::FontId::proportional(15.0), muted);
            return;
        };
        if mesh.vertices.is_empty() { return; }

        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for p in &mesh.vertices {
            for axis in 0..3 {
                low[axis] = low[axis].min(p[axis]);
                high[axis] = high[axis].max(p[axis]);
            }
        }
        let bounds = camera::Bounds { min: low, max: high };
        let diagonal = camera::bounds_diagonal(&bounds);
        let cam = self.resolve_view(&bounds, rect.width(), rect.height());
        let rotation = cam.rotation;
        let nav_origin=rect.right_bottom()+Vec2::new(-55.0,-55.0);
        let nav_rect=Rect::from_center_size(nav_origin,Vec2::splat(82.0));
        let nav_click=response.clicked_by(egui::PointerButton::Primary)&&response.interact_pointer_pos().is_some_and(|p|nav_rect.contains(p));
        let axes= navigation_axes();
        let mut targets=axes.map(|(axis,label,color,yaw,pitch)|{let c=rotate(axis,rotation);(nav_origin+Vec2::new(c[0],-c[1])*28.0,c[2],label,color,yaw,pitch)});
        targets.sort_by(|a,b|a.1.total_cmp(&b.1));
        let hovered=response.hover_pos().filter(|p|nav_rect.contains(*p)).and_then(|p|targets.iter().rev().find(|t|p.distance(t.0)<=9.0)).map(|t|t.2);
        if nav_click {
            if let Some(target)=targets.iter().find(|t|Some(t.2)==hovered){self.standard_view(target.4,target.5);ui.ctx().request_repaint();}
        }
        if !nav_click && response.clicked_by(egui::PointerButton::Primary) {
            self.selected_solid_faces.clear();
            self.selected_face = response.interact_pointer_pos().and_then(|point| {
                let mut best: Option<(f32,u64)> = None;
                for (face, tri) in mesh.face_ids.iter().zip(mesh.indices.chunks_exact(3)) {
                    if self.hidden_faces.contains(face){continue;}
                    let p = [mesh.vertices[tri[0] as usize],mesh.vertices[tri[1] as usize],mesh.vertices[tri[2] as usize]];
                    let q = p.map(|p| cam.view_position(p));
                    let screen = p.map(|p| cam.on_screen(p, rect));
                    if let Some(weights) = barycentric(point,screen) {
                        // Perspective-correct clip barycentrics: beta_i ∝ lambda_i / w_i.
                        let w = q.map(|v| 1.0 - v[2] * cam.projection[3]);
                        if w.iter().any(|w| *w <= 1e-6) { continue; }
                        let scaled = [weights[0]/w[0], weights[1]/w[1], weights[2]/w[2]];
                        let sum = scaled[0] + scaled[1] + scaled[2];
                        let qz = (0..3).map(|i| scaled[i] * q[i][2]).sum::<f32>() / sum;
                        let view_w = 1.0 - qz * cam.projection[3];
                        // Forward depth: smaller is nearer.
                        let depth = cam.projection[2] - cam.depth[0] * qz / view_w;
                        if best.is_none_or(|(nearest,_)| depth < nearest) { best = Some((depth,*face)); }
                    }
                }
                best.map(|(_,id)| id)
            });
        }

        // Expanded GPU streams: cached and rebuilt off-thread when mesh, visibility or selection change.
        let built = self.mesh.resolve(mesh, &self.hidden_faces, self.selected_face, &self.selected_solid_faces, self.show_edges);
        if self.mesh.pending() { ui.ctx().request_repaint(); }

        let camera = gpu::Camera {
            center: [cam.center[0], cam.center[1], cam.center[2], 0.0],
            rotation,
            projection: cam.projection,
            pan: [cam.pan[0], cam.pan[1], 0.0, 0.0],
            depth: cam.depth,
        };
        // Z-up world (OCCT/cadrum): the floor is the XY plane at the model's minimum Z, matching the grid.
        let basis = ground::ground_basis(ground::GroundUpAxis::Z);
        let level = if self.dark { profile::DARK_SCHEME.light_intensity_scale } else { 1.0 };
        let ground = ground::resolve_ground_render(
            ground::GroundBounds { min: low, max: high },
            basis,
            0.0,
            gpu::render_tier(),
            cam.eye,
            cam.direction,
            cam.perspective,
            mesh.indices.len() / 3,
            level,
        );
        let globals = gpu::Globals::new(camera, rect.width(), rect.height(), self.dark, ground.as_ref());
        // Post-processing state: AO radius from the model size and the CSS viewport, grid decade
        // from the visible span (`calculateGridSizes` / `resolveInfiniteGridFrame`).
        let dpr = ui.ctx().pixels_per_point();
        let ao_frame = ao::AoRadiusFrame {
            model_radius: diagonal * 0.5,
            world_per_css_pixel: cam.vertical_span / rect.height().max(1.0),
            viewport: ao::Viewport { width: rect.width(), height: rect.height(), dpr },
        };
        let ao_pass = ao::AoPass::resolve(&self.post, &ao_frame);
        let grid_frame = grid::resolve_grid_frame(
            cam.vertical_span,
            [cam.center[0], cam.center[1]],
            [0.0; 3],
            self.dark,
            self.post.high_contrast,
        );
        let mut post_globals =
            gpu::PostGlobals::new(camera, rect.width(), rect.height(), dpr, self.dark, &ao_pass, &grid_frame);
        post_globals.depth[3] = if self.show_grid { 1.0 } else { 0.0 };
        painter.add(eframe::egui_wgpu::Callback::new_paint_callback(
            rect,
            gpu::Draw { mesh: built, globals, post_globals, fxaa: self.post.fxaa, ground },
        ));
        // Orientation triad uses the same rotation as GPU rendering and CPU picking.
        let origin=nav_origin;
        painter.circle_filled(origin,40.0,Color32::from_rgba_unmultiplied(20,25,33,210));
        if response.hover_pos().is_some_and(|p|nav_rect.contains(p)){painter.circle_stroke(origin,40.0,Stroke::new(1.0,Color32::from_rgb(130,145,165)));}
        for (end,depth,label,color,_,_) in targets {
            if depth>=0.0{painter.line_segment([origin,end],Stroke::new(2.0,color));}
            painter.circle_filled(end,8.0,if hovered==Some(label){Color32::WHITE}else{color});
            painter.text(end,egui::Align2::CENTER_CENTER,label,egui::FontId::monospace(9.0),Color32::BLACK);
        }
        painter.text(rect.left_top() + Vec2::new(12.0, 12.0),
            egui::Align2::LEFT_TOP, "Tessera / GPU shaded / mm",
            egui::FontId::monospace(11.0), ink);
        painter.text(rect.left_bottom() + Vec2::new(12.0, -12.0),
            egui::Align2::LEFT_BOTTOM, "Left: orbit | Middle/right: pan | Wheel: zoom",
            egui::FontId::monospace(10.0), muted);
    }
}

/// Expand visible triangles into GPU vertices, carrying each face's material from the preview table.
fn build_solid_vertices(
    mesh: &PreviewMesh,
    hidden_faces: &std::collections::BTreeSet<u64>,
    selected_face: Option<u64>,
    selected_solid_faces: &std::collections::BTreeSet<u64>,
) -> Vec<gpu::Vertex> {
    let mut vertices = Vec::with_capacity(mesh.indices.len());
    for (triangle, &i) in mesh.indices.iter().enumerate() {
        let face = mesh.face_ids.get(triangle / 3).copied();
        if face.is_some_and(|id| hidden_faces.contains(&id)) { continue; }
        let material = face.map(|id| mesh.material(id)).unwrap_or(tessera_geometry::FaceMaterial::DEFAULT);
        vertices.push(gpu::Vertex {
            position: mesh.vertices[i as usize],
            normal: mesh.normals[i as usize],
            selected: if face.is_some_and(|id| selected_face == Some(id) || selected_solid_faces.contains(&id)) { 1.0 } else { 0.0 },
            base_color: material.base_color,
            roughness: material.roughness,
            metalness: material.metalness,
        });
    }
    vertices
}

/// Build the screen-space edge quads: base edges first, selected component edges last so they win
/// depth ties and take Tau's yellow emphasis tint. Each segment expands to six corners in
/// `post.wgsl` `vs_edge` (`side` ∈ {-1, 1}, `end` ∈ {0, 1}).
fn build_edge_vertices(
    mesh: &PreviewMesh,
    hidden_faces: &std::collections::BTreeSet<u64>,
    selected_face: Option<u64>,
    selected_solid_faces: &std::collections::BTreeSet<u64>,
    show_edges: bool,
) -> Vec<gpu::EdgeVertex> {
    if !show_edges {
        return Vec::new();
    }
    const CORNERS: [(f32, f32); 6] = [(-1.0, 0.0), (1.0, 0.0), (1.0, 1.0), (-1.0, 0.0), (1.0, 1.0), (-1.0, 1.0)];
    let mut base = Vec::new();
    let mut selected = Vec::new();
    let push_segment = |out: &mut Vec<gpu::EdgeVertex>, a: [f32; 3], b: [f32; 3], emphasized: bool| {
        let flag = if emphasized { 1.0 } else { 0.0 };
        for (side, end) in CORNERS {
            out.push(gpu::EdgeVertex { p0: a, p1: b, side, end, selected: flag, _pad: 0.0 });
        }
    };
    if mesh.solid_wires.is_empty() {
        if hidden_faces.is_empty() {
            for pair in mesh.edges.windows(2) {
                if let [Some(a), Some(b)] = pair {
                    push_segment(&mut base, *a, *b, false);
                }
            }
        }
    } else {
        for wire in &mesh.solid_wires {
            if !wire.face_ids.iter().any(|id| !hidden_faces.contains(id)) {
                continue;
            }
            let emphasized = wire
                .face_ids
                .iter()
                .any(|id| selected_face == Some(*id) || selected_solid_faces.contains(id));
            let target = if emphasized { &mut selected } else { &mut base };
            for pair in wire.points.windows(2) {
                if let [Some(a), Some(b)] = pair {
                    push_segment(target, *a, *b, emphasized);
                }
            }
        }
    }
    base.extend(selected);
    base
}

/// egui painter fallback of the profile's vertical backdrop gradient (top stop at `t = 0`).
fn paint_backdrop(painter: &egui::Painter, rect: Rect, dark: bool) {
    const BANDS: usize = 48;
    for i in 0..BANDS {
        let t0 = i as f32 / BANDS as f32;
        let t1 = (i + 1) as f32 / BANDS as f32;
        let c = profile::backdrop_color(dark, (t0 + t1) * 0.5);
        let to_u8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let band = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + rect.height() * t0),
            Pos2::new(rect.right(), rect.top() + rect.height() * t1 + 1.0),
        );
        painter.rect_filled(band, 0.0, Color32::from_rgb(to_u8(c[0]), to_u8(c[1]), to_u8(c[2])));
    }
}

fn barycentric(p: Pos2, q: [Pos2;3]) -> Option<[f32;3]> {
    let a=q[1]-q[0]; let b=q[2]-q[0]; let c=p-q[0];
    let det=a.x*b.y-a.y*b.x;
    if det.abs()<1e-8 { return None; }
    let u=(c.x*b.y-c.y*b.x)/det;
    let v=(a.x*c.y-a.y*c.x)/det;
    let w=1.0-u-v;
    if u>=0.0 && v>=0.0 && w>=0.0 { Some([w,u,v]) } else { None }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pick_triangle() {
        let q=[Pos2::new(0.0,0.0),Pos2::new(2.0,0.0),Pos2::new(0.0,2.0)];
        assert!(barycentric(Pos2::new(0.5,0.5),q).is_some());
        assert!(barycentric(Pos2::new(2.0,2.0),q).is_none());
    }
    #[test]
    fn camera_projection_is_finite() {
        let v = ViewerState::default();
        assert!(v.camera([1.0,2.0,3.0], [0.0;3]).iter().all(|x| x.is_finite()));
    }
    #[test]
    fn resolved_view_depth_maps_bounds_between_near_and_far() {
        let bounds = camera::Bounds { min: [-5.0, -5.0, -5.0], max: [5.0, 5.0, 5.0] };
        for fov in [0.0_f32, 60.0] {
            let mut v = ViewerState::default();
            v.set_field_of_view(fov);
            let cam = v.resolve_view(&bounds, 800.0, 600.0);
            // All bounds corners project to forward depths inside [0, 1] and finite NDC.
            for corner in camera::bounds_corners(&bounds) {
                let (ndc, depth) = cam.project(corner);
                assert!(ndc[0].is_finite() && ndc[1].is_finite(), "fov {fov}: {ndc:?}");
                assert!(depth >= -1e-4 && depth <= 1.0 + 1e-4, "fov {fov}: depth {depth}");
            }
            // The eye sits on the target-to-eye direction at the resolved distance.
            let to_eye = [cam.eye[0] - cam.center[0], cam.eye[1] - cam.center[1], cam.eye[2] - cam.center[2]];
            let distance = (to_eye[0] * to_eye[0] + to_eye[1] * to_eye[1] + to_eye[2] * to_eye[2]).sqrt();
            assert!(distance > 0.0 && distance.is_finite());
            assert!((distance * cam.direction[0] - to_eye[0]).abs() < 1e-2);
        }
    }
    #[test]
    fn perspective_defaults_to_tau_sixty_degrees_and_zero_is_orthographic() {
        let mut v = ViewerState::default();
        assert_eq!(v.field_of_view, 60.0);
        assert!(v.is_perspective());
        v.set_perspective(false);
        assert_eq!(v.field_of_view, 0.0);
        assert!(!v.is_perspective());
        v.set_perspective(true);
        assert_eq!(v.field_of_view, 60.0);
        v.set_field_of_view(200.0);
        assert_eq!(v.field_of_view, 60.0, "out-of-range field of view is rejected");
        v.set_field_of_view(35.0);
        assert_eq!(v.field_of_view, 35.0);
    }
    #[test]
    fn vertices_carry_per_face_material_and_default() {
        use tessera_geometry::{FaceMaterial, PreviewMesh};
        let mut mesh = PreviewMesh {
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 6],
            indices: vec![0, 1, 2, 3, 4, 5],
            face_ids: vec![10, 20],
            face_materials: Default::default(),
            edges: vec![],
            solid_wires: vec![],
            volume_mm3: 1.0,
            solid_id: 1,
        };
        mesh.face_materials.insert(10, FaceMaterial { base_color: [1.0, 0.25, 0.0], roughness: 0.2, metalness: 0.9 });
        let none = Default::default();
        let all = build_solid_vertices(&mesh, &none, Some(20), &none);
        assert_eq!(all.len(), 6);
        for vertex in &all[..3] {
            assert_eq!(vertex.base_color, [1.0, 0.25, 0.0]);
            assert_eq!(vertex.roughness, 0.2);
            assert_eq!(vertex.metalness, 0.9);
            assert_eq!(vertex.selected, 0.0);
        }
        for vertex in &all[3..] {
            assert_eq!(vertex.base_color, FaceMaterial::DEFAULT.base_color);
            assert_eq!(vertex.roughness, FaceMaterial::DEFAULT.roughness);
            assert_eq!(vertex.metalness, FaceMaterial::DEFAULT.metalness);
            assert_eq!(vertex.selected, 1.0);
        }
        // Hidden faces are omitted from the GPU stream.
        let hidden: std::collections::BTreeSet<u64> = [10].into_iter().collect();
        let visible = build_solid_vertices(&mesh, &hidden, None, &none);
        assert_eq!(visible.len(), 3);
        assert!(visible.iter().all(|v| v.base_color == FaceMaterial::DEFAULT.base_color));
    }
}

#[cfg(test)]
mod camera_controls_tests {
    use super::*;
    #[test] fn fit_preserves_visibility_and_orientation(){let mut v=ViewerState::default();v.hidden_faces.insert(42);v.selected_face=Some(7);v.yaw=0.3;v.zoom=2.0;v.fit();assert_eq!(v.yaw,0.3);assert_eq!(v.zoom,1.0);assert!(v.hidden_faces.contains(&42));assert_eq!(v.selected_face,Some(7));}
    #[test] fn zoom_is_bounded(){let mut v=ViewerState::default();v.zoom_by(1000.0);assert_eq!(v.zoom,30.0);v.zoom_by(f32::NAN);assert_eq!(v.zoom,30.0);}
}

fn navigation_axes()->[([f32;3], &'static str,Color32,f32,f32);6]{
    use std::f32::consts::{PI,FRAC_PI_2};
    let x=Color32::from_rgb(230,90,90);let y=Color32::from_rgb(90,210,120);let z=Color32::from_rgb(100,150,245);
    [([1.,0.,0.],"+X",x,FRAC_PI_2,0.),([-1.,0.,0.],"-X",x,-FRAC_PI_2,0.),([0.,1.,0.],"+Y",y,0.,0.),([0.,-1.,0.],"-Y",y,PI,0.),([0.,0.,1.],"+Z",z,0.,-FRAC_PI_2),([0.,0.,-1.],"-Z",z,0.,FRAC_PI_2)]
}
#[cfg(test)]
#[test] fn navigation_views_face_requested_axis(){for (axis,_,_,yaw,pitch) in navigation_axes(){let mut v=ViewerState::default();v.standard_view(yaw,pitch);let c=v.camera(axis,[0.;3]);assert!(c[2]>0.999);}}
