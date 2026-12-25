//! Ground Truth Ambient Occlusion and the post-processing settings that drive it.
//!
//! Port of Tau's `gtao-node.ts` (three r184 GTAONode with XeGTAO smooth distance falloff),
//! `ao-denoise.ts`, `ao-normal.ts`, `gtao-depth-camera.ts` and the radius resolvers from
//! `viewer-render-profile.constants.ts` / `post-processing-settings.ts`. The GPU shaders in
//! `post.wgsl` mirror these functions; the CPU copies exist so the projection, octahedral normal
//! codec, noise texture, falloff and horizon integration are unit-testable without a GPU.

use crate::profile::ambient_occlusion as p;

/// A screen-space AO radius setting (`radiusCssPixels` in Tau).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AoRadiusSetting {
    /// `'model'`: `RADIUS_MODEL_FRACTION` of the model's bounding-sphere radius, held between the
    /// minimum device-pixel radius and `RADIUS_MAXIMUM_VIEWPORT_FRACTION` of the viewport diagonal.
    Model,
    /// `'viewport'`: `RADIUS_VIEWPORT_FRACTION` of the CSS viewport diagonal, at least the minimum
    /// device-pixel radius.
    Viewport,
    /// A fixed radius in CSS pixels.
    CssPixels(f32),
}

/// Where the AO visibility is applied (`aoCompositeStage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AoCompositeStage {
    /// Multiply scene radiance before tone mapping.
    Scene,
    /// Multiply tone-mapped linear display RGB.
    Display,
}

/// AO diagnostic display (`displayMode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AoDisplayMode {
    Combined,
    AoOnly,
    NoAo,
}

impl AoDisplayMode {
    pub fn code(self) -> f32 {
        match self {
            Self::Combined => 0.0,
            Self::AoOnly => 1.0,
            Self::NoAo => 2.0,
        }
    }
}

/// The production post-processing settings (`defaultPostProcessingSettings` in Tau).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostSettings {
    pub ao_enabled: bool,
    pub ao_radius: AoRadiusSetting,
    pub ao_composite_stage: AoCompositeStage,
    pub gtao_intensity: f32,
    pub gtao_distance_falloff: f32,
    pub display_mode: AoDisplayMode,
    pub fxaa: bool,
    /// High-contrast overlay preference (`infiniteGridHighContrastOpacity` / pure black/white tint).
    pub high_contrast: bool,
}

impl Default for PostSettings {
    fn default() -> Self {
        Self {
            ao_enabled: true,
            ao_radius: AoRadiusSetting::Model,
            ao_composite_stage: AoCompositeStage::Display,
            gtao_intensity: p::INTENSITY,
            gtao_distance_falloff: p::DISTANCE_FALLOFF,
            display_mode: AoDisplayMode::Combined,
            fxaa: true,
            high_contrast: false,
        }
    }
}

impl PostSettings {
    pub fn ao_active(&self) -> bool {
        self.ao_enabled && self.display_mode != AoDisplayMode::NoAo
    }
}

/// Viewport in CSS pixels and its device pixel ratio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub dpr: f32,
}

/// Where an AO radius is resolved (`ViewerAoRadiusFrame` in Tau).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AoRadiusFrame {
    /// The model's bounding-sphere radius in world units (half the bounding-box diagonal).
    pub model_radius: f32,
    /// World units per CSS pixel at the camera target.
    pub world_per_css_pixel: f32,
    pub viewport: Viewport,
}

/// Resolve a fixed screen-space radius in CSS pixels (Tau `resolveViewerAoRadiusCssPixels`).
pub fn resolve_radius_css_pixels(radius: AoRadiusSetting, viewport: &Viewport) -> f32 {
    match radius {
        AoRadiusSetting::Viewport => (viewport.width.hypot(viewport.height) * p::RADIUS_VIEWPORT_FRACTION)
            .max(p::RADIUS_MINIMUM_DEVICE_PIXELS / viewport.dpr.max(1e-6)),
        AoRadiusSetting::CssPixels(value) => value,
        // The `'model'` branch resolves directly in world units; a CSS-pixel equivalent is the
        // model fraction held between the same two screen bounds.
        AoRadiusSetting::Model => p::RADIUS_MODEL_FRACTION * p::RADIUS_MINIMUM_DEVICE_PIXELS / viewport.dpr,
    }
}

/// Resolve the AO sampling radius in world units (Tau `resolveViewerAoWorldRadius`).
pub fn resolve_world_radius(radius: AoRadiusSetting, frame: &AoRadiusFrame) -> f32 {
    let world_per_css = frame.world_per_css_pixel;
    match radius {
        AoRadiusSetting::Model => {
            let smallest = (p::RADIUS_MINIMUM_DEVICE_PIXELS / frame.viewport.dpr.max(1e-6)) * world_per_css;
            let largest =
                frame.viewport.width.hypot(frame.viewport.height) * p::RADIUS_MAXIMUM_VIEWPORT_FRACTION * world_per_css;
            smallest.max(largest.min(p::RADIUS_MODEL_FRACTION * frame.model_radius))
        }
        AoRadiusSetting::Viewport | AoRadiusSetting::CssPixels(_) => {
            resolve_radius_css_pixels(radius, &frame.viewport) * world_per_css
        }
    }
}

/// Per-frame values handed to the GTAO / denoise / composite shaders.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AoPass {
    pub enabled: bool,
    pub radius_world: f32,
    /// Denoise plane-distance tolerance (`radius * DENOISE_DEPTH_TOLERANCE`).
    pub depth_phi: f32,
    pub intensity: f32,
    pub distance_falloff: f32,
    pub display_mode: AoDisplayMode,
    pub composite_stage: AoCompositeStage,
    pub resolution_scale: f32,
}

impl AoPass {
    pub fn resolve(settings: &PostSettings, frame: &AoRadiusFrame) -> Self {
        let radius_world = resolve_world_radius(settings.ao_radius, frame);
        Self {
            enabled: settings.ao_active(),
            radius_world,
            depth_phi: radius_world * p::DENOISE_DEPTH_TOLERANCE,
            intensity: settings.gtao_intensity,
            distance_falloff: settings.gtao_distance_falloff,
            display_mode: settings.display_mode,
            composite_stage: settings.ao_composite_stage,
            resolution_scale: p::RESOLUTION_SCALE,
        }
    }

    /// Composite stage code: `0` = scene radiance, `1` = tone-mapped display RGB.
    pub fn stage_code(&self) -> f32 {
        match self.composite_stage {
            AoCompositeStage::Scene => 0.0,
            AoCompositeStage::Display => 1.0,
        }
    }
}

/// Reconstruct a view-space position from a top-left UV and forward `[0,1]` depth, matching the
/// viewer's projection (`project` in `cad.wgsl` / `post.wgsl`). `projection` is
/// `[scale_x, scale_y, depth_constant, perspective]`, `depth_encoding` is
/// `[depth_scale, near, far, 0]` and `pan` is `[pan_x, pan_y, 0, 0]`. The forward depth of a
/// view-space point is `depth_constant - depth_scale * q.z / w` with `w = 1 - q.z * perspective`.
pub fn view_from_depth(
    uv: [f32; 2],
    depth: f32,
    projection: [f32; 4],
    depth_encoding: [f32; 4],
    pan: [f32; 4],
) -> [f32; 3] {
    let ndc_x = uv[0] * 2.0 - 1.0;
    let ndc_y = 1.0 - uv[1] * 2.0;
    let depth_constant = projection[2];
    let depth_scale = depth_encoding[0].max(1e-12);
    // w = 1 - q.z * projection.w and q.z = (depth_constant - depth) * w / depth_scale.
    let w = 1.0 / (1.0 + (depth_constant - depth) * projection[3] / depth_scale);
    [
        (ndc_x - pan[0]) * w / projection[0].max(1e-12),
        (ndc_y - pan[1]) * w / projection[1].max(1e-12),
        (depth_constant - depth) * w / depth_scale,
    ]
}

/// Project a view-space position to a top-left UV and forward depth.
pub fn project_view(q: [f32; 3], projection: [f32; 4], depth_encoding: [f32; 4], pan: [f32; 4]) -> ([f32; 2], f32) {
    let w = 1.0 - q[2] * projection[3];
    let x = q[0] * projection[0] + pan[0] * w;
    let y = q[1] * projection[1] + pan[1] * w;
    let z = projection[2] * w - q[2] * depth_encoding[0];
    ([x / w * 0.5 + 0.5, 0.5 - y / w * 0.5], z / w)
}

/// XeGTAO smooth distance falloff weight (`clamp(d * falloffMul + falloffAdd, 0, 1)`).
pub fn falloff_weight(sample_distance: f32, radius: f32, falloff_end: f32, falloff_range: f32) -> f32 {
    let falloff_mul = -1.0 / (radius * falloff_end * falloff_range);
    let falloff_add = 1.0 / falloff_range;
    (sample_distance * falloff_mul + falloff_add).clamp(0.0, 1.0)
}

/// One slice's occlusion contribution from its two horizon cosines (GTAO integral).
pub fn horizon_occlusion(
    normal_in_slice: [f32; 3],
    slice_tangent: [f32; 3],
    view_direction: [f32; 3],
    cos_horizons: [f32; 2],
) -> f32 {
    let dot3 = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let sin_horizons = [
        (1.0 - cos_horizons[0] * cos_horizons[0]).max(0.0).sqrt(),
        (1.0 - cos_horizons[1] * cos_horizons[1]).max(0.0).sqrt(),
    ];
    let nx = dot3(normal_in_slice, slice_tangent);
    let ny = dot3(normal_in_slice, view_direction);
    let nxb = 0.5
        * ((cos_horizons[1].acos() - cos_horizons[0].acos())
            + (sin_horizons[0] * cos_horizons[0] - sin_horizons[1] * cos_horizons[1]));
    let nyb = 0.5 * (2.0 - cos_horizons[0] * cos_horizons[0] - cos_horizons[1] * cos_horizons[1]);
    nx * nxb + ny * nyb
}

/// Encode a view-space unit normal into two channels (`encodeAoNormal` in `ao-normal.ts`).
/// The result is in `[1/255, 1]`; zero is reserved for cleared background texels.
pub fn encode_ao_normal(normal: [f32; 3]) -> [f32; 2] {
    let length = normal[0].abs() + normal[1].abs() + normal[2].abs();
    let l = length.max(0.000001);
    let projected = [normal[0] / l, normal[1] / l, normal[2] / l];
    let signs = [
        if projected[0] >= 0.0 { 1.0 } else { -1.0 },
        if projected[1] >= 0.0 { 1.0 } else { -1.0 },
    ];
    let folded = [(1.0 - projected[1].abs()) * signs[0], (1.0 - projected[0].abs()) * signs[1]];
    let xy = if projected[2] >= 0.0 { [projected[0], projected[1]] } else { folded };
    [
        (xy[0] * 0.5 + 0.5) * (254.0 / 255.0) + 1.0 / 255.0,
        (xy[1] * 0.5 + 0.5) * (254.0 / 255.0) + 1.0 / 255.0,
    ]
}

/// Decode an octahedral normal stored in UNORM channels (`decodeAoNormal` in `ao-normal.ts`).
/// A cleared texel `(0, 0)` decodes to `[-1, -1, -1]`.
pub fn decode_ao_normal(encoded: [f32; 2]) -> [f32; 3] {
    if encoded[0] == 0.0 && encoded[1] == 0.0 {
        return [-1.0, -1.0, -1.0];
    }
    let xy = [
        ((encoded[0] * 255.0 - 1.0) / 254.0) * 2.0 - 1.0,
        ((encoded[1] * 255.0 - 1.0) / 254.0) * 2.0 - 1.0,
    ];
    let normal = [xy[0], xy[1], 1.0 - xy[0].abs() - xy[1].abs()];
    let fold = (-normal[2]).max(0.0);
    let decoded = [
        normal[0] + if normal[0] >= 0.0 { -fold } else { fold },
        normal[1] + if normal[1] >= 0.0 { -fold } else { fold },
        normal[2],
    ];
    let len = (decoded[0] * decoded[0] + decoded[1] * decoded[1] + decoded[2] * decoded[2]).sqrt().max(1e-12);
    [decoded[0] / len, decoded[1] / len, decoded[2] / len]
}

/// Tau's `generateMagicSquare(size)`: odd magic square filled row-major with `1..=size*size`.
pub fn magic_square(size: usize) -> Vec<u32> {
    let noise_size = if size % 2 == 0 { size + 1 } else { size };
    let count = noise_size * noise_size;
    let mut square = vec![0_u32; count];
    let mut i = (noise_size / 2) as isize;
    let mut j = noise_size as isize - 1;
    let mut number = 1_u32;
    while number <= count as u32 {
        if i == -1 && j == noise_size as isize {
            j = noise_size as isize - 2;
            i = 0;
        } else {
            if j == noise_size as isize {
                j = 0;
            }
            if i < 0 {
                i = noise_size as isize - 1;
            }
        }
        let index = (i as usize) * noise_size + j as usize;
        if square[index] == 0 {
            square[index] = number;
            number += 1;
        } else {
            j -= 2;
            i += 1;
            continue;
        }
        j += 1;
        i -= 1;
    }
    square
}

/// The 5x5 RGBA8 GTAO rotation noise texture (`generateMagicSquareNoise(5)`).
pub fn noise_texels() -> [u8; 5 * 5 * 4] {
    let size = 5_usize;
    let square = magic_square(size);
    let mut data = [0_u8; 5 * 5 * 4];
    let count = (size * size) as f32;
    for (index, value) in square.iter().enumerate() {
        let angle = 2.0 * std::f32::consts::PI * (*value as f32) / count;
        let x = angle.cos();
        let y = angle.sin();
        data[index * 4] = ((x * 0.5 + 0.5) * 255.0) as u8;
        data[index * 4 + 1] = ((y * 0.5 + 0.5) * 255.0) as u8;
        data[index * 4 + 2] = 127;
        data[index * 4 + 3] = 255;
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> AoRadiusFrame {
        AoRadiusFrame {
            model_radius: 1.0,
            world_per_css_pixel: 0.004,
            viewport: Viewport { width: 768.0, height: 576.0, dpr: 1.0 },
        }
    }

    #[test]
    fn radius_resolution_matches_upstream_example() {
        // Tau's documented example: model radius 1, 768x576 CSS viewport, dpr 1 -> 0.04 world.
        let frame = frame();
        let radius = resolve_world_radius(AoRadiusSetting::Model, &frame);
        assert!((radius - 0.04).abs() < 1e-6, "{radius}");
        // 10 CSS pixels at 0.004 world per CSS pixel.
        assert!((radius / frame.world_per_css_pixel - 10.0).abs() < 1e-4);
    }

    #[test]
    fn radius_clamps_model_radius_between_screen_bounds() {
        let mut frame = frame();
        // Tiny model: clamped up to the four-device-pixel floor (4 CSS px at dpr 1).
        frame.model_radius = 0.001;
        let small = resolve_world_radius(AoRadiusSetting::Model, &frame);
        assert!((small - 4.0 * 0.004).abs() < 1e-6, "{small}");
        // Huge model: clamped down to 4% of the viewport diagonal.
        frame.model_radius = 1000.0;
        let large = resolve_world_radius(AoRadiusSetting::Model, &frame);
        let expected = 768.0_f32.hypot(576.0) * p::RADIUS_MAXIMUM_VIEWPORT_FRACTION * 0.004;
        assert!((large - expected).abs() < 1e-5, "{large}");
    }

    #[test]
    fn viewport_and_fixed_radius_resolve_in_css_pixels_with_device_floor() {
        let viewport = Viewport { width: 800.0, height: 600.0, dpr: 2.0 };
        // 1% of 1000 px diagonal = 10 CSS px; minimum 4 device px / 2 = 2 CSS px.
        let viewport_radius = resolve_radius_css_pixels(AoRadiusSetting::Viewport, &viewport);
        assert!((viewport_radius - 10.0).abs() < 1e-5);
        // Tiny viewport hits the four-device-pixel floor.
        let tiny = Viewport { width: 100.0, height: 100.0, dpr: 2.0 };
        let floored = resolve_radius_css_pixels(AoRadiusSetting::Viewport, &tiny);
        assert!((floored - 2.0).abs() < 1e-6);
        // Fixed CSS pixels pass through unchanged.
        assert_eq!(resolve_radius_css_pixels(AoRadiusSetting::CssPixels(7.5), &viewport), 7.5);
    }

    #[test]
    fn view_projection_round_trips_for_ortho_and_perspective() {
        // [scale_x, scale_y, depth_constant, perspective], [depth_scale, near, far, 0], pan.
        let cases = [
            ([0.01, 0.02, 0.5, 0.0], [0.008, 0.5, 1.5, 0.0], [0.0, 0.0, 0.0, 0.0]),
            ([0.01, 0.02, 0.98, 0.005], [0.0012, 1.5, 2.5, 0.0], [0.03, -0.02, 0.0, 0.0]),
        ];
        for (projection, depth_encoding, pan) in cases {
            for uv in [[0.0, 0.0], [0.5, 0.5], [0.25, 0.75], [1.0, 0.1]] {
                for depth in [0.0, 0.25, 0.7, 0.999] {
                    let q = view_from_depth(uv, depth, projection, depth_encoding, pan);
                    let (uv2, depth2) = project_view(q, projection, depth_encoding, pan);
                    assert!((uv2[0] - uv[0]).abs() < 1e-4, "{uv:?} -> {uv2:?}");
                    assert!((uv2[1] - uv[1]).abs() < 1e-4, "{uv:?} -> {uv2:?}");
                    assert!((depth2 - depth).abs() < 1e-4, "{depth} -> {depth2}");
                }
            }
        }
    }

    #[test]
    fn falloff_weight_is_one_inside_the_plateau_and_zero_at_the_end() {
        let radius = 0.5_f32;
        let end = p::FALLOFF_END_RATIO;
        let range = p::FALLOFF_RANGE;
        // Weight 1 up to (1 - range) * end * radius = 4.4 radii.
        let plateau = (1.0 - range) * end * radius;
        assert!((falloff_weight(0.0, radius, end, range) - 1.0).abs() < 1e-6);
        assert!((falloff_weight(plateau, radius, end, range) - 1.0).abs() < 1e-6);
        // Zero from end * radius.
        assert_eq!(falloff_weight(end * radius, radius, end, range), 0.0);
        assert_eq!(falloff_weight(end * radius * 2.0, radius, end, range), 0.0);
        // Halfway through the linear ramp the weight is 0.5.
        let half = plateau + 0.5 * (end * radius - plateau);
        assert!((falloff_weight(half, radius, end, range) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn flat_surface_slice_integrates_to_full_visibility() {
        // A flat surface seen along its normal: both horizons sit on the tangent plane (cos = 0).
        let occlusion = horizon_occlusion([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]);
        assert!((occlusion - 1.0).abs() < 1e-6, "{occlusion}");
        // A horizon raised to cos = 0.5 on both sides halves the visibility: nyb = 0.5 * (2 - 0.5) = 0.75.
        let raised = horizon_occlusion([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.5, 0.5]);
        assert!((raised - 0.75).abs() < 1e-5, "{raised}");
        // A horizon at the normal itself (cos = 1) closes the hemisphere completely.
        let closed = horizon_occlusion([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0]);
        assert!(closed.abs() < 1e-6, "{closed}");
    }

    #[test]
    fn octahedral_normal_codec_round_trips_and_reserves_zero() {
        assert_eq!(decode_ao_normal([0.0, 0.0]), [-1.0, -1.0, -1.0]);
        let normals: [[f32; 3]; 8] = [
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.57735, 0.57735, 0.57735],
            [-0.3, 0.5, -0.8124],
        ];
        for n in normals {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let n = [n[0] / len, n[1] / len, n[2] / len];
            let encoded = encode_ao_normal(n);
            // Quantise through UNORM8 like the RGBA8 attachment does.
            let stored = [
                (encoded[0] * 255.0).round() / 255.0,
                (encoded[1] * 255.0).round() / 255.0,
            ];
            assert!(stored[0] > 0.0 && stored[1] > 0.0, "{n:?} -> {stored:?}");
            let decoded = decode_ao_normal(stored);
            let dot = decoded[0] * n[0] + decoded[1] * n[1] + decoded[2] * n[2];
            assert!(dot > 0.995, "{n:?} -> {decoded:?} (dot {dot})");
        }
    }

    #[test]
    fn magic_square_and_noise_match_upstream() {
        let square = magic_square(5);
        assert_eq!(square.len(), 25);
        // Every value 1..=25 appears once.
        let mut sorted = square.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (1..=25).collect::<Vec<_>>());
        // Odd-order magic square: rows, columns and both diagonals sum to 5 * (25 + 1) / 2 = 65.
        for i in 0..5 {
            let row: u32 = (0..5).map(|j| square[i * 5 + j]).sum();
            let col: u32 = (0..5).map(|j| square[j * 5 + i]).sum();
            assert_eq!(row, 65);
            assert_eq!(col, 65);
        }
        let diag_a: u32 = (0..5).map(|i| square[i * 5 + i]).sum();
        let diag_b: u32 = (0..5).map(|i| square[i * 5 + (4 - i)]).sum();
        assert_eq!(diag_a, 65);
        assert_eq!(diag_b, 65);
        let texels = noise_texels();
        assert_eq!(texels[2], 127);
        assert_eq!(texels[3], 255);
        // Every vector is unit length within 8-bit quantisation: x^2 + y^2 = 1.
        for i in 0..25 {
            let x = texels[i * 4] as f32 / 255.0 * 2.0 - 1.0;
            let y = texels[i * 4 + 1] as f32 / 255.0 * 2.0 - 1.0;
            assert!((x * x + y * y - 1.0).abs() < 0.02, "texel {i}: {x}, {y}");
        }
    }

    #[test]
    fn default_post_settings_follow_tau_profile() {
        let settings = PostSettings::default();
        assert!(settings.ao_enabled);
        assert_eq!(settings.ao_radius, AoRadiusSetting::Model);
        assert_eq!(settings.ao_composite_stage, AoCompositeStage::Display);
        assert_eq!(settings.gtao_intensity, 0.75);
        assert_eq!(settings.gtao_distance_falloff, 0.5);
        assert_eq!(settings.display_mode, AoDisplayMode::Combined);
        assert!(settings.fxaa);
        let pass = AoPass::resolve(&settings, &frame());
        assert!(pass.enabled);
        assert!((pass.radius_world - 0.04).abs() < 1e-6);
        assert!((pass.depth_phi - 0.004).abs() < 1e-6);
        assert_eq!(pass.stage_code(), 1.0);
        let disabled = PostSettings { display_mode: AoDisplayMode::NoAo, ..settings };
        assert!(!disabled.ao_active());
    }
}
