//! Общие мелочи интерфейса: текст с подсветкой, строка-карточка, значок-ряд.

use super::theme::*;
use eframe::egui::{self, text::LayoutJob, Color32, FontId, TextFormat};
use filepilot::search::{HL_END, HL_START};

fn fmt(size: f32, color: Color32) -> TextFormat {
    TextFormat { font_id: FontId::proportional(size), color, ..Default::default() }
}

/// Текст с маркерами подсветки (\x02 слово \x03) в строку для отрисовки.
pub fn marked_job(text: &str, size: f32, base: Color32, wrap_w: f32, rows: usize) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_w;
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = true;
    let mut hl = false;
    for part in text.split_inclusive([HL_START, HL_END]) {
        let (body, marker) = match part.chars().last() {
            Some(c) if c == HL_START || c == HL_END => (&part[..part.len() - c.len_utf8()], Some(c)),
            _ => (part, None),
        };
        let one_line = body.replace(['\n', '\r'], " ");
        if !one_line.is_empty() {
            let mut f = fmt(size, if hl { pal().text } else { base });
            if hl {
                f.background = pal().accent_soft;
            }
            job.append(&one_line, 0.0, f);
        }
        match marker {
            Some(HL_START) => hl = true,
            Some(_) => hl = false,
            None => {}
        }
    }
    job
}

/// Текст с подсветкой по диапазонам совпадений (для окна просмотра).
pub fn ranged_job(text: &str, ranges: &[(usize, usize)], size: f32, base: Color32, wrap_w: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_w;
    let mono = |color: Color32| TextFormat { font_id: FontId::monospace(size), color, ..Default::default() };
    let mut pos = 0;
    for &(a, b) in ranges {
        if a < pos || b > text.len() {
            continue;
        }
        job.append(&text[pos..a], 0.0, mono(base));
        let mut f = mono(pal().text);
        f.background = pal().accent_soft;
        job.append(&text[a..b], 0.0, f);
        pos = b;
    }
    job.append(&text[pos..], 0.0, mono(base));
    job
}

/// Обрезка текста по числу символов (безопасно для UTF-8).
pub fn clip(text: &str, max_chars: usize) -> &str {
    match text.char_indices().nth(max_chars) {
        Some((i, _)) => &text[..i],
        None => text,
    }
}

/// Подпись «значение / название» в одну строку статистики.
pub fn stat(ui: &mut egui::Ui, value: impl Into<String>, label: &str) {
    ui.vertical(|ui| {
        ui.label(egui::RichText::new(value.into()).size(20.0).strong());
        ui.label(muted(label));
    });
}

/// Горизонтальный столбик доли (0..1) с подписью справа от него.
pub fn bar(ui: &mut egui::Ui, share: f32, color: Color32, width: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 10.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3, pal().control);
    let mut fill = rect;
    fill.set_width((rect.width() * share.clamp(0.0, 1.0)).max(4.0));
    ui.painter().rect_filled(fill, 3, color);
}
