//! Phase-0 preview: egui primitives are composed by eframe's **wgpu** backend.
//! This is deliberately NOT the eventual Tau PBR/WGSL renderer.
use egui::{Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use tessera_geometry::PreviewMesh;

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

        // Temporary CPU painter pass for a working first build. Depth-sorted faces;
        // it is not an adequate substitute for a depth-buffered PBR renderer.
        let mut triangles = Vec::with_capacity(mesh.indices.len() / 3);
        for indices in mesh.indices.chunks_exact(3) {
            let [a, b, c] = [
                mesh.vertices[indices[0] as usize],
                mesh.vertices[indices[1] as usize],
                mesh.vertices[indices[2] as usize],
            ];
            let z = (self.camera(a, center)[2] + self.camera(b, center)[2] + self.camera(c, center)[2]) / 3.0;
            let n = mesh.normals[indices[0] as usize];
            let lambert = (n[0] * 0.34 + n[1] * 0.49 + n[2] * 0.80).clamp(-1.0, 1.0);
            let light = (0.56 + lambert.max(0.0) * 0.40).clamp(0.2, 1.0);
            let rgb = Color32::from_rgb((168.0 * light) as u8, (184.0 * light) as u8, (205.0 * light) as u8);
            triangles.push((z, [a,b,c], rgb));
        }
        triangles.sort_by(|l, r| l.0.total_cmp(&r.0));
        for (_, points, color) in triangles {
            let pts = points.map(|p| self.on_screen(p, center, rect, scale));
            painter.add(egui::Shape::convex_polygon(pts.to_vec(), color, Stroke::NONE));
        }

        if self.show_edges {
            let mut prev: Option<Pos2> = None;
            for item in &mesh.edges {
                match item {
                    Some(pos) => {
                        let p = self.on_screen(*pos, center, rect, scale);
                        if let Some(pr) = prev {
                            painter.line_segment([pr,p], Stroke::new(1.1, Color32::from_rgb(43, 55, 70)));
                        }
                        prev = Some(p);
                    }
                    None => prev = None,
                }
            }
        }
        painter.text(rect.left_top() + Vec2::new(12.0, 12.0),
            egui::Align2::LEFT_TOP, "Tessera / shaded preview / mm",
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
