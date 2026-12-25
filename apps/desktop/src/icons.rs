//! Minimal Lucide-style line icons for the workbench (`lucide-react` names from Tau's pane registry
//! and top bar), drawn as vector strokes in a 16x16 box so no icon font is required.
use egui::{Color32, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

use crate::theme;

/// Pane icons listed in `docs/ui-parity.json` (Tau pane registry order).
#[allow(dead_code)]
pub const PANE_ICONS: [&str; 6] = ["SlidersHorizontal", "Box", "Rotate3d", "Download", "Share2", "FolderOpen"];

/// Icons drawn by the workbench chrome.
#[allow(dead_code)]
pub const CHROME_ICONS: [&str; 10] = [
    "Home", "Play", "Save", "Undo2", "Redo2", "Settings", "FileCode", "Sparkles", "Eye", "Grid",
];

struct Geometry {
    lines: Vec<Vec<[f32; 2]>>,
    /// Centre x, centre y, radius, filled.
    circles: Vec<(f32, f32, f32, bool)>,
}

fn lines(segments: &[&[[f32; 2]]]) -> Vec<Vec<[f32; 2]>> {
    segments.iter().map(|segment| segment.to_vec()).collect()
}

fn geometry(name: &str) -> Geometry {
    match name {
        "SlidersHorizontal" => Geometry {
            lines: lines(&[&[[2.0, 4.5], [14.0, 4.5]], &[[2.0, 8.0], [14.0, 8.0]], &[[2.0, 11.5], [14.0, 11.5]]]),
            circles: vec![(10.0, 4.5, 1.7, true), (5.5, 8.0, 1.7, true), (11.5, 11.5, 1.7, true)],
        },
        "Box" => Geometry {
            lines: lines(&[
                &[[8.0, 2.0], [14.0, 5.5], [14.0, 10.5], [8.0, 14.0], [2.0, 10.5], [2.0, 5.5], [8.0, 2.0]],
                &[[8.0, 2.0], [8.0, 8.0]],
                &[[8.0, 8.0], [2.0, 5.5]],
                &[[8.0, 8.0], [14.0, 5.5]],
            ]),
            circles: vec![],
        },
        "Rotate3d" => Geometry {
            lines: vec![(0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0 * std::f32::consts::TAU;
                    [8.0 + t.cos() * 6.4, 8.0 + t.sin() * 2.6]
                })
                .collect()],
            circles: vec![(8.0, 8.0, 4.2, false)],
        },
        "Download" => Geometry {
            lines: lines(&[
                &[[8.0, 2.5], [8.0, 10.0]],
                &[[5.0, 7.0], [8.0, 10.0], [11.0, 7.0]],
                &[[3.0, 11.5], [3.0, 13.5], [13.0, 13.5], [13.0, 11.5]],
            ]),
            circles: vec![],
        },
        "Share2" => Geometry {
            lines: lines(&[&[[5.2, 7.2], [10.8, 4.3]], &[[5.2, 8.8], [10.8, 11.7]]]),
            circles: vec![(12.5, 3.5, 1.8, false), (3.5, 8.0, 1.8, false), (12.5, 12.5, 1.8, false)],
        },
        "FolderOpen" => Geometry {
            lines: lines(&[
                &[[2.0, 4.0], [6.0, 4.0], [8.0, 6.0], [14.0, 6.0], [14.0, 13.0], [2.0, 13.0], [2.0, 4.0]],
                &[[2.0, 8.5], [12.5, 8.5]],
            ]),
            circles: vec![],
        },
        "Home" => Geometry {
            lines: lines(&[
                &[[2.0, 8.0], [8.0, 2.0], [14.0, 8.0]],
                &[[4.0, 7.5], [4.0, 14.0], [12.0, 14.0], [12.0, 7.5]],
                &[[6.5, 14.0], [6.5, 10.0], [9.5, 10.0], [9.5, 14.0]],
            ]),
            circles: vec![],
        },
        "Play" => Geometry {
            lines: lines(&[&[[5.0, 3.0], [12.5, 8.0], [5.0, 13.0], [5.0, 3.0]]]),
            circles: vec![],
        },
        "Save" => Geometry {
            lines: lines(&[
                &[[3.0, 3.0], [11.0, 3.0], [13.0, 5.0], [13.0, 13.0], [3.0, 13.0], [3.0, 3.0]],
                &[[5.0, 3.0], [5.0, 7.0], [10.0, 7.0], [10.0, 3.0]],
                &[[5.0, 13.0], [5.0, 9.0], [11.0, 9.0], [11.0, 13.0]],
            ]),
            circles: vec![],
        },
        "Undo2" => Geometry {
            lines: lines(&[
                &[[4.0, 7.0], [7.0, 4.0]],
                &[[4.0, 7.0], [7.0, 10.0]],
                &[[4.0, 7.0], [10.0, 7.0], [12.0, 9.0], [12.0, 12.5]],
            ]),
            circles: vec![],
        },
        "Redo2" => Geometry {
            lines: lines(&[
                &[[12.0, 7.0], [9.0, 4.0]],
                &[[12.0, 7.0], [9.0, 10.0]],
                &[[12.0, 7.0], [6.0, 7.0], [4.0, 9.0], [4.0, 12.5]],
            ]),
            circles: vec![],
        },
        "Settings" => {
            let mut spokes = Vec::new();
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::TAU / 8.0;
                spokes.push(vec![
                    [8.0 + angle.cos() * 4.6, 8.0 + angle.sin() * 4.6],
                    [8.0 + angle.cos() * 6.2, 8.0 + angle.sin() * 6.2],
                ]);
            }
            Geometry { lines: spokes, circles: vec![(8.0, 8.0, 2.5, false)] }
        }
        "FileCode" => Geometry {
            lines: lines(&[
                &[[4.0, 2.0], [10.0, 2.0], [12.0, 4.0], [12.0, 14.0], [4.0, 14.0], [4.0, 2.0]],
                &[[6.8, 7.5], [5.0, 9.5], [6.8, 11.5]],
                &[[9.2, 7.5], [11.0, 9.5], [9.2, 11.5]],
            ]),
            circles: vec![],
        },
        "Sparkles" => Geometry {
            lines: lines(&[
                &[[6.0, 2.0], [7.1, 4.9], [10.0, 6.0], [7.1, 7.1], [6.0, 10.0], [4.9, 7.1], [2.0, 6.0], [4.9, 4.9], [6.0, 2.0]],
                &[[11.5, 9.5], [11.5, 13.5]],
                &[[9.5, 11.5], [13.5, 11.5]],
            ]),
            circles: vec![],
        },
        "Eye" => Geometry {
            lines: lines(&[
                &[[2.0, 8.0], [5.0, 4.8], [8.0, 3.8], [11.0, 4.8], [14.0, 8.0]],
                &[[2.0, 8.0], [5.0, 11.2], [8.0, 12.2], [11.0, 11.2], [14.0, 8.0]],
            ]),
            circles: vec![(8.0, 8.0, 2.2, false)],
        },
        "Grid" => Geometry {
            lines: lines(&[
                &[[3.0, 3.0], [13.0, 3.0], [13.0, 13.0], [3.0, 13.0], [3.0, 3.0]],
                &[[6.33, 3.0], [6.33, 13.0]],
                &[[9.67, 3.0], [9.67, 13.0]],
                &[[3.0, 6.33], [13.0, 6.33]],
                &[[3.0, 9.67], [13.0, 9.67]],
            ]),
            circles: vec![],
        },
        _ => Geometry { lines: vec![vec![[7.0, 7.0], [9.0, 9.0]]], circles: vec![(8.0, 8.0, 1.5, false)] },
    }
}

/// Draws `name` into `rect` in `color`; unknown names draw a small placeholder dot.
pub fn draw(painter: &egui::Painter, rect: Rect, name: &str, color: Color32) {
    let scale = rect.width().min(rect.height()) / 16.0;
    let to = |p: [f32; 2]| {
        Pos2::new(rect.center().x + (p[0] - 8.0) * scale, rect.center().y + (p[1] - 8.0) * scale)
    };
    let stroke = Stroke::new((1.4 * scale).max(1.0), color);
    let geometry = geometry(name);
    for line in geometry.lines {
        let points: Vec<Pos2> = line.iter().map(|p| to(*p)).collect();
        if points.len() >= 2 {
            painter.add(egui::Shape::line(points, stroke));
        }
    }
    for (cx, cy, radius, filled) in geometry.circles {
        let center = to([cx, cy]);
        if filled {
            painter.circle_filled(center, radius * scale, color);
        } else {
            painter.circle_stroke(center, radius * scale, stroke);
        }
    }
}

/// Allocates a non-interactive icon box of `size` pixels.
pub fn icon(ui: &mut Ui, name: &str, size: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    if ui.is_rect_visible(rect) {
        draw(ui.painter(), rect, name, ui.visuals().widgets.inactive.fg_stroke.color);
    }
    response
}

/// A button with a leading icon and a label, painted with the active egui widget visuals.
pub fn labeled_button(ui: &mut Ui, name: &str, label: &str, selected: bool) -> Response {
    let font = FontId::proportional(theme::TEXT_ROW);
    let text = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), ui.visuals().text_color());
    let icon = 14.0;
    let gap = 6.0;
    let padding = ui.spacing().button_padding;
    let size = Vec2::new(
        padding.x * 2.0 + icon + gap + text.size().x,
        (padding.y * 2.0 + text.size().y).max(28.0),
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let visuals = ui.style().interact_selectable(&response, selected);
    let painter = ui.painter();
    painter.rect(rect, visuals.corner_radius, visuals.bg_fill, visuals.bg_stroke, StrokeKind::Inside);
    let color = visuals.fg_stroke.color;
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + padding.x + icon * 0.5, rect.center().y),
        Vec2::splat(icon),
    );
    draw(painter, icon_rect, name, color);
    painter.text(
        Pos2::new(icon_rect.right() + gap, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        color,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_icon_has_geometry() {
        for name in PANE_ICONS.iter().chain(CHROME_ICONS.iter()) {
            let g = geometry(name);
            assert!(!g.lines.is_empty() || !g.circles.is_empty(), "{name}");
            for line in &g.lines {
                assert!(line.len() >= 2, "{name} line too short");
                for p in line {
                    assert!(p[0] >= 0.0 && p[0] <= 16.0 && p[1] >= 0.0 && p[1] <= 16.0, "{name} out of box: {p:?}");
                }
            }
            for (cx, cy, radius, _) in &g.circles {
                assert!(*radius > 0.0 && cx - radius >= 0.0 && cx + radius <= 16.0 && cy - radius >= 0.0 && cy + radius <= 16.0, "{name} circle out of box");
            }
        }
        // Unknown names fall back to a placeholder instead of panicking.
        let fallback = geometry("NotAnIcon");
        assert!(!fallback.lines.is_empty());
    }
}
