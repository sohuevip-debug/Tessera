//! Display transform: Tau's tone mapping (`neutral`, exposure 1) and sRGB encoding.
//!
//! The `Neutral` operator is the Khronos PBR Neutral tone mapper as implemented by Three.js
//! (`NeutralToneMapping`), which is what Tau's WebGL `ToneMappingMode.NEUTRAL` and WebGPU node
//! pipeline run. Ported formula-for-formula so the CPU tests and the WGSL copy agree.

/// Linear exposure applied before tone mapping (`viewerRenderProfile.exposure`).
pub const DEFAULT_EXPOSURE: f32 = 1.0;

/// Khronos PBR Neutral tone mapping on linear RGB, with exposure applied first.
pub fn neutral(mut color: [f32; 3], exposure: f32) -> [f32; 3] {
    const START_COMPRESSION: f32 = 0.8 - 0.04;
    const DESATURATION: f32 = 0.15;
    for c in &mut color {
        *c *= exposure;
    }
    let x = color[0].min(color[1]).min(color[2]);
    let offset = if x < 0.08 { x - 6.25 * x * x } else { 0.04 };
    for c in &mut color {
        *c -= offset;
    }
    let peak = color[0].max(color[1]).max(color[2]);
    if peak < START_COMPRESSION {
        return color;
    }
    let d = 1.0 - START_COMPRESSION;
    let new_peak = 1.0 - d * d / (peak + d - START_COMPRESSION);
    for c in &mut color {
        *c *= new_peak / peak;
    }
    let g = 1.0 - 1.0 / (DESATURATION * (peak - new_peak) + 1.0);
    [
        color[0] + (new_peak - color[0]) * g,
        color[1] + (new_peak - color[1]) * g,
        color[2] + (new_peak - color[2]) * g,
    ]
}

/// Linear to sRGB transfer function for one channel.
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// sRGB to linear transfer function for one channel.
pub fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Tone map linear radiance and encode to display sRGB (what a non-sRGB target receives).
pub fn encode_display(linear: [f32; 3], exposure: f32) -> [f32; 3] {
    let mapped = neutral(linear, exposure);
    mapped.map(linear_to_srgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3], eps: f32) {
        for i in 0..3 {
            assert!((a[i] - b[i]).abs() <= eps, "{a:?} vs {b:?}");
        }
    }

    /// Expected values from a Python port of Three.js `NeutralToneMapping`.
    #[test]
    fn neutral_matches_reference() {
        close(neutral([0.5, 0.5, 0.5], 1.0), [0.46, 0.46, 0.46], 1e-6);
        close(neutral([1.0, 1.0, 1.0], 1.0), [0.869091, 0.869091, 0.869091], 1e-5);
        close(neutral([0.9, 0.2, 0.05], 1.0), [0.833345, 0.162696, 0.018985], 1e-5);
        close(neutral([4.0, 2.0, 0.5], 1.0), [0.983256, 0.639951, 0.382473], 1e-5);
        close(neutral([0.04, 0.04, 0.04], 1.0), [0.01, 0.01, 0.01], 1e-6);
        close(neutral([0.5, 0.5, 0.5], 2.0), [0.869091, 0.869091, 0.869091], 1e-5);
    }

    #[test]
    fn output_stays_bounded_for_extreme_radiance() {
        let mapped = neutral([1000.0, 500.0, 100.0], 1.0);
        assert!(mapped.iter().all(|c| *c <= 1.0 + 1e-4 && *c >= 0.0));
        let display = encode_display([1000.0, 500.0, 100.0], 1.0);
        assert!(display.iter().all(|c| (0.0..=1.0).contains(c)));
    }

    #[test]
    fn srgb_roundtrip() {
        for v in [0.0, 0.02, 0.2, 0.5, 0.9, 1.0] {
            let rt = linear_to_srgb(srgb_to_linear(v));
            assert!((rt - v).abs() < 1e-5);
        }
        assert!((linear_to_srgb(0.5) - 0.735357).abs() < 1e-5);
    }
}
