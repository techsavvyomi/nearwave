//! Colors, fonts and widget styling. One palette for dark mode and one for light mode;
//! the window follows the macOS appearance setting.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
    Theme, Visuals,
    epaint::text::VariationCoords,
};

#[derive(Clone, Copy)]
pub struct Palette {
    /// Window background (right side).
    pub bg: Color32,
    /// Sidebar background.
    pub sidebar: Color32,
    /// Cards.
    pub surface: Color32,
    /// Hovered rows, chips, secondary buttons.
    pub raised: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub ok: Color32,
    pub bad: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const DARK: Palette = Palette {
    bg: rgb(0x0B0E13),
    sidebar: rgb(0x10141B),
    surface: rgb(0x141922),
    raised: rgb(0x1C2230),
    line: rgb(0x232A37),
    text: rgb(0xE9EDF3),
    muted: rgb(0x8D97A8),
    faint: rgb(0x5A6373),
    accent: rgb(0x4F8BFF),
    accent_hover: rgb(0x6B9DFF),
    accent_soft: rgb(0x16264A),
    on_accent: rgb(0xFFFFFF),
    ok: rgb(0x34D17B),
    bad: rgb(0xFF6767),
};

pub const LIGHT: Palette = Palette {
    bg: rgb(0xF3F5F9),
    sidebar: rgb(0xFFFFFF),
    surface: rgb(0xFFFFFF),
    raised: rgb(0xEFF2F7),
    line: rgb(0xE1E5ED),
    text: rgb(0x0F141B),
    muted: rgb(0x5F6878),
    faint: rgb(0x9AA3B2),
    accent: rgb(0x2F6BFF),
    accent_hover: rgb(0x1F5AF0),
    accent_soft: rgb(0xE5EDFF),
    on_accent: rgb(0xFFFFFF),
    ok: rgb(0x16A34A),
    bad: rgb(0xDC2626),
};

impl Palette {
    pub fn of(ui: &egui::Ui) -> Self {
        if ui.visuals().dark_mode { DARK } else { LIGHT }
    }
}

/// The semibold font family, used for titles and file names.
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn install(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_visuals_of(Theme::Dark, visuals(DARK, true));
    ctx.set_visuals_of(Theme::Light, visuals(LIGHT, false));
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, bold(20.0)),
            (TextStyle::Body, regular(13.5)),
            (TextStyle::Button, regular(13.5)),
            (TextStyle::Small, regular(11.5)),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 28.0;
    });
}

/// SF Pro from the system (regular and semibold), with egui's own fonts kept as
/// fallbacks for symbols, plus Devanagari so Hindi file names show up.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let defaults = fonts.families[&FontFamily::Proportional].clone();
    let mut proportional = Vec::new();
    let mut semibold = Vec::new();

    if let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNS.ttf") {
        let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(bytes);
        for (name, weight, list) in [
            ("sf-regular", 430.0, &mut proportional),
            ("sf-semibold", 620.0, &mut semibold),
        ] {
            let mut data = FontData::from_blob(blob.clone(), 0);
            data.tweak.coords = VariationCoords::new([("wght", weight)]);
            fonts.font_data.insert(name.into(), Arc::new(data));
            list.push(name.to_string());
        }
    }
    proportional.extend(defaults.iter().cloned());
    semibold.extend(defaults.iter().cloned());

    if let Ok(bytes) = std::fs::read("/System/Library/Fonts/Kohinoor.ttc") {
        fonts
            .font_data
            .insert("devanagari".into(), Arc::new(FontData::from_owned(bytes)));
        proportional.push("devanagari".into());
        semibold.push("devanagari".into());
    }

    fonts.families.insert(FontFamily::Proportional, proportional);
    fonts.families.insert(FontFamily::Name("bold".into()), semibold);
    fonts
}

fn visuals(p: Palette, dark: bool) -> Visuals {
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(10);
    v.extreme_bg_color = p.raised;
    v.faint_bg_color = p.raised;
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.0, p.accent);

    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    for (state, fill) in [
        (&mut w.inactive, p.raised),
        (&mut w.hovered, p.line),
        (&mut w.active, p.accent_soft),
        (&mut w.open, p.raised),
    ] {
        state.corner_radius = CornerRadius::same(9);
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::NONE;
        state.fg_stroke = Stroke::new(1.5, p.text);
        state.expansion = 0.0;
    }
    v
}
