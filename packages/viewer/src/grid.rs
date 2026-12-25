//! Tau's infinite viewport grid (`grid.tsx`, `infinite-grid-frame.ts`,
//! `overlay-colors.constants.ts`, `infinite-grid-material.node.ts`).
//!
//! The grid is a Pristine Grid (Ben Golus) fragment shader on a world-plane proxy quad, with a
//! decade of metric grid sizes derived from the camera's visible span, theme-aware tint and
//! radial fade. The CPU functions here mirror the shader for unit tests; `post.wgsl` draws it.

/// Grid tint and opacity for a colour scheme and contrast preference (`resolveInfiniteGridTint`).
pub const COLOR_LIGHT: u32 = 0xb9_b9_b9;
pub const COLOR_DARK: u32 = 0x58_58_58;
pub const COLOR_HIGH_CONTRAST_LIGHT: u32 = 0x00_00_00;
pub const COLOR_HIGH_CONTRAST_DARK: u32 = 0xff_ff_ff;
pub const OPACITY: f32 = 0.3;
pub const OPACITY_HIGH_CONTRAST: f32 = 0.7;

/// Line widths in framebuffer pixels, minor then major (`infiniteGridSmallThickness` etc.).
pub const SMALL_THICKNESS: f32 = 1.25;
pub const LARGE_THICKNESS: f32 = 2.0;

/// Radial fade band in normalized proxy coordinates.
pub const FADE_START_RATIO: f32 = 0.05;
pub const FADE_END_RATIO: f32 = 0.2;
/// Camera-visible spans covered by the retained grid proxy in each tangent direction.
pub const PROXY_DISTANCE_VISIBLE_SPANS: f32 = 20.0;
/// `baseGridSizeCoefficient` in `graphics.machine.ts`.
pub const BASE_GRID_SIZE_COEFFICIENT: f32 = 3.0;
/// Alpha below which grid fragments are discarded.
pub const ALPHA_THRESHOLD: f32 = 0.01;

/// The grid's decade for a metric visible span (`calculateGridSizes` in `graphics.machine.ts`).
/// Returns `(small_size, large_size)` in the same world units as `visible_span`.
pub fn grid_sizes(visible_span: f32) -> (f32, f32) {
    let span = visible_span.max(1e-9);
    let base = span / BASE_GRID_SIZE_COEFFICIENT;
    let exponent = base.log10().floor();
    let decade = 10.0_f32.powf(exponent);
    let mantissa = base / decade;
    let large = if mantissa < 10.0_f32.sqrt() { decade } else { 5.0 * decade };
    (large / 10.0, large)
}

/// The sRGB hex tint and line opacity for a scheme (`resolveInfiniteGridTint`).
pub fn grid_tint(dark: bool, high_contrast: bool) -> (u32, f32) {
    if high_contrast {
        (if dark { COLOR_HIGH_CONTRAST_DARK } else { COLOR_HIGH_CONTRAST_LIGHT }, OPACITY_HIGH_CONTRAST)
    } else {
        (if dark { COLOR_DARK } else { COLOR_LIGHT }, OPACITY)
    }
}

fn positive_modulo(value: f32, divisor: f32) -> f32 {
    ((value % divisor) + divisor) % divisor
}

/// Resolved grid plane and proxy state for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridFrame {
    pub small_size: f32,
    pub large_size: f32,
    pub small_phase: [f32; 2],
    pub large_phase: [f32; 2],
    pub grid_distance: f32,
    /// View target's foot on the grid plane, in world tangent coordinates.
    pub center: [f32; 2],
    pub plane_offset: f32,
    pub fade_start: f32,
    pub fade_end: f32,
    pub line_opacity: f32,
    pub tint_hex: u32,
    pub small_thickness: f32,
    pub large_thickness: f32,
}

impl Default for GridFrame {
    fn default() -> Self {
        Self {
            small_size: 1.0,
            large_size: 10.0,
            small_phase: [0.0, 0.0],
            large_phase: [0.0, 0.0],
            grid_distance: 20.0,
            center: [0.0, 0.0],
            plane_offset: 0.0,
            fade_start: FADE_START_RATIO,
            fade_end: FADE_END_RATIO,
            line_opacity: OPACITY,
            tint_hex: COLOR_LIGHT,
            small_thickness: SMALL_THICKNESS,
            large_thickness: LARGE_THICKNESS,
        }
    }
}

/// Resolve the grid frame (`resolveInfiniteGridFrame` + `resolveInfiniteGridDistance` +
/// `resolveInfiniteGridCenter`) for the Z-up grid plane XY (Tessera's stage is Z-up: the floor is
/// the XY plane at `z = 0`). `center_on_plane` is the view target's `(x, y)` in world units,
/// `origin` the world origin (zero in Tessera's mm frame).
pub fn resolve_grid_frame(
    visible_span: f32,
    center_on_plane: [f32; 2],
    origin: [f32; 3],
    dark: bool,
    high_contrast: bool,
) -> GridFrame {
    let (small, large) = grid_sizes(visible_span);
    let phase = |spacing: f32, a: f32, b: f32| [positive_modulo(a, spacing) / spacing, positive_modulo(b, spacing) / spacing];
    let (tint_hex, line_opacity) = grid_tint(dark, high_contrast);
    GridFrame {
        small_size: small,
        large_size: large,
        // XY plane: tangent axes are X (0) and Y (1).
        small_phase: phase(small, origin[0], origin[1]),
        large_phase: phase(large, origin[0], origin[1]),
        grid_distance: visible_span.max(1e-9) * PROXY_DISTANCE_VISIBLE_SPANS,
        center: center_on_plane,
        plane_offset: -origin[2],
        fade_start: FADE_START_RATIO,
        fade_end: FADE_END_RATIO,
        line_opacity,
        tint_hex,
        small_thickness: SMALL_THICKNESS,
        large_thickness: LARGE_THICKNESS,
    }
}

/// Pristine Grid intensity for one scale (`pristineGridIntensity` in `infinite-grid-material.node.ts`).
/// `uv` is in grid cells, `uv_deriv` is the per-pixel footprint in cells.
pub fn pristine_grid_intensity(uv: [f32; 2], uv_deriv: [f32; 2], thickness: f32) -> f32 {
    let target = [clamp01(uv_deriv[0] * thickness), clamp01(uv_deriv[1] * thickness)];
    // `clamp(x, min, max)` is `min(max(x, min), max)` in WGSL/TSL: it stays well-defined when
    // `uv_deriv` exceeds the 0.5 upper bound (Rust's `f32::clamp` would panic instead).
    let draw = [
        target[0].max(uv_deriv[0]).min(0.5),
        target[1].max(uv_deriv[1]).min(0.5),
    ];
    let aa = [(uv_deriv[0].max(1e-6)) * 1.5, (uv_deriv[1].max(1e-6)) * 1.5];
    let grid_uv = [
        1.0 - (fract(uv[0]) * 2.0 - 1.0).abs(),
        1.0 - (fract(uv[1]) * 2.0 - 1.0).abs(),
    ];
    // Reversed smoothstep: 1 at the line centre (grid_uv = 0), 0 beyond draw + aa.
    let line = |grid: f32, draw: f32, aa: f32| 1.0 - smoothstep(draw - aa, draw + aa, grid);
    let mut axes = [line(grid_uv[0], draw[0], aa[0]), line(grid_uv[1], draw[1], aa[1])];
    for axis in 0..2 {
        axes[axis] *= (target[axis] / draw[axis].max(1e-9)).clamp(0.0, 1.0);
    }
    let deriv_scale = uv_deriv[0].max(uv_deriv[1]);
    let line_blend = (deriv_scale * 2.0 - 1.0).clamp(0.0, 1.0);
    let axes = [
        axes[0] + (target[0] - axes[0]) * line_blend,
        axes[1] + (target[1] - axes[1]) * line_blend,
    ];
    axes[0] + (1.0 - axes[0]) * axes[1]
}

fn clamp01(value: f32) -> f32 {
    value.clamp(0.0, 1.0)
}

fn fract(value: f32) -> f32 {
    value - value.floor()
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-12 {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Radial fade of the grid proxy (`1 - smoothstep(fade_start, fade_end, |proxy|)`).
pub fn proxy_fade(proxy: [f32; 2], frame: &GridFrame) -> f32 {
    let ratio = (proxy[0] * proxy[0] + proxy[1] * proxy[1]).sqrt();
    1.0 - smoothstep(frame.fade_start, frame.fade_end, ratio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_sizes_follow_tau_decade_rule() {
        // Visible span 30 mm: base = 10 -> decade 10, mantissa 1 < sqrt(10) -> large 10, small 1.
        assert_eq!(grid_sizes(30.0), (1.0, 10.0));
        // Mantissa at or above sqrt(10) picks 5 * decade: span 150 -> base 50 -> mantissa 5 -> large 50, small 5.
        assert_eq!(grid_sizes(150.0), (5.0, 50.0));
        // Small spans keep the same ratio: 0.3 -> base 0.1 -> large 0.1, small 0.01.
        let (small, large) = grid_sizes(0.3);
        assert!((small - 0.01).abs() < 1e-6, "{small}");
        assert!((large - 0.1).abs() < 1e-6, "{large}");
        for span in [0.05, 1.0, 7.0, 42.0, 333.0, 5000.0] {
            let (small, large) = grid_sizes(span);
            assert!((large / small - 10.0).abs() < 1e-4);
            // `large` is a decade or a half-decade step (5 * 10^exp), so the base size sits within
            // [0.5 * large, sqrt(10) * large] (or [large, sqrt(10) * large] on the decade branch).
            let base = span / BASE_GRID_SIZE_COEFFICIENT;
            let ratio = base / large;
            assert!(ratio >= 0.5 && ratio <= 10.0_f32.sqrt() + 1e-4, "span {span}: {small}/{large} ratio {ratio}");
        }
    }

    #[test]
    fn tint_and_opacity_follow_scheme_and_contrast() {
        assert_eq!(grid_tint(false, false), (COLOR_LIGHT, OPACITY));
        assert_eq!(grid_tint(true, false), (COLOR_DARK, OPACITY));
        assert_eq!(grid_tint(false, true), (COLOR_HIGH_CONTRAST_LIGHT, OPACITY_HIGH_CONTRAST));
        assert_eq!(grid_tint(true, true), (COLOR_HIGH_CONTRAST_DARK, OPACITY_HIGH_CONTRAST));
    }

    #[test]
    fn frame_carries_phases_distance_and_plane_offset() {
        // Visible span 30 mm -> small 1, large 10. Origin (2.5, 4, 7) on Z-up: XY phases modulo spacing.
        let frame = resolve_grid_frame(30.0, [12.0, -3.0], [2.5, 4.0, 7.0], false, false);
        assert_eq!(frame.small_size, 1.0);
        assert_eq!(frame.large_size, 10.0);
        assert!((frame.small_phase[0] - 0.5).abs() < 1e-6);
        assert!((frame.small_phase[1] - 0.0).abs() < 1e-6);
        assert!((frame.large_phase[0] - 0.25).abs() < 1e-6);
        assert!((frame.large_phase[1] - 0.4).abs() < 1e-6);
        assert_eq!(frame.grid_distance, 600.0);
        assert_eq!(frame.center, [12.0, -3.0]);
        assert_eq!(frame.plane_offset, -7.0);
        assert_eq!(frame.line_opacity, OPACITY);
        assert_eq!(frame.tint_hex, COLOR_LIGHT);
    }

    #[test]
    fn pristine_grid_peaks_on_lines_and_vanishes_between_them() {
        // A fine footprint (0.1 cell per pixel) resolves the line profile: intensity 1 on a line
        // (uv = 0, grid_uv = 0) and 0 midway between lines (uv = 0.5, grid_uv = 1).
        let on_line = pristine_grid_intensity([0.0, 0.0], [0.1, 0.1], SMALL_THICKNESS);
        assert!((on_line - 1.0).abs() < 0.03, "{on_line}");
        let between = pristine_grid_intensity([0.5, 0.5], [0.1, 0.1], SMALL_THICKNESS);
        assert!(between < 1e-6, "{between}");
        // Halfway between centre and edge of a thick line (uv = 0.1 -> grid_uv = 0.2) the coverage is partial.
        let partial = pristine_grid_intensity([0.1, 0.5], [0.2, 0.2], LARGE_THICKNESS);
        assert!(partial > 0.0 && partial < 1.0, "{partial}");
    }

    #[test]
    fn pristine_grid_phone_wire_fades_and_moire_averages() {
        // Sub-pixel cells: uv_deriv = 2 cells per pixel (line_blend = 1) returns the target width
        // (clamped to 1), i.e. the average coverage of a solid line instead of aliasing.
        let moire = pristine_grid_intensity([0.13, 0.13], [2.0, 2.0], SMALL_THICKNESS);
        assert!((moire - 1.0).abs() < 1e-5, "{moire}");
        // Phone-wire thickness below one pixel: the target width is a fraction of the footprint
        // and `clamp(target / draw, 0, 1)` dims the line proportionally (draw = footprint = 0.1,
        // target = 0.05), while a resolved line of the same footprint stays near full intensity.
        let thin = pristine_grid_intensity([0.0, 0.5], [0.1, 0.1], 0.5);
        let thick = pristine_grid_intensity([0.0, 0.5], [0.1, 0.1], SMALL_THICKNESS);
        assert!(thin > 0.0 && thin < thick, "{thin} vs {thick}");
        assert!(thick > 0.95, "{thick}");
    }

    #[test]
    fn proxy_fade_is_one_at_centre_and_zero_at_the_edge() {
        let frame = GridFrame::default();
        assert_eq!(proxy_fade([0.0, 0.0], &frame), 1.0);
        assert_eq!(proxy_fade([0.2, 0.0], &frame), 0.0);
        assert_eq!(proxy_fade([0.5, 0.5], &frame), 0.0);
        let mid = proxy_fade([0.125, 0.0], &frame);
        assert!((mid - 0.5).abs() < 1e-6, "{mid}");
    }
}
