//! Вкладка «Поиск»: строка запроса с операторами, фильтры, список результатов и просмотр найденного текста.

use super::app::{file_menu, Cx, Prompt};
use super::fx;
use super::icons::Icon;
use super::jobs::Job;
use super::shell;
use super::theme::*;
use super::widgets::{clip, marked_job, ranged_job};
use eframe::egui::{self, FontId, RichText, Sense};
use filepilot::config::{format_time, human_size};
use filepilot::db::Db;
use filepilot::i18n::tr;
use filepilot::search::{self, find_matches, parse_exts, Filters, Hit, SortBy};
use filepilot::settings::SavedSearch;
use std::time::{Duration, Instant};

const ROW_H: f32 = 94.0;

#[derive(Default)]
pub struct SearchTab {
    query: String,
    exts: String,
    min_kb: u64,
    max_kb: u64,
    older: u32,
    newer: u32,
    folder: String,
    save_name: String,
    hits: Vec<Hit>,
    by_relevance: Vec<Hit>,
    sort: SortBy,
    sort_desc: bool,
    shown_query: String,
    ran_key: Option<String>,
    edited: Option<Instant>,
    job: Job<Vec<Hit>>,
    selected: Option<usize>,
    /// Отмеченные файлы (Ctrl+щелчок, Shift+щелчок): действия применяются сразу ко всем.
    marked: std::collections::BTreeSet<String>,
    anchor: Option<usize>,
    preview: Option<(String, String)>,
    seen_gen: u64,
    searched: bool,
    started: Option<Instant>,
    last_ms: Option<f32>,
    last_at: Option<Instant>,
}

impl SearchTab {
    pub fn with_query(q: String) -> SearchTab {
        SearchTab { query: q, ..Default::default() }
    }

    /// Время последнего поиска, мс.
    pub fn last_ms(&self) -> Option<f32> {
        self.last_ms
    }

    /// Поиск закончился меньше двух секунд назад (для графика).
    pub fn recent(&self) -> bool {
        self.last_at.is_some_and(|t| t.elapsed() < Duration::from_secs(2))
    }

    pub fn found(&self) -> usize {
        self.hits.len()
    }

    fn filters(&self) -> Filters {
        Filters {
            exts: parse_exts(&self.exts),
            min_kb: Some(self.min_kb).filter(|v| *v > 0),
            max_kb: Some(self.max_kb).filter(|v| *v > 0),
            older_days: Some(self.older).filter(|v| *v > 0),
            newer_days: Some(self.newer).filter(|v| *v > 0),
            folder: Some(self.folder.trim().to_string()).filter(|v| !v.is_empty()),
            name: None,
        }
    }

    fn key(&self, on: bool) -> String {
        format!("{}|{:?}", self.query, if on { Some(self.filters()) } else { None })
    }

    fn run(&mut self, cx: &mut Cx) {
        let key = self.key(cx.settings.filters_enabled);
        if self.job.running() {
            return; // после завершения запрос уйдёт заново, если он изменился
        }
        let (q, f) = (self.query.clone(), if cx.settings.filters_enabled { self.filters() } else { Filters::default() });
        self.ran_key = Some(key);
        self.started = Some(Instant::now());
        self.shown_query = q.clone();
        self.job.start(cx.ctx, move |_, _| match Db::open_default() {
            Ok(db) => search::search(&db, &q, &f, 300),
            Err(_) => vec![],
        });
    }

    fn select(&mut self, i: Option<usize>, cx: &mut Cx) {
        self.selected = i;
        self.preview = i.and_then(|i| self.hits.get(i)).and_then(|h| search::get_content(cx.db, &h.path).map(|c| (h.path.clone(), c)));
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        if let Some(h) = self.job.take() {
            if let Some(t) = self.started.take() {
                self.last_ms = Some(t.elapsed().as_secs_f32() * 1000.0);
                self.last_at = Some(Instant::now());
            }
            self.by_relevance = h;
            self.hits = self.by_relevance.clone();
            search::sort_hits(&mut self.hits, self.sort, self.sort_desc);
            self.searched = true;
            self.marked.clear();
            self.select(None, cx);
        }
        if self.seen_gen != *cx.data_gen {
            self.seen_gen = *cx.data_gen;
            self.ran_key = None;
            self.edited = Some(Instant::now() - Duration::from_secs(1));
        }
        ui.horizontal(|ui| {
            ui.label(title(tr("Поиск", "Search")));
        });
        let hint = tr("Слово или фраза. Например: договор ext:pdf bigger:1mb", "A word or phrase, e.g. contract ext:pdf bigger:1mb");
        let mut enter = false;
        ui.horizontal(|ui| {
            let w = ui.available_width() - 330.0;
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(hint)
                    .desired_width(w.max(200.0))
                    .font(FontId::proportional(17.0))
                    .margin(egui::Margin::symmetric(14, 9)),
            );
            if r.changed() {
                self.edited = Some(Instant::now());
            }
            if filepilot::sys_win::FOCUS_SEARCH.swap(false, std::sync::atomic::Ordering::Relaxed) {
                r.request_focus();
            }
            enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.add(primary(tr("Найти", "Search"))).clicked() {
                enter = true;
            }
            ui.menu_button(tr("История", "History"), |ui| {
                if cx.settings.history.is_empty() {
                    ui.label(muted(tr("Пока пусто", "Empty")));
                }
                for h in cx.settings.history.clone() {
                    if ui.button(clip(&h, 60)).clicked() {
                        self.query = h;
                        self.edited = Some(Instant::now() - Duration::from_secs(1));
                        ui.close();
                    }
                }
            });
            self.saved_menu(ui, cx);
            if ui.checkbox(&mut cx.settings.filters_enabled, tr("Фильтры", "Filters")).changed() {
                *cx.settings_dirty = true;
                self.edited = Some(Instant::now() - Duration::from_secs(1));
            }
        });
        if cx.settings.filters_enabled {
            self.filters_ui(ui, cx);
        }

        if enter {
            cx.settings.add_history(&self.query);
            *cx.settings_dirty = true;
            self.edited = Some(Instant::now() - Duration::from_secs(1));
        }
        // запрос уходит после небольшой паузы в наборе
        let key = self.key(cx.settings.filters_enabled);
        if self.ran_key.as_deref() != Some(&key) {
            let wait = Duration::from_millis(250);
            match self.edited {
                Some(t) if t.elapsed() < wait => cx.ctx.request_repaint_after(wait - t.elapsed()),
                _ => self.run(cx),
            }
        }

        ui.add_space(4.0);
        if self.job.running() {
            ui.add(egui::ProgressBar::new(0.0).animate(true).desired_height(4.0).fill(pal().accent));
        }
        let have_preview = self.preview.is_some();
        let list_w = if have_preview { (ui.available_width() * 0.46).max(340.0) } else { ui.available_width() };
        ui.horizontal_top(|ui| {
            ui.allocate_ui(egui::vec2(list_w, ui.available_height()), |ui| ui.vertical(|ui| self.results(ui, cx)));
            if have_preview {
                ui.allocate_ui(egui::vec2(ui.available_width(), ui.available_height()), |ui| ui.vertical(|ui| self.preview_ui(ui, cx)));
            }
        });
    }

    fn filters_ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let mut changed = false;
        card().inner_margin(12.0).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("Расширения", "Extensions"));
                changed |= ui.add(egui::TextEdit::singleline(&mut self.exts).hint_text("pdf, docx").desired_width(130.0)).changed();
                ui.label(tr("Размер от", "Size from"));
                changed |= ui.add(egui::DragValue::new(&mut self.min_kb).range(0..=100_000_000).suffix(tr(" КБ", " KB"))).changed();
                ui.label(tr("до", "to"));
                changed |= ui.add(egui::DragValue::new(&mut self.max_kb).range(0..=100_000_000).suffix(tr(" КБ", " KB"))).changed();
                ui.label(tr("Старше", "Older than"));
                changed |= ui.add(egui::DragValue::new(&mut self.older).range(0..=36500).suffix(tr(" дн", " d"))).changed();
                ui.label(tr("Свежее", "Newer than"));
                changed |= ui.add(egui::DragValue::new(&mut self.newer).range(0..=36500).suffix(tr(" дн", " d"))).changed();
                ui.label(tr("Папка", "Folder"));
                changed |= ui.add(egui::TextEdit::singleline(&mut self.folder).desired_width(160.0)).changed();
                if ui.add(pill(tr("Сбросить", "Reset"))).clicked() {
                    self.exts.clear();
                    self.folder.clear();
                    (self.min_kb, self.max_kb, self.older, self.newer) = (0, 0, 0, 0);
                    changed = true;
                }
            });
            ui.label(muted(tr(
                "Операторы в строке запроса сильнее этих полей: ext: in: name: older: newer: bigger: smaller:",
                "Operators in the query override these fields: ext: in: name: older: newer: bigger: smaller:",
            )));
        });
        if changed {
            self.edited = Some(Instant::now());
        }
        let _ = cx;
    }

    /// Сохранённые поиски: выбор в меню и запись текущего запроса под своим именем.
    fn saved_menu(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let saved = cx.settings.saved_searches.clone();
        ui.menu_button(tr("Сохранённые", "Saved"), |ui| {
            if saved.is_empty() {
                ui.label(muted(tr("Пока пусто", "Empty")));
            }
            for s in &saved {
                ui.horizontal(|ui| {
                    if ui.button(&s.name).on_hover_text(&s.query).clicked() {
                        self.query = s.query.clone();
                        self.exts = s.exts.clone();
                        self.min_kb = s.min_kb.unwrap_or(0);
                        self.max_kb = s.max_kb.unwrap_or(0);
                        self.older = s.older.unwrap_or(0);
                        self.folder = s.folder.clone();
                        self.edited = Some(Instant::now() - Duration::from_secs(1));
                        ui.close();
                    }
                    if ui.add(pill("×")).clicked() {
                        cx.settings.delete_search(&s.name);
                        *cx.settings_dirty = true;
                    }
                });
            }
            ui.separator();
            ui.add(egui::TextEdit::singleline(&mut self.save_name).hint_text(tr("Имя поиска", "Search name")).desired_width(160.0));
            if ui.add_enabled(!self.save_name.trim().is_empty() && !self.query.trim().is_empty(), pill(tr("Запомнить текущий", "Save current"))).clicked()
            {
                let f = self.filters();
                cx.settings.save_search(SavedSearch {
                    name: self.save_name.trim().to_string(),
                    query: self.query.clone(),
                    exts: self.exts.clone(),
                    min_kb: f.min_kb,
                    max_kb: f.max_kb,
                    older: f.older_days,
                    folder: self.folder.clone(),
                });
                self.save_name.clear();
                *cx.settings_dirty = true;
                ui.close();
            }
        });
    }

    fn results(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        if self.hits.is_empty() {
            ui.add_space(30.0);
            let msg = if self.query.trim().is_empty() && !cx.settings.filters_enabled {
                tr(
                    "Введите слово или фразу. Поиск идёт по содержимому проиндексированных файлов.",
                    "Type a word or phrase. Search covers the content of indexed files.",
                )
            } else if self.searched {
                tr("Ничего не найдено.", "Nothing found.")
            } else {
                ""
            };
            ui.vertical_centered(|ui| ui.label(muted(msg)));
            if cx.settings.folders.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.label(muted(tr(
                        "Сначала добавьте папки на вкладке «Индекс» или перетащите папку в окно.",
                        "First add folders on the Index tab or drop a folder into the window.",
                    )))
                });
            }
            return;
        }
        let mut resort = false;
        ui.horizontal(|ui| {
            ui.label(muted(format!("{} {}", tr("Найдено:", "Found:"), self.hits.len())));
            ui.label(muted(tr("Порядок:", "Sort:")));
            for (by, ru, en) in [
                (SortBy::Relevance, "Релевантность", "Relevance"),
                (SortBy::Name, "Имя", "Name"),
                (SortBy::Size, "Размер", "Size"),
                (SortBy::Date, "Дата", "Date"),
            ] {
                let arrow = if self.sort == by && by != SortBy::Relevance {
                    if self.sort_desc {
                        " (v)"
                    } else {
                        " (^)"
                    }
                } else {
                    ""
                };
                let text = format!("{}{arrow}", tr(ru, en));
                let btn = if self.sort == by { primary(&text) } else { pill(&text) };
                if ui.add(btn).clicked() {
                    if self.sort == by {
                        self.sort_desc = !self.sort_desc;
                    } else {
                        self.sort = by;
                        self.sort_desc = matches!(by, SortBy::Size | SortBy::Date);
                    }
                    resort = true;
                }
            }
            if ui.add(pill(tr("В CSV", "To CSV"))).clicked() {
                if let Some(p) = shell::save_csv("filepilot-search.csv") {
                    match search::export_csv(&self.hits, std::path::Path::new(&p)) {
                        Ok(n) => cx.say(format!("{} {n} → {p}", tr("Сохранено строк:", "Rows saved:")), false),
                        Err(e) => cx.say(e.to_string(), true),
                    }
                }
            }
        });
        if !self.marked.is_empty() {
            self.marked_bar(ui, cx);
        }
        if resort {
            let selected_path = self.selected.and_then(|i| self.hits.get(i)).map(|h| h.path.clone());
            self.hits = self.by_relevance.clone();
            search::sort_hits(&mut self.hits, self.sort, self.sort_desc);
            self.selected = selected_path.and_then(|p| self.hits.iter().position(|h| h.path == p));
        }
        let width = ui.available_width();
        let mut clicked: Option<(usize, bool, bool)> = None;
        let mut open: Option<usize> = None;
        let query = self.shown_query.clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, ROW_H, self.hits.len(), |ui, range| {
            for i in range {
                let h = &self.hits[i];
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(width - 8.0, ROW_H - 6.0), Sense::click());
                let on = self.selected == Some(i) || self.marked.contains(&h.path);
                let bg = if on {
                    pal().accent_soft
                } else if resp.hovered() {
                    pal().hover
                } else {
                    pal().surface
                };
                ui.painter().rect_filled(rect, 6, bg);
                if on {
                    selection_bar(ui, rect);
                }
                let (icon, color) = file_kind(&h.name);
                let tile_r = egui::Rect::from_min_size(rect.left_top() + egui::vec2(14.0, 12.0), egui::vec2(34.0, 34.0));
                let tint = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 38);
                ui.painter().rect_filled(tile_r, 6, tint);
                super::icons::draw(ui.painter(), icon, tile_r.center(), 20.0, color);
                let inner = egui::Rect::from_min_max(egui::pos2(rect.left() + 60.0, rect.top() + 8.0), egui::pos2(rect.right() - 14.0, rect.bottom() - 8.0));
                let p = ui.painter();
                let meta = p.layout_no_wrap(format!("{} · {}", human_size(h.size), format_time(h.mtime)), FontId::monospace(12.0), pal().muted);
                let name = p.layout_no_wrap(
                    clip(&h.name, ((inner.width() - meta.size().x - 12.0) / 8.0).max(8.0) as usize).to_string(),
                    FontId::proportional(15.0),
                    pal().text,
                );
                p.galley(inner.left_top(), name, pal().text);
                p.galley(egui::pos2(inner.right() - meta.size().x, inner.top() + 2.0), meta, pal().muted);
                let path = p.layout_job(marked_job(&h.path, 12.0, pal().muted, inner.width(), 1));
                p.galley(egui::pos2(inner.left(), inner.top() + 22.0), path, pal().muted);
                if !h.snippet.is_empty() {
                    let sn = p.layout_job(marked_job(&h.snippet, 13.0, pal().text2, inner.width(), 2));
                    p.galley(egui::pos2(inner.left(), inner.top() + 40.0), sn, pal().text2);
                }
                if resp.clicked() {
                    let m = ui.input(|inp| inp.modifiers);
                    clicked = Some((i, m.command, m.shift));
                }
                if resp.double_clicked() {
                    open = Some(i);
                }
                let path = h.path.clone();
                resp.context_menu(|ui| file_menu(ui, cx, &path));
            }
        });
        let _ = query;
        if let Some((i, ctrl, shift)) = clicked {
            if ctrl {
                if self.marked.is_empty() {
                    if let Some(s) = self.selected.and_then(|s| self.hits.get(s)) {
                        self.marked.insert(s.path.clone());
                    }
                }
                let p = self.hits[i].path.clone();
                if !self.marked.remove(&p) {
                    self.marked.insert(p);
                }
                self.anchor = Some(i);
            } else if shift {
                let a = self.anchor.or(self.selected).unwrap_or(i);
                let (lo, hi) = (a.min(i), a.max(i));
                self.marked = self.hits[lo..=hi].iter().map(|h| h.path.clone()).collect();
            } else {
                self.marked.clear();
                self.anchor = Some(i);
                self.select(Some(i), cx);
            }
        }
        if let Some(i) = open {
            shell::open(&self.hits[i].path);
        }
    }

    /// Панель действий над отмеченными файлами.
    fn marked_bar(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let paths: Vec<String> = self.marked.iter().cloned().collect();
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{} {}", tr("Выбрано:", "Selected:"), paths.len())).strong());
            if ui.add(primary(tr("В корзину…", "Recycle Bin…"))).clicked() {
                *cx.prompt = Some(Prompt::Trash { paths: paths.clone() });
            }
            if ui.add(pill(tr("Переместить…", "Move…"))).clicked() {
                *cx.prompt = Some(Prompt::Dest { paths: paths.clone(), text: String::new(), copy: false });
            }
            if ui.add(pill(tr("Копировать в…", "Copy to…"))).clicked() {
                *cx.prompt = Some(Prompt::Dest { paths: paths.clone(), text: String::new(), copy: true });
            }
            if ui.add(pill(tr("Копировать пути", "Copy paths"))).clicked() {
                cx.ctx.copy_text(paths.join("\n"));
                cx.say(format!("{} {}", tr("Скопировано путей:", "Paths copied:"), paths.len()), false);
            }
            if ui.add(pill(tr("Выбрать все", "Select all"))).clicked() {
                self.marked = self.hits.iter().map(|h| h.path.clone()).collect();
            }
            if ui.add(pill(tr("Снять выбор", "Clear"))).clicked() {
                self.marked.clear();
            }
        });
        ui.label(muted(tr("Ctrl+щелчок добавляет файл, Shift+щелчок выбирает диапазон", "Ctrl+click adds a file, Shift+click selects a range")));
    }

    fn preview_ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        let Some((path, content)) = self.preview.clone() else { return };
        let t = fx::anim(cx.ctx, "preview-in", if self.preview.is_some() { 1.0 } else { 0.0 });
        card().show(ui, |ui| {
            ui.set_opacity(t.max(0.2));
            ui.set_width(ui.available_width());
            ui.set_height(ui.available_height());
            let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let (icon, color) = file_kind(&name);
            ui.horizontal(|ui| {
                fx::tile(ui, icon, color, 36.0);
                ui.label(RichText::new(clip(&name, 40)).size(17.0).strong());
            });
            ui.label(muted(&path));
            ui.horizontal_wrapped(|ui| {
                if ui.add(primary(tr("Открыть", "Open"))).clicked() {
                    shell::open(&path);
                }
                if ui.add(pill(tr("В папке", "In folder"))).clicked() {
                    shell::reveal(&path);
                }
                ui.menu_button(tr("Ещё…", "More…"), |ui| file_menu(ui, cx, &path));
                if ui.add(pill("×")).clicked() {
                    self.preview = None;
                    self.selected = None;
                }
            });
            let shown = clip(&content, 120_000);
            let matches = find_matches(shown, &self.shown_query);
            ui.label(muted(if matches.is_empty() {
                tr("Совпадений в тексте нет (поиск мог сработать по имени)", "No matches in the text (the name may have matched)").to_string()
            } else {
                format!("{} {}", tr("Совпадений:", "Matches:"), matches.len())
            }));
            let w = ui.available_width() - 8.0;
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                let job = ranged_job(shown, &matches, 13.0, pal().text2, w);
                ui.label(job);
            });
        });
    }
}

/// Значок и цвет по расширению файла.
fn file_kind(name: &str) -> (Icon, egui::Color32) {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    let pal = &super::theme::PALETTE;
    match ext.as_str() {
        "xlsx" | "xls" | "csv" | "ods" | "tsv" => (Icon::Sheet, pal[2]),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" => (Icon::Image, pal[4]),
        "zip" | "rar" | "7z" | "tar" | "gz" => (Icon::Archive, pal[1]),
        "rs" | "py" | "js" | "ts" | "html" | "css" | "json" | "xml" | "c" | "cpp" | "h" | "java" | "go" | "toml" | "yml" | "yaml" | "sh" | "bat" | "ps1" => {
            (Icon::Code, pal[3])
        }
        "txt" | "md" | "log" | "pdf" | "docx" | "doc" | "odt" | "rtf" | "pptx" | "epub" | "fb2" => (Icon::File, pal[0]),
        _ => (Icon::File, pal[7]),
    }
}
