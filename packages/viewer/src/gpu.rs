//! Native wgpu renderer driven by Tau's viewer render profile.
//!
//! Frame graph:
//! 1. `prepare` records the ground-shadow / key-atlas bakes when the caster or frame changes
//!    (Tau's `GroundShadowBaker` + `KeyLight` bakes).
//! 2. Scene pass into off-screen linear Rgba16Float colour, RGBA8 octahedral view normals and
//!    Depth32Float forward depth: backdrop, PBR solids, ground composite.
//! 3. Post chain (`post.wgsl`): half-res GTAO -> half-res joint-bilateral denoise -> AO upsample +
//!    Neutral tone mapping + display-stage AO -> FXAA.
//! 4. Overlay pass on the FXAA result with the scene depth: infinite grid and 1 CSS px fat edges
//!    (selected component edges in Tau's yellow).
//! 5. `paint` blits the final linear image into egui's render pass, encoding sRGB as needed.
use crate::ao::AoPass;
use crate::environment::StudioEnvironment;
use crate::grid::GridFrame;
use crate::ground::{self, GroundBasis, GroundRender, GroundTier, KeyShare};
use crate::profile;
use eframe::egui_wgpu::{self, wgpu};
use std::sync::OnceLock;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub selected: f32,
    /// Linear base colour of the face this vertex belongs to.
    pub base_color: [f32; 3],
    pub roughness: f32,
    pub metalness: f32,
}

/// One screen-space expanded edge corner (`post.wgsl` `vs_edge`): p0/p1 are the segment endpoints,
/// `side` picks the perpendicular side, `end` the endpoint and `selected` the emphasis colour.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct EdgeVertex {
    pub p0: [f32; 3],
    pub p1: [f32; 3],
    pub side: f32,
    pub end: f32,
    pub selected: f32,
    pub _pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Camera {
    pub center: [f32; 4],
    pub rotation: [f32; 4],
    /// `[scale_x, scale_y, depth_constant, 1/distance]`; `projection.w` is 0 for orthographic.
    pub projection: [f32; 4],
    pub pan: [f32; 4],
    /// `[depth_scale, near, far, 0]`: forward depth = `depth_constant - depth_scale * q.z / w`.
    pub depth: [f32; 4],
}

fn backdrop_stops(dark: bool) -> ([[f32; 4]; 4], [f32; 4]) {
    // Tau's `profileBackdrop` pads the stop list to four by repeating the last stop.
    let stops: &[profile::BackdropStop] = if dark { &profile::BACKDROP_DARK } else { &profile::BACKDROP_LIGHT };
    let mut colors = [[0.0_f32; 4]; 4];
    let mut positions = [1.0_f32; 4];
    for (i, color) in colors.iter_mut().enumerate() {
        let stop = stops[i.min(stops.len() - 1)];
        let c = profile::srgb_hex_to_display(stop.color);
        *color = [c[0], c[1], c[2], 0.0];
        positions[i] = stop.position;
    }
    (colors, positions)
}

/// Uniform block shared by all scene pipelines; must match `Globals` in `cad.wgsl` / `ground_bake.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Globals {
    pub center: [f32; 4],
    pub rotation: [f32; 4],
    pub projection: [f32; 4],
    pub pan: [f32; 4],
    /// Physical width, physical height, target-is-sRGB (0: scene targets are linear), reserved.
    pub viewport: [f32; 4],
    /// Ambient (theme-scaled), environment intensity (theme-scaled, studio share applied), headlamp
    /// intensity (studio share applied), exposure.
    pub lighting: [f32; 4],
    /// View-space direction toward the headlamp.
    pub headlamp: [f32; 4],
    /// Default linear base colour (rgb) and default roughness (w) for faces without a material.
    pub material: [f32; 4],
    /// Default metalness (x) and linear edge colour (yzw).
    pub material2: [f32; 4],
    /// Backdrop stops in display sRGB, padded to four.
    pub backdrop_colors: [[f32; 4]; 4],
    pub backdrop_positions: [f32; 4],
    /// Dither amplitude (8-bit steps), active, reserved, reserved.
    pub backdrop_params: [f32; 4],
    /// Surround zenith, horizon, nadir, card count.
    pub surround: [f32; 4],
    /// Cosine-convolved irradiance SH coefficients (l = 0..4) in `.x`.
    pub sh: [[f32; 4]; 25],
    pub card_centre: [[f32; 4]; 16],
    pub card_right: [[f32; 4]; 16],
    pub card_up: [[f32; 4]; 16],
    /// Half width, half height, corner, feather.
    pub card_params: [[f32; 4]; 16],
    /// Radiance, cosine reach, reserved, reserved.
    pub card_radiance: [[f32; 4]; 16],
    /// World centre of the floor frame (at floor level).
    pub ground_center: [f32; 4],
    /// Floor basis `across` (xyz) and area quad side (w).
    pub ground_across: [f32; 4],
    /// Floor basis `along` (xyz) and contact quad side (w).
    pub ground_along: [f32; 4],
    /// Floor basis `up` (xyz) and footprint half extent across (w).
    pub ground_up: [f32; 4],
    /// Footprint half extent along (x), floor-light sigma (y), floor level (z), diagonal (w).
    pub ground_params: [f32; 4],
    /// Cone degrees (x), samples (y), has key (z), ground occlusion strength (w).
    pub ground_frame: [f32; 4],
    /// Shadow colour in display sRGB (rgb), area gamma (w).
    pub ground_tint: [f32; 4],
    /// Area opacity (x), contact opacity (y), floor-light opacity (z), elevation fade (w).
    pub ground_opacity: [f32; 4],
    /// Floor-light colour in display sRGB (rgb), active (w).
    pub ground_light: [f32; 4],
    /// World eye position for perspective or world direction toward the eye for ortho; w = perspective.
    pub eye: [f32; 4],
    /// World direction toward the key light (xyz), key intensity (w).
    pub key_dir: [f32; 4],
    /// Key atlas floor (x), below (y), range (z), texel (w).
    pub key_atlas: [f32; 4],
    /// Key atlas rectangle corner (xy) and size (zw) in floor coordinates.
    pub key_rect: [f32; 4],
    /// Key shadow enabled (x), atlas columns (y), rows (z), samples (w).
    pub key_info: [f32; 4],
    /// Key tile texels (x), penumbra taps (y), silhouette spread (z), reserved (w).
    pub key_tile: [f32; 4],
    /// Forward depth scale, near clip, far clip, reserved (matches `depth` in `cad.wgsl`).
    pub depth: [f32; 4],
}

fn colour(hex: u32) -> [f32; 3] {
    profile::srgb_hex_to_display(hex)
}

impl Globals {
    /// Build the per-frame block from the profile (see `profile.rs` for the upstream source of each value).
    /// `ground` is `Some` when a ground frame resolved; it also drives the key-light studio share.
    pub fn new(camera: Camera, width: f32, height: f32, dark: bool, ground: Option<&GroundRender>) -> Self {
        let scheme = profile::scheme(dark);
        let theme_scale = scheme.light_intensity_scale;
        let ambient = profile::AMBIENT_INTENSITY * theme_scale * scheme.ambient_boost;
        let share = ground.map(|g| g.share).unwrap_or(KeyShare {
            intensity: 0.0,
            headlamp: 1.0,
            environment: 1.0,
            share: 0.0,
        });
        // `applyLightingForCamera`: the studio keeps its share; the key carries the rest.
        let environment = profile::ENVIRONMENT_INTENSITY * theme_scale * share.environment;
        let headlamp = profile::HEADLAMP.intensity * theme_scale * share.headlamp;
        let headlamp_dir = profile::headlamp_view_direction();
        let material = profile::DEFAULT_MATERIAL;
        let edge = profile::srgb_hex_to_linear(scheme.edge_color);
        let (backdrop_colors, backdrop_positions) = backdrop_stops(dark);

        let env = StudioEnvironment::softbox();
        let mut card_centre = [[0.0_f32; 4]; 16];
        let mut card_right = [[0.0_f32; 4]; 16];
        let mut card_up = [[0.0_f32; 4]; 16];
        let mut card_params = [[0.0_f32; 4]; 16];
        let mut card_radiance = [[0.0_f32; 4]; 16];
        for (i, card) in env.cards.iter().enumerate().take(16) {
            card_centre[i] = [card.centre[0], card.centre[1], card.centre[2], 0.0];
            card_right[i] = [card.right[0], card.right[1], card.right[2], 0.0];
            card_up[i] = [card.up[0], card.up[1], card.up[2], 0.0];
            card_params[i] = [card.half_width, card.half_height, card.corner, card.feather];
            card_radiance[i] = [card.radiance, card.cosine_reach, 0.0, 0.0];
        }

        let mut globals = Self {
            center: camera.center,
            rotation: camera.rotation,
            projection: camera.projection,
            pan: camera.pan,
            viewport: [width, height, 0.0, 0.0],
            lighting: [ambient, environment, headlamp, profile::EXPOSURE],
            headlamp: [headlamp_dir[0], headlamp_dir[1], headlamp_dir[2], 0.0],
            material: [
                material.base_color[0],
                material.base_color[1],
                material.base_color[2],
                material.roughness,
            ],
            material2: [material.metalness, edge[0], edge[1], edge[2]],
            backdrop_colors,
            backdrop_positions,
            backdrop_params: [profile::BACKDROP_DITHER_AMPLITUDE, 1.0, 0.0, 0.0],
            surround: [env.surround.zenith, env.surround.horizon, env.surround.nadir, env.cards.len() as f32],
            sh: [[0.0; 4]; 25],
            card_centre,
            card_right,
            card_up,
            card_params,
            card_radiance,
            ground_center: [0.0; 4],
            ground_across: [1.0, 0.0, 0.0, 1.0],
            ground_along: [0.0, 1.0, 0.0, 1.0],
            ground_up: [0.0, 0.0, 1.0, 1.0],
            ground_params: [1.0, 1.0, 0.0, 1.0],
            ground_frame: [0.0, 0.0, 0.0, 0.0],
            ground_tint: [0.0, 0.0, 0.0, 1.0],
            ground_opacity: [0.0, 0.0, 0.0, 0.0],
            ground_light: [1.0, 1.0, 1.0, 0.0],
            eye: [0.0, 0.0, 1.0, 0.0],
            key_dir: [0.0, 0.0, 1.0, 0.0],
            key_atlas: [0.0, 0.01, 1.0, 0.01],
            key_rect: [0.0, 0.0, 1.0, 1.0],
            key_info: [0.0, 4.0, 3.0, 12.0],
            key_tile: [1024.0, 4.0, ground::key_spread(), 0.0],
            depth: camera.depth,
        };

        if let Some(render) = ground {
            let frame = &render.frame;
            let basis: GroundBasis = render.basis;
            let (cols, rows, tile, taps) = ground::key_atlas_layout(render.tier);
            let center = ground::ground_point(basis, frame.center[0], frame.center[1], frame.floor);
            let (tint_color, area_gamma, area_opacity, contact_opacity, light_color, light_opacity) = if dark {
                (
                    colour(profile::ground::DARK_COLOR),
                    profile::ground::DARK_AREA_GAMMA,
                    profile::ground::DARK_AREA_OPACITY,
                    profile::ground::DARK_CONTACT_OPACITY,
                    colour(profile::ground::DARK_FLOOR_LIGHT_COLOR),
                    profile::ground::DARK_FLOOR_LIGHT_OPACITY,
                )
            } else {
                (
                    colour(profile::ground::LIGHT_COLOR),
                    profile::ground::LIGHT_AREA_GAMMA,
                    profile::ground::LIGHT_AREA_OPACITY,
                    profile::ground::LIGHT_CONTACT_OPACITY,
                    [1.0, 1.0, 1.0],
                    0.0,
                )
            };
            // Tau's composite multiplies the scheme opacity by the frame's lift fades; the contact seam
            // is only drawn when `contactFade > 0.01` and a contact texture was baked.
            let contact_drawn = frame.contact_fade > 0.01;
            globals.ground_center = [center[0], center[1], center[2], 0.0];
            globals.ground_across = [basis.across[0], basis.across[1], basis.across[2], frame.area_side];
            globals.ground_along = [basis.along[0], basis.along[1], basis.along[2], frame.contact_side];
            globals.ground_up = [basis.up[0], basis.up[1], basis.up[2], frame.half_extents[0]];
            globals.ground_params = [frame.half_extents[1], render.sigma, frame.floor, frame.diagonal];
            globals.ground_frame = [
                frame.cone_degrees,
                frame.samples as f32,
                if frame.has_key { 1.0 } else { 0.0 },
                profile::ground::OCCLUSION_STRENGTH,
            ];
            globals.ground_tint = [tint_color[0], tint_color[1], tint_color[2], area_gamma];
            globals.ground_opacity = [
                area_opacity * frame.area_fade,
                if contact_drawn { contact_opacity * frame.contact_fade } else { 0.0 },
                light_opacity,
                render.fade,
            ];
            globals.ground_light =
                [light_color[0], light_color[1], light_color[2], if light_opacity > 0.0 { 1.0 } else { 0.0 }];
            globals.eye = [render.eye[0], render.eye[1], render.eye[2], if render.perspective { 1.0 } else { 0.0 }];
            let key_dir = ground::key_light_world_direction(basis);
            globals.key_dir = [
                key_dir[0],
                key_dir[1],
                key_dir[2],
                if render.key_enabled { render.share.intensity } else { 0.0 },
            ];
            globals.key_atlas = [
                frame.floor,
                0.01 * frame.diagonal,
                render.key_extent.height + 0.02 * frame.diagonal,
                render.key_fit.texel,
            ];
            globals.key_rect = [
                render.key_fit.corner[0],
                render.key_fit.corner[1],
                render.key_fit.size[0],
                render.key_fit.size[1],
            ];
            globals.key_info = [
                if render.key_enabled { 1.0 } else { 0.0 },
                cols as f32,
                rows as f32,
                profile::key_light::SAMPLES as f32,
            ];
            globals.key_tile = [tile as f32, taps as f32, ground::key_spread(), 0.0];
        }
        globals
    }
}

/// Uniform block for the post-processing passes; must match `PostGlobals` in `post.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct PostGlobals {
    pub center: [f32; 4],
    pub rotation: [f32; 4],
    pub projection: [f32; 4],
    pub pan: [f32; 4],
    /// Physical width, height, 1/width, 1/height.
    pub viewport: [f32; 4],
    /// CSS width, height, dpr, reserved.
    pub viewport_css: [f32; 4],
    /// Exposure, reserved, reserved, reserved.
    pub lighting: [f32; 4],
    /// AO world radius, denoise depth phi, GTAO intensity, GTAO distance falloff.
    pub ao_params: [f32; 4],
    /// AO enabled, display mode (0 combined, 1 ao, 2 no-ao), composite stage (0 scene, 1 display),
    /// resolution scale.
    pub ao_meta: [f32; 4],
    /// Grid small size, large size, small thickness, large thickness.
    pub grid_params: [f32; 4],
    /// Grid line opacity, fade start, fade end, grid proxy distance.
    pub grid_params2: [f32; 4],
    /// Grid centre x/y, plane offset, alpha threshold.
    pub grid_center: [f32; 4],
    /// Grid small phase x/y, large phase x/y.
    pub grid_phase: [f32; 4],
    /// Linear grid tint rgb, active.
    pub grid_tint: [f32; 4],
    /// Linear edge rgb, width CSS px.
    pub edge_base: [f32; 4],
    /// Linear selected-edge rgb, width CSS px.
    pub edge_selected: [f32; 4],
    pub backdrop_colors: [[f32; 4]; 4],
    pub backdrop_positions: [f32; 4],
    /// Forward depth scale, near, far, grid visible (matches `depth` in `post.wgsl`).
    pub depth: [f32; 4],
}

impl PostGlobals {
    /// Build the post-processing block for one frame.
    pub fn new(
        camera: Camera,
        css_width: f32,
        css_height: f32,
        dpr: f32,
        dark: bool,
        ao_pass: &AoPass,
        grid_frame: &GridFrame,
    ) -> Self {
        let dpr = if dpr.is_finite() && dpr > 0.0 { dpr } else { 1.0 };
        let width = (css_width * dpr).round().max(1.0);
        let height = (css_height * dpr).round().max(1.0);
        let scheme = profile::scheme(dark);
        let edge = profile::srgb_hex_to_linear(scheme.edge_color);
        let selected = profile::srgb_hex_to_linear(profile::EDGE_SELECTED_COLOR);
        let tint = profile::srgb_hex_to_linear(grid_frame.tint_hex);
        let (backdrop_colors, backdrop_positions) = backdrop_stops(dark);
        Self {
            center: camera.center,
            rotation: camera.rotation,
            projection: camera.projection,
            pan: camera.pan,
            viewport: [width, height, 1.0 / width, 1.0 / height],
            viewport_css: [css_width, css_height, dpr, 0.0],
            lighting: [profile::EXPOSURE, 0.0, 0.0, 0.0],
            ao_params: [ao_pass.radius_world, ao_pass.depth_phi, ao_pass.intensity, ao_pass.distance_falloff],
            ao_meta: [
                if ao_pass.enabled { 1.0 } else { 0.0 },
                ao_pass.display_mode.code(),
                ao_pass.stage_code(),
                ao_pass.resolution_scale,
            ],
            grid_params: [
                grid_frame.small_size,
                grid_frame.large_size,
                grid_frame.small_thickness,
                grid_frame.large_thickness,
            ],
            grid_params2: [
                grid_frame.line_opacity,
                grid_frame.fade_start,
                grid_frame.fade_end,
                grid_frame.grid_distance,
            ],
            grid_center: [
                grid_frame.center[0],
                grid_frame.center[1],
                grid_frame.plane_offset,
                crate::grid::ALPHA_THRESHOLD,
            ],
            grid_phase: [
                grid_frame.small_phase[0],
                grid_frame.small_phase[1],
                grid_frame.large_phase[0],
                grid_frame.large_phase[1],
            ],
            grid_tint: [tint[0], tint[1], tint[2], 1.0],
            edge_base: [edge[0], edge[1], edge[2], profile::EDGE_LINE_WIDTH_CSS_PIXELS],
            edge_selected: [selected[0], selected[1], selected[2], profile::EDGE_LINE_WIDTH_CSS_PIXELS],
            backdrop_colors,
            backdrop_positions,
            depth: [camera.depth[0], camera.depth[1], camera.depth[2], 1.0],
        }
    }
}

pub struct Draw {
    /// Expanded solid and edge streams for this frame (built off-thread and cached by `mesh::MeshCache`).
    pub mesh: std::sync::Arc<crate::mesh::BuiltMesh>,
    pub globals: Globals,
    pub post_globals: PostGlobals,
    /// Runs the FXAA pass between the AO composite and the overlay; `false` composes straight to
    /// the final image (`antialias: false` in Tau).
    pub fxaa: bool,
    /// Ground frame, composite quad and key-light fit for this frame; `None` disables the ground.
    pub ground: Option<GroundRender>,
}

static TIER: OnceLock<GroundTier> = OnceLock::new();

/// Ground render tier chosen at start-up: `Full` on a discrete GPU, `Coarse` otherwise.
pub fn render_tier() -> GroundTier {
    *TIER.get().unwrap_or(&GroundTier::Coarse)
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BlurDir {
    dir: [f32; 4],
}

struct Targets {
    // Keep the textures alive; the bind groups and views reference them.
    _area_tex: wgpu::Texture,
    area_view: wgpu::TextureView,
    area_depth: wgpu::TextureView,
    area_a: wgpu::TextureView,
    area_b: wgpu::TextureView,
    _contact_tex: wgpu::Texture,
    contact_view: wgpu::TextureView,
    contact_depth: wgpu::TextureView,
    contact_a: wgpu::TextureView,
    contact_b: wgpu::TextureView,
    _key_tex: wgpu::Texture,
    key_view: wgpu::TextureView,
    key_depth: wgpu::TextureView,
}

/// Off-screen scene and post-processing targets, recreated when the viewport size changes.
/// The textures are held only to keep their views alive; passes bind the `*_view` fields.
#[allow(dead_code)]
struct PostTargets {
    width: u32,
    height: u32,
    scene_color: wgpu::Texture,
    scene_color_view: wgpu::TextureView,
    scene_normal: wgpu::Texture,
    scene_normal_view: wgpu::TextureView,
    scene_depth: wgpu::Texture,
    scene_depth_view: wgpu::TextureView,
    ao_raw: wgpu::Texture,
    ao_raw_view: wgpu::TextureView,
    ao_filtered: wgpu::Texture,
    ao_filtered_view: wgpu::TextureView,
    composed: wgpu::Texture,
    composed_view: wgpu::TextureView,
    final_tex: wgpu::Texture,
    final_view: wgpu::TextureView,
    _dummy_color: wgpu::Texture,
    dummy_color_view: wgpu::TextureView,
    _dummy_normal: wgpu::Texture,
    dummy_normal_view: wgpu::TextureView,
    _dummy_depth: wgpu::Texture,
    dummy_depth_view: wgpu::TextureView,
}

struct PostBinds {
    gtao: wgpu::BindGroup,
    denoise: wgpu::BindGroup,
    composite: wgpu::BindGroup,
    fxaa: wgpu::BindGroup,
    overlay: wgpu::BindGroup,
    present: wgpu::BindGroup,
}

struct Resources {
    // Scene pipelines (linear colour + view normal + depth).
    solid: wgpu::RenderPipeline,
    backdrop: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    // Ground-shadow / key-atlas bake pipelines.
    area: wgpu::RenderPipeline,
    contact: wgpu::RenderPipeline,
    key_height: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    // Post-processing and overlay pipelines.
    gtao: wgpu::RenderPipeline,
    ao_denoise: wgpu::RenderPipeline,
    ao_composite: wgpu::RenderPipeline,
    fxaa: wgpu::RenderPipeline,
    grid: wgpu::RenderPipeline,
    edge: wgpu::RenderPipeline,
    present_srgb: wgpu::RenderPipeline,
    present_unorm: wgpu::RenderPipeline,
    vertices: GpuChunks,
    edge_vertices: GpuChunks,
    ground_vertices: Option<wgpu::Buffer>,
    ground_count: u32,
    ground_capacity: u64,
    globals: wgpu::Buffer,
    post_globals: wgpu::Buffer,
    bind: wgpu::BindGroup,
    bake_bind: wgpu::BindGroup,
    blur_binds: [wgpu::BindGroup; 6],
    blur_dirs: wgpu::Buffer,
    post_layout: wgpu::BindGroupLayout,
    present_layout: wgpu::BindGroupLayout,
    linear_sampler: wgpu::Sampler,
    _noise_tex: wgpu::Texture,
    noise_view: wgpu::TextureView,
    targets: Targets,
    post_targets: Option<PostTargets>,
    post_binds: Option<PostBinds>,
    bake_hash: u64,
    baked: bool,
    irradiance_sh: [[f32; 4]; 25],
    target_srgb: bool,
}

const BAKE_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];
const GROUND_ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x3];
const EDGE_ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32x3,
    2 => Float32,
    3 => Float32,
    4 => Float32
];

fn offscreen(device: &wgpu::Device, label: &str, width: u32, height: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn offscreen_depth(device: &wgpu::Device, label: &str, width: u32, height: u32) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

fn texture_with_format(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

impl PostTargets {
    fn new(device: &wgpu::Device, width: u32, height: u32, resolution_scale: f32) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        let ao_width = ((width as f32 * resolution_scale).ceil() as u32).max(1);
        let ao_height = ((height as f32 * resolution_scale).ceil() as u32).max(1);
        let colour = wgpu::TextureFormat::Rgba16Float;
        let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let (scene_color, scene_color_view) =
            texture_with_format(device, "Tessera scene colour", width, height, colour, attachment);
        let (scene_normal, scene_normal_view) = texture_with_format(
            device,
            "Tessera scene normal",
            width,
            height,
            wgpu::TextureFormat::Rgba8Unorm,
            attachment,
        );
        let (scene_depth, scene_depth_view) = texture_with_format(
            device,
            "Tessera scene depth",
            width,
            height,
            wgpu::TextureFormat::Depth32Float,
            attachment,
        );
        let (ao_raw, ao_raw_view) = texture_with_format(device, "Tessera ao raw", ao_width, ao_height, colour, attachment);
        let (ao_filtered, ao_filtered_view) =
            texture_with_format(device, "Tessera ao filtered", ao_width, ao_height, colour, attachment);
        let (composed, composed_view) = texture_with_format(device, "Tessera composed", width, height, colour, attachment);
        let (final_tex, final_view) = texture_with_format(device, "Tessera final", width, height, colour, attachment);
        let dummy_usage = wgpu::TextureUsages::TEXTURE_BINDING;
        let (_dummy_color, dummy_color_view) =
            texture_with_format(device, "Tessera dummy colour", 1, 1, colour, dummy_usage);
        let (_dummy_normal, dummy_normal_view) =
            texture_with_format(device, "Tessera dummy normal", 1, 1, wgpu::TextureFormat::Rgba8Unorm, dummy_usage);
        let (_dummy_depth, dummy_depth_view) =
            texture_with_format(device, "Tessera dummy depth", 1, 1, wgpu::TextureFormat::Depth32Float, dummy_usage);
        Self {
            width,
            height,
            scene_color,
            scene_color_view,
            scene_normal,
            scene_normal_view,
            scene_depth,
            scene_depth_view,
            ao_raw,
            ao_raw_view,
            ao_filtered,
            ao_filtered_view,
            composed,
            composed_view,
            final_tex,
            final_view,
            _dummy_color,
            dummy_color_view,
            _dummy_normal,
            dummy_normal_view,
            _dummy_depth,
            dummy_depth_view,
        }
    }
}

fn begin_bake_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &'a str,
    color: &'a wgpu::TextureView,
    depth: &'a wgpu::TextureView,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

fn begin_blur_pass<'a>(encoder: &'a mut wgpu::CommandEncoder, color: &'a wgpu::TextureView) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Tessera ground blur"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

fn begin_fullscreen_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    label: &'a str,
    color: &'a wgpu::TextureView,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: color,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

pub fn initialize(state: &egui_wgpu::RenderState) {
    let device = &state.device;
    let tier = if state.adapter.get_info().device_type == wgpu::DeviceType::DiscreteGpu {
        GroundTier::Full
    } else {
        GroundTier::Coarse
    };
    let _ = TIER.set(tier);

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Tessera CAD shading"),
        source: wgpu::ShaderSource::Wgsl(include_str!("cad.wgsl").into()),
    });
    let post_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Tessera post processing"),
        source: wgpu::ShaderSource::Wgsl(include_str!("post.wgsl").into()),
    });
    let bake_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Tessera ground bake"),
        source: wgpu::ShaderSource::Wgsl(include_str!("ground_bake.wgsl").into()),
    });
    let blur_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Tessera ground blur"),
        source: wgpu::ShaderSource::Wgsl(include_str!("ground_blur.wgsl").into()),
    });

    // ---- ground bake off-screen targets -------------------------------------------------------
    let area_size = profile::ground::AREA_RESOLUTION;
    let (contact_size, _contact_blur) = match tier {
        GroundTier::Full => (profile::ground::CONTACT_RESOLUTION_FULL, profile::ground::CONTACT_BLUR_FULL),
        GroundTier::Coarse => (profile::ground::CONTACT_RESOLUTION_COARSE, profile::ground::CONTACT_BLUR_COARSE),
    };
    let (cols, rows, key_tile, _) = ground::key_atlas_layout(tier);
    let (area_tex, area_view) = offscreen(device, "Tessera area shadow", area_size, area_size);
    let area_depth = offscreen_depth(device, "Tessera area depth", area_size, area_size);
    let (_, area_a) = offscreen(device, "Tessera area blur a", area_size, area_size);
    let (_, area_b) = offscreen(device, "Tessera area blur b", area_size, area_size);
    let (contact_tex, contact_view) = offscreen(device, "Tessera contact seam", contact_size, contact_size);
    let contact_depth = offscreen_depth(device, "Tessera contact depth", contact_size, contact_size);
    let (_, contact_a) = offscreen(device, "Tessera contact blur a", contact_size, contact_size);
    let (_, contact_b) = offscreen(device, "Tessera contact blur b", contact_size, contact_size);
    let (key_tex, key_view) = offscreen(device, "Tessera key atlas", key_tile * cols, key_tile * rows);
    let key_depth = offscreen_depth(device, "Tessera key depth", key_tile * cols, key_tile * rows);

    // GTAO rotation noise: Tau's 5x5 magic square (`generateMagicSquareNoise`), RGBA8 UNORM.
    let noise_texels = crate::ao::noise_texels();
    let (noise_tex, noise_view) = texture_with_format(
        device,
        "Tessera GTAO noise",
        5,
        5,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
    );
    state.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &noise_tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &noise_texels,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(5 * 4), rows_per_image: Some(5) },
        wgpu::Extent3d { width: 5, height: 5, depth_or_array_layers: 1 },
    );

    let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("Tessera linear clamp"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        ..Default::default()
    });
    let nearest_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("Tessera nearest clamp"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        address_mode_w: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        mipmap_filter: wgpu::MipmapFilterMode::Nearest,
        ..Default::default()
    });

    // ---- uniforms and layouts -----------------------------------------------------------------
    let globals = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Tessera viewer globals"),
        size: std::mem::size_of::<Globals>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let post_globals = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Tessera post globals"),
        size: std::mem::size_of::<PostGlobals>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let blur_dirs = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Tessera ground blur directions"),
        size: 8 * 256,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let uniform_entry = |binding: u32, dynamic: bool| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        },
        count: None,
    };
    let texture_entry = |binding: u32, visibility: wgpu::ShaderStages| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let depth_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let sampler_entry = |binding: u32, visibility: wgpu::ShaderStages| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    };
    let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Tessera viewer globals layout"),
        entries: &[
            uniform_entry(0, false),
            texture_entry(1, wgpu::ShaderStages::FRAGMENT),
            texture_entry(2, wgpu::ShaderStages::FRAGMENT),
            texture_entry(3, wgpu::ShaderStages::FRAGMENT),
            sampler_entry(4, wgpu::ShaderStages::FRAGMENT),
            sampler_entry(5, wgpu::ShaderStages::FRAGMENT),
        ],
    });
    let post_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Tessera post layout"),
        entries: &[
            uniform_entry(0, false),
            texture_entry(1, wgpu::ShaderStages::FRAGMENT),
            depth_entry(2),
            texture_entry(3, wgpu::ShaderStages::FRAGMENT),
            texture_entry(4, wgpu::ShaderStages::FRAGMENT),
            texture_entry(5, wgpu::ShaderStages::FRAGMENT),
            texture_entry(6, wgpu::ShaderStages::FRAGMENT),
            texture_entry(7, wgpu::ShaderStages::FRAGMENT),
            sampler_entry(8, wgpu::ShaderStages::FRAGMENT),
        ],
    });
    let present_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Tessera present layout"),
        entries: &[
            texture_entry(10, wgpu::ShaderStages::FRAGMENT),
            sampler_entry(11, wgpu::ShaderStages::FRAGMENT),
        ],
    });
    let bake_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Tessera ground bake layout"),
        entries: &[uniform_entry(0, false)],
    });
    let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("Tessera ground blur layout"),
        entries: &[
            texture_entry(0, wgpu::ShaderStages::FRAGMENT),
            sampler_entry(1, wgpu::ShaderStages::FRAGMENT),
            uniform_entry(2, true),
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Tessera viewer pipeline layout"),
        bind_group_layouts: &[Some(&bind_group_layout)],
        immediate_size: 0,
    });
    let post_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Tessera post pipeline layout"),
        bind_group_layouts: &[Some(&post_layout)],
        immediate_size: 0,
    });
    let present_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Tessera present pipeline layout"),
        bind_group_layouts: &[Some(&present_layout)],
        immediate_size: 0,
    });
    let bake_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Tessera ground bake pipeline layout"),
        bind_group_layouts: &[Some(&bake_layout)],
        immediate_size: 0,
    });
    let blur_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Tessera ground blur pipeline layout"),
        bind_group_layouts: &[Some(&blur_layout)],
        immediate_size: 0,
    });

    // ---- scene pipelines: linear Rgba16Float + RGBA8 normal + Depth32Float, single-sampled -----
    let colour_target = wgpu::ColorTargetState {
        format: wgpu::TextureFormat::Rgba16Float,
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
    };
    let normal_target_off = wgpu::ColorTargetState {
        format: wgpu::TextureFormat::Rgba8Unorm,
        blend: None,
        write_mask: wgpu::ColorWrites::empty(),
    };
    let normal_target_on = wgpu::ColorTargetState {
        format: wgpu::TextureFormat::Rgba8Unorm,
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
    };
    let scene_pipeline = |label: &'static str,
                          vs: &'static str,
                          fs: &'static str,
                          topology: wgpu::PrimitiveTopology,
                          vertex_buffers: &[Option<wgpu::VertexBufferLayout>],
                          depth_write: bool,
                          depth_compare: wgpu::CompareFunction,
                          blend: Option<wgpu::BlendState>,
                          normal_write: bool| {
        let colour = wgpu::ColorTargetState { blend, ..colour_target };
        let normal = if normal_write { normal_target_on.clone() } else { normal_target_off.clone() };
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some(vs),
                buffers: vertex_buffers,
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState { topology, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(depth_compare),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(fs),
                targets: &[Some(colour), Some(normal)],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let vertex_layout = wgpu::VertexBufferLayout {
        array_stride: 48,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x3,
            1 => Float32x3,
            2 => Float32,
            3 => Float32x3,
            4 => Float32,
            5 => Float32
        ],
    };
    let backdrop = scene_pipeline(
        "Tessera viewer backdrop",
        "vs_backdrop",
        "backdrop",
        wgpu::PrimitiveTopology::TriangleList,
        &[],
        false,
        wgpu::CompareFunction::Always,
        None,
        false,
    );
    let solid = scene_pipeline(
        "Tessera viewer solid",
        "vs",
        "shade",
        wgpu::PrimitiveTopology::TriangleList,
        &[Some(vertex_layout.clone())],
        true,
        wgpu::CompareFunction::LessEqual,
        None,
        true,
    );
    let composite = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Tessera ground composite"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_ground"),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &GROUND_ATTRS,
            })],
            compilation_options: Default::default(),
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("ground_composite"),
            targets: &[
                Some(wgpu::ColorTargetState {
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    ..colour_target
                }),
                Some(normal_target_off.clone()),
            ],
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache: None,
    });

    // ---- post-processing pipelines (single Rgba16Float target, no depth) ----------------------
    let post_pipeline = |label: &'static str, fs: &'static str, blend: Option<wgpu::BlendState>| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&post_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &post_shader,
                entry_point: Some("vs_fullscreen"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &post_shader,
                entry_point: Some(fs),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let gtao = post_pipeline("Tessera GTAO", "fs_gtao", None);
    let ao_denoise = post_pipeline("Tessera AO denoise", "fs_ao_denoise", None);
    let ao_composite = post_pipeline("Tessera AO composite", "fs_composite", None);
    let fxaa = post_pipeline("Tessera FXAA", "fs_fxaa", None);

    // Overlay pipelines draw into the linear final image with the scene depth attachment.
    let overlay_pipeline = |label: &'static str,
                            vs: &'static str,
                            fs: &'static str,
                            buffers: &[Option<wgpu::VertexBufferLayout>],
                            bias: wgpu::DepthBiasState| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&post_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &post_shader,
                entry_point: Some(vs),
                buffers,
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias,
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &post_shader,
                entry_point: Some(fs),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let grid = overlay_pipeline(
        "Tessera infinite grid",
        "vs_grid",
        "fs_grid",
        &[],
        wgpu::DepthBiasState { constant: 2, slope_scale: 1.0, clamp: 0.0 },
    );
    let edge_layout = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<EdgeVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &EDGE_ATTRS,
    };
    let edge = overlay_pipeline(
        "Tessera fat edges",
        "vs_edge",
        "fs_edge",
        &[Some(edge_layout)],
        wgpu::DepthBiasState::default(),
    );

    // Present pipelines write egui's target format; the sRGB variant lets hardware encode.
    let present_pipeline = |label: &'static str, fs: &'static str| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&present_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &post_shader,
                entry_point: Some("vs_fullscreen"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            // The desktop host runs eframe's egui pass single-sample and without depth
            // (`NativeOptions` leaves `multisampling`/`depth_buffer` at their defaults), so the blit
            // pipeline declares no depth attachment and sample count 1.
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &post_shader,
                entry_point: Some(fs),
                targets: &[Some(wgpu::ColorTargetState {
                    format: state.target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let present_srgb = present_pipeline("Tessera present sRGB", "fs_present_srgb");
    let present_unorm = present_pipeline("Tessera present UNORM", "fs_present_unorm");

    // ---- ground bake pipelines ----------------------------------------------------------------
    let bake_pipeline = |label: &'static str,
                         vs: &'static str,
                         fs: &'static str,
                         cull: Option<wgpu::Face>,
                         depth_write: bool,
                         compare: wgpu::CompareFunction,
                         blend: Option<wgpu::BlendState>| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&bake_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &bake_shader,
                entry_point: Some(vs),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 48,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &BAKE_ATTRS,
                })],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: cull,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(depth_write),
                depth_compare: Some(compare),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &bake_shader,
                entry_point: Some(fs),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let additive = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
    };
    let area = bake_pipeline(
        "Tessera ground area projection",
        "vs_area",
        "fs_area",
        None,
        true,
        wgpu::CompareFunction::Less,
        Some(additive),
    );
    let contact = bake_pipeline(
        "Tessera ground contact seam",
        "vs_contact",
        "fs_contact",
        None,
        true,
        wgpu::CompareFunction::Less,
        None,
    );
    let key_height = bake_pipeline(
        "Tessera key light height",
        "vs_key",
        "fs_key",
        None,
        true,
        wgpu::CompareFunction::Less,
        None,
    );
    let blur = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Tessera ground blur"),
        layout: Some(&blur_pipeline_layout),
        vertex: wgpu::VertexState {
            module: &blur_shader,
            entry_point: Some("vs_blur"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &blur_shader,
            entry_point: Some("fs_blur"),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache: None,
    });

    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Tessera viewer globals binding"),
        layout: &bind_group_layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&area_b) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&contact_b) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&key_view) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&linear_sampler) },
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&nearest_sampler) },
        ],
    });
    let bake_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Tessera ground bake binding"),
        layout: &bake_layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() }],
    });
    let blur_bind = |label: &str, view: &wgpu::TextureView| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &blur_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&linear_sampler) },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &blur_dirs,
                        offset: 0,
                        size: wgpu::BufferSize::new(16),
                    }),
                },
            ],
        })
    };
    let blur_binds = [
        blur_bind("Tessera blur area source", &area_view),
        blur_bind("Tessera blur area a", &area_a),
        blur_bind("Tessera blur area b", &area_b),
        blur_bind("Tessera blur contact source", &contact_view),
        blur_bind("Tessera blur contact a", &contact_a),
        blur_bind("Tessera blur contact b", &contact_b),
    ];

    // The softbox irradiance (l <= 4) is constant in view space, so it is projected once at start-up.
    let sh = StudioEnvironment::softbox().irradiance_sh();
    let mut irradiance_sh = [[0.0_f32; 4]; 25];
    for (slot, coefficient) in irradiance_sh.iter_mut().zip(sh) {
        slot[0] = coefficient;
    }

    state.renderer.write().callback_resources.insert(Resources {
        solid,
        backdrop,
        composite,
        area,
        contact,
        key_height,
        blur,
        gtao,
        ao_denoise,
        ao_composite,
        fxaa,
        grid,
        edge,
        present_srgb,
        present_unorm,
        vertices: GpuChunks::default(),
        edge_vertices: GpuChunks::default(),
        ground_vertices: None,
        ground_count: 0,
        ground_capacity: 0,
        globals,
        post_globals,
        bind,
        bake_bind,
        blur_binds,
        blur_dirs,
        post_layout,
        present_layout,
        linear_sampler,
        _noise_tex: noise_tex,
        noise_view,
        targets: Targets {
            _area_tex: area_tex,
            area_view,
            area_depth,
            area_a,
            area_b,
            _contact_tex: contact_tex,
            contact_view,
            contact_depth,
            contact_a,
            contact_b,
            _key_tex: key_tex,
            key_view,
            key_depth,
        },
        post_targets: None,
        post_binds: None,
        bake_hash: 0,
        baked: false,
        irradiance_sh,
        target_srgb: state.target_format.is_srgb(),
    });
}

fn upload_raw(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    slot: &mut Option<wgpu::Buffer>,
    capacity: &mut u64,
    bytes: &[u8],
) {
    let size = bytes.len() as u64;
    if size == 0 || size > device.limits().max_buffer_size {
        return;
    }
    if slot.is_none() || *capacity < size {
        *capacity = size.checked_next_power_of_two().unwrap_or(size).min(device.limits().max_buffer_size);
        *slot = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Tessera viewer persistent vertex buffer"),
            size: *capacity,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }
    if let Some(buffer) = slot {
        queue.write_buffer(buffer, 0, bytes);
    }
}

/// Fixed-size GPU chunk streams for the solid and edge vertex data (`buffer chunking`).
const SOLID_CHUNK_VERTICES: usize = 65_536;
const EDGE_CHUNK_CORNERS: usize = 16_384;

/// Persistent vertex stream split into fixed-size chunks: each chunk is its own growable buffer
/// drawn with one draw call, so large tessellations stay inside per-buffer limits and only the
/// chunks whose capacity grows are reallocated.
#[derive(Default)]
struct GpuChunks {
    buffers: Vec<wgpu::Buffer>,
    counts: Vec<u32>,
    capacities: Vec<u64>,
}

impl GpuChunks {
    fn upload<T: bytemuck::Pod>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &[T],
        chunk_len: usize,
        label: &str,
    ) -> u32 {
        let chunk_len = chunk_len.max(1);
        let needed = data.len().div_ceil(chunk_len);
        self.buffers.truncate(needed);
        self.counts.truncate(needed);
        self.capacities.truncate(needed);
        let max_buffer = device.limits().max_buffer_size;
        let mut total = 0u32;
        let mut written = 0usize;
        for (index, slice) in data.chunks(chunk_len).enumerate() {
            if slice.len() > u32::MAX as usize {
                break;
            }
            let bytes: &[u8] = bytemuck::cast_slice(slice);
            let size = bytes.len() as u64;
            if size == 0 || size > max_buffer {
                break;
            }
            if index >= self.buffers.len() || self.capacities[index] < size {
                let capacity = size.checked_next_power_of_two().unwrap_or(size).min(max_buffer).max(1);
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: capacity,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                if index < self.buffers.len() {
                    self.buffers[index] = buffer;
                    self.capacities[index] = capacity;
                } else {
                    self.buffers.push(buffer);
                    self.capacities.push(capacity);
                    self.counts.push(0);
                }
            }
            queue.write_buffer(&self.buffers[index], 0, bytes);
            self.counts[index] = slice.len() as u32;
            total += slice.len() as u32;
            written = index + 1;
        }
        let first_stale = written.min(self.counts.len());
        for count in &mut self.counts[first_stale..] {
            *count = 0;
        }
        total
    }

    fn total(&self) -> u32 {
        self.counts.iter().sum()
    }
}

fn bake_key(vertices: &[Vertex], ground: &GroundRender) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for vertex in vertices {
        for axis in vertex.position {
            axis.to_bits().hash(&mut hasher);
        }
    }
    let frame = &ground.frame;
    for value in [
        frame.floor,
        frame.area_side,
        frame.contact_side,
        frame.blur_step,
        frame.contact_blur,
        frame.cone_degrees,
        frame.diagonal,
        ground.key_extent.height,
        ground.key_fit.corner[0],
        ground.key_fit.corner[1],
        ground.key_fit.size[0],
        ground.key_fit.size[1],
    ] {
        value.to_bits().hash(&mut hasher);
    }
    frame.samples.hash(&mut hasher);
    ground.key_enabled.hash(&mut hasher);
    hasher.finish()
}

impl Resources {
    /// Recreate the off-screen scene/post targets and their bind groups when the size changes.
    fn ensure_post_targets(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if let Some(existing) = &self.post_targets {
            if existing.width == width && existing.height == height {
                return;
            }
        }
        let scale = profile::ambient_occlusion::RESOLUTION_SCALE;
        let targets = PostTargets::new(device, width, height, scale);
        let post_bind = |label: &str,
                         scene_color: &wgpu::TextureView,
                         scene_depth: &wgpu::TextureView,
                         scene_normal: &wgpu::TextureView,
                         ao_raw: &wgpu::TextureView,
                         ao_filtered: &wgpu::TextureView,
                         composed: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label),
                layout: &self.post_layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.post_globals.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(scene_color) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(scene_depth) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(scene_normal) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(ao_raw) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(ao_filtered) },
                    wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(composed) },
                    wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&self.noise_view) },
                    wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::Sampler(&self.linear_sampler) },
                ],
            })
        };
        let dummy_color = &targets.dummy_color_view;
        let dummy_normal = &targets.dummy_normal_view;
        let dummy_depth = &targets.dummy_depth_view;
        let gtao = post_bind(
            "Tessera GTAO binding",
            dummy_color,
            &targets.scene_depth_view,
            &targets.scene_normal_view,
            dummy_color,
            dummy_color,
            dummy_color,
        );
        let denoise = post_bind(
            "Tessera AO denoise binding",
            dummy_color,
            &targets.scene_depth_view,
            &targets.scene_normal_view,
            &targets.ao_raw_view,
            dummy_color,
            dummy_color,
        );
        let composite = post_bind(
            "Tessera AO composite binding",
            &targets.scene_color_view,
            &targets.scene_depth_view,
            &targets.scene_normal_view,
            dummy_color,
            &targets.ao_filtered_view,
            dummy_color,
        );
        let fxaa = post_bind(
            "Tessera FXAA binding",
            dummy_color,
            dummy_depth,
            dummy_normal,
            dummy_color,
            dummy_color,
            &targets.composed_view,
        );
        let overlay = post_bind(
            "Tessera overlay binding",
            dummy_color,
            dummy_depth,
            dummy_normal,
            dummy_color,
            dummy_color,
            dummy_color,
        );
        let present = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Tessera present binding"),
            layout: &self.present_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 10, resource: wgpu::BindingResource::TextureView(&targets.final_view) },
                wgpu::BindGroupEntry { binding: 11, resource: wgpu::BindingResource::Sampler(&self.linear_sampler) },
            ],
        });
        self.post_targets = Some(targets);
        self.post_binds = Some(PostBinds { gtao, denoise, composite, fxaa, overlay, present });
    }

    /// Record the area/contact/key bakes into the frame encoder when the caster or frame changed.
    fn ensure_bake(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        queue: &wgpu::Queue,
        ground: &GroundRender,
        vertices: &[Vertex],
    ) {
        if self.vertices.total() == 0 {
            self.baked = false;
            self.bake_hash = 0;
            return;
        }
        let key = bake_key(vertices, ground);
        if self.baked && self.bake_hash == key {
            return;
        }
        let frame = &ground.frame;
        // Blur directions, one 256-byte aligned slot each.
        let half = frame.contact_blur * 0.5;
        let directions: [[f32; 4]; 8] = [
            [frame.blur_step, 0.0, 0.0, 0.0],
            [0.0, frame.blur_step, 0.0, 0.0],
            [frame.blur_step * 0.5, 0.0, 0.0, 0.0],
            [0.0, frame.blur_step * 0.5, 0.0, 0.0],
            [half, 0.0, 0.0, 0.0],
            [0.0, half, 0.0, 0.0],
            [half * 0.4, 0.0, 0.0, 0.0],
            [0.0, half * 0.4, 0.0, 0.0],
        ];
        let mut bytes = vec![0u8; 8 * 256];
        for (index, dir) in directions.iter().enumerate() {
            bytes[index * 256..index * 256 + 16].copy_from_slice(bytemuck::bytes_of(&BlurDir { dir: *dir }));
        }
        queue.write_buffer(&self.blur_dirs, 0, &bytes);
        if self.vertices.buffers.is_empty() {
            return;
        }

        // 1. Area shadow projection (instanced per light sample, additive 1/samples).
        {
            let mut pass = begin_bake_pass(
                encoder,
                "Tessera ground area bake",
                &self.targets.area_view,
                &self.targets.area_depth,
            );
            pass.set_pipeline(&self.area);
            pass.set_bind_group(0, &self.bake_bind, &[]);
            for (buffer, &count) in self.vertices.buffers.iter().zip(&self.vertices.counts) {
                if count > 0 {
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..count, 0..frame.samples);
                }
            }
        }
        // 2. Area blur: two separable 9-tap Gaussian steps (source -> a -> b, then b -> a -> b).
        let area_chain: [(usize, &wgpu::TextureView, u32); 4] = [
            (0, &self.targets.area_a, 0),
            (1, &self.targets.area_b, 1),
            (2, &self.targets.area_a, 2),
            (1, &self.targets.area_b, 3),
        ];
        for (source, destination, slot) in area_chain {
            let mut pass = begin_blur_pass(encoder, destination);
            pass.set_pipeline(&self.blur);
            pass.set_bind_group(0, &self.blur_binds[source], &[slot * 256]);
            pass.draw(0..3, 0..1);
        }

        // 3. Contact seam from just under the floor (only when the frame draws it).
        if frame.contact_fade > 0.01 {
            {
                let mut pass = begin_bake_pass(
                    encoder,
                    "Tessera ground contact bake",
                    &self.targets.contact_view,
                    &self.targets.contact_depth,
                );
                pass.set_pipeline(&self.contact);
                pass.set_bind_group(0, &self.bake_bind, &[]);
                for (buffer, &count) in self.vertices.buffers.iter().zip(&self.vertices.counts) {
                    if count > 0 {
                        pass.set_vertex_buffer(0, buffer.slice(..));
                        pass.draw(0..count, 0..1);
                    }
                }
            }
            let contact_chain: [(usize, &wgpu::TextureView, u32); 4] = [
                (3, &self.targets.contact_a, 4),
                (4, &self.targets.contact_b, 5),
                (5, &self.targets.contact_a, 6),
                (4, &self.targets.contact_b, 7),
            ];
            for (source, destination, slot) in contact_chain {
                let mut pass = begin_blur_pass(encoder, destination);
                pass.set_pipeline(&self.blur);
                pass.set_bind_group(0, &self.blur_binds[source], &[slot * 256]);
                pass.draw(0..3, 0..1);
            }
        }

        // 4. Key light height atlas: one tile per sample, highest surface wins the depth test.
        if ground.key_enabled {
            let (cols, _rows, tile, _) = ground::key_atlas_layout(ground.tier);
            let samples = profile::key_light::SAMPLES;
            let mut pass =
                begin_bake_pass(encoder, "Tessera key atlas bake", &self.targets.key_view, &self.targets.key_depth);
            pass.set_pipeline(&self.key_height);
            pass.set_bind_group(0, &self.bake_bind, &[]);
            for (buffer, &count) in self.vertices.buffers.iter().zip(&self.vertices.counts) {
                if count == 0 {
                    continue;
                }
                pass.set_vertex_buffer(0, buffer.slice(..));
                for index in 0..samples {
                    let col = index % cols;
                    let row = index / cols;
                    pass.set_scissor_rect(col * tile, row * tile, tile, tile);
                    pass.draw(0..count, index..index + 1);
                }
            }
        }

        self.bake_hash = key;
        self.baked = true;
    }

    /// Record the scene pass, post chain and overlay pass for one frame.
    fn record_frame(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        ground: Option<&GroundRender>,
        fxaa: bool,
    ) {
        let (Some(targets), Some(binds)) = (self.post_targets.as_ref(), self.post_binds.as_ref()) else {
            return;
        };
        // 1. Scene pass: backdrop, solids (colour + normal), ground composite.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Tessera scene pass"),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view: &targets.scene_color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                    Some(wgpu::RenderPassColorAttachment {
                        view: &targets.scene_normal_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.scene_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_pipeline(&self.backdrop);
            pass.draw(0..3, 0..1);
            if !self.vertices.buffers.is_empty() {
                pass.set_pipeline(&self.solid);
                for (buffer, &count) in self.vertices.buffers.iter().zip(&self.vertices.counts) {
                    if count > 0 {
                        pass.set_vertex_buffer(0, buffer.slice(..));
                        pass.draw(0..count, 0..1);
                    }
                }
            }
            if let (Some(ground_vertices), Some(ground)) = (&self.ground_vertices, ground) {
                if self.baked && self.ground_count == 6 && ground.fade > 0.001 {
                    pass.set_pipeline(&self.composite);
                    pass.set_vertex_buffer(0, ground_vertices.slice(..));
                    pass.draw(0..6, 0..1);
                }
            }
        }
        // 2. GTAO -> denoise -> composite -> FXAA, each a full-screen triangle.
        let fullscreen = |encoder: &mut wgpu::CommandEncoder,
                          label: &'static str,
                          view: &wgpu::TextureView,
                          pipeline: &wgpu::RenderPipeline,
                          bind: &wgpu::BindGroup| {
            let mut pass = begin_fullscreen_pass(encoder, label, view);
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        };
        fullscreen(encoder, "Tessera GTAO pass", &targets.ao_raw_view, &self.gtao, &binds.gtao);
        fullscreen(encoder, "Tessera AO denoise pass", &targets.ao_filtered_view, &self.ao_denoise, &binds.denoise);
        if fxaa {
            fullscreen(
                encoder,
                "Tessera AO composite pass",
                &targets.composed_view,
                &self.ao_composite,
                &binds.composite,
            );
            fullscreen(encoder, "Tessera FXAA pass", &targets.final_view, &self.fxaa, &binds.fxaa);
        } else {
            // `antialias: false`: the composed display image goes straight to the final target.
            fullscreen(encoder, "Tessera AO composite pass", &targets.final_view, &self.ao_composite, &binds.composite);
        }
        // 3. Overlay pass: grid and fat edges on the FXAA result with the scene depth.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Tessera overlay pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &targets.final_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &targets.scene_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &binds.overlay, &[]);
            pass.set_pipeline(&self.grid);
            pass.draw(0..6, 0..1);
            if self.edge_vertices.total() > 0 {
                pass.set_pipeline(&self.edge);
                for (buffer, &count) in self.edge_vertices.buffers.iter().zip(&self.edge_vertices.counts) {
                    if count > 0 {
                        pass.set_vertex_buffer(0, buffer.slice(..));
                        pass.draw(0..count, 0..1);
                    }
                }
            }
        }
    }
}

impl egui_wgpu::CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(r) = resources.get_mut::<Resources>() else { return vec![]; };
        let mut globals = self.globals;
        globals.sh = r.irradiance_sh;
        // The scene pass is always linear; fragment positions are physical pixels, so the ground
        // composite's backdrop lookup uses the physical viewport.
        globals.viewport = [self.post_globals.viewport[0], self.post_globals.viewport[1], 0.0, 0.0];
        queue.write_buffer(&r.globals, 0, bytemuck::bytes_of(&globals));
        queue.write_buffer(&r.post_globals, 0, bytemuck::bytes_of(&self.post_globals));
        r.vertices.upload(device, queue, &self.mesh.vertices, SOLID_CHUNK_VERTICES, "Tessera solid vertex chunk");
        r.edge_vertices.upload(device, queue, &self.mesh.edges, EDGE_CHUNK_CORNERS, "Tessera edge vertex chunk");
        if let Some(ground) = &self.ground {
            let positions: Vec<[f32; 3]> = ground.vertices.to_vec();
            upload_raw(device, queue, &mut r.ground_vertices, &mut r.ground_capacity, bytemuck::cast_slice(&positions));
            r.ground_count = positions.len() as u32;
            r.ensure_bake(encoder, queue, ground, &self.mesh.vertices);
        } else {
            r.ground_count = 0;
            r.baked = false;
            r.bake_hash = 0;
        }
        let width = self.post_globals.viewport[0].round().max(1.0) as u32;
        let height = self.post_globals.viewport[1].round().max(1.0) as u32;
        r.ensure_post_targets(device, width, height);
        r.record_frame(encoder, self.ground.as_ref(), self.fxaa);
        vec![]
    }

    fn paint(&self, _: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &egui_wgpu::CallbackResources) {
        let Some(r) = resources.get::<Resources>() else { return; };
        let Some(binds) = &r.post_binds else { return; };
        pass.set_pipeline(if r.target_srgb { &r.present_srgb } else { &r.present_unorm });
        pass.set_bind_group(0, &binds.present, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ao::{AoDisplayMode, AoRadiusFrame, PostSettings, Viewport};
    use crate::grid;
    use crate::ground::{self, GroundBounds, GroundUpAxis};

    fn validate(source: &str, what: &str) {
        let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{what} parses: {e:?}"));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{what} validates: {e:?}"));
    }

    #[test]
    fn shader_parses_and_validates() {
        validate(include_str!("cad.wgsl"), "cad.wgsl");
        validate(include_str!("post.wgsl"), "post.wgsl");
        validate(include_str!("ground_bake.wgsl"), "ground_bake.wgsl");
        validate(include_str!("ground_blur.wgsl"), "ground_blur.wgsl");
    }

    #[test]
    fn globals_layout_matches_wgsl_offsets() {
        // Every field is a vec4 or an array of vec4, so the block is a whole number of 16-byte rows.
        assert_eq!(std::mem::size_of::<Globals>() % 16, 0);
        assert_eq!(
            std::mem::size_of::<Globals>(),
            9 * 16 + 4 * 16 + 16 + 16 + 16 + 25 * 16 + 5 * 16 * 16 + 15 * 16 + 16
        );
        assert_eq!(std::mem::offset_of!(Globals, ground_center), 1936);
        assert_eq!(std::mem::offset_of!(Globals, key_tile), 1936 + 14 * 16);
        assert_eq!(
            std::mem::offset_of!(Globals, depth),
            9 * 16 + 4 * 16 + 16 + 16 + 16 + 25 * 16 + 5 * 16 * 16 + 15 * 16
        );
    }

    #[test]
    fn post_globals_layout_matches_wgsl_offsets() {
        // 16 named vec4 fields, then 4 backdrop colours, then 4 positions, then depth -> 22 rows.
        assert_eq!(std::mem::size_of::<PostGlobals>(), 22 * 16);
        assert_eq!(std::mem::offset_of!(PostGlobals, viewport), 4 * 16);
        assert_eq!(std::mem::offset_of!(PostGlobals, ao_params), 7 * 16);
        assert_eq!(std::mem::offset_of!(PostGlobals, grid_params), 9 * 16);
        assert_eq!(std::mem::offset_of!(PostGlobals, grid_center), 11 * 16);
        assert_eq!(std::mem::offset_of!(PostGlobals, edge_base), 14 * 16);
        assert_eq!(std::mem::offset_of!(PostGlobals, backdrop_colors), 16 * 16);
        assert_eq!(std::mem::offset_of!(PostGlobals, backdrop_positions), 20 * 16);
        assert_eq!(std::mem::offset_of!(PostGlobals, depth), 21 * 16);
    }

    #[test]
    fn globals_carry_profile_values() {
        let camera = Camera { center: [0.0; 4], rotation: [0.0, 1.0, 0.0, 1.0], projection: [1.0; 4], pan: [0.0; 4], depth: [0.0; 4] };
        let dark = Globals::new(camera, 800.0, 600.0, true, None);
        let light = Globals::new(camera, 800.0, 600.0, false, None);
        // ambient = 0.1 * 1 * 1.15 in dark, 0.1 in light
        assert!((dark.lighting[0] - 0.115).abs() < 1e-6);
        assert!((light.lighting[0] - 0.1).abs() < 1e-6);
        assert_eq!(dark.lighting[1], 1.0);
        assert_eq!(dark.lighting[2], 1.5);
        assert_eq!(dark.lighting[3], 1.0);
        let expected = 1.0 / 3.0_f32.sqrt();
        assert!((light.headlamp[0] - expected).abs() < 1e-6);
        assert_eq!(light.surround[3], 7.0);
        // Dark backdrop has four stops; light has two padded with the bottom colour.
        assert_eq!(light.backdrop_positions, [0.0, 1.0, 1.0, 1.0]);
        assert_eq!(dark.backdrop_positions, [0.0, 0.3, 0.78, 1.0]);
        assert_eq!(light.backdrop_colors[2], light.backdrop_colors[1]);
        // Edge colour is linearised from the scheme's sRGB hex (0x86 -> ~0.238).
        assert!((dark.material2[1] - 0.2377).abs() < 1e-3);
        assert_eq!(light.material2[1], 0.0);
        // Default material is Tau's face-table default: linear grey 0.7, roughness 0.5, metalness 0.0.
        assert_eq!(light.material, [0.7, 0.7, 0.7, 0.5]);
        assert_eq!(light.material2[0], 0.0);
        // No ground: no key light, no occlusion, no floor.
        assert_eq!(light.key_info[0], 0.0);
        assert_eq!(light.ground_frame[3], 0.0);
        assert_eq!(light.ground_opacity, [0.0, 0.0, 0.0, 0.0]);
    }

    fn sample_ground(dark: bool, eye_direction: [f32; 3], perspective: bool) -> (Globals, GroundRender) {
        let basis = ground::ground_basis(GroundUpAxis::Y);
        let bounds = GroundBounds { min: [-10.0, 0.0, -10.0], max: [10.0, 20.0, 10.0] };
        let eye = [0.0, 60.0, 0.0];
        let render = ground::resolve_ground_render(
            bounds,
            basis,
            0.0,
            GroundTier::Coarse,
            eye,
            eye_direction,
            perspective,
            12,
            1.0,
        )
        .expect("ground render");
        let camera = Camera {
            center: [0.0, 10.0, 0.0, 0.0],
            rotation: [0.0, 1.0, 0.0, 1.0],
            projection: [0.01, 0.01, 0.01, 0.0],
            pan: [0.0; 4],
            depth: [0.001, 0.1, 100.0, 0.0],
        };
        let globals = Globals::new(camera, 800.0, 600.0, dark, Some(&render));
        (globals, render)
    }

    #[test]
    fn ground_globals_apply_key_share_and_scheme_tints() {
        // Camera above the +Y floor: the key carries its share of the studio.
        let (light, render) = sample_ground(false, [0.0, 1.0, 0.0], false);
        assert_eq!(render.share.share, 1.0);
        assert!((light.lighting[1] - profile::key_light::ENVIRONMENT).abs() < 1e-6);
        assert_eq!(light.lighting[2], 0.0);
        assert!((light.key_dir[3] - profile::key_light::INTENSITY).abs() < 1e-5);
        assert_eq!(light.key_info[0], 1.0);
        assert_eq!(light.key_info[1], 4.0);
        assert_eq!(light.key_info[2], 3.0);
        assert_eq!(light.key_info[3], 12.0);
        assert_eq!(light.key_tile[0], profile::key_light::TILE_COARSE as f32);
        assert_eq!(light.key_tile[1], profile::key_light::TAPS_COARSE as f32);
        assert_eq!(light.ground_frame[3], profile::ground::OCCLUSION_STRENGTH);
        assert_eq!(light.ground_opacity[0], profile::ground::LIGHT_AREA_OPACITY);
        assert_eq!(light.ground_opacity[1], profile::ground::LIGHT_CONTACT_OPACITY);
        assert_eq!(light.ground_opacity[2], 0.0);
        assert_eq!(light.ground_opacity[3], 1.0);
        assert_eq!(light.ground_tint[3], profile::ground::LIGHT_AREA_GAMMA);
        // Dark scheme: dark shadow tint and the floor-light halo.
        let (dark, _) = sample_ground(true, [0.0, 1.0, 0.0], false);
        assert_eq!(dark.ground_tint[..3], [0.0, 0.0, 0.0]);
        assert_eq!(dark.ground_tint[3], profile::ground::DARK_AREA_GAMMA);
        assert!((dark.ground_opacity[0] - profile::ground::DARK_AREA_OPACITY).abs() < 1e-6);
        assert!((dark.ground_opacity[1] - profile::ground::DARK_CONTACT_OPACITY).abs() < 1e-6);
        assert_eq!(dark.ground_opacity[2], profile::ground::DARK_FLOOR_LIGHT_OPACITY);
        assert_eq!(dark.ground_light[3], 1.0);
        let expected = profile::srgb_hex_to_display(profile::ground::DARK_FLOOR_LIGHT_COLOR);
        assert_eq!(&dark.ground_light[..3], &expected);
        // Camera below the floor: the key hands everything back to the studio, the floor fades out.
        let (below, render) = sample_ground(false, [0.0, -1.0, 0.0], false);
        assert_eq!(render.share.share, 0.0);
        assert_eq!(below.lighting[2], profile::HEADLAMP.intensity);
        assert_eq!(below.lighting[1], profile::ENVIRONMENT_INTENSITY);
        assert_eq!(below.key_dir[3], 0.0);
        assert_eq!(below.ground_opacity[3], 0.0);
    }

    #[test]
    fn post_globals_carry_ao_grid_edge_and_viewport_state() {
        let camera = Camera {
            center: [1.0, 2.0, 3.0, 0.0],
            rotation: [0.0, 1.0, 0.0, 1.0],
            projection: [0.02, 0.03, 0.98, 0.005],
            pan: [0.1, -0.2, 0.0, 0.0],
            depth: [0.0012, 1.5, 2.5, 0.0],
        };
        let settings = PostSettings::default();
        let frame = AoRadiusFrame {
            model_radius: 50.0,
            world_per_css_pixel: 0.25,
            viewport: Viewport { width: 800.0, height: 600.0, dpr: 2.0 },
        };
        let pass = AoPass::resolve(&settings, &frame);
        let grid_frame = grid::resolve_grid_frame(120.0, [5.0, -7.0], [0.0; 3], true, false);
        let globals = PostGlobals::new(camera, 800.0, 600.0, 2.0, true, &pass, &grid_frame);
        // Physical viewport is CSS size times dpr.
        assert_eq!(globals.viewport, [1600.0, 1200.0, 1.0 / 1600.0, 1.0 / 1200.0]);
        assert_eq!(globals.viewport_css, [800.0, 600.0, 2.0, 0.0]);
        assert_eq!(globals.lighting[0], profile::EXPOSURE);
        // Model radius 50 * 0.04 = 2.0 world; depth phi = 0.2; intensity 0.75; falloff 0.5.
        assert!((globals.ao_params[0] - 2.0).abs() < 1e-5, "{:?}", globals.ao_params);
        assert!((globals.ao_params[1] - 0.2).abs() < 1e-5);
        assert_eq!(globals.ao_params[2], profile::ambient_occlusion::INTENSITY);
        assert_eq!(globals.ao_params[3], profile::ambient_occlusion::DISTANCE_FALLOFF);
        assert_eq!(globals.ao_meta, [1.0, 0.0, 1.0, profile::ambient_occlusion::RESOLUTION_SCALE]);
        // Grid: span 120 -> base 40 -> decade 10, mantissa 4 >= sqrt(10) -> large 5 * 10 = 50, small 5.
        assert_eq!(globals.grid_params, [5.0, 50.0, grid::SMALL_THICKNESS, grid::LARGE_THICKNESS]);
        assert_eq!(globals.grid_params2[0], grid::OPACITY);
        assert_eq!(globals.grid_params2[3], 120.0 * grid::PROXY_DISTANCE_VISIBLE_SPANS);
        assert_eq!(globals.grid_center[..3], [5.0, -7.0, 0.0]);
        assert_eq!(globals.grid_center[3], grid::ALPHA_THRESHOLD);
        assert_eq!(globals.grid_tint[3], 1.0);
        let tint = profile::srgb_hex_to_linear(grid::COLOR_DARK);
        assert_eq!(&globals.grid_tint[..3], &tint);
        // Depth encoding and grid visibility ride along for `project_post` / `view_from_depth`.
        assert_eq!(globals.depth, [0.0012, 1.5, 2.5, 1.0]);
        // Edges: dark scheme base tint, yellow selected, both 1 CSS px.
        let base = profile::srgb_hex_to_linear(profile::DARK_SCHEME.edge_color);
        assert_eq!(&globals.edge_base[..3], &base);
        assert_eq!(globals.edge_base[3], profile::EDGE_LINE_WIDTH_CSS_PIXELS);
        let selected = profile::srgb_hex_to_linear(profile::EDGE_SELECTED_COLOR);
        assert_eq!(&globals.edge_selected[..3], &selected);
        assert_eq!(globals.edge_selected[3], profile::EDGE_LINE_WIDTH_CSS_PIXELS);
        // Backdrop stops are padded to four like the scene globals.
        assert_eq!(globals.backdrop_positions, [0.0, 0.3, 0.78, 1.0]);
        // AO disabled through displayMode no-ao, and enabled false through settings.
        let no_ao = PostSettings { display_mode: AoDisplayMode::NoAo, ..settings };
        let pass = AoPass::resolve(&no_ao, &frame);
        let g = PostGlobals::new(camera, 800.0, 600.0, 2.0, false, &pass, &grid_frame);
        assert_eq!(g.ao_meta[0], 0.0);
        assert_eq!(g.ao_meta[1], 2.0);
        // Light scheme: black base edge and light grid tint.
        assert_eq!(g.edge_base[..3], [0.0, 0.0, 0.0]);
    }

    #[test]
    fn vertex_and_edge_layouts_match_shaders() {
        // position(3) + normal(3) + selected(1) + base_color(3) + roughness(1) + metalness(1).
        assert_eq!(std::mem::size_of::<Vertex>(), 48);
        assert_eq!(std::mem::offset_of!(Vertex, base_color), 28);
        assert_eq!(std::mem::offset_of!(Vertex, roughness), 40);
        assert_eq!(std::mem::offset_of!(Vertex, metalness), 44);
        // p0(3) + p1(3) + side + end + selected + pad.
        assert_eq!(std::mem::size_of::<EdgeVertex>(), 40);
        assert_eq!(std::mem::offset_of!(EdgeVertex, p1), 12);
        assert_eq!(std::mem::offset_of!(EdgeVertex, side), 24);
        assert_eq!(std::mem::offset_of!(EdgeVertex, end), 28);
        assert_eq!(std::mem::offset_of!(EdgeVertex, selected), 32);
    }
}
