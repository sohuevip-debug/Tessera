//! Native depth-tested wgpu callback. World-space vertices are transformed by a camera uniform.
use eframe::egui_wgpu::{self, wgpu};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex { pub position: [f32;3], pub normal: [f32;3], pub selected: f32 }
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Camera { pub center: [f32;4], pub rotation: [f32;4], pub projection: [f32;4], pub pan: [f32;4] }
pub struct Draw { pub vertices: Vec<Vertex>, pub edges: Vec<Vertex>, pub camera: Camera }
struct Resources { solid: wgpu::RenderPipeline, edge: wgpu::RenderPipeline, vertices: Option<wgpu::Buffer>, edges: Option<wgpu::Buffer>, counts: [u32;2], capacities: [u64;2], camera: wgpu::Buffer, bind: wgpu::BindGroup, edge_bind: wgpu::BindGroup }
pub fn initialize(state: &egui_wgpu::RenderState) {
    let device = &state.device;
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("Tessera CAD shading"), source: wgpu::ShaderSource::Wgsl(include_str!("cad.wgsl").into()) });
    let camera = device.create_buffer(&wgpu::BufferDescriptor { label: Some("CAD camera"), size: 64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let pipeline = |edge: bool| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if edge {"CAD edges"} else {"CAD solid"}),
        layout: None,
        vertex: wgpu::VertexState { module: &shader, entry_point: Some(if edge {"vs_edge"} else {"vs"}), buffers: &[Some(wgpu::VertexBufferLayout { array_stride: 28, step_mode: wgpu::VertexStepMode::Vertex, attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32] })], compilation_options: Default::default() },
        primitive: wgpu::PrimitiveState { topology: if edge {wgpu::PrimitiveTopology::LineList} else {wgpu::PrimitiveTopology::TriangleList}, ..Default::default() },
        depth_stencil: Some(wgpu::DepthStencilState { format: wgpu::TextureFormat::Depth32Float, depth_write_enabled: Some(!edge), depth_compare: Some(wgpu::CompareFunction::LessEqual), stencil: Default::default(), bias: Default::default() }),
        multisample: wgpu::MultisampleState { count: 4, ..Default::default() },
        fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some(if edge {"edge"} else if state.target_format.is_srgb() {"shade_linear"} else {"shade_gamma"}), targets: &[Some(wgpu::ColorTargetState { format: state.target_format, blend: None, write_mask: wgpu::ColorWrites::ALL })], compilation_options: Default::default() }),
        multiview_mask: None, cache: None,
    });
    let solid = pipeline(false);
    let edge = pipeline(true);
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("CAD camera binding"), layout: &solid.get_bind_group_layout(0), entries: &[wgpu::BindGroupEntry { binding: 0, resource: camera.as_entire_binding() }] });
    let edge_bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("CAD edge camera binding"), layout: &edge.get_bind_group_layout(0), entries: &[wgpu::BindGroupEntry { binding: 0, resource: camera.as_entire_binding() }] });
    state.renderer.write().callback_resources.insert(Resources { solid, edge, vertices: None, edges: None, counts: [0;2], capacities: [0;2], camera, bind, edge_bind });
}
impl egui_wgpu::CallbackTrait for Draw {
    fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, _: &egui_wgpu::ScreenDescriptor, _: &mut wgpu::CommandEncoder, resources: &mut egui_wgpu::CallbackResources) -> Vec<wgpu::CommandBuffer> {
        let Some(r) = resources.get_mut::<Resources>() else { return vec![]; };
        queue.write_buffer(&r.camera,0,bytemuck::bytes_of(&self.camera));
        fn upload(device: &wgpu::Device, queue: &wgpu::Queue, slot: &mut Option<wgpu::Buffer>, capacity: &mut u64, vertices: &[Vertex]) -> u32 {
            let bytes: &[u8] = bytemuck::cast_slice(vertices);
            let size = bytes.len() as u64;
            if size == 0 || size > device.limits().max_buffer_size || vertices.len() > u32::MAX as usize { return 0; }
            if slot.is_none() || *capacity < size {
                *capacity = size.checked_next_power_of_two().unwrap_or(size).min(device.limits().max_buffer_size);
                *slot = Some(device.create_buffer(&wgpu::BufferDescriptor { label: Some("CAD persistent vertex buffer"), size: *capacity, usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }));
            }
            if let Some(buffer) = slot { queue.write_buffer(buffer, 0, bytes); }
            vertices.len() as u32
        }
        r.counts[0] = upload(device, queue, &mut r.vertices, &mut r.capacities[0], &self.vertices);
        r.counts[1] = upload(device, queue, &mut r.edges, &mut r.capacities[1], &self.edges);
        vec![]
    }
    fn paint(&self, _: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        let Some(r) = resources.get::<Resources>() else { return; };
        if let Some(v) = &r.vertices { pass.set_pipeline(&r.solid); pass.set_bind_group(0,&r.bind,&[]); pass.set_vertex_buffer(0,v.slice(..)); pass.draw(0..r.counts[0],0..1); }
        if let Some(v) = &r.edges { pass.set_pipeline(&r.edge); pass.set_bind_group(0,&r.edge_bind,&[]); pass.set_vertex_buffer(0,v.slice(..)); pass.draw(0..r.counts[1],0..1); }
    }
}
