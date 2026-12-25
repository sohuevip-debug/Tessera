//! Tau design tokens, ported from `packages/ui/src/styles/tokens.css` (baseline `6b9cfc2f`) and
//! converted from OKLCH to sRGB for egui.
//!
//! Covers the neutral lightness ladder for the light and dark schemes, the accent / primary-action /
//! control-edge / ring / selected-indicator tokens, the semantic hue tokens, the radius ladder and
//! the row/pane/badge typography sizes.
use egui::{Color32, Context, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle, Visuals};

/// Semantic hue angles in degrees (`--hue-*` in `tokens.css`).
pub const HUE_PRIMARY: f32 = 180.0;
pub const HUE_DESTRUCTIVE: f32 = 15.0;
pub const HUE_SUCCESS: f32 = 150.0;
pub const HUE_WARNING: f32 = 70.0;
pub const HUE_FEATURE: f32 = 280.0;
pub const HUE_INFORMATION: f32 = 250.0;
pub const HUE_HIGHLIGHTED: f32 = 330.0;
pub const HUE_STABLE: f32 = 185.0;
pub const HUE_ALERT: f32 = 90.0;
pub const HUE_VERIFIED: f32 = 210.0;

/// Primary chroma (`--c-primary`); exported for token parity, consumed by component work.
#[allow(dead_code)]
pub const C_PRIMARY: f32 = 0.1898;

/// Radius ladder in CSS pixels (1rem = 16px): 2xs 5, xs 7, sm 9, md 11, lg 13, xl 17, 2xl 21,
/// 3xl 29, 4xl 41 (`--radius-*`).
pub const RADIUS_2XS: f32 = 5.0;
#[allow(dead_code)]
pub const RADIUS_XS: f32 = 7.0;
#[allow(dead_code)]
pub const RADIUS_SM: f32 = 9.0;
pub const RADIUS_MD: f32 = 11.0;
#[allow(dead_code)]
pub const RADIUS_LG: f32 = 13.0;
pub const RADIUS_XL: f32 = 17.0;
#[allow(dead_code)]
pub const RADIUS_2XL: f32 = 21.0;
#[allow(dead_code)]
pub const RADIUS_3XL: f32 = 29.0;
pub const RADIUS_4XL: f32 = 41.0;

/// Typography: `--text-row` / `--text-pane` 0.875rem on 1.25rem, `--text-badge` 0.6875rem on 1rem.
pub const TEXT_ROW: f32 = 14.0;
#[allow(dead_code)]
pub const TEXT_PANE: f32 = 14.0;
pub const TEXT_BADGE: f32 = 11.0;
pub const TEXT_BADGE_LINE_HEIGHT: f32 = 16.0;
pub const TEXT_HEADING: f32 = 18.0;
pub const TEXT_MONO: f32 = 13.0;
/// `--opacity-dimmed`; exported for token parity, consumed by disabled component styling.
#[allow(dead_code)]
pub const OPACITY_DIMMED: f32 = 0.25;
/// Density tokens: `--control-size` 2.25rem, `--chrome-size` 2.75rem.
pub const CONTROL_SIZE: f32 = 36.0;
#[allow(dead_code)]
pub const CHROME_SIZE: f32 = 44.0;

/// Neutral lightness ladder (`--l-*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lightness {
    pub base: f32,
    pub surface: f32,
    pub subtle: f32,
    pub element: f32,
    pub medium: f32,
    pub emphasized: f32,
    pub high: f32,
    pub intense: f32,
    pub deepest: f32,
    pub primary: f32,
    pub highlighter: f32,
}

/// `:root` ladder (light scheme).
pub const LIGHT: Lightness = Lightness {
    base: 1.0,
    surface: 0.965,
    subtle: 0.9,
    element: 0.85,
    medium: 0.55,
    emphasized: 0.47,
    high: 0.25,
    intense: 0.16,
    deepest: 0.16,
    primary: 0.53,
    highlighter: 0.9,
};

/// `.dark` ladder (dark scheme).
pub const DARK: Lightness = Lightness {
    base: 0.19,
    surface: 0.245,
    subtle: 0.315,
    element: 0.35,
    medium: 0.55,
    emphasized: 0.67,
    high: 0.82,
    intense: 0.95,
    deepest: 0.95,
    primary: 0.53,
    highlighter: 0.8,
};

fn linear_to_srgb(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.0031308 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
}

fn to_u8(x: f32) -> u8 {
    (linear_to_srgb(x) * 255.0).round().clamp(0.0, 255.0) as u8
}

/// OKLCH (lightness 0..1, chroma, hue degrees) converted to linear sRGB through OKLab.
pub fn oklch_linear(l: f32, c: f32, hue_degrees: f32) -> [f32; 3] {
    let h = hue_degrees.to_radians();
    let a = c * h.cos();
    let b = c * h.sin();
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    [
        4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3,
        -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3,
        -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3,
    ]
}

/// OKLCH converted to sRGB for egui.
pub fn oklch(l: f32, c: f32, hue_degrees: f32) -> Color32 {
    let rgb = oklch_linear(l, c, hue_degrees);
    Color32::from_rgb(to_u8(rgb[0]), to_u8(rgb[1]), to_u8(rgb[2]))
}

/// Neutral token: `oklch(l 0 none)`.
pub fn neutral(l: f32) -> Color32 {
    oklch(l, 0.0, 0.0)
}

/// Resolved colour tokens for one scheme.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub background: Color32,
    pub surface: Color32,
    pub subtle: Color32,
    pub element: Color32,
    pub medium: Color32,
    pub emphasized: Color32,
    pub high: Color32,
    pub deepest: Color32,
    pub accent: Color32,
    pub accent_foreground: Color32,
    pub primary_action: Color32,
    pub primary_action_foreground: Color32,
    pub control_edge: Color32,
    pub border: Color32,
    pub ring: Color32,
    pub selected_indicator: Color32,
    pub destructive: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub feature: Color32,
    pub information: Color32,
    pub highlighted: Color32,
    pub stable: Color32,
    pub alert: Color32,
    pub verified: Color32,
}

impl Palette {
    pub fn for_scheme(dark: bool) -> Self {
        let l = if dark { DARK } else { LIGHT };
        Self {
            dark,
            background: neutral(l.base),
            surface: neutral(l.surface),
            subtle: neutral(l.subtle),
            element: neutral(l.element),
            medium: neutral(l.medium),
            emphasized: neutral(l.emphasized),
            high: neutral(l.high),
            deepest: neutral(l.deepest),
            accent: if dark { oklch(0.295, 0.0, 0.0) } else { oklch(0.935, 0.0, 0.0) },
            accent_foreground: neutral(l.deepest),
            primary_action: if dark { oklch(0.33, 0.008, HUE_PRIMARY) } else { oklch(0.4, 0.008, HUE_PRIMARY) },
            primary_action_foreground: oklch(0.985, 0.0, 0.0),
            control_edge: if dark { oklch(0.6, 0.0, 0.0) } else { oklch(0.58, 0.0, 0.0) },
            border: neutral(l.subtle),
            ring: oklch(l.medium, 0.08, HUE_PRIMARY),
            selected_indicator: neutral(l.emphasized),
            destructive: oklch(l.medium, 0.25, HUE_DESTRUCTIVE),
            success: oklch(l.medium, 0.18, HUE_SUCCESS),
            warning: oklch(l.medium, 0.18, HUE_WARNING),
            feature: oklch(l.medium, 0.22, HUE_FEATURE),
            information: oklch(l.medium, 0.22, HUE_INFORMATION),
            highlighted: oklch(l.medium, 0.25, HUE_HIGHLIGHTED),
            stable: oklch(l.medium, 0.18, HUE_STABLE),
            alert: oklch(l.medium, 0.18, HUE_ALERT),
            verified: oklch(l.medium, 0.25, HUE_VERIFIED),
        }
    }
}

fn radius(px: f32) -> CornerRadius {
    CornerRadius::same(px.round() as u8)
}

/// Applies the Tau token palette, radii, spacing and typography to the egui context.
pub fn apply(ctx: &Context, dark: bool) {
    let p = Palette::for_scheme(dark);
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.background;
    v.window_fill = p.background;
    v.extreme_bg_color = p.surface;
    v.faint_bg_color = p.surface;
    v.override_text_color = Some(p.deepest);
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = radius(RADIUS_XL);
    v.menu_corner_radius = radius(RADIUS_MD);
    v.selection.bg_fill = p.ring;
    v.selection.stroke = Stroke::new(1.0, p.background);

    v.widgets.noninteractive.bg_fill = p.background;
    v.widgets.noninteractive.weak_bg_fill = p.surface;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.deepest);
    v.widgets.noninteractive.corner_radius = radius(RADIUS_MD);

    v.widgets.inactive.bg_fill = p.surface;
    v.widgets.inactive.weak_bg_fill = p.surface;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.control_edge);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.deepest);
    v.widgets.inactive.corner_radius = radius(RADIUS_MD);

    v.widgets.hovered.bg_fill = p.accent;
    v.widgets.hovered.weak_bg_fill = p.accent;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.control_edge);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.deepest);
    v.widgets.hovered.corner_radius = radius(RADIUS_MD);

    v.widgets.active.bg_fill = p.element;
    v.widgets.active.weak_bg_fill = p.element;
    v.widgets.active.bg_stroke = Stroke::new(1.0, p.ring);
    v.widgets.active.fg_stroke = Stroke::new(1.0, p.deepest);
    v.widgets.active.corner_radius = radius(RADIUS_MD);

    v.widgets.open.bg_fill = p.element;
    v.widgets.open.weak_bg_fill = p.element;
    v.widgets.open.bg_stroke = Stroke::new(1.0, p.control_edge);
    v.widgets.open.fg_stroke = Stroke::new(1.0, p.deepest);
    v.widgets.open.corner_radius = radius(RADIUS_MD);

    ctx.set_visuals(v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
        s.spacing.interact_size.y = CONTROL_SIZE;
        s.spacing.window_margin = Margin::same(12);
        s.text_styles = [
            (TextStyle::Small, FontId::new(TEXT_BADGE, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(TEXT_ROW, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(TEXT_ROW, FontFamily::Proportional)),
            (TextStyle::Heading, FontId::new(TEXT_HEADING, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(TEXT_MONO, FontFamily::Monospace)),
        ]
        .into();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn neutral_monotonic() { for i in 0..100 { assert!(neutral(i as f32/100.0).r() <= neutral((i+1) as f32/100.0).r()); } }
    #[test] fn neutral_endpoints() { assert_eq!(neutral(0.0), Color32::BLACK); assert_eq!(neutral(1.0), Color32::WHITE); }

    #[test]
    fn lightness_ladders_match_tokens_css() {
        assert_eq!(LIGHT.base, 1.0);
        assert_eq!(LIGHT.surface, 0.965);
        assert_eq!(LIGHT.subtle, 0.9);
        assert_eq!(LIGHT.element, 0.85);
        assert_eq!(LIGHT.medium, 0.55);
        assert_eq!(LIGHT.emphasized, 0.47);
        assert_eq!(LIGHT.high, 0.25);
        assert_eq!(LIGHT.intense, 0.16);
        assert_eq!(LIGHT.deepest, 0.16);
        assert_eq!(LIGHT.primary, 0.53);
        assert_eq!(DARK.base, 0.19);
        assert_eq!(DARK.surface, 0.245);
        assert_eq!(DARK.subtle, 0.315);
        assert_eq!(DARK.element, 0.35);
        assert_eq!(DARK.medium, 0.55);
        assert_eq!(DARK.emphasized, 0.67);
        assert_eq!(DARK.high, 0.82);
        assert_eq!(DARK.intense, 0.95);
        assert_eq!(DARK.deepest, 0.95);
        assert_eq!(DARK.primary, 0.53);
        assert_eq!(DARK.highlighter, 0.8);
    }

    #[test]
    fn radius_ladder_follows_tokens_css() {
        // xs 0.4375rem, 2xs = xs - 0.125rem, then +0.125rem / +0.25rem / +0.5rem steps.
        assert_eq!(RADIUS_XS, 7.0);
        assert_eq!(RADIUS_2XS, 5.0);
        assert_eq!(RADIUS_SM, 9.0);
        assert_eq!(RADIUS_MD, 11.0);
        assert_eq!(RADIUS_LG, 13.0);
        assert_eq!(RADIUS_XL, 17.0);
        assert_eq!(RADIUS_2XL, 21.0);
        assert_eq!(RADIUS_3XL, 29.0);
        assert_eq!(RADIUS_4XL, 41.0);
        assert_eq!((TEXT_ROW, TEXT_PANE, TEXT_BADGE, TEXT_BADGE_LINE_HEIGHT), (14.0, 14.0, 11.0, 16.0));
    }

    #[test]
    fn semantic_hues_and_palettes_follow_scheme() {
        assert_eq!((HUE_PRIMARY, HUE_DESTRUCTIVE, HUE_SUCCESS, HUE_WARNING), (180.0, 15.0, 150.0, 70.0));
        assert_eq!((HUE_FEATURE, HUE_INFORMATION, HUE_HIGHLIGHTED), (280.0, 250.0, 330.0));
        assert_eq!((HUE_STABLE, HUE_ALERT, HUE_VERIFIED), (185.0, 90.0, 210.0));
        let light = Palette::for_scheme(false);
        let dark = Palette::for_scheme(true);
        assert_eq!(light.background, Color32::WHITE);
        assert!(dark.background.r() < 80 && light.background.r() > 240);
        assert!(dark.deepest.r() > dark.background.r());
        assert!(light.deepest.r() < light.background.r());
        // Semantic colours carry their hue: destructive leans red, success leans green.
        assert!(light.destructive.r() > light.destructive.g());
        assert!(light.success.g() > light.success.r());
        // Accent and primary-action tokens differ per scheme (0.935 light / 0.295 dark accent).
        assert!(light.accent.r() > dark.accent.r());
        assert!(dark.primary_action.r() < 120 && light.primary_action.r() < 120);
        assert_eq!(light.primary_action_foreground, oklch(0.985, 0.0, 0.0));
    }
}
