//! Оформление в духе Windows 11 (Fluent), как у Argus: светлая и тёмная тема по системе, акцент Windows, скругления 4 и 8 px,
//! выбранная строка с акцентной полоской слева.

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Theme};
use std::cell::Cell;

/// Цвета текущей темы. Обновляются в начале каждого кадра (`sync`), читаются через `cur()`.
#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    /// Фон окна.
    pub bg: Color32,
    /// Боковая панель, чуть отличается от фона.
    pub side: Color32,
    /// Карточки.
    pub surface: Color32,
    /// Кнопки и поля.
    pub control: Color32,
    pub hover: Color32,
    pub stroke: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub muted: Color32,
    pub accent: Color32,
    /// Акцент с прозрачностью: фон выбранной строки.
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub warn: Color32,
}

impl Pal {
    pub fn new(dark: bool, accent: Color32) -> Pal {
        let accent = readable(accent, dark);
        let soft = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), if dark { 56 } else { 40 });
        let on_accent = if luma(accent) > 0.55 { Color32::BLACK } else { Color32::WHITE };
        if dark {
            Pal {
                dark,
                bg: rgb(0x20, 0x20, 0x20),
                side: rgb(0x1a, 0x1a, 0x1a),
                surface: rgb(0x2b, 0x2b, 0x2b),
                control: rgb(0x34, 0x34, 0x34),
                hover: rgb(0x3d, 0x3d, 0x3d),
                stroke: rgb(0x47, 0x47, 0x47),
                text: rgb(0xff, 0xff, 0xff),
                text2: rgb(0xd0, 0xd0, 0xd0),
                muted: rgb(0x9d, 0x9d, 0x9d),
                accent,
                accent_soft: soft,
                on_accent,
                warn: rgb(0xfc, 0xb8, 0x4a),
            }
        } else {
            Pal {
                dark,
                bg: rgb(0xf3, 0xf3, 0xf3),
                side: rgb(0xeb, 0xeb, 0xeb),
                surface: rgb(0xff, 0xff, 0xff),
                control: rgb(0xfb, 0xfb, 0xfb),
                hover: rgb(0xf0, 0xf0, 0xf0),
                stroke: rgb(0xd6, 0xd6, 0xd6),
                text: rgb(0x1a, 0x1a, 0x1a),
                text2: rgb(0x4a, 0x4a, 0x4a),
                muted: rgb(0x6b, 0x6b, 0x6b),
                accent,
                accent_soft: soft,
                on_accent,
                warn: rgb(0x9d, 0x5d, 0x00),
            }
        }
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn luma(c: Color32) -> f32 {
    (0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32) / 255.0
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Акцент должен быть виден на фоне темы: тёмный на тёмном подсветляем, светлый на светлом затемняем.
fn readable(c: Color32, dark: bool) -> Color32 {
    let l = luma(c);
    if dark && l < 0.35 {
        mix(c, Color32::WHITE, 0.35)
    } else if !dark && l > 0.6 {
        mix(c, Color32::BLACK, 0.35)
    } else {
        c
    }
}

thread_local! {
    static CUR: Cell<Pal> = Cell::new(Pal::new(true, DEFAULT_ACCENT));
    static ACCENT: Cell<Color32> = const { Cell::new(DEFAULT_ACCENT) };
}

const DEFAULT_ACCENT: Color32 = rgb(0x00, 0x78, 0xd4);

pub fn cur() -> Pal {
    CUR.with(|c| c.get())
}

/// Запоминает акцент системы (один раз при старте).
pub fn set_accent(c: Color32) {
    ACCENT.with(|a| a.set(c));
}

/// Берёт тему из системы через egui и обновляет палитру. Вызывать в начале кадра.
pub fn sync(ctx: &egui::Context) {
    let dark = ctx.global_style().visuals.dark_mode;
    let accent = ACCENT.with(|a| a.get());
    CUR.with(|c| c.set(Pal::new(dark, accent)));
}

fn install(ctx: &egui::Context) {
    fonts(ctx);
    ctx.set_visuals_of(Theme::Dark, visuals(Pal::new(true, ACCENT.with(|a| a.get()))));
    ctx.set_visuals_of(Theme::Light, visuals(Pal::new(false, ACCENT.with(|a| a.get()))));
    // Для снимков экрана: FILEPILOT_THEME=light|dark. Обычно тема берётся из системы.
    let pref = match std::env::var("FILEPILOT_THEME").as_deref() {
        Ok("light") => egui::ThemePreference::Light,
        Ok("dark") => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    };
    ctx.options_mut(|o| o.theme_preference = pref);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 5.0);
        s.spacing.interact_size.y = 30.0;
        s.animation_time = 0.15;
    });
}

/// Segoe UI Variable (Windows 11), иначе Segoe UI: есть кириллица. Если шрифтов нет, остаётся встроенный.
fn fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    let main = [r"C:\Windows\Fonts\SegUIVar.ttf", r"C:\Windows\Fonts\segoeui.ttf"].iter().find_map(|p| std::fs::read(p).ok().map(|b| (*p, b)));
    if let Some((path, bytes)) = main {
        let name = format!("sys-{path}");
        defs.font_data.insert(name.clone(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        defs.families.entry(egui::FontFamily::Proportional).or_default().insert(0, name);
    }
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\seguisym.ttf") {
        defs.font_data.insert("sys-symbols".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        defs.families.entry(egui::FontFamily::Proportional).or_default().push("sys-symbols".into());
    }
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\CascadiaMono.ttf").or_else(|_| std::fs::read(r"C:\Windows\Fonts\consola.ttf")) {
        defs.font_data.insert("sys-mono".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
        defs.families.entry(egui::FontFamily::Monospace).or_default().insert(0, "sys-mono".into());
    }
    ctx.set_fonts(defs);
}

fn visuals(p: Pal) -> egui::Visuals {
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.stroke);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = p.control;
    v.faint_bg_color = p.side;
    v.selection.bg_fill = p.accent_soft;
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    v.override_text_color = None;
    let r = CornerRadius::same(4);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.stroke);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text2);
    for (state, fill) in [(&mut w.inactive, p.control), (&mut w.hovered, p.hover), (&mut w.active, p.hover), (&mut w.open, p.hover)] {
        state.corner_radius = r;
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, p.stroke);
        state.fg_stroke = Stroke::new(1.0, p.text);
    }
    w.noninteractive.corner_radius = r;
    w.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.bg_stroke = Stroke::new(1.5, p.accent);
    v
}

/// Акцентный цвет Windows из настроек пользователя.
#[cfg(windows)]
fn system_accent() -> Option<Color32> {
    use windows_sys::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ};
    let w = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let mut key: HKEY = std::ptr::null_mut();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, w(r"Software\Microsoft\Windows\DWM").as_ptr(), 0, KEY_READ, &mut key) } != 0 {
        return None;
    }
    let (mut data, mut size) = (0u32, 4u32);
    let rc = unsafe { RegQueryValueExW(key, w("AccentColor").as_ptr(), std::ptr::null(), std::ptr::null_mut(), &mut data as *mut u32 as *mut u8, &mut size) };
    unsafe { RegCloseKey(key) };
    // Значение хранится как 0xAABBGGRR.
    (rc == 0 && size == 4).then(|| Color32::from_rgb((data & 0xff) as u8, ((data >> 8) & 0xff) as u8, ((data >> 16) & 0xff) as u8))
}

#[cfg(not(windows))]
fn system_accent() -> Option<Color32> {
    None
}

pub fn apply(ctx: &egui::Context) {
    if let Some(c) = system_accent() {
        set_accent(c);
    }
    install(ctx);
}

pub fn pal() -> Pal {
    cur()
}

/// Цвета диаграмм и столбиков (как у метрик в Argus: у каждой категории свой).
pub const PALETTE: [Color32; 8] = [
    rgb(0x2b, 0xb6, 0xd3),
    rgb(0xe6, 0xa2, 0x3c),
    rgb(0x4c, 0xc3, 0x8a),
    rgb(0xa7, 0x8b, 0xfa),
    rgb(0xe8, 0x61, 0x8c),
    rgb(0x9c, 0xcc, 0x3c),
    rgb(0x7b, 0x8c, 0xde),
    rgb(0x80, 0x80, 0x80),
];

/// Карточка: поверхность с тонкой кромкой, радиус 8.
pub fn card() -> egui::Frame {
    let p = cur();
    egui::Frame::new().fill(p.surface).stroke(Stroke::new(1.0, p.stroke)).corner_radius(8).inner_margin(14.0)
}

/// Основная кнопка: акцентная заливка.
pub fn primary(text: &str) -> egui::Button<'static> {
    let p = cur();
    egui::Button::new(RichText::new(text.to_string()).color(p.on_accent).strong()).fill(p.accent).stroke(Stroke::NONE).min_size(egui::vec2(0.0, 32.0))
}

pub fn pill(text: &str) -> egui::Button<'static> {
    egui::Button::new(text.to_string()).min_size(egui::vec2(0.0, 32.0))
}

pub fn danger(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE)).fill(rgb(0xc4, 0x2b, 0x1c)).stroke(Stroke::NONE).min_size(egui::vec2(0.0, 32.0))
}

pub fn title(text: &str) -> RichText {
    RichText::new(text.to_string()).size(22.0).strong()
}

pub fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(cur().muted)
}

/// Пункт меню слева: выбранный получает акцентную заливку и полоску (3 px), остальные подсвечиваются при наведении.
pub fn nav_item(ui: &mut egui::Ui, selected: bool, label: &str, width: f32) -> egui::Response {
    let p = cur();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 36.0), egui::Sense::click());
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || selected, 0.12);
    let fill = if selected { p.accent_soft } else { Color32::from_rgba_unmultiplied(p.hover.r(), p.hover.g(), p.hover.b(), (t * 255.0) as u8) };
    ui.painter().rect_filled(rect, 4, fill);
    if selected {
        let bar = egui::Rect::from_min_size(rect.left_center() - egui::vec2(-3.0, 10.0), egui::vec2(3.0, 20.0));
        ui.painter().rect_filled(bar, 2, p.accent);
    }
    let color = if selected { p.text } else { p.text2 };
    let galley = ui.painter().layout(label.to_string(), egui::FontId::proportional(15.0), color, rect.width() - 24.0);
    ui.painter().galley(rect.left_center() + egui::vec2(14.0, -galley.size().y / 2.0), galley, color);
    resp
}

/// Тонкая полоска справа от выбранной строки списка.
pub fn selection_bar(ui: &egui::Ui, rect: egui::Rect) {
    let bar = egui::Rect::from_min_size(rect.left_center() - egui::vec2(-3.0, 14.0), egui::vec2(3.0, 28.0));
    ui.painter().rect_filled(bar, 2, cur().accent);
}
