use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Style, TextStyle,
    Theme, ThemePreference, Visuals,
};

use crate::settings::ThemeMode;

/// Switch Hardware Crimson accent: high-contrast white ink on crimson (> 5.5:1 WCAG AA).
pub const ACCENT_FILL: Color32 = Color32::from_rgb(0xC8, 0x22, 0x31);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0xB0, 0x1B, 0x29);
pub const ACCENT_INK: Color32 = Color32::WHITE;

/// Semantic status colors calibrated for Dark and Light themes (always paired with text/icon).
pub struct SemanticColors {
    pub ok: Color32,
    pub warn: Color32,
    pub err: Color32,
    pub muted: Color32,
    pub surface_elevated: Color32,
    pub hairline: Color32,
    pub accent_soft_bg: Color32,
}

pub fn semantic_colors(visuals: &Visuals) -> SemanticColors {
    if visuals.dark_mode {
        SemanticColors {
            ok: Color32::from_rgb(0x4A, 0xDE, 0x80),
            warn: Color32::from_rgb(0xFB, 0xBF, 0x24),
            err: Color32::from_rgb(0xF8, 0x71, 0x71),
            muted: Color32::from_rgb(0x9A, 0xA3, 0xB2),
            surface_elevated: Color32::from_rgb(0x1E, 0x21, 0x28),
            hairline: Color32::from_rgb(0x2D, 0x32, 0x3D),
            accent_soft_bg: Color32::from_rgba_unmultiplied(0xC8, 0x22, 0x31, 36),
        }
    } else {
        SemanticColors {
            ok: Color32::from_rgb(0x15, 0x7A, 0x42),
            warn: Color32::from_rgb(0xB4, 0x53, 0x09),
            err: Color32::from_rgb(0xC8, 0x22, 0x31),
            muted: Color32::from_rgb(0x52, 0x5C, 0x6E),
            surface_elevated: Color32::WHITE,
            hairline: Color32::from_rgb(0xD6, 0xDB, 0xE3),
            accent_soft_bg: Color32::from_rgba_unmultiplied(0xC8, 0x22, 0x31, 24),
        }
    }
}

/// Configure fonts (including system CJK fallback for Japanese), typography scale, and both themes
/// ONCE at application startup.
pub fn configure_context(ctx: &egui::Context, theme_mode: ThemeMode) {
    install_fonts(ctx);
    ctx.set_visuals_of(Theme::Dark, dark_visuals());
    ctx.set_visuals_of(Theme::Light, light_visuals());
    ctx.all_styles_mut(configure_style);
    apply_theme_mode(ctx, theme_mode);
}

pub fn apply_theme_mode(ctx: &egui::Context, mode: ThemeMode) {
    let pref = match mode {
        ThemeMode::System => ThemePreference::System,
        ThemeMode::Light => ThemePreference::Light,
        ThemeMode::Dark => ThemePreference::Dark,
    };
    ctx.set_theme(pref);
}

fn configure_style(style: &mut Style) {
    style.text_styles = [
        (
            TextStyle::Heading,
            FontId::new(20.0, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(14.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(12.5, FontFamily::Monospace),
        ),
        (
            TextStyle::Small,
            FontId::new(11.5, FontFamily::Proportional),
        ),
    ]
    .into();

    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size.y = 28.0;
    style.animation_time = 0.14;
}

fn dark_visuals() -> Visuals {
    let mut v = Visuals::dark();
    let canvas = Color32::from_rgb(0x16, 0x18, 0x1D);
    let surface = Color32::from_rgb(0x1E, 0x21, 0x28);
    let well = Color32::from_rgb(0x11, 0x13, 0x18);
    let border = Color32::from_rgb(0x2D, 0x32, 0x3D);
    let border_hover = Color32::from_rgb(0x47, 0x50, 0x62);
    let ink = Color32::from_rgb(0xEC, 0xEF, 0xF4);
    let ink_muted = Color32::from_rgb(0x9A, 0xA3, 0xB2);

    v.panel_fill = canvas;
    v.window_fill = surface;
    v.extreme_bg_color = well;
    v.faint_bg_color = Color32::from_rgb(0x1B, 0x1E, 0x24);
    v.override_text_color = Some(ink);
    v.error_fg_color = Color32::from_rgb(0xF8, 0x71, 0x71);
    v.warn_fg_color = Color32::from_rgb(0xFB, 0xBF, 0x24);
    v.hyperlink_color = Color32::from_rgb(0xF4, 0x6B, 0x77);
    v.selection.bg_fill = ACCENT_FILL;
    v.selection.stroke = Stroke::new(1.5, ACCENT_INK);

    v.window_corner_radius = CornerRadius::same(8);
    v.window_stroke = Stroke::new(1.0, border);
    v.widgets.noninteractive.bg_fill = surface;
    v.widgets.noninteractive.weak_bg_fill = surface;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, ink_muted);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    v.widgets.inactive.bg_fill = Color32::from_rgb(0x25, 0x29, 0x32);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0x22, 0x26, 0x2E);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, ink);
    v.widgets.inactive.corner_radius = CornerRadius::same(6);

    v.widgets.hovered.bg_fill = Color32::from_rgb(0x2E, 0x33, 0x40);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x2B, 0x30, 0x3B);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, border_hover);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    v.widgets.hovered.corner_radius = CornerRadius::same(6);

    v.widgets.active.bg_fill = Color32::from_rgb(0x36, 0x3C, 0x4B);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0x32, 0x38, 0x46);
    v.widgets.active.bg_stroke = Stroke::new(1.5, Color32::from_rgb(0xF0, 0x4E, 0x5C));
    v.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    v.widgets.active.corner_radius = CornerRadius::same(6);

    v.widgets.open.bg_fill = Color32::from_rgb(0x2C, 0x31, 0x3E);
    v.widgets.open.bg_stroke = Stroke::new(1.0, border_hover);
    v.widgets.open.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    v.widgets.open.corner_radius = CornerRadius::same(6);

    v
}

fn light_visuals() -> Visuals {
    let mut v = Visuals::light();
    let canvas = Color32::from_rgb(0xF6, 0xF7, 0xF9);
    let surface = Color32::WHITE;
    let well = Color32::from_rgb(0xEE, 0xF0, 0xF4);
    let border = Color32::from_rgb(0xD6, 0xDB, 0xE3);
    let border_hover = Color32::from_rgb(0xA4, 0xAE, 0xBE);
    let ink = Color32::from_rgb(0x18, 0x1C, 0x24);
    let ink_muted = Color32::from_rgb(0x52, 0x5C, 0x6E);

    v.panel_fill = canvas;
    v.window_fill = surface;
    v.extreme_bg_color = well;
    v.faint_bg_color = Color32::from_rgb(0xF0, 0xF2, 0xF6);
    v.override_text_color = Some(ink);
    v.error_fg_color = Color32::from_rgb(0xC8, 0x22, 0x31);
    v.warn_fg_color = Color32::from_rgb(0xB4, 0x53, 0x09);
    v.hyperlink_color = Color32::from_rgb(0xB8, 0x1D, 0x2B);
    v.selection.bg_fill = ACCENT_FILL;
    v.selection.stroke = Stroke::new(1.5, ACCENT_INK);

    v.window_corner_radius = CornerRadius::same(8);
    v.window_stroke = Stroke::new(1.0, border);
    v.widgets.noninteractive.bg_fill = surface;
    v.widgets.noninteractive.weak_bg_fill = surface;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, border);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, ink_muted);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    v.widgets.inactive.bg_fill = Color32::WHITE;
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(0xFB, 0xFC, 0xFD);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, border);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, ink);
    v.widgets.inactive.corner_radius = CornerRadius::same(6);

    v.widgets.hovered.bg_fill = Color32::from_rgb(0xED, 0xF0, 0xF5);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0xED, 0xF0, 0xF5);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, border_hover);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, ink);
    v.widgets.hovered.corner_radius = CornerRadius::same(6);

    v.widgets.active.bg_fill = Color32::from_rgb(0xE2, 0xE6, 0xEE);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0xE2, 0xE6, 0xEE);
    v.widgets.active.bg_stroke = Stroke::new(1.5, ACCENT_FILL);
    v.widgets.active.fg_stroke = Stroke::new(1.0, ink);
    v.widgets.active.corner_radius = CornerRadius::same(6);

    v.widgets.open.bg_fill = Color32::from_rgb(0xE9, 0xEC, 0xF2);
    v.widgets.open.bg_stroke = Stroke::new(1.0, border_hover);
    v.widgets.open.fg_stroke = Stroke::new(1.0, ink);
    v.widgets.open.corner_radius = CornerRadius::same(6);

    v
}

/// Load a system CJK fallback font so Japanese UI text renders crisply on Windows, Linux, and macOS.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    if let Some((bytes, index)) = find_system_cjk_font() {
        let mut data = FontData::from_owned(bytes);
        data.index = index;
        fonts
            .font_data
            .insert("cjk_fallback".into(), Arc::new(data));
        if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
            prop.push("cjk_fallback".into());
        }
        if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
            mono.push("cjk_fallback".into());
        }
        ctx.set_fonts(fonts);
    }
}

fn find_system_cjk_font() -> Option<(Vec<u8>, u32)> {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();

    const CANDIDATES: &[&str] = &[
        "Noto Sans CJK JP",
        "Noto Sans JP",
        "Hiragino Sans",
        "Hiragino Kaku Gothic ProN",
        "Yu Gothic UI",
        "Yu Gothic",
        "Meiryo",
        "MS Gothic",
        "IPAGothic",
        "VL Gothic",
        "WenQuanYi Zen Hei",
        "Droid Sans Fallback",
    ];

    for family in CANDIDATES {
        let query = fontdb::Query {
            families: &[fontdb::Family::Name(family)],
            weight: fontdb::Weight::NORMAL,
            ..fontdb::Query::default()
        };
        if let Some(id) = db.query(&query)
            && let Some(face) = db.face(id)
        {
            match &face.source {
                fontdb::Source::File(path) => {
                    if let Ok(bytes) = std::fs::read(path) {
                        return Some((bytes, face.index));
                    }
                }
                fontdb::Source::Binary(bin) => {
                    return Some((bin.as_ref().as_ref().to_vec(), face.index));
                }
                fontdb::Source::SharedFile(path, _) => {
                    if let Ok(bytes) = std::fs::read(path) {
                        return Some((bytes, face.index));
                    }
                }
            }
        }
    }
    None
}
