//! Оформление: чёрный фон, карточки #1c1c1e, круглые углы, голубой акцент (как на сайте и в MacroPilot).

use eframe::egui::{self, Color32, CornerRadius, RichText};

pub const ACCENT: Color32 = Color32::from_rgb(0x0e, 0xa5, 0xe9);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(0x0b, 0x4a, 0x68);
pub const CARD: Color32 = Color32::from_rgb(0x1c, 0x1c, 0x1e);
pub const DEEP: Color32 = Color32::from_rgb(0x11, 0x11, 0x13);
pub const PILL: Color32 = Color32::from_rgb(0x2c, 0x2c, 0x30);
pub const ORANGE: Color32 = Color32::from_rgb(0xff, 0xa6, 0x4b);
pub const MUTED: Color32 = Color32::from_gray(130);

/// Цвета для кольцевой диаграммы и столбиков.
pub const PALETTE: [Color32; 8] = [
    Color32::from_rgb(0x0e, 0xa5, 0xe9),
    Color32::from_rgb(0xff, 0xa6, 0x4b),
    Color32::from_rgb(0x4a, 0xde, 0x80),
    Color32::from_rgb(0xa7, 0x8b, 0xfa),
    Color32::from_rgb(0xf4, 0x72, 0xb6),
    Color32::from_rgb(0xfa, 0xcc, 0x15),
    Color32::from_rgb(0x2d, 0xd4, 0xbf),
    Color32::from_gray(110),
];

/// Системный Segoe UI: в нём есть кириллица, окно выглядит как родное. Если шрифта нет, остаётся встроенный.
fn fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    for path in [r"C:\Windows\Fonts\segoeui.ttf", r"C:\Windows\Fonts\seguisym.ttf"] {
        if let Ok(bytes) = std::fs::read(path) {
            let name = format!("sys-{path}");
            defs.font_data.insert(name.clone(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            let fam = defs.families.entry(egui::FontFamily::Proportional).or_default();
            if path.ends_with("segoeui.ttf") {
                fam.insert(0, name);
            } else {
                fam.push(name);
            }
        }
    }
    ctx.set_fonts(defs);
}

pub fn apply(ctx: &egui::Context) {
    fonts(ctx);
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::BLACK;
    v.window_fill = CARD;
    v.extreme_bg_color = DEEP;
    v.faint_bg_color = DEEP;
    v.selection.bg_fill = ACCENT_DIM;
    v.hyperlink_color = ACCENT;
    let r = CornerRadius::same(14);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
    }
    v.widgets.inactive.bg_fill = PILL;
    v.widgets.inactive.weak_bg_fill = PILL;
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x3a, 0x3a, 0x40);
    v.window_corner_radius = CornerRadius::same(22);
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
    });
}

pub fn card() -> egui::Frame {
    egui::Frame::new().fill(CARD).corner_radius(24).inner_margin(16.0)
}

/// Основная кнопка: акцентная таблетка.
pub fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).strong()).fill(ACCENT).corner_radius(20).min_size(egui::vec2(0.0, 32.0))
}

pub fn pill(text: &str) -> egui::Button<'static> {
    egui::Button::new(text.to_string()).corner_radius(20)
}

pub fn danger(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE)).fill(Color32::from_rgb(0xb9, 0x3a, 0x3a)).corner_radius(20)
}

pub fn title(text: &str) -> RichText {
    RichText::new(text.to_string()).size(22.0).strong()
}

pub fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(MUTED)
}
