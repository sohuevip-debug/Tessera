//! Tau viewer render profile, ported value-for-value from upstream.
//!
//! Source of truth (Tau `6b9cfc2f2b6532649c9c4aa35649d047288e6999`):
//! - `libs/types/src/constants/viewer-render-profile.constants.ts`
//! - `packages/viewer/src/graphics/three/stage-options.ts`
//! - `packages/viewer/src/graphics/three/post-processing-settings.ts`
//! - `packages/viewer/src/graphics/three/utils/lights.utils.ts`
//!
//! Every value here is an upstream literal, not a tuned guess. When upstream changes the profile, bump the
//! commit recorded in `docs/render-baseline.json` together with these constants.
//! The machine-readable copy lives in `docs/render-baseline.json`; a test keeps both in sync for the
//! fields mirrored there.

/// Final display transform of the viewer (`viewerRenderProfile.toneMapping`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToneMapping {
    Aces,
    Neutral,
    Linear,
    None,
}

/// `viewerRenderProfile.toneMapping`.
pub const TONE_MAPPING: ToneMapping = ToneMapping::Neutral;
/// `viewerRenderProfile.exposure`: linear exposure applied before tone mapping.
pub const EXPOSURE: f32 = 1.0;

/// `viewerRenderProfile.lighting.ambientIntensity` (Three.js units, flat ambient light).
pub const AMBIENT_INTENSITY: f32 = 0.1;
/// `viewerRenderProfile.lighting.environmentIntensity`.
pub const ENVIRONMENT_INTENSITY: f32 = 1.0;

/// `viewerRenderProfile.lighting.headlamp`: camera-relative directional key.
#[derive(Debug, Clone, Copy)]
pub struct Headlamp {
    pub intensity: f32,
    /// Offsets of the light and its target, as multiples of the scene radius, in camera axes
    /// (right, up, forward-away-from-camera).
    pub right_offset: f32,
    pub up_offset: f32,
    pub target_right_skew: f32,
    pub target_up_skew: f32,
    pub target_distance: f32,
}

pub const HEADLAMP: Headlamp = Headlamp {
    intensity: 1.5,
    right_offset: 2.0,
    up_offset: 2.0,
    target_right_skew: 0.0,
    target_up_skew: 0.0,
    target_distance: 2.0,
};

/// A backdrop gradient stop in display sRGB, `position` from top (0) to bottom (1).
#[derive(Debug, Clone, Copy)]
pub struct BackdropStop {
    pub color: u32,
    pub position: f32,
}

/// `viewerRenderProfile.backdrop.ditherAmplitude` (8-bit steps).
pub const BACKDROP_DITHER_AMPLITUDE: f32 = 1.0;

pub const BACKDROP_LIGHT: [BackdropStop; 2] = [
    BackdropStop { color: 0xfc_fc_fd, position: 0.0 },
    BackdropStop { color: 0xee_f0_f2, position: 1.0 },
];

pub const BACKDROP_DARK: [BackdropStop; 4] = [
    BackdropStop { color: 0x19_19_1c, position: 0.0 },
    BackdropStop { color: 0x1d_1e_21, position: 0.3 },
    BackdropStop { color: 0x2b_2c_31, position: 0.78 },
    BackdropStop { color: 0x2f_30_35, position: 1.0 },
];

/// Per-scheme factors (`viewerRenderProfile.colorSchemes`).
#[derive(Debug, Clone, Copy)]
pub struct ColorScheme {
    pub light_intensity_scale: f32,
    pub ambient_boost: f32,
    /// Characteristic-edge tint, sRGB hex.
    pub edge_color: u32,
}

pub const LIGHT_SCHEME: ColorScheme = ColorScheme {
    light_intensity_scale: 1.0,
    ambient_boost: 1.0,
    edge_color: 0x00_00_00,
};

pub const DARK_SCHEME: ColorScheme = ColorScheme {
    light_intensity_scale: 1.0,
    ambient_boost: 1.15,
    edge_color: 0x86_86_86,
};

pub fn scheme(dark: bool) -> ColorScheme {
    if dark {
        DARK_SCHEME
    } else {
        LIGHT_SCHEME
    }
}

/// `viewerRenderProfile.edges.lineWidthCssPixels`.
pub const EDGE_LINE_WIDTH_CSS_PIXELS: f32 = 1.0;
/// `gltfEdgeSelectedColor` / `gltfEdgeHoverColor`: selected and hovered component edges (light yellow,
/// both schemes).
pub const EDGE_SELECTED_COLOR: u32 = 0xff_d5_4a;

/// `defaultStageOptions.fitMargin`.
pub const STAGE_FIT_MARGIN: f32 = 0.1;
/// `defaultStageOptions.rotation.side` (radians): camera turned 45 degrees to the side.
pub const STAGE_ROTATION_SIDE: f32 = -std::f32::consts::FRAC_PI_4;
/// `defaultStageOptions.rotation.vertical` (radians): camera turned 30 degrees upwards.
pub const STAGE_ROTATION_VERTICAL: f32 = std::f32::consts::FRAC_PI_6;

/// `viewerRenderProfile.ambientOcclusion` — GTAO pass, denoise and radius resolution (`ao.rs`).
pub mod ambient_occlusion {
    pub const INTENSITY: f32 = 0.75;
    pub const DISTANCE_FALLOFF: f32 = 0.5;
    pub const RADIUS_MODEL_FRACTION: f32 = 0.04;
    pub const RADIUS_VIEWPORT_FRACTION: f32 = 0.01;
    pub const RADIUS_MINIMUM_DEVICE_PIXELS: f32 = 4.0;
    pub const RADIUS_MAXIMUM_VIEWPORT_FRACTION: f32 = 0.04;
    pub const FALLOFF_END_RATIO: f32 = 22.0;
    pub const FALLOFF_RANGE: f32 = 0.8;
    pub const DENOISE_DEPTH_TOLERANCE: f32 = 0.1;
    pub const SAMPLES: u32 = 16;
    pub const RESOLUTION_SCALE: f32 = 0.5;
}

/// GTAO `ao-denoise.ts` constants: deterministic joint bilateral reconstruction and grazing fade.
pub mod ao_denoise {
    /// `|N·V|` below which AO fades out (about 1.7° to 7° from edge-on).
    pub const GRAZING_FADE: [f32; 2] = [0.03, 0.12];
    /// 5x5 stencil, keeping the 13 taps where `(x + y) % 2 == 0`.
    pub const STENCIL_RADIUS: i32 = 2;
    /// Normal agreement exponent (`pow(max(dot(center, neighbour), 0), 8)`).
    pub const NORMAL_POWER: f32 = 8.0;
    /// Floor on the accumulated weight before dividing.
    pub const WEIGHT_EPSILON: f32 = 0.0001;
    /// Normal agreement exponent for the 2x2 upsample reconstruction.
    pub const UPSAMPLE_NORMAL_POWER: f32 = 8.0;
}

/// `createViewportFxaa` (`fxaa.ts`) constants: linear tone-mapped input, Rec.709 luminance.
pub mod fxaa {
    pub const SEARCH_STEPS: u32 = 6;
    pub const EDGE_THRESHOLD_MIN: f32 = 0.0312;
    pub const EDGE_THRESHOLD_SCALE: f32 = 0.125;
    pub const SUBPIXEL_QUALITY: f32 = 0.75;
    pub const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
}

/// `viewerRenderProfile.ground` — soft ground shadow and floor light; not yet drawn by Tessera.
pub mod ground {
    pub const FLOOR_GROUNDED_TOLERANCE: f32 = 0.002;
    pub const FLOOR_FLOAT_TOLERANCE: f32 = 0.5;
    pub const CONE_FOOTPRINT_FACTOR: f32 = 0.9;
    pub const CONE_MIN_DEGREES: f32 = 12.0;
    pub const CONE_MAX_DEGREES: f32 = 32.0;
    pub const SAMPLES_FULL: u32 = 64;
    pub const SAMPLES_COARSE: u32 = 48;
    pub const SAMPLES_PHASE: f32 = 0.37;
    pub const SAMPLES_GOLDEN_ANGLE: f32 = 2.39996;
    pub const CUT_BELOW_FLOOR: f32 = 1e-4;
    pub const AREA_RESOLUTION: u32 = 512;
    pub const AREA_MARGIN: f32 = 0.3;
    pub const AREA_MAX_HALF: f32 = 6.0;
    pub const AREA_BLUR_FACTOR: f32 = 0.6;
    pub const AREA_BLUR_MIN: f32 = 0.003;
    pub const AREA_BLUR_MAX: f32 = 0.012;
    pub const AREA_LIFT_FACTOR: f32 = 1.5;
    pub const AREA_LIFT_FLOOR: f32 = 0.25;
    pub const CONTACT_RESOLUTION_FULL: u32 = 512;
    pub const CONTACT_RESOLUTION_COARSE: u32 = 256;
    pub const CONTACT_SIDE: f32 = 3.6;
    pub const CONTACT_NEAR_OFFSET: f32 = 0.004;
    pub const CONTACT_RANGE: f32 = 0.064;
    pub const CONTACT_BLUR_FULL: f32 = 0.012;
    pub const CONTACT_BLUR_COARSE: f32 = 0.015;
    pub const CONTACT_FADE_LIFT: f32 = 0.06;
    pub const KERNEL: [f32; 5] = [0.051, 0.0918, 0.12245, 0.1531, 0.1633];
    pub const EDGE_FADE: f32 = 0.85;
    pub const ELEVATION_FADE: f32 = 4.0;
    pub const GRAZING_FADE_SHADOW: [f32; 2] = [0.03, 0.2];
    pub const GRAZING_FADE_LIGHT: [f32; 2] = [0.08, 0.5];
    pub const OCCLUSION_STRENGTH: f32 = 0.3;
    pub const OCCLUSION_FALLOFF: f32 = 0.05;
    pub const OCCLUSION_UPWARD: f32 = 0.45;
    /// Light scheme: `color`, `areaOpacity`, `areaGamma`, `contactOpacity`.
    pub const LIGHT_COLOR: u32 = 0x1b_22_30;
    pub const LIGHT_AREA_OPACITY: f32 = 0.5;
    pub const LIGHT_AREA_GAMMA: f32 = 1.0;
    pub const LIGHT_CONTACT_OPACITY: f32 = 0.55;
    /// Dark scheme.
    pub const DARK_COLOR: u32 = 0x00_00_00;
    pub const DARK_AREA_OPACITY: f32 = 0.9;
    pub const DARK_AREA_GAMMA: f32 = 0.75;
    pub const DARK_CONTACT_OPACITY: f32 = 0.95;
    pub const DARK_FLOOR_LIGHT_COLOR: u32 = 0xe6_ea_f5;
    pub const DARK_FLOOR_LIGHT_OPACITY: f32 = 0.12;
    pub const DARK_FLOOR_LIGHT_FALLOFF: f32 = 1.8;
    pub const DARK_FLOOR_LIGHT_MIN_FALLOFF: f32 = 0.3;
    pub const DARK_FLOOR_LIGHT_EXTENT: f32 = 3.3;
}

/// `viewerRenderProfile.lighting.key` — the world-fixed soft key light that casts ground/self shadows.
/// Recorded for the shadow pass; not yet drawn by Tessera.
pub mod key_light {
    pub const AZIMUTH_DEGREES: f32 = 165.0;
    pub const ELEVATION_DEGREES: f32 = 50.0;
    pub const CONE_DEGREES: f32 = 10.0;
    pub const INTENSITY: f32 = 5.8;
    pub const ENVIRONMENT: f32 = 0.55;
    pub const SAMPLES: u32 = 12;
    pub const TILE_FULL: u32 = 1024;
    pub const TILE_COARSE: u32 = 512;
    pub const TAPS_FULL: u32 = 4;
    pub const TAPS_COARSE: u32 = 2;
    pub const BIAS: f32 = 0.5;
    pub const SOFT: f32 = 1.0;
    pub const WALL_OFFSET: f32 = 1.0;
    pub const FILTER: f32 = 1.0;
}

/// `emission.lights.maxLights` — most derived emitter lights a floor pool draws.
pub const MAX_EMITTER_LIGHTS: u32 = 4;

/// `presentations.lightsOn.floorPool` — the additive floor light pool under "lights on".
pub mod floor_pool {
    pub const EXPOSURE: f32 = 0.25;
    pub const STRENGTH_LIGHT: f32 = 0.12;
    pub const STRENGTH_DARK: f32 = 0.35;
    pub const EXTENT: f32 = 1.2;
}

/// Environment cubemap resolution by device class (`lighting.environmentResolution`).
pub const ENVIRONMENT_RESOLUTION_DEFAULT: u32 = 512;
pub const ENVIRONMENT_RESOLUTION_COARSE_POINTER: u32 = 256;
pub const ENVIRONMENT_RESOLUTION_SOFTWARE: u32 = 64;

/// The analytic softbox studio (`viewerRenderProfile.lighting.softbox`): a graded surround and seven
/// feathered cards, in view space.
#[derive(Debug, Clone, Copy)]
pub struct SoftboxCard {
    pub direction: [f32; 3],
    /// Angular width and height in degrees.
    pub size: [f32; 2],
    pub radiance: f32,
    pub roundness: f32,
    pub feather_degrees: f32,
    pub roll_degrees: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct SoftboxSurround {
    pub zenith: f32,
    pub horizon: f32,
    pub nadir: f32,
}

pub const SOFTBOX_SURROUND: SoftboxSurround = SoftboxSurround {
    zenith: 0.25,
    horizon: 0.45,
    nadir: 0.12,
};

pub const SOFTBOX_CARDS: [SoftboxCard; 7] = [
    SoftboxCard { direction: [0.47, 0.574, 0.671], size: [20.0, 24.0], radiance: 40.0, roundness: 0.2, feather_degrees: 1.5, roll_degrees: 0.0 },
    SoftboxCard { direction: [-0.824, 0.309, 0.476], size: [4.0, 40.0], radiance: 24.0, roundness: 1.0, feather_degrees: 1.0, roll_degrees: 0.0 },
    SoftboxCard { direction: [0.925, 0.342, -0.163], size: [20.0, 30.0], radiance: 6.0, roundness: 0.2, feather_degrees: 2.0, roll_degrees: 0.0 },
    SoftboxCard { direction: [0.0, 0.966, 0.259], size: [40.0, 30.0], radiance: 2.5, roundness: 0.2, feather_degrees: 4.0, roll_degrees: 0.0 },
    SoftboxCard { direction: [-0.47, 0.342, -0.814], size: [3.0, 36.0], radiance: 10.0, roundness: 1.0, feather_degrees: 1.0, roll_degrees: 0.0 },
    SoftboxCard { direction: [0.47, 0.342, -0.814], size: [3.0, 36.0], radiance: 10.0, roundness: 1.0, feather_degrees: 1.0, roll_degrees: 0.0 },
    SoftboxCard { direction: [0.0, -1.0, 0.0], size: [38.0, 56.0], radiance: 2.85, roundness: 0.3, feather_degrees: 6.0, roll_degrees: 0.0 },
];

/// Tau's B-Rep face-table defaults for a face with no authored material.
///
/// Source: `packages/viewer/src/graphics/three/materials/brep-table-wgsl.ts` — `tau_brep_color`
/// returns linear grey `(0.7, 0.7, 0.7, 1)` and `tau_brep_surface` returns `(0.5, 0.0)` when a face
/// has no material entry. `tessera_geometry::FaceMaterial::DEFAULT` carries the same values; a test
/// keeps them equal.
pub const DEFAULT_MATERIAL: Material = Material {
    base_color: [0.7, 0.7, 0.7],
    roughness: 0.5,
    metalness: 0.0,
};

#[derive(Debug, Clone, Copy)]
pub struct Material {
    /// Linear base colour.
    pub base_color: [f32; 3],
    pub roughness: f32,
    pub metalness: f32,
}

/// Convert an sRGB hex colour to linear RGB (`0..1`).
pub fn srgb_hex_to_linear(hex: u32) -> [f32; 3] {
    let channel = |shift: u32| {
        let c = ((hex >> shift) & 0xff) as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    [channel(16), channel(8), channel(0)]
}

/// Convert an sRGB hex colour to display sRGB floats (`0..1`), without linearisation.
pub fn srgb_hex_to_display(hex: u32) -> [f32; 3] {
    let channel = |shift: u32| ((hex >> shift) & 0xff) as f32 / 255.0;
    [channel(16), channel(8), channel(0)]
}

/// The view-space direction from the subject toward the camera-relative headlamp.
///
/// The lamp sits `right_offset` and `up_offset` scene radii off the camera and aims `target_distance`
/// radii ahead of it; in view space (+x right, +y up, +z toward the viewer) that is the direction from
/// the target to the lamp.
pub fn headlamp_view_direction() -> [f32; 3] {
    let h = HEADLAMP;
    let v = [
        h.right_offset - h.target_right_skew,
        h.up_offset - h.target_up_skew,
        h.target_distance,
    ];
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / len, v[1] / len, v[2] / len]
}

/// Backdrop gradient colour in display sRGB at `t` (0 top .. 1 bottom).
pub fn backdrop_color(dark: bool, t: f32) -> [f32; 3] {
    let stops: &[BackdropStop] = if dark { &BACKDROP_DARK } else { &BACKDROP_LIGHT };
    let t = t.clamp(0.0, 1.0);
    let mut result = srgb_hex_to_display(stops[0].color);
    for pair in stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if t >= a.position {
            let span = (b.position - a.position).max(f32::EPSILON);
            let f = ((t - a.position) / span).clamp(0.0, 1.0);
            let ca = srgb_hex_to_display(a.color);
            let cb = srgb_hex_to_display(b.color);
            result = [
                ca[0] + (cb[0] - ca[0]) * f,
                ca[1] + (cb[1] - ca[1]) * f,
                ca[2] + (cb[2] - ca[2]) * f,
            ];
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_matches_upstream_literals() {
        assert_eq!(TONE_MAPPING, ToneMapping::Neutral);
        assert_eq!(EXPOSURE, 1.0);
        assert_eq!(AMBIENT_INTENSITY, 0.1);
        assert_eq!(ENVIRONMENT_INTENSITY, 1.0);
        assert_eq!(HEADLAMP.intensity, 1.5);
        assert_eq!(SOFTBOX_CARDS.len(), 7);
        assert_eq!(SOFTBOX_SURROUND.zenith, 0.25);
        assert_eq!(DARK_SCHEME.ambient_boost, 1.15);
        assert_eq!(DARK_SCHEME.edge_color, 0x868686);
        assert_eq!(LIGHT_SCHEME.edge_color, 0x000000);
        assert_eq!(STAGE_FIT_MARGIN, 0.1);
        assert_eq!(EDGE_SELECTED_COLOR, 0xff_d5_4a);
        assert_eq!(fxaa::SEARCH_STEPS, 6);
        assert_eq!(fxaa::SUBPIXEL_QUALITY, 0.75);
        assert_eq!(ao_denoise::GRAZING_FADE, [0.03, 0.12]);
        assert_eq!(ao_denoise::STENCIL_RADIUS, 2);
    }

    #[test]
    fn headlamp_direction_is_normalised_view_space_diagonal() {
        let d = headlamp_view_direction();
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        assert!((len - 1.0).abs() < 1e-6);
        let expected = 1.0 / 3.0_f32.sqrt();
        for c in d {
            assert!((c - expected).abs() < 1e-6, "{d:?}");
        }
    }

    #[test]
    fn backdrop_interpolates_stops() {
        let top = backdrop_color(false, 0.0);
        assert!((top[0] - 0xfc as f32 / 255.0).abs() < 1e-5);
        let bottom = backdrop_color(false, 1.0);
        assert!((bottom[0] - 0xee as f32 / 255.0).abs() < 1e-5);
        // Dark scheme has a stop at 0.78: just below it the colour is still the 0.3 stop.
        let dark = backdrop_color(true, 0.3);
        assert!((dark[1] - 0x1e as f32 / 255.0).abs() < 1e-5);
    }

    #[test]
    fn default_material_matches_face_material_default() {
        let face = tessera_geometry::FaceMaterial::DEFAULT;
        assert_eq!(DEFAULT_MATERIAL.base_color, face.base_color);
        assert_eq!(DEFAULT_MATERIAL.roughness, face.roughness);
        assert_eq!(DEFAULT_MATERIAL.metalness, face.metalness);
        assert_eq!(DEFAULT_MATERIAL.base_color, [0.7, 0.7, 0.7]);
        assert_eq!(DEFAULT_MATERIAL.roughness, 0.5);
        assert_eq!(DEFAULT_MATERIAL.metalness, 0.0);
    }

    #[test]
    fn srgb_conversion_endpoints() {
        assert_eq!(srgb_hex_to_linear(0x00_00_00), [0.0, 0.0, 0.0]);
        let white = srgb_hex_to_linear(0xff_ff_ff);
        assert!(white.iter().all(|c| (*c - 1.0).abs() < 1e-6));
    }

    #[test]
    fn render_baseline_json_matches_profile() {
        let baseline: serde_json::Value =
            serde_json::from_str(include_str!("../../../docs/render-baseline.json")).expect("baseline json parses");
        let f = |v: &serde_json::Value| v.as_f64().expect("number") as f32;
        let hex = |v: &serde_json::Value| {
            u32::from_str_radix(v.as_str().expect("hex colour").trim_start_matches('#'), 16).expect("hex colour")
        };
        assert_eq!(baseline["upstream"]["tauCommit"].as_str(), Some("6b9cfc2f2b6532649c9c4aa35649d047288e6999"));
        let profile = &baseline["profile"];
        assert_eq!(profile["toneMapping"].as_str(), Some("neutral"));
        assert_eq!(TONE_MAPPING, ToneMapping::Neutral);
        assert_eq!(f(&profile["exposure"]), EXPOSURE);

        let lighting = &profile["lighting"];
        assert_eq!(f(&lighting["ambientIntensity"]), AMBIENT_INTENSITY);
        assert_eq!(f(&lighting["environmentIntensity"]), ENVIRONMENT_INTENSITY);
        let headlamp = &lighting["headlamp"];
        assert_eq!(f(&headlamp["intensity"]), HEADLAMP.intensity);
        assert_eq!(f(&headlamp["rightOffset"]), HEADLAMP.right_offset);
        assert_eq!(f(&headlamp["upOffset"]), HEADLAMP.up_offset);
        assert_eq!(f(&headlamp["targetRightSkew"]), HEADLAMP.target_right_skew);
        assert_eq!(f(&headlamp["targetUpSkew"]), HEADLAMP.target_up_skew);
        assert_eq!(f(&headlamp["targetDistance"]), HEADLAMP.target_distance);
        let resolution = &lighting["environmentResolution"];
        assert_eq!(resolution["default"].as_u64(), Some(ENVIRONMENT_RESOLUTION_DEFAULT as u64));
        assert_eq!(resolution["coarsePointer"].as_u64(), Some(ENVIRONMENT_RESOLUTION_COARSE_POINTER as u64));
        assert_eq!(resolution["software"].as_u64(), Some(ENVIRONMENT_RESOLUTION_SOFTWARE as u64));

        let backdrop = &profile["backdrop"];
        assert_eq!(f(&backdrop["ditherAmplitude"]), BACKDROP_DITHER_AMPLITUDE);
        for (key, stops) in [("light", &BACKDROP_LIGHT[..]), ("dark", &BACKDROP_DARK[..])] {
            let list = backdrop[key].as_array().expect("stops");
            assert_eq!(list.len(), stops.len(), "{key}");
            for (entry, stop) in list.iter().zip(stops) {
                assert_eq!(hex(&entry["color"]), stop.color, "{key}");
                assert_eq!(f(&entry["position"]), stop.position, "{key}");
            }
        }
        for (key, scheme_value) in [("light", LIGHT_SCHEME), ("dark", DARK_SCHEME)] {
            let scheme = &profile["colorSchemes"][key];
            assert_eq!(f(&scheme["lightIntensityScale"]), scheme_value.light_intensity_scale, "{key}");
            assert_eq!(f(&scheme["ambientBoost"]), scheme_value.ambient_boost, "{key}");
            assert_eq!(hex(&scheme["edgeColor"]), scheme_value.edge_color, "{key}");
        }
        assert_eq!(f(&profile["edges"]["lineWidthCssPixels"]), EDGE_LINE_WIDTH_CSS_PIXELS);
        let stage = &profile["stage"];
        assert_eq!(f(&stage["fitMargin"]), STAGE_FIT_MARGIN);
        assert!((f(&stage["rotation"]["side"]) - STAGE_ROTATION_SIDE).abs() < 1e-6);
        assert!((f(&stage["rotation"]["vertical"]) - STAGE_ROTATION_VERTICAL).abs() < 1e-6);

        let softbox = &lighting["softbox"];
        assert_eq!(f(&softbox["surround"]["zenith"]), SOFTBOX_SURROUND.zenith);
        assert_eq!(f(&softbox["surround"]["horizon"]), SOFTBOX_SURROUND.horizon);
        assert_eq!(f(&softbox["surround"]["nadir"]), SOFTBOX_SURROUND.nadir);
        let cards = softbox["cards"].as_array().expect("cards");
        assert_eq!(cards.len(), SOFTBOX_CARDS.len());
        for (entry, card) in cards.iter().zip(SOFTBOX_CARDS.iter()) {
            for axis in 0..3 {
                assert_eq!(f(&entry["direction"][axis]), card.direction[axis]);
            }
            assert_eq!(f(&entry["size"][0]), card.size[0]);
            assert_eq!(f(&entry["size"][1]), card.size[1]);
            assert_eq!(f(&entry["radiance"]), card.radiance);
            assert_eq!(f(&entry["roundness"]), card.roundness);
            assert_eq!(f(&entry["featherDegrees"]), card.feather_degrees);
            assert_eq!(f(&entry["rollDegrees"]), card.roll_degrees);
        }

        let key = &lighting["key"];
        assert_eq!(f(&key["azimuthDegrees"]), key_light::AZIMUTH_DEGREES);
        assert_eq!(f(&key["elevationDegrees"]), key_light::ELEVATION_DEGREES);
        assert_eq!(f(&key["coneDegrees"]), key_light::CONE_DEGREES);
        assert_eq!(f(&key["intensity"]), key_light::INTENSITY);
        assert_eq!(f(&key["environment"]), key_light::ENVIRONMENT);
        assert_eq!(key["samples"].as_u64(), Some(key_light::SAMPLES as u64));
        assert_eq!(key["tileFull"].as_u64(), Some(key_light::TILE_FULL as u64));
        assert_eq!(key["tileCoarse"].as_u64(), Some(key_light::TILE_COARSE as u64));
        assert_eq!(key["tapsFull"].as_u64(), Some(key_light::TAPS_FULL as u64));
        assert_eq!(key["tapsCoarse"].as_u64(), Some(key_light::TAPS_COARSE as u64));
        assert_eq!(f(&key["bias"]), key_light::BIAS);
        assert_eq!(f(&key["soft"]), key_light::SOFT);
        assert_eq!(f(&key["wallOffset"]), key_light::WALL_OFFSET);
        assert_eq!(f(&key["filter"]), key_light::FILTER);

        let ao = &profile["ambientOcclusion"];
        let emission = &profile["emission"];
        assert_eq!(emission["maxLights"].as_u64(), Some(MAX_EMITTER_LIGHTS as u64));
        let pool = &profile["presentations"]["lightsOn"]["floorPool"];
        assert_eq!(f(&pool["exposure"]), floor_pool::EXPOSURE);
        assert_eq!(f(&pool["strength"]["light"]), floor_pool::STRENGTH_LIGHT);
        assert_eq!(f(&pool["strength"]["dark"]), floor_pool::STRENGTH_DARK);
        assert_eq!(f(&pool["extent"]), floor_pool::EXTENT);
        assert_eq!(f(&ao["intensity"]), ambient_occlusion::INTENSITY);
        assert_eq!(f(&ao["distanceFalloff"]), ambient_occlusion::DISTANCE_FALLOFF);
        assert_eq!(f(&ao["radius"]["modelFraction"]), ambient_occlusion::RADIUS_MODEL_FRACTION);
        assert_eq!(f(&ao["radius"]["viewportFraction"]), ambient_occlusion::RADIUS_VIEWPORT_FRACTION);
        assert_eq!(f(&ao["radius"]["minimumDevicePixels"]), ambient_occlusion::RADIUS_MINIMUM_DEVICE_PIXELS);
        assert_eq!(f(&ao["radius"]["maximumViewportFraction"]), ambient_occlusion::RADIUS_MAXIMUM_VIEWPORT_FRACTION);
        assert_eq!(f(&ao["falloffEndRatio"]), ambient_occlusion::FALLOFF_END_RATIO);
        assert_eq!(f(&ao["falloffRange"]), ambient_occlusion::FALLOFF_RANGE);
        assert_eq!(f(&ao["denoiseDepthTolerance"]), ambient_occlusion::DENOISE_DEPTH_TOLERANCE);
        assert_eq!(ao["samples"].as_u64(), Some(ambient_occlusion::SAMPLES as u64));
        assert_eq!(f(&ao["resolutionScale"]), ambient_occlusion::RESOLUTION_SCALE);

        let material = &profile["material"]["default"];
        for axis in 0..3 {
            assert_eq!(f(&material["colorLinear"][axis]), DEFAULT_MATERIAL.base_color[axis]);
        }
        assert_eq!(f(&material["roughness"]), DEFAULT_MATERIAL.roughness);
        assert_eq!(f(&material["metalness"]), DEFAULT_MATERIAL.metalness);

        let ground = &profile["ground"];
        assert_eq!(f(&ground["floorGroundedTolerance"]), ground::FLOOR_GROUNDED_TOLERANCE);
        assert_eq!(f(&ground["floorFloatTolerance"]), ground::FLOOR_FLOAT_TOLERANCE);
        assert_eq!(f(&ground["coneFootprintFactor"]), ground::CONE_FOOTPRINT_FACTOR);
        assert_eq!(f(&ground["coneMinDegrees"]), ground::CONE_MIN_DEGREES);
        assert_eq!(f(&ground["coneMaxDegrees"]), ground::CONE_MAX_DEGREES);
        assert_eq!(ground["samplesFull"].as_u64(), Some(ground::SAMPLES_FULL as u64));
        assert_eq!(ground["samplesCoarse"].as_u64(), Some(ground::SAMPLES_COARSE as u64));
        assert_eq!(f(&ground["samplesPhase"]), ground::SAMPLES_PHASE);
        assert_eq!(f(&ground["samplesGoldenAngle"]), ground::SAMPLES_GOLDEN_ANGLE);
        assert_eq!(f(&ground["cutBelowFloor"]), ground::CUT_BELOW_FLOOR);
        let area = &ground["area"];
        assert_eq!(area["resolution"].as_u64(), Some(ground::AREA_RESOLUTION as u64));
        assert_eq!(f(&area["margin"]), ground::AREA_MARGIN);
        assert_eq!(f(&area["maxHalf"]), ground::AREA_MAX_HALF);
        assert_eq!(f(&area["blurFactor"]), ground::AREA_BLUR_FACTOR);
        assert_eq!(f(&area["blurMin"]), ground::AREA_BLUR_MIN);
        assert_eq!(f(&area["blurMax"]), ground::AREA_BLUR_MAX);
        assert_eq!(f(&area["liftFactor"]), ground::AREA_LIFT_FACTOR);
        assert_eq!(f(&area["liftFloor"]), ground::AREA_LIFT_FLOOR);
        let contact = &ground["contact"];
        assert_eq!(contact["resolutionFull"].as_u64(), Some(ground::CONTACT_RESOLUTION_FULL as u64));
        assert_eq!(contact["resolutionCoarse"].as_u64(), Some(ground::CONTACT_RESOLUTION_COARSE as u64));
        assert_eq!(f(&contact["side"]), ground::CONTACT_SIDE);
        assert_eq!(f(&contact["nearOffset"]), ground::CONTACT_NEAR_OFFSET);
        assert_eq!(f(&contact["range"]), ground::CONTACT_RANGE);
        assert_eq!(f(&contact["blurFull"]), ground::CONTACT_BLUR_FULL);
        assert_eq!(f(&contact["blurCoarse"]), ground::CONTACT_BLUR_COARSE);
        assert_eq!(f(&contact["fadeLift"]), ground::CONTACT_FADE_LIFT);
        for (i, expected) in ground::KERNEL.iter().enumerate() {
            assert_eq!(f(&ground["kernel"][i]), *expected);
        }
        assert_eq!(f(&ground["edgeFade"]), ground::EDGE_FADE);
        assert_eq!(f(&ground["elevationFade"]), ground::ELEVATION_FADE);
        for i in 0..2 {
            assert_eq!(f(&ground["grazingFadeShadow"][i]), ground::GRAZING_FADE_SHADOW[i]);
            assert_eq!(f(&ground["grazingFadeLight"][i]), ground::GRAZING_FADE_LIGHT[i]);
        }
        assert_eq!(f(&ground["occlusionStrength"]), ground::OCCLUSION_STRENGTH);
        assert_eq!(f(&ground["occlusionFalloff"]), ground::OCCLUSION_FALLOFF);
        assert_eq!(f(&ground["occlusionUpward"]), ground::OCCLUSION_UPWARD);
        assert_eq!(hex(&ground["light"]["color"]), ground::LIGHT_COLOR);
        assert_eq!(f(&ground["light"]["areaOpacity"]), ground::LIGHT_AREA_OPACITY);
        assert_eq!(f(&ground["light"]["areaGamma"]), ground::LIGHT_AREA_GAMMA);
        assert_eq!(f(&ground["light"]["contactOpacity"]), ground::LIGHT_CONTACT_OPACITY);
        assert_eq!(hex(&ground["dark"]["color"]), ground::DARK_COLOR);
        assert_eq!(f(&ground["dark"]["areaOpacity"]), ground::DARK_AREA_OPACITY);
        assert_eq!(f(&ground["dark"]["areaGamma"]), ground::DARK_AREA_GAMMA);
        assert_eq!(f(&ground["dark"]["contactOpacity"]), ground::DARK_CONTACT_OPACITY);
        let floor_light = &ground["dark"]["floorLight"];
        assert_eq!(hex(&floor_light["color"]), ground::DARK_FLOOR_LIGHT_COLOR);
        assert_eq!(f(&floor_light["opacity"]), ground::DARK_FLOOR_LIGHT_OPACITY);
        assert_eq!(f(&floor_light["falloff"]), ground::DARK_FLOOR_LIGHT_FALLOFF);
        assert_eq!(f(&floor_light["minFalloff"]), ground::DARK_FLOOR_LIGHT_MIN_FALLOFF);
        assert_eq!(f(&floor_light["extent"]), ground::DARK_FLOOR_LIGHT_EXTENT);
    }
}
