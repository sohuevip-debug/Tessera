//! Tau neutral OKLCH tokens, converted to sRGB for egui.
use egui::{Color32, Context, Visuals};
fn neutral(l: f32) -> Color32 {
    let x = l.powi(3);
    let s = if x <= 0.0031308 { 12.92*x } else { 1.055*x.powf(1.0/2.4)-0.055 };
    Color32::from_gray((s*255.0).round().clamp(0.0,255.0) as u8)
}
pub fn apply(ctx: &Context, dark: bool) {
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    if dark {
        // Neutral dark palette; shared spacing and typography across both themes.
        v.panel_fill = neutral(0.205);
        v.window_fill = neutral(0.205);
        v.extreme_bg_color = neutral(0.145);
        v.override_text_color = Some(neutral(0.97));
        v.widgets.noninteractive.bg_stroke.color = neutral(0.32);
        v.widgets.inactive.bg_fill = neutral(0.27);
        v.widgets.hovered.bg_fill = neutral(0.34);
    } else {
        v.panel_fill = neutral(1.0);
        v.window_fill = neutral(1.0);
        v.extreme_bg_color = neutral(0.965);
        v.override_text_color = Some(neutral(0.16));
        v.widgets.noninteractive.bg_stroke.color = neutral(0.9);
        v.widgets.inactive.bg_fill = neutral(0.965);
        v.widgets.hovered.bg_fill = neutral(0.935);
    }
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(8.0, 4.0);
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn neutral_monotonic() { for i in 0..100 { assert!(neutral(i as f32/100.0).r() <= neutral((i+1) as f32/100.0).r()); } }
    #[test] fn neutral_endpoints() { assert_eq!(neutral(0.0), Color32::BLACK); assert_eq!(neutral(1.0), Color32::WHITE); }
}
