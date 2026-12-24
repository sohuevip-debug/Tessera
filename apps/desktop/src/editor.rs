//! Source editor with JSON lexical highlighting and parse diagnostics.
use egui::{Color32, FontId, TextFormat, text::LayoutJob};
fn highlight(source: &str, dark: bool) -> LayoutJob {
    let mut job = LayoutJob::default();
    let normal = if dark { Color32::LIGHT_GRAY } else { Color32::DARK_GRAY };
    let string = if dark { Color32::from_rgb(165,214,167) } else { Color32::from_rgb(30,110,65) };
    let number = if dark { Color32::from_rgb(144,202,249) } else { Color32::from_rgb(25,80,160) };
    let mut chars = source.char_indices().peekable();
    while let Some((start,c)) = chars.next() {
        let color = if c == '"' {
            let mut escaped = false;
            while let Some((_,next)) = chars.next() {
                if escaped { escaped = false; continue; }
                if next == '\\' { escaped = true; continue; }
                if next == '"' { break; }
            }
            string
        } else if c.is_ascii_digit() || c == '-' {
            while chars.peek().is_some_and(|(_,x)| x.is_ascii_digit() || matches!(x,'.'|'e'|'E'|'+'|'-')) { chars.next(); }
            number
        } else { normal };
        let end = chars.peek().map_or(source.len(), |(i,_)| *i);
        job.append(&source[start..end], 0.0, TextFormat { font_id: FontId::monospace(13.0), color, ..Default::default() });
    }
    job
}
pub fn show(ui: &mut egui::Ui, source: &mut String) {
    let dark = ui.visuals().dark_mode;
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, width: f32| {
        let mut job = highlight(text.as_str(), dark);
        job.wrap.max_width = width;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    egui::ScrollArea::both().show(ui, |ui| {
        ui.add(egui::TextEdit::multiline(source).code_editor().desired_width(f32::INFINITY).layouter(&mut layouter));
    });
    if let Err(e) = tessera_project::Project::from_json(source) {
        ui.colored_label(Color32::from_rgb(220,100,90), e);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn unicode_and_escape_preserved() {
        let s = r#"{"name":"零件\"A","radius":1.5}"#;
        assert_eq!(highlight(s,true).text,s);
    }
}
