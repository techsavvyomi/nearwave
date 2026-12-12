//! Custom-drawn pieces of the window: icons, buttons, file tiles, progress bars,
//! and the QR code with its pulsing rings.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, Margin, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::theme::{self, Palette};

// ---------------------------------------------------------------------------
// Icons, drawn as lines so they stay sharp at any size.

#[derive(Clone, Copy)]
pub enum Icon {
    Plus,
    Close,
    Up,
    Down,
    Folder,
    Copy,
    Refresh,
    Phone,
    Tablet,
    Laptop,
    Check,
    Globe,
    Text,
    Wifi,
    Search,
    Open,
}

pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let stroke = Stroke::new((s / 10.0).clamp(1.3, 2.0), color);
    let p = |x: f32, y: f32| pos2(c.x + x * s, c.y + y * s);
    let line = |points: Vec<Pos2>| painter.add(Shape::line(points, stroke));

    match icon {
        Icon::Plus => {
            line(vec![p(-0.32, 0.0), p(0.32, 0.0)]);
            line(vec![p(0.0, -0.32), p(0.0, 0.32)]);
        }
        Icon::Close => {
            line(vec![p(-0.25, -0.25), p(0.25, 0.25)]);
            line(vec![p(0.25, -0.25), p(-0.25, 0.25)]);
        }
        Icon::Up | Icon::Down => {
            let d = if matches!(icon, Icon::Up) { 1.0 } else { -1.0 };
            line(vec![p(0.0, 0.34 * d), p(0.0, -0.32 * d)]);
            line(vec![p(-0.24, -0.08 * d), p(0.0, -0.32 * d), p(0.24, -0.08 * d)]);
        }
        Icon::Folder => {
            painter.add(Shape::closed_line(
                vec![
                    p(-0.38, -0.26),
                    p(-0.1, -0.26),
                    p(0.0, -0.15),
                    p(0.38, -0.15),
                    p(0.38, 0.28),
                    p(-0.38, 0.28),
                ],
                stroke,
            ));
        }
        Icon::Copy => {
            let r1 = Rect::from_min_max(p(-0.32, -0.18), p(0.14, 0.34));
            let r2 = Rect::from_min_max(p(-0.14, -0.36), p(0.32, 0.16));
            painter.rect_stroke(r1, s * 0.08, stroke, StrokeKind::Middle);
            // Only the parts of the back sheet not hidden by the front one.
            line(vec![pos2(r2.left(), r1.top()), r2.left_top(), r2.right_top(), r2.right_bottom(), pos2(r1.right(), r2.bottom())]);
        }
        Icon::Refresh => {
            let r = s * 0.3;
            let points: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let a = -0.6 + i as f32 / 24.0 * 4.9;
                    pos2(c.x + r * a.cos(), c.y + r * a.sin())
                })
                .collect();
            let end = *points.last().unwrap();
            line(points);
            line(vec![end + vec2(-s * 0.16, -s * 0.02), end, end + vec2(0.02 * s, -s * 0.17)]);
        }
        Icon::Phone => {
            let body = Rect::from_min_max(p(-0.2, -0.38), p(0.2, 0.38));
            painter.rect_stroke(body, s * 0.1, stroke, StrokeKind::Middle);
            line(vec![p(-0.06, 0.26), p(0.06, 0.26)]);
        }
        Icon::Tablet => {
            let body = Rect::from_min_max(p(-0.3, -0.36), p(0.3, 0.36));
            painter.rect_stroke(body, s * 0.08, stroke, StrokeKind::Middle);
            line(vec![p(-0.06, 0.25), p(0.06, 0.25)]);
        }
        Icon::Laptop => {
            let screen = Rect::from_min_max(p(-0.3, -0.28), p(0.3, 0.14));
            painter.rect_stroke(screen, s * 0.05, stroke, StrokeKind::Middle);
            line(vec![p(-0.42, 0.28), p(0.42, 0.28)]);
        }
        Icon::Check => {
            line(vec![p(-0.28, 0.02), p(-0.08, 0.22), p(0.3, -0.2)]);
        }
        Icon::Globe => {
            painter.circle_stroke(c, s * 0.36, stroke);
            line(vec![p(-0.36, 0.0), p(0.36, 0.0)]);
            let meridian: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + i as f32 / 16.0 * std::f32::consts::PI;
                    pos2(c.x + s * 0.16 * a.cos(), c.y + s * 0.36 * a.sin())
                })
                .collect();
            line(meridian.iter().map(|q| pos2(2.0 * c.x - q.x, q.y)).collect());
            line(meridian);
        }
        Icon::Text => {
            for (y, w) in [(-0.22, 0.32), (-0.02, 0.32), (0.18, 0.2)] {
                line(vec![p(-0.32, y), p(-0.32 + 2.0 * w, y)]);
            }
        }
        Icon::Wifi => {
            for r in [0.14f32, 0.27, 0.40] {
                let r = r * s;
                let points: Vec<Pos2> = (0..=12)
                    .map(|k| {
                        let a = -2.36 + k as f32 / 12.0 * 1.57;
                        pos2(c.x + r * a.cos(), c.y + s * 0.26 + r * a.sin())
                    })
                    .collect();
                line(points);
            }
            painter.circle_filled(p(0.0, 0.26), s * 0.05, color);
        }
        Icon::Search => {
            painter.circle_stroke(p(-0.06, -0.06), s * 0.22, stroke);
            line(vec![p(0.1, 0.1), p(0.32, 0.32)]);
        }
        Icon::Open => {
            line(vec![p(-0.1, -0.3), p(-0.3, -0.3), p(-0.3, 0.3), p(0.3, 0.3), p(0.3, 0.1)]);
            line(vec![p(-0.02, 0.02), p(0.32, -0.32)]);
            line(vec![p(0.08, -0.32), p(0.32, -0.32), p(0.32, -0.08)]);
        }
    }
}

// ---------------------------------------------------------------------------
// Buttons

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Secondary,
}

/// A rounded button with an optional icon. `width` of `None` fits the content.
pub fn button(ui: &mut Ui, p: Palette, kind: Kind, icon: Option<Icon>, text: &str, width: Option<f32>) -> Response {
    let font = theme::bold(13.0);
    let text_color = match kind {
        Kind::Primary => p.on_accent,
        Kind::Secondary => p.text,
    };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, text_color);
    let icon_size = 15.0;
    let gap = if icon.is_some() { 7.0 } else { 0.0 };
    let content_w = galley.size().x + icon.map_or(0.0, |_| icon_size) + gap;
    let size = vec2(width.unwrap_or(content_w + 30.0), 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let pressed = response.is_pointer_button_down_on();
        let fill = match (kind, hovered) {
            (Kind::Primary, false) => p.accent,
            (Kind::Primary, true) => p.accent_hover,
            (Kind::Secondary, false) => p.raised,
            (Kind::Secondary, true) => p.line,
        };
        let rect = if pressed { rect.shrink(0.5) } else { rect };
        ui.painter().rect_filled(rect, CornerRadius::same(10), fill);
        let start_x = rect.center().x - content_w / 2.0;
        if let Some(icon) = icon {
            let r = Rect::from_center_size(pos2(start_x + icon_size / 2.0, rect.center().y), Vec2::splat(icon_size));
            paint_icon(ui.painter(), r, icon, text_color);
        }
        let text_pos = pos2(start_x + content_w - galley.size().x, rect.center().y - galley.size().y / 2.0);
        ui.painter().galley(text_pos, galley, text_color);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// A small round icon-only button that shows a background on hover.
pub fn icon_button(ui: &mut Ui, p: Palette, icon: Icon, tooltip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let color = if response.hovered() {
            ui.painter().circle_filled(rect.center(), 15.0, p.line);
            p.text
        } else {
            p.muted
        };
        paint_icon(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(15.0)), icon, color);
    }
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tooltip)
}

// ---------------------------------------------------------------------------
// Containers and small pieces

/// A rounded card on the window background.
pub fn card<R>(ui: &mut Ui, p: Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(18))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Small uppercase label above a group, e.g. "DEVICES".
pub fn overline(ui: &mut Ui, p: Palette, text: &str) {
    ui.label(
        egui::RichText::new(text.to_uppercase())
            .font(theme::bold(10.5))
            .color(p.faint)
            .extra_letter_spacing(1.2),
    );
}

/// Slim rounded progress bar.
pub fn progress(ui: &mut Ui, p: Palette, fraction: f32, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 4.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(2), p.line);
    let mut fill = rect;
    fill.set_width((rect.width() * fraction.clamp(0.0, 1.0)).max(4.0));
    painter.rect_filled(fill, CornerRadius::same(2), p.accent);
}

/// A colored square with the file's extension, like a file icon.
pub fn file_tile(painter: &egui::Painter, rect: Rect, dark: bool, name: &str) {
    let ext = name
        .rsplit_once('.')
        .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && ext.len() <= 5)
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    let hue = match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "heic" | "webp" | "bmp" | "svg" | "tiff" => (0x22C55E, "IMG"),
        "mp4" | "mov" | "mkv" | "avi" | "m4v" | "webm" => (0xA855F7, "VID"),
        "mp3" | "m4a" | "wav" | "aac" | "flac" | "ogg" => (0xF97316, "AUD"),
        "pdf" => (0xEF4444, "PDF"),
        "doc" | "docx" | "pages" | "txt" | "rtf" | "md" => (0x3B82F6, "DOC"),
        "xls" | "xlsx" | "csv" | "numbers" => (0x10B981, "XLS"),
        "ppt" | "pptx" | "key" => (0xF59E0B, "PPT"),
        "zip" | "rar" | "7z" | "tar" | "gz" | "dmg" => (0xEAB308, "ZIP"),
        "apk" => (0x84CC16, "APK"),
        _ => (0x64748B, ""),
    };
    let base = Color32::from_rgb((hue.0 >> 16) as u8, (hue.0 >> 8) as u8, hue.0 as u8);
    let (fill, fg) = if dark {
        (base.gamma_multiply(0.22), base)
    } else {
        (base.gamma_multiply(0.14), base)
    };
    painter.rect_filled(rect, CornerRadius::same(10), fill);
    let label = if hue.1.is_empty() {
        if ext.is_empty() { "FILE".to_string() } else { ext.to_uppercase() }
    } else {
        hue.1.to_string()
    };
    painter.text(rect.center(), Align2::CENTER_CENTER, label, theme::bold(9.5), fg);
}

/// Draws a dot that softly pulses when `pulse` is true.
pub fn status_dot(painter: &egui::Painter, center: Pos2, color: Color32, pulse: bool, time: f64) {
    if pulse {
        let phase = (time % 1.6 / 1.6) as f32;
        painter.circle_filled(center, 3.5 + phase * 5.0, color.gamma_multiply(0.35 * (1.0 - phase)));
    }
    painter.circle_filled(center, 3.5, color);
}

/// This Mac in a circle, with rings rippling out while it is visible to phones.
pub fn radar_hero(ui: &mut Ui, p: Palette, icon: Icon, color: Color32, animate: bool, time: f64) {
    let height = 210.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let painter = ui.painter().clone();
    let c = rect.center();
    let core = 46.0;
    painter.circle_filled(c, core + 52.0, color.gamma_multiply(0.05));
    if animate {
        for i in 0..3 {
            let phase = ((time / 2.8) + i as f64 / 3.0).fract() as f32;
            let radius = core + 6.0 + phase * 52.0;
            let alpha = (1.0 - phase).powf(1.5) * 0.6;
            painter.circle_stroke(c, radius, Stroke::new(1.5, color.gamma_multiply(alpha)));
        }
    } else {
        painter.circle_stroke(c, core + 18.0, Stroke::new(1.2, color.gamma_multiply(0.3)));
        painter.circle_stroke(c, core + 38.0, Stroke::new(1.0, color.gamma_multiply(0.14)));
    }
    painter.circle_filled(c, core, p.surface);
    painter.circle_stroke(c, core, Stroke::new(1.5, color.gamma_multiply(0.7)));
    paint_icon(&painter, Rect::from_center_size(c, Vec2::splat(40.0)), icon, color);
}

/// A QR code on a white rounded tile.
pub fn qr_tile(ui: &mut Ui, texture: &egui::TextureHandle, side: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(16), Color32::WHITE);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    painter.image(texture.id(), rect.shrink(side * 0.06), uv, Color32::WHITE);
    response
}
