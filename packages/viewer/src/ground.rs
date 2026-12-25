//! Ground shadow frame and key-light maths, ported from Tau's `ground/ground-frame.ts`,
//! `ground/ground-self-shadow.ts` (fit/apply), `ground/ground-occlusion.ts` and
//! `ground/ground-shadow-composite.ts` (floor-light sizing and alpha hand-off).
//!
//! Everything here follows `profile::ground` and `profile::key_light`; the numbers are checked against
//! Tau's `ground-golden.fixture.json` in the tests below.
use crate::profile;

fn radians(degrees: f32) -> f32 {
    degrees * std::f32::consts::PI / 180.0
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Where the key light stands: its offset across the floor (`across`, `along`) per unit of height.
pub fn key_light_direction() -> [f32; 2] {
    let azimuth = radians(profile::key_light::AZIMUTH_DEGREES);
    let tan_elevation = radians(profile::key_light::ELEVATION_DEGREES).tan();
    [azimuth.cos() / tan_elevation, azimuth.sin() / tan_elevation]
}

/// How far across the floor the key's shadow falls, per unit of height: its steepest sample's.
pub fn key_light_reach() -> f32 {
    (radians(90.0 - profile::key_light::ELEVATION_DEGREES + profile::key_light::CONE_DEGREES)).tan()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroundUpAxis {
    X,
    Y,
    Z,
}

/// A right-handed floor basis: `across` × `along` = `up`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundBasis {
    pub across: [f32; 3],
    pub along: [f32; 3],
    pub up: [f32; 3],
}

/// The floor basis for a world up axis, matching the grid's plane for that axis.
pub fn ground_basis(axis: GroundUpAxis) -> GroundBasis {
    match axis {
        GroundUpAxis::Z => GroundBasis { across: [1.0, 0.0, 0.0], along: [0.0, 1.0, 0.0], up: [0.0, 0.0, 1.0] },
        GroundUpAxis::Y => GroundBasis { across: [0.0, 0.0, 1.0], along: [1.0, 0.0, 0.0], up: [0.0, 1.0, 0.0] },
        GroundUpAxis::X => GroundBasis { across: [0.0, 1.0, 0.0], along: [0.0, 0.0, 1.0], up: [1.0, 0.0, 0.0] },
    }
}

/// Axis-aligned bounds in world units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundBounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroundTier {
    Full,
    Coarse,
}

/// Everything the bake and the composite need about one part on its floor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundFrame {
    /// The floor's level along `up`.
    pub floor: f32,
    /// The footprint's centre in (`across`, `along`).
    pub center: [f32; 2],
    /// The footprint's half extents in (`across`, `along`).
    pub half_extents: [f32; 2],
    /// The bounding-box diagonal, `D`.
    pub diagonal: f32,
    /// The footprint half-diagonal, `F`.
    pub footprint: f32,
    /// The part's top above the floor.
    pub height: f32,
    /// The gap between the floor and the part's lowest point.
    pub lift: f32,
    /// The light cone's half angle, in degrees.
    pub cone_degrees: f32,
    /// The area quad's side.
    pub area_side: f32,
    /// The contact quad's side.
    pub contact_side: f32,
    /// The area blur's step per tap, as a fraction of the area quad's side.
    pub blur_step: f32,
    /// The area shadow's opacity factor for the lift.
    pub area_fade: f32,
    /// The contact seam's opacity factor for the lift; below 0.01 the seam is not drawn.
    pub contact_fade: f32,
    /// Light samples in the bake.
    pub samples: u32,
    /// Whether the key light shares the floor's shadow with the overhead light.
    pub has_key: bool,
    /// The contact depth texture's size in texels.
    pub contact_resolution: u32,
    /// The contact blur extent as a fraction of the contact quad's side.
    pub contact_blur: f32,
}

/// The extent along the basis' axes, in `across`, `along`, `up` order.
fn project_bounds(bounds: GroundBounds, basis: GroundBasis) -> ([f32; 3], [f32; 3]) {
    let mut low = [f32::INFINITY; 3];
    let mut high = [f32::NEG_INFINITY; 3];
    for corner in 0..8 {
        let point = [
            if corner % 2 == 1 { bounds.max[0] } else { bounds.min[0] },
            if (corner / 2) % 2 == 1 { bounds.max[1] } else { bounds.min[1] },
            if corner >= 4 { bounds.max[2] } else { bounds.min[2] },
        ];
        let projected = [dot(point, basis.across), dot(point, basis.along), dot(point, basis.up)];
        for axis in 0..3 {
            low[axis] = low[axis].min(projected[axis]);
            high[axis] = high[axis].max(projected[axis]);
        }
    }
    (low, high)
}

/// The part of a [`GroundFrame`] the key light's atlas is fitted to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyExtent {
    pub center: [f32; 2],
    pub half_extents: [f32; 2],
    pub height: f32,
}

/// Widen the frame's extent to include extra world bounds.
pub fn widen_key_extent(frame: &GroundFrame, basis: GroundBasis, bounds: &[GroundBounds]) -> KeyExtent {
    let mut low = [frame.center[0] - frame.half_extents[0], frame.center[1] - frame.half_extents[1]];
    let mut high = [frame.center[0] + frame.half_extents[0], frame.center[1] + frame.half_extents[1]];
    let mut height = frame.height;
    for each in bounds {
        let (projected_low, projected_high) = project_bounds(*each, basis);
        for axis in 0..2 {
            low[axis] = low[axis].min(projected_low[axis]);
            high[axis] = high[axis].max(projected_high[axis]);
        }
        height = height.max(projected_high[2] - frame.floor);
    }
    KeyExtent {
        center: [(low[0] + high[0]) * 0.5, (low[1] + high[1]) * 0.5],
        half_extents: [(high[0] - low[0]) * 0.5, (high[1] - low[1]) * 0.5],
        height,
    }
}

/// The cone half angle for a footprint and height: wide for flat parts, narrower for tall ones.
pub fn ground_cone_degrees(footprint: f32, size_up: f32) -> f32 {
    let natural = (profile::ground::CONE_FOOTPRINT_FACTOR * footprint / size_up.max(1e-3)).atan().to_degrees();
    natural.clamp(profile::ground::CONE_MIN_DEGREES, profile::ground::CONE_MAX_DEGREES)
}

/// Resolve the ground frame of a part, or `None` for empty or degenerate bounds.
pub fn resolve_ground_frame(
    bounds: GroundBounds,
    basis: GroundBasis,
    origin_level: f32,
    tier: GroundTier,
    has_key: bool,
) -> Option<GroundFrame> {
    let (low, high) = project_bounds(bounds, basis);
    let size = [high[0] - low[0], high[1] - low[1], high[2] - low[2]];
    if !size.iter().all(|value| value.is_finite() && *value >= 0.0) {
        return None;
    }
    let diagonal = (size[0] * size[0] + size[1] * size[1] + size[2] * size[2]).sqrt();
    let footprint = (size[0] * size[0] + size[1] * size[1]).sqrt() * 0.5;
    if diagonal <= 0.0 || footprint <= 0.0 {
        return None;
    }

    let bottom = low[2] - origin_level;
    let rests_on_origin = bottom.abs() <= profile::ground::FLOOR_GROUNDED_TOLERANCE * diagonal
        || (bottom > 0.0 && bottom <= profile::ground::FLOOR_FLOAT_TOLERANCE * diagonal);
    let floor = if rests_on_origin { origin_level } else { low[2] };
    let height = (high[2] - floor).max(1e-3);
    let lift = (low[2] - floor).max(0.0);
    let cone_degrees = ground_cone_degrees(footprint, size[2]);
    let tan_cone = radians(cone_degrees).tan();
    let reach = if has_key { tan_cone.max(key_light_reach()) } else { tan_cone };
    let area_side = 2.0
        * (footprint + height * reach + profile::ground::AREA_MARGIN * footprint)
            .min(profile::ground::AREA_MAX_HALF * footprint);
    let samples = match tier {
        GroundTier::Full => profile::ground::SAMPLES_FULL,
        GroundTier::Coarse => profile::ground::SAMPLES_COARSE,
    };
    let blur_step = (profile::ground::AREA_BLUR_FACTOR * (high[2] - floor).max(0.0) * tan_cone
        / (samples as f32).sqrt()
        / area_side)
        .clamp(profile::ground::AREA_BLUR_MIN, profile::ground::AREA_BLUR_MAX);
    let (contact_resolution, contact_blur) = match tier {
        GroundTier::Full => (profile::ground::CONTACT_RESOLUTION_FULL, profile::ground::CONTACT_BLUR_FULL),
        GroundTier::Coarse => (profile::ground::CONTACT_RESOLUTION_COARSE, profile::ground::CONTACT_BLUR_COARSE),
    };

    Some(GroundFrame {
        floor,
        center: [(low[0] + high[0]) * 0.5, (low[1] + high[1]) * 0.5],
        half_extents: [size[0] * 0.5, size[1] * 0.5],
        diagonal,
        footprint,
        height,
        lift,
        cone_degrees,
        area_side,
        contact_side: profile::ground::CONTACT_SIDE * footprint,
        blur_step,
        area_fade: if lift > 0.0 {
            (1.0 / (1.0 + profile::ground::AREA_LIFT_FACTOR * lift / footprint)).max(profile::ground::AREA_LIFT_FLOOR)
        } else {
            1.0
        },
        contact_fade: 1.0 - smoothstep(0.0, profile::ground::CONTACT_FADE_LIFT * diagonal, lift),
        samples,
        has_key,
        contact_resolution,
        contact_blur,
    })
}

/// Light samples of a bake: `[shear_across, shear_along, layer]` per sample. With the key light on,
/// every other sample is the key's.
pub fn ground_samples(samples: u32, cone_degrees: f32, has_key: bool) -> Vec<[f32; 3]> {
    let cos_cone = radians(cone_degrees).cos();
    let mut out: Vec<[f32; 3]> = (0..samples)
        .map(|index| {
            let t = (index as f32 + 0.5) / samples as f32;
            let cz = 1.0 - t * (1.0 - cos_cone);
            let sz = (1.0 - cz * cz).sqrt();
            let angle = profile::ground::SAMPLES_PHASE + index as f32 * profile::ground::SAMPLES_GOLDEN_ANGLE;
            [-sz * angle.sin() / cz, sz * angle.cos() / cz, 1.0 - (index as f32 + 1.0) / (samples as f32 + 1.0)]
        })
        .collect();
    if has_key {
        // Tau writes `out[index * 6 + 3..5]`: the odd samples (2*index + 1) take the key's shears.
        for (index, shear) in key_light_shears(samples / 2).into_iter().enumerate() {
            out[index * 2 + 1][0] = shear[0];
            out[index * 2 + 1][1] = shear[1];
        }
    }
    out
}

/// Light samples over the key's cone: a Fibonacci spiral about its direction.
pub fn key_light_shears(samples: u32) -> Vec<[f32; 2]> {
    let azimuth = radians(profile::key_light::AZIMUTH_DEGREES);
    let tilt = radians(90.0 - profile::key_light::ELEVATION_DEGREES);
    let cos_cone = radians(profile::key_light::CONE_DEGREES).cos();
    (0..samples)
        .map(|index| {
            let cz = 1.0 - ((index as f32 + 0.5) / samples as f32) * (1.0 - cos_cone);
            let sz = (1.0 - cz * cz).sqrt();
            let angle = profile::ground::SAMPLES_PHASE + index as f32 * profile::ground::SAMPLES_GOLDEN_ANGLE;
            let x = sz * angle.cos() * tilt.cos() + cz * tilt.sin();
            let y = sz * angle.sin();
            let z = cz * tilt.cos() - sz * angle.cos() * tilt.sin();
            [
                (x * azimuth.cos() - y * azimuth.sin()) / z,
                (x * azimuth.sin() + y * azimuth.cos()) / z,
            ]
        })
        .collect()
}

/// The fade of the floor with camera elevation above it (sine of elevation, positive above).
pub fn ground_elevation_fade(sine: f32) -> f32 {
    let degrees = sine.clamp(-1.0, 1.0).asin().to_degrees();
    smoothstep(-profile::ground::ELEVATION_FADE, profile::ground::ELEVATION_FADE, degrees)
}

/// The direction from the part toward the key light for a floor basis.
pub fn key_light_world_direction(basis: GroundBasis) -> [f32; 3] {
    let [across, along] = key_light_direction();
    let mut direction = [
        basis.up[0] + basis.across[0] * across + basis.along[0] * along,
        basis.up[1] + basis.across[1] * across + basis.along[1] * along,
        basis.up[2] + basis.across[2] * across + basis.along[2] * along,
    ];
    let length = (direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2]).sqrt();
    if length > 0.0 {
        direction = [direction[0] / length, direction[1] / length, direction[2] / length];
    }
    direction
}

/// How much of the studio the key light carries while it shines, and the key's intensity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyShare {
    /// Key light intensity (`key.intensity * share * level`).
    pub intensity: f32,
    /// Headlamp share of its base intensity.
    pub headlamp: f32,
    /// Environment share of its base intensity.
    pub environment: f32,
    /// The elevation fade itself, 0..1.
    pub share: f32,
}

/// `KeyLight.apply`: the key hands its light back to the studio as the camera sinks below the floor.
pub fn key_light_share(sine: f32, level: f32) -> KeyShare {
    let share = ground_elevation_fade(sine);
    KeyShare {
        intensity: profile::key_light::INTENSITY * share * level,
        headlamp: 1.0 - share,
        environment: 1.0 - share * (1.0 - profile::key_light::ENVIRONMENT),
        share,
    }
}

/// The sine of a camera's elevation above the floor plane, from the world-space direction toward the
/// camera and (for a perspective camera) the eye position.
pub fn camera_elevation_sine(eye_direction: [f32; 3], eye_to_center: Option<[f32; 3]>, up: [f32; 3]) -> f32 {
    if let Some(to_eye) = eye_to_center {
        let length = (to_eye[0] * to_eye[0] + to_eye[1] * to_eye[1] + to_eye[2] * to_eye[2]).sqrt();
        if length > 0.0 {
            return dot([to_eye[0] / length, to_eye[1] / length, to_eye[2] / length], up);
        }
    }
    dot(eye_direction, up)
}

/// Where the key light's atlas rectangle sits on the floor: `corner` and `size` in floor coordinates
/// (`across`, `along`), and the world size of its longer texel side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyAtlasFit {
    pub corner: [f32; 2],
    pub size: [f32; 2],
    pub texel: f32,
}

/// `KeyLight.#fit`: fit the tiles' rectangle to where the samples project the part.
pub fn key_atlas_fit(extent: KeyExtent, tile: u32) -> KeyAtlasFit {
    let shears = key_light_shears(profile::key_light::SAMPLES);
    let mut low = [0.0_f32; 2];
    let mut high = [0.0_f32; 2];
    for shear in &shears {
        for axis in 0..2 {
            low[axis] = low[axis].min(-shear[axis] * extent.height);
            high[axis] = high[axis].max(-shear[axis] * extent.height);
        }
    }
    // Two texels of margin, so the rings round the outline read inside the tile.
    let margin = 1.0 + 4.0 / tile as f32;
    let mut size = [0.0_f32; 2];
    let mut corner = [0.0_f32; 2];
    for axis in 0..2 {
        size[axis] = (2.0 * extent.half_extents[axis] + high[axis] - low[axis]) * margin;
        corner[axis] = extent.center[axis] + (low[axis] + high[axis]) * 0.5 - size[axis] * 0.5;
    }
    KeyAtlasFit { corner, size, texel: size[0].max(size[1]) / tile as f32 }
}

/// Key atlas layout for a render tier: `(columns, rows, tile, taps)`.
pub fn key_atlas_layout(tier: GroundTier) -> (u32, u32, u32, u32) {
    let samples = profile::key_light::SAMPLES;
    let columns = (samples as f32).sqrt().ceil() as u32;
    let rows = samples.div_ceil(columns);
    let (tile, taps) = match tier {
        GroundTier::Full => (profile::key_light::TILE_FULL, profile::key_light::TAPS_FULL),
        GroundTier::Coarse => (profile::key_light::TILE_COARSE, profile::key_light::TAPS_COARSE),
    };
    (columns, rows, tile, taps)
}

/// How far apart neighbouring key samples' silhouettes fall, per unit of height.
pub fn key_spread() -> f32 {
    profile::key_light::FILTER * radians(profile::key_light::CONE_DEGREES).tan()
        / (profile::key_light::SAMPLES as f32).sqrt()
}

/// The nine-tap separable blur kernel (profile kernel mirrored around its centre).
pub fn blur_kernel() -> [f32; 9] {
    let k = profile::ground::KERNEL;
    [k[0], k[1], k[2], k[3], k[4], k[3], k[2], k[1], k[0]]
}

/// `GroundOcclusionNode`: factor applied to indirect light near the floor.
pub fn ground_occlusion_factor(height: f32, normal_up: f32, falloff_length: f32, strength: f32) -> f32 {
    let near = (-height.max(0.0) / falloff_length.max(1e-6)).exp();
    let downward = (0.5 - normal_up * 0.5).clamp(0.0, 1.0);
    let upward = profile::ground::OCCLUSION_UPWARD;
    1.0 - strength * near * (upward + (1.0 - upward) * downward)
}

/// The dark scheme's floor-light halo width in world units (`lightSigma`).
pub fn floor_light_sigma(frame: &GroundFrame) -> f32 {
    profile::ground::DARK_FLOOR_LIGHT_FALLOFF
        * frame.footprint.max(profile::ground::DARK_FLOOR_LIGHT_MIN_FALLOFF * frame.diagonal)
}

/// Half side of the composite quad: the largest of area, contact and floor-light extents.
pub fn composite_half(frame: &GroundFrame) -> f32 {
    let light_half = frame.half_extents[0].max(frame.half_extents[1])
        + profile::ground::DARK_FLOOR_LIGHT_EXTENT * floor_light_sigma(frame);
    (frame.area_side * 0.5).max(frame.contact_side * 0.5).max(light_half)
}

/// A world point from floor coordinates.
pub fn ground_point(basis: GroundBasis, across: f32, along: f32, level: f32) -> [f32; 3] {
    [
        basis.across[0] * across + basis.along[0] * along + basis.up[0] * level,
        basis.across[1] * across + basis.along[1] * along + basis.up[1] * level,
        basis.across[2] * across + basis.along[2] * along + basis.up[2] * level,
    ]
}

/// The composite quad's six vertices (two triangles), just above the floor as Tau places it.
pub fn composite_vertices(frame: &GroundFrame, basis: GroundBasis) -> [[f32; 3]; 6] {
    let half = composite_half(frame);
    let level = frame.floor + 2e-5 * frame.diagonal;
    let corner = |u: f32, v: f32| ground_point(basis, frame.center[0] + u, frame.center[1] + v, level);
    let (a, b, c, d) = (
        corner(-half, -half),
        corner(half, -half),
        corner(half, half),
        corner(-half, half),
    );
    [a, b, c, a, c, d]
}

fn srgb_to_linear_channel(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(c: [f32; 3]) -> f32 {
    c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722
}

/// The composite's display-space hand-off to the linear framebuffer: `(darkens, alpha)` where
/// `darkens` selects the shadow colour over the light colour. `behind`, `target`, `shadow` and
/// `light` are display-sRGB colours.
pub fn composite_alpha(
    behind: [f32; 3],
    target: [f32; 3],
    shadow: [f32; 3],
    light: [f32; 3],
) -> (bool, f32) {
    let linear = |c: [f32; 3]| {
        [srgb_to_linear_channel(c[0]), srgb_to_linear_channel(c[1]), srgb_to_linear_channel(c[2])]
    };
    let behind_l = luminance(linear(behind));
    let target_l = luminance(linear(target));
    let shadow_l = luminance(linear(shadow));
    let light_l = luminance(linear(light));
    let darkens = target_l < behind_l;
    let alpha = if darkens {
        (behind_l - target_l) / (behind_l - shadow_l).max(1e-5)
    } else {
        (target_l - behind_l) / (light_l - behind_l).max(1e-5)
    };
    (darkens, alpha.clamp(0.0, 1.0))
}

/// Everything the viewer needs to draw one part's ground shadow and key light for a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundRender {
    pub frame: GroundFrame,
    pub basis: GroundBasis,
    pub tier: GroundTier,
    /// Elevation fade of the floor, 0..1.
    pub fade: f32,
    /// World eye position (perspective) or world direction toward the camera (orthographic).
    pub eye: [f32; 3],
    pub perspective: bool,
    /// Studio share handed to the key light.
    pub share: KeyShare,
    /// Whether the key light's shadow atlas is baked and shown.
    pub key_enabled: bool,
    pub key_extent: KeyExtent,
    pub key_fit: KeyAtlasFit,
    /// Composite quad's six world vertices.
    pub vertices: [[f32; 3]; 6],
    /// Dark-scheme floor-light halo width (`lightSigma`).
    pub sigma: f32,
}

/// Triangles above which the key shines unshadowed (Tau `selfShadowTriangleBudget`).
pub const SELF_SHADOW_TRIANGLE_BUDGET: usize = 2_000_000;

/// Resolve the ground frame, key-light fit and studio share for one frame.
///
/// `eye` is the world eye position for a perspective camera or the world direction toward the camera
/// for an orthographic one; `level` is the studio's intensity level (the theme scale).
#[allow(clippy::too_many_arguments)]
pub fn resolve_ground_render(
    bounds: GroundBounds,
    basis: GroundBasis,
    origin_level: f32,
    tier: GroundTier,
    eye: [f32; 3],
    eye_direction: [f32; 3],
    perspective: bool,
    triangles: usize,
    level: f32,
) -> Option<GroundRender> {
    let frame = resolve_ground_frame(bounds, basis, origin_level, tier, true)?;
    let center_world = ground_point(basis, frame.center[0], frame.center[1], frame.floor);
    let to_eye = if perspective {
        Some([eye[0] - center_world[0], eye[1] - center_world[1], eye[2] - center_world[2]])
    } else {
        None
    };
    let sine = camera_elevation_sine(eye_direction, to_eye, basis.up);
    let share = key_light_share(sine, level);
    let key_extent = widen_key_extent(&frame, basis, &[]);
    let (_, _, tile, _) = key_atlas_layout(tier);
    let key_fit = key_atlas_fit(key_extent, tile);
    Some(GroundRender {
        frame,
        basis,
        tier,
        fade: share.share,
        eye,
        perspective,
        share,
        key_enabled: triangles <= SELF_SHADOW_TRIANGLE_BUDGET,
        key_extent,
        key_fit,
        vertices: composite_vertices(&frame, basis),
        sigma: floor_light_sigma(&frame),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(actual: f32, expected: f32, tolerance: f32, what: &str) {
        assert!((actual - expected).abs() <= tolerance, "{what}: {actual} vs {expected}");
    }

    fn golden_bounds(footprint: f32, size_z: f32) -> GroundBounds {
        let along = ((2.0 * footprint).powi(2) - footprint * footprint).sqrt();
        GroundBounds {
            min: [-footprint * 0.5, -along * 0.5, 0.0],
            max: [footprint * 0.5, along * 0.5, size_z],
        }
    }

    #[test]
    fn golden_cutter_desktop_frame_matches_upstream() {
        // ground-golden.fixture.json: cutterDesktop (full tier).
        let frame = resolve_ground_frame(
            golden_bounds(64.767372, 24.249999),
            ground_basis(GroundUpAxis::Z),
            0.0,
            GroundTier::Full,
            false,
        )
        .expect("frame");
        assert_eq!(frame.samples, 64);
        approx(frame.diagonal, 131.7851, 1e-3, "D");
        approx(frame.footprint, 64.76737, 1e-3, "F");
        approx(frame.cone_degrees, 32.0, 1e-4, "cone");
        approx(frame.area_side, 198.7013, 1e-2, "side");
        approx(frame.blur_step, 0.00572, 5e-6, "blurStep");
        assert_eq!(frame.floor, 0.0);
        assert_eq!(frame.area_fade, 1.0);
        assert_eq!(frame.contact_fade, 1.0);
        // First/last golden shears and layers.
        let samples = ground_samples(frame.samples, frame.cone_degrees, false);
        let golden = [
            (-0.017636_f32, 0.045469_f32, 0.984615_f32),
            (-0.03073, -0.078846, 0.969231),
            (0.098186, 0.048345, 0.953846),
            (-0.124527, 0.036362, 0.938462),
        ];
        for (index, (across, along, layer)) in golden.into_iter().enumerate() {
            approx(samples[index][0], across, 2e-5, "shear across");
            approx(samples[index][1], along, 2e-5, "shear along");
            approx(samples[index][2], layer, 2e-5, "layer");
        }
        let last = samples[63];
        approx(last[0], -0.433285, 2e-5, "last shear across");
        approx(last[1], 0.445916, 2e-5, "last shear along");
        approx(last[2], 0.015385, 2e-5, "last layer");
    }

    #[test]
    fn golden_cutter_mobile_and_vase_frames_match_upstream() {
        // cutterMobile (coarse).
        let mobile = resolve_ground_frame(
            golden_bounds(64.767372, 24.249999),
            ground_basis(GroundUpAxis::Z),
            0.0,
            GroundTier::Coarse,
            false,
        )
        .unwrap();
        assert_eq!(mobile.samples, 48);
        approx(mobile.area_side, 198.7013, 1e-2, "mobile side");
        approx(mobile.blur_step, 0.006604, 5e-6, "mobile blurStep");
        assert_eq!(mobile.contact_resolution, 256);
        let samples = ground_samples(mobile.samples, mobile.cone_degrees, false);
        approx(samples[0][0], -0.02037, 2e-5, "mobile shear0 across");
        approx(samples[0][1], 0.052519, 2e-5, "mobile shear0 along");
        approx(samples[47][0], -0.0439, 2e-5, "mobile last across");
        approx(samples[47][1], 0.61916, 2e-5, "mobile last along");

        // vaseDesktop (full).
        let vase = resolve_ground_frame(
            golden_bounds(75.933725, 150.0),
            ground_basis(GroundUpAxis::Z),
            0.0,
            GroundTier::Full,
            false,
        )
        .unwrap();
        assert_eq!(vase.samples, 64);
        approx(vase.cone_degrees, 24.4941, 1e-3, "vase cone");
        approx(vase.area_side, 334.1084, 1e-2, "vase side");
        approx(vase.blur_step, 0.012, 1e-6, "vase blurStep clamped at max");
        let samples = ground_samples(vase.samples, vase.cone_degrees, false);
        approx(samples[0][0], -0.013567, 2e-5, "vase shear0 across");
        approx(samples[0][1], 0.03498, 2e-5, "vase shear0 along");
    }

    #[test]
    fn floor_stays_at_origin_when_floating_near_and_drops_when_far() {
        let basis = ground_basis(GroundUpAxis::Z);
        let near = resolve_ground_frame(
            GroundBounds { min: [-1.0, -1.0, 0.5], max: [1.0, 1.0, 2.5] },
            basis,
            0.0,
            GroundTier::Full,
            false,
        )
        .unwrap();
        let far = resolve_ground_frame(
            GroundBounds { min: [-1.0, -1.0, 50.0], max: [1.0, 1.0, 52.0] },
            basis,
            0.0,
            GroundTier::Full,
            false,
        )
        .unwrap();
        assert_eq!(near.floor, 0.0);
        assert_eq!(near.lift, 0.5);
        assert!(near.area_fade < 1.0);
        assert_eq!(far.floor, 50.0);
        assert_eq!(far.lift, 0.0);
    }

    #[test]
    fn basis_switches_axes_and_refuses_empty_bounds() {
        let frame = resolve_ground_frame(
            GroundBounds { min: [-1.0, 0.0, -3.0], max: [1.0, 4.0, 3.0] },
            ground_basis(GroundUpAxis::Y),
            0.0,
            GroundTier::Full,
            false,
        )
        .unwrap();
        assert_eq!(frame.floor, 0.0);
        assert_eq!(frame.height, 4.0);
        assert_eq!(frame.half_extents, [3.0, 1.0]);
        assert!(resolve_ground_frame(
            GroundBounds { min: [f32::INFINITY; 3], max: [f32::NEG_INFINITY; 3] },
            ground_basis(GroundUpAxis::Z),
            0.0,
            GroundTier::Full,
            false,
        )
        .is_none());
    }

    #[test]
    fn cone_is_clamped_and_elevation_fade_crosses_at_half() {
        assert_eq!(ground_cone_degrees(1.0, 300.0), 12.0);
        assert_eq!(ground_cone_degrees(100.0, 1.0), 32.0);
        assert_eq!(ground_elevation_fade(1.0), 1.0);
        assert_eq!(ground_elevation_fade(-0.5), 0.0);
        approx(ground_elevation_fade(0.0), 0.5, 1e-6, "fade at horizon");
    }

    #[test]
    fn key_samples_share_every_other_slot_and_widen_the_quad() {
        let samples = ground_samples(64, 30.0, true);
        let overhead = ground_samples(64, 30.0, false);
        let mut mean = [0.0_f32; 2];
        for index in (0..64).step_by(2) {
            // Even samples stay overhead; odd samples carry the key's shears.
            assert_eq!(samples[index], overhead[index]);
            assert_ne!(samples[index + 1], overhead[index + 1]);
            mean[0] += samples[index + 1][0] / 32.0;
            mean[1] += samples[index + 1][1] / 32.0;
        }
        let direction = key_light_direction();
        assert!((mean[0] / direction[0] - 1.0).abs() < 0.1, "{mean:?}");
        approx(mean[1].atan2(mean[0]), direction[1].atan2(direction[0]), 0.1, "mean azimuth");

        let bounds = GroundBounds { min: [-10.0, -10.0, 0.0], max: [10.0, 10.0, 40.0] };
        let basis = ground_basis(GroundUpAxis::Z);
        let with_key = resolve_ground_frame(bounds, basis, 0.0, GroundTier::Full, true).unwrap();
        let without_key = resolve_ground_frame(bounds, basis, 0.0, GroundTier::Full, false).unwrap();
        let reach = (direction[0].hypot(direction[1])) * 40.0;
        assert!(with_key.area_side * 0.5 > reach + 10.0);
        assert!(with_key.area_side > without_key.area_side);
    }

    #[test]
    fn key_atlas_fit_holds_every_shear_projection() {
        let basis = ground_basis(GroundUpAxis::Z);
        let bounds = GroundBounds { min: [-10.0, -10.0, 0.0], max: [10.0, 10.0, 40.0] };
        let frame = resolve_ground_frame(bounds, basis, 0.0, GroundTier::Full, true).unwrap();
        let extent = widen_key_extent(&frame, basis, &[]);
        let fit = key_atlas_fit(extent, profile::key_light::TILE_FULL);
        assert!(fit.size[0] > 0.0 && fit.size[1] > 0.0);
        for shear in key_light_shears(profile::key_light::SAMPLES) {
            for axis in 0..2 {
                let shift = -shear[axis] * extent.height;
                assert!(extent.center[axis] + shift >= fit.corner[axis]);
                assert!(extent.center[axis] + shift <= fit.corner[axis] + fit.size[axis]);
            }
        }
        let (cols, rows, tile, taps) = key_atlas_layout(GroundTier::Full);
        assert_eq!((cols, rows, tile, taps), (4, 3, 1024, 4));
        let (cols, rows, tile, taps) = key_atlas_layout(GroundTier::Coarse);
        assert_eq!((cols, rows, tile, taps), (4, 3, 512, 2));
        approx(fit.texel, fit.size[0].max(fit.size[1]) / 1024.0, 1e-6, "texel");
        // Widen includes extra bounds.
        let widened = widen_key_extent(
            &frame,
            basis,
            &[GroundBounds { min: [-50.0, -5.0, 0.0], max: [0.0, 5.0, 60.0] }],
        );
        assert!(widened.half_extents[0] > extent.half_extents[0]);
        assert_eq!(widened.height, 60.0);
    }

    #[test]
    fn key_light_share_transfers_light_from_the_studio() {
        let above = key_light_share(1.0, 1.0);
        assert_eq!(above.share, 1.0);
        approx(above.intensity, profile::key_light::INTENSITY, 1e-5, "key intensity");
        assert_eq!(above.headlamp, 0.0);
        approx(above.environment, profile::key_light::ENVIRONMENT, 1e-6, "environment share");
        let below = key_light_share(-1.0, 1.0);
        assert_eq!(below.intensity, 0.0);
        assert_eq!(below.headlamp, 1.0);
        assert_eq!(below.environment, 1.0);
        let dark_scale = key_light_share(1.0, 1.15);
        approx(dark_scale.intensity, profile::key_light::INTENSITY * 1.15, 1e-4, "theme scaled key");
        // Orthographic cameras use their view direction; perspective uses eye-to-center.
        let basis = ground_basis(GroundUpAxis::Z);
        let dir = key_light_world_direction(basis);
        let length = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
        approx(length, 1.0, 1e-6, "normalised key direction");
        approx(camera_elevation_sine([0.0, 0.0, 1.0], None, basis.up), 1.0, 1e-6, "ortho sine");
        approx(camera_elevation_sine([0.0, 0.0, 1.0], Some([1.0, 0.0, 0.0]), basis.up), 0.0, 1e-6, "persp sine");
    }

    #[test]
    fn blur_kernel_and_occlusion_follow_upstream() {
        let kernel = blur_kernel();
        assert_eq!(kernel[4], profile::ground::KERNEL[4]);
        assert_eq!(kernel[0], kernel[8]);
        assert_eq!(kernel[1], kernel[7]);
        let sum: f32 = kernel.iter().sum();
        approx(sum, 1.0, 1e-3, "kernel sum");
        // At the floor facing down, full strength; far away, none.
        let at_floor = ground_occlusion_factor(0.0, -1.0, 5.0, 0.3);
        approx(at_floor, 1.0 - 0.3, 1e-6, "occlusion at floor");
        let facing_up = ground_occlusion_factor(0.0, 1.0, 5.0, 0.3);
        approx(facing_up, 1.0 - 0.3 * 0.45, 1e-6, "occlusion facing up");
        approx(ground_occlusion_factor(100.0, -1.0, 5.0, 0.3), 1.0, 1e-6, "occlusion far");
    }

    #[test]
    fn composite_quad_and_alpha_handoff() {
        let basis = ground_basis(GroundUpAxis::Y);
        let frame = resolve_ground_frame(
            GroundBounds { min: [-10.0, 0.0, -10.0], max: [10.0, 20.0, 10.0] },
            basis,
            0.0,
            GroundTier::Coarse,
            true,
        )
        .unwrap();
        let sigma = floor_light_sigma(&frame);
        assert!(sigma > 0.0);
        let half = composite_half(&frame);
        assert!(half >= frame.area_side * 0.5);
        let vertices = composite_vertices(&frame, basis);
        assert_eq!(vertices.len(), 6);
        // Every vertex is above the floor by 2e-5 diagonals.
        for vertex in vertices {
            approx(dot(vertex, basis.up), frame.floor + 2e-5 * frame.diagonal, 1e-4, "quad level");
        }
        // A shadow that darkens hands the shadow colour and the alpha that lands on the target.
        let behind = [0.9_f32, 0.9, 0.9];
        let shadow = [0.1_f32, 0.13, 0.19];
        let light = [1.0_f32, 1.0, 1.0];
        let linear_lum = |c: [f32; 3]| {
            let lin = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055_f32).powf(2.4) };
            lin(c[0]) * 0.2126 + lin(c[1]) * 0.7152 + lin(c[2]) * 0.0722
        };
        let encode = |c: [f32; 3]| {
            let enc = |v: f32| if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
            [enc(c[0]), enc(c[1]), enc(c[2])]
        };
        let behind_l = linear_lum(behind);
        let shadow_l = linear_lum(shadow);
        let target_l = behind_l + (shadow_l - behind_l) * 0.4;
        let gray = [target_l, target_l, target_l];
        let target = encode(gray);
        let (darkens, alpha) = composite_alpha(behind, target, shadow, light);
        assert!(darkens);
        approx(alpha, 0.4, 1e-3, "darkening alpha");
        let light_l = linear_lum(light);
        let bright_l = behind_l + (light_l - behind_l) * 0.5;
        let brighter = encode([bright_l, bright_l, bright_l]);
        let (darkens, alpha) = composite_alpha(behind, brighter, shadow, light);
        assert!(!darkens);
        approx(alpha, 0.5, 1e-3, "lightening alpha");
        // Identical target needs no quad.
        assert_eq!(composite_alpha(behind, behind, shadow, light).1, 0.0);
    }
}
