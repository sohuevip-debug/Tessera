//! Phase-0 preview: egui primitives are composed by eframe's **wgpu** backend.
//! This is deliberately NOT the eventual Tau PBR/WGSL renderer.
use egui::{Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use tessera_geometry::PreviewMesh;
mod gpu;
pub use gpu::initialize;

pub struct ViewerState {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    pub pan: Vec2,
    pub show_edges: bool,
}

impl Default for ViewerState {
    fn default() -> Self {
        Self { yaw: -std::f32::consts::FRAC_PI_4, pitch: std::f32::consts::FRAC_PI_6, zoom: 1.0, pan: Vec2::ZERO, show_edges: true }
    }
}

impl ViewerState {
    pub fn reset(&mut self) { *self = Self::default(); }

    fn camera(&self, p: [f32; 3], center: [f32; 3]) -> [f32; 3] {
        let [x, y, z] = [p[0] - center[0], p[1] - center[1], p[2] - center[2]];
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let xr = x * cy - y * sy;
        let yr = x * sy + y * cy;
        [xr, yr * sp + z * cp, yr * cp - z * sp]
    }

    fn on_screen(&self, p: [f32; 3], center: [f32; 3], rect: Rect, scale: f32) -> Pos2 {
        let c = self.camera(p, center);
        Pos2::new(rect.center().x + self.pan.x + c[0] * scale, rect.center().y + self.pan.y - c[1] * scale)
    }

    pub fn show(&mut self, ui: &mut Ui, mesh: Option<&PreviewMesh>) {
        let size = ui.available_size().max(Vec2::new(200.0, 180.0));
        let (rect, response) = ui.allocate_exact_size(size, Sense::drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(29, 34, 43));
        if response.dragged_by(egui::PointerButton::Middle) || response.dragged_by(egui::PointerButton::Secondary) {
            self.pan += ui.input(|i| i.pointer.delta());
        } else if response.dragged_by(egui::PointerButton::Primary) {
            let delta = ui.input(|i| i.pointer.delta());
            self.yaw += delta.x * 0.008;
            self.pitch = (self.pitch + delta.y * 0.008).clamp(-1.45, 1.45);
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > f32::EPSILON {
                self.zoom = (self.zoom * (scroll * 0.0015).exp()).clamp(0.05, 30.0);
            }
        }
        let Some(mesh) = mesh else {
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "No geometry built",
                egui::FontId::proportional(15.0), Color32::from_rgb(162, 174, 190));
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
        let center = [
            (low[0] + high[0]) * 0.5,
            (low[1] + high[1]) * 0.5,
            (low[2] + high[2]) * 0.5,
        ];
        let diagonal = ((high[0]-low[0]).powi(2)+(high[1]-low[1]).powi(2)+(high[2]-low[2]).powi(2)).sqrt().max(1.0);
        let scale = rect.width().min(rect.height()) * 0.8 * self.zoom / diagonal;

        // Finite orthographic helper grid on the z=0 reference plane.
        let extent = diagonal.max(20.0);
        for i in -10..=10 {
            let p = i as f32 * extent / 10.0;
            let color = if i == 0 { Color32::from_rgb(83, 96, 112) } else { Color32::from_rgb(47, 55, 67) };
            for (a, b) in [
                ([p,-extent,0.0],[p,extent,0.0]),
                ([-extent,p,0.0],[extent,p,0.0]),
            ] {
                painter.line_segment([self.on_screen(a, center, rect, scale), self.on_screen(b, center, rect, scale)], Stroke::new(1.0, color));
            }
        }

        let mut vertices = Vec::with_capacity(mesh.indices.len());
        for &i in &mesh.indices {
            let p = mesh.vertices[i as usize];
            let n = mesh.normals[i as usize];
            let screen = self.on_screen(p, center, rect, scale);
            let z = self.camera(p, center)[2];
            vertices.push(gpu::Vertex {
                position: [(screen.x-rect.center().x)*2.0/rect.width(), (rect.center().y-screen.y)*2.0/rect.height(), (0.5-z/diagonal*0.8).clamp(0.01,0.99)],
                normal: self.camera(n, [0.0;3]),
            });
        }
        let mut edges = Vec::new();
        if self.show_edges {
            for pair in mesh.edges.windows(2) {
                if let [Some(a), Some(b)] = pair {
                    for p in [*a,*b] {
                        let screen = self.on_screen(p, center, rect, scale);
                        let z = self.camera(p, center)[2];
                        edges.push(gpu::Vertex { position: [(screen.x-rect.center().x)*2.0/rect.width(), (rect.center().y-screen.y)*2.0/rect.height(), (0.5-z/diagonal*0.8-0.0001).clamp(0.0,0.99)], normal: [0.0;3] });
                    }
                }
            }
        }
        painter.add(eframe::egui_wgpu::Callback::new_paint_callback(rect, gpu::Draw { vertices, edges }));
        painter.text(rect.left_top() + Vec2::new(12.0, 12.0),
            egui::Align2::LEFT_TOP, "Tessera / GPU shaded / mm",
            egui::FontId::monospace(11.0), Color32::from_rgb(174, 186, 200));
        painter.text(rect.left_bottom() + Vec2::new(12.0, -12.0),
            egui::Align2::LEFT_BOTTOM, "Left: orbit | Middle/right: pan | Wheel: zoom",
            egui::FontId::monospace(10.0), Color32::from_rgb(149, 159, 173));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_projection_is_finite() {
        let v = ViewerState::default();
        assert!(v.camera([1.0,2.0,3.0], [0.0;3]).iter().all(|x| x.is_finite()));
    }
}
