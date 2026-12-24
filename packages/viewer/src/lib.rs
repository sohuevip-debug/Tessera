//! Depth-tested wgpu CAD viewport with GPU camera projection and CPU picking.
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
    pub perspective: bool,
    pub selected_face: Option<u64>,
    pub selected_solid_faces: std::collections::BTreeSet<u64>,
    pub hidden_faces: std::collections::BTreeSet<u64>,
}

impl Default for ViewerState {
    fn default() -> Self {
        Self { yaw: -std::f32::consts::FRAC_PI_4, pitch: std::f32::consts::FRAC_PI_6, zoom: 1.0, pan: Vec2::ZERO, show_edges: true, perspective:false, selected_face: None, selected_solid_faces:Default::default(), hidden_faces:Default::default() }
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

    fn camera(&self, p: [f32; 3], center: [f32; 3]) -> [f32; 3] {
        let [x, y, z] = [p[0] - center[0], p[1] - center[1], p[2] - center[2]];
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let xr = x * cy - y * sy;
        let yr = x * sy + y * cy;
        [xr, yr * sp + z * cp, yr * cp - z * sp]
    }

    fn on_screen(&self, p: [f32; 3], center: [f32; 3], rect: Rect, scale: f32, perspective:f32) -> Pos2 {
        let c = self.camera(p, center);
        Pos2::new(rect.center().x + self.pan.x + c[0] * scale/(1.0-c[2]*perspective), rect.center().y + self.pan.y - c[1] * scale/(1.0-c[2]*perspective))
    }

    pub fn show(&mut self, ui: &mut Ui, mesh: Option<&PreviewMesh>) {
        let size = ui.available_size().max(Vec2::new(200.0, 180.0));
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(29, 34, 43));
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
        let perspective=if self.perspective{0.5/diagonal}else{0.0};
        let mut half = [0.0_f32;2];
        for x in [low[0],high[0]] { for y in [low[1],high[1]] { for z in [low[2],high[2]] {
            let p = self.camera([x,y,z],center);
            half[0] = half[0].max(p[0].abs()/(1.0-p[2]*perspective));
            half[1] = half[1].max(p[1].abs()/(1.0-p[2]*perspective));
        }}}
        let scale = (rect.width()*0.4/half[0].max(0.0001)).min(rect.height()*0.4/half[1].max(0.0001))*self.zoom;
        let nav_origin=rect.right_bottom()+Vec2::new(-55.0,-55.0);
        let nav_rect=Rect::from_center_size(nav_origin,Vec2::splat(82.0));
        let nav_click=response.clicked_by(egui::PointerButton::Primary)&&response.interact_pointer_pos().is_some_and(|p|nav_rect.contains(p));
        let axes= navigation_axes();
        let mut targets=axes.map(|(axis,label,color,yaw,pitch)|{let c=self.camera(axis,[0.0;3]);(nav_origin+Vec2::new(c[0],-c[1])*28.0,c[2],label,color,yaw,pitch)});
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
                    let q = p.map(|p| self.on_screen(p,center,rect,scale,perspective));
                    if let Some(weights) = barycentric(point,q) {
                        let z=p.map(|p|self.camera(p,center)[2]);
                        let denominator=(0..3).map(|i|weights[i]/(1.0-z[i]*perspective)).sum::<f32>();
                        let depth=(0..3).map(|i|weights[i]*z[i]/(1.0-z[i]*perspective)).sum::<f32>()/denominator;
                        if best.is_none_or(|(z,_)| depth > z) { best = Some((depth,*face)); }
                    }
                }
                best.map(|(_,id)| id)
            });
        }

        // Finite orthographic helper grid on the z=0 reference plane.
        let extent = diagonal.max(20.0);
        for i in -10..=10 {
            if self.perspective{break;}
            let p = i as f32 * extent / 10.0;
            let color = if i == 0 { Color32::from_rgb(83, 96, 112) } else { Color32::from_rgb(47, 55, 67) };
            for (a, b) in [
                ([p,-extent,0.0],[p,extent,0.0]),
                ([-extent,p,0.0],[extent,p,0.0]),
            ] {
                painter.line_segment([self.on_screen(a, center, rect, scale,perspective), self.on_screen(b, center, rect, scale,perspective)], Stroke::new(1.0, color));
            }
        }

        let mut vertices = Vec::with_capacity(mesh.indices.len());
        for (triangle, &i) in mesh.indices.iter().enumerate() {
            if mesh.face_ids.get(triangle/3).is_some_and(|id|self.hidden_faces.contains(id)){continue;}
            let p = mesh.vertices[i as usize];
            let n = mesh.normals[i as usize];
            
            vertices.push(gpu::Vertex {
                position: p,
                normal: n,
                selected: if mesh.face_ids.get(triangle/3).is_some_and(|id|self.selected_face==Some(*id)||self.selected_solid_faces.contains(id)) { 1.0 } else { 0.0 },
            });
        }
        let mut edges = Vec::new();
        if self.show_edges {
            let streams:Vec<&[Option<[f32;3]>]>=if mesh.solid_wires.is_empty(){
                if self.hidden_faces.is_empty(){vec![&mesh.edges]}else{vec![]}
            }else{
                mesh.solid_wires.iter().filter(|w|w.face_ids.iter().any(|id|!self.hidden_faces.contains(id))).map(|w|w.points.as_slice()).collect()
            };
            for stream in streams {for pair in stream.windows(2) {
                if let [Some(a), Some(b)] = pair {
                    for p in [*a,*b] {
                        edges.push(gpu::Vertex { position: p, normal: [0.0;3], selected: 0.0 });
                    }
                }
            }
        }
        }
        painter.add(eframe::egui_wgpu::Callback::new_paint_callback(rect, gpu::Draw { vertices, edges, camera: gpu::Camera {
            center: [center[0],center[1],center[2],0.0],
            rotation: [self.yaw.sin(),self.yaw.cos(),self.pitch.sin(),self.pitch.cos()],
            projection: [2.0*scale/rect.width(),2.0*scale/rect.height(),0.8/diagonal,perspective],
            pan: [2.0*self.pan.x/rect.width(),-2.0*self.pan.y/rect.height(),0.0,0.0],
        } }));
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
            egui::FontId::monospace(11.0), Color32::from_rgb(174, 186, 200));
        painter.text(rect.left_bottom() + Vec2::new(12.0, -12.0),
            egui::Align2::LEFT_BOTTOM, "Left: orbit | Middle/right: pan | Wheel: zoom",
            egui::FontId::monospace(10.0), Color32::from_rgb(149, 159, 173));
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
