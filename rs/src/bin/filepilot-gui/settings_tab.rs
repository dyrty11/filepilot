//! Вкладки «Индекс» (папки, исключения, обслуживание) и «Настройки» (язык, автоиндекс, обновления, о программе).

use super::app::Cx;
use super::jobs::Job;
use super::shell;
use super::theme::*;
use eframe::egui::{self, RichText};
use filepilot::config::{self, human_size};
use filepilot::db::{Db, Stats};
use filepilot::i18n::{self, tr};

#[derive(Default)]
pub struct SettingsTab {
    new_folder: String,
    new_excl: String,
    confirm_clear: bool,
    optimize: Job<Result<(u64, u64), String>>,
}

impl SettingsTab {
    /// Возвращает true, если нажали «Проверить обновления».
    pub fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx, index_page: bool, busy: bool, stats: &Stats) -> bool {
        let mut check = false;
        if let Some(r) = self.optimize.take() {
            match r {
                Ok((a, b)) => cx.say(format!("{} {} → {}", tr("Индекс сжат:", "Index compacted:"), human_size(a), human_size(b)), false),
                Err(e) => cx.say(e, true),
            }
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if index_page {
                self.index_page(ui, cx, busy, stats);
            } else {
                check = self.settings_page(ui, cx);
            }
        });
        check
    }

    fn index_page(&mut self, ui: &mut egui::Ui, cx: &mut Cx, busy: bool, stats: &Stats) {
        ui.label(title(tr("Индекс", "Index")));
        ui.label(muted(tr("Перетащите папку из Проводника в окно или добавьте её здесь. Диск целиком индексируется безопасно: системные папки, AppData и облачные заглушки пропускаются.", "Drop a folder into the window or add it here. Whole drives are safe to index: system folders, AppData and cloud placeholders are skipped.")));
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(tr("Папки", "Folders")).strong());
            let mut remove = None;
            for f in &cx.settings.folders {
                ui.horizontal(|ui| {
                    if ui.add(pill("×")).on_hover_text(tr("Убрать из списка", "Remove")).clicked() {
                        remove = Some(f.clone());
                    }
                    ui.add(egui::Label::new(f.as_str()).truncate());
                });
            }
            if let Some(f) = remove {
                cx.settings.remove_folder(&f);
                *cx.settings_dirty = true;
            }
            if cx.settings.folders.is_empty() {
                ui.label(muted(tr("Папок пока нет.", "No folders yet.")));
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.new_folder).hint_text(tr("Путь к папке", "Folder path")).desired_width(340.0));
                if ui.add(pill(tr("Обзор…", "Browse…"))).clicked() {
                    if let Some(f) = shell::pick_folder() {
                        self.new_folder = f;
                    }
                }
                if ui.add_enabled(!self.new_folder.trim().is_empty(), primary(tr("Добавить", "Add"))).clicked() {
                    let p = self.new_folder.trim().to_string();
                    if std::path::Path::new(&p).is_dir() {
                        if cx.settings.add_folder(&p) {
                            *cx.settings_dirty = true;
                            *cx.start_index = true;
                        }
                        self.new_folder.clear();
                    } else {
                        cx.say(tr("Такой папки нет.", "No such folder."), true);
                    }
                }
            });
        });
        ui.add_space(6.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(tr("Исключения", "Exclusions")).strong());
            ui.label(muted(tr(
                "Путь папки (всё внутри пропускается) или маска имени: node_modules, *.tmp, ~$*",
                "A folder path (everything inside is skipped) or a name mask: node_modules, *.tmp, ~$*",
            )));
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                for e in &cx.settings.exclude {
                    if ui.add(pill(&format!("{e}  ×"))).clicked() {
                        remove = Some(e.clone());
                    }
                }
            });
            if let Some(e) = remove {
                cx.settings.remove_exclude(&e);
                *cx.settings_dirty = true;
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.new_excl).desired_width(260.0));
                if ui.add_enabled(!self.new_excl.trim().is_empty(), pill(tr("Добавить исключение", "Add exclusion"))).clicked()
                    && cx.settings.add_exclude(&self.new_excl)
                {
                    self.new_excl.clear();
                    *cx.settings_dirty = true;
                }
            });
        });
        ui.add_space(6.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(tr("Обслуживание", "Maintenance")).strong());
            ui.label(muted(format!(
                "{} {} · {} {} · {} {}",
                tr("Файлов:", "Files:"),
                stats.files,
                tr("размер:", "size:"),
                human_size(stats.bytes),
                tr("индекс на диске:", "index on disk:"),
                human_size(stats.db_bytes)
            )));
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy && !cx.settings.folders.is_empty(), primary(tr("Индексировать сейчас", "Index now"))).clicked() {
                    *cx.start_index = true;
                }
                if ui
                    .add_enabled(!busy && !self.optimize.running(), pill(tr("Сжать индекс", "Compact index")))
                    .on_hover_text(tr("Освобождает место на диске", "Frees disk space"))
                    .clicked()
                {
                    self.optimize.start(cx.ctx, |_, _| Db::open_default().and_then(|mut db| db.optimize()).map_err(|e| e.to_string()));
                }
                if self.confirm_clear {
                    if ui.add(danger(tr("Да, очистить", "Yes, clear"))).clicked() {
                        match cx.db.clear_index() {
                            Ok(n) => cx.say(format!("{} {n}", tr("Удалено записей:", "Entries removed:")), false),
                            Err(e) => cx.say(e.to_string(), true),
                        }
                        *cx.data_gen += 1;
                        self.confirm_clear = false;
                    }
                    if ui.add(pill(tr("Отмена", "Cancel"))).clicked() {
                        self.confirm_clear = false;
                    }
                } else if ui.add_enabled(!busy, pill(tr("Очистить индекс", "Clear index"))).clicked() {
                    self.confirm_clear = true;
                }
                if self.optimize.running() {
                    ui.add(egui::Spinner::new());
                }
            });
            ui.label(muted(tr(
                "Файлы на диске не затрагиваются: очищается только список для поиска.",
                "Files on disk are untouched: only the search index is cleared.",
            )));
        });
    }

    fn settings_page(&mut self, ui: &mut egui::Ui, cx: &mut Cx) -> bool {
        let mut check = false;
        ui.label(title(tr("Настройки", "Settings")));
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(tr("Язык", "Language"));
                let cur = match cx.settings.language.as_str() {
                    "ru" => "Русский",
                    "en" => "English",
                    _ => tr("Как в системе", "System"),
                };
                egui::ComboBox::from_id_salt("lang").selected_text(cur).show_ui(ui, |ui| {
                    for (v, label) in [("auto", tr("Как в системе", "System")), ("ru", "Русский"), ("en", "English")] {
                        if ui.selectable_value(&mut cx.settings.language, v.to_string(), label).clicked() {
                            i18n::set_en(i18n::resolve(v));
                            *cx.settings_dirty = true;
                        }
                    }
                });
            });
            if ui.checkbox(&mut cx.settings.auto_index, tr("Индексировать при запуске", "Index on startup")).changed() {
                *cx.settings_dirty = true;
            }
            ui.horizontal(|ui| {
                ui.label(tr("Фоновое обновление индекса", "Background re-index"));
                let label = |m: u32| match m {
                    15 => tr("каждые 15 минут", "every 15 minutes"),
                    60 => tr("каждый час", "every hour"),
                    360 => tr("каждые 6 часов", "every 6 hours"),
                    _ => tr("выключено", "off"),
                };
                egui::ComboBox::from_id_salt("every").selected_text(label(cx.settings.reindex_minutes)).show_ui(ui, |ui| {
                    for m in [0, 15, 60, 360] {
                        if ui.selectable_value(&mut cx.settings.reindex_minutes, m, label(m)).clicked() {
                            *cx.settings_dirty = true;
                        }
                    }
                });
            });
            if cfg!(windows) {
                if ui.checkbox(&mut cx.settings.tray, tr("Прятать в трей при закрытии окна", "Hide to tray when the window is closed")).changed()
                {
                    *cx.settings_dirty = true;
                }
                if ui
                    .checkbox(
                        &mut cx.settings.hotkey,
                        tr("Горячая клавиша Ctrl+Alt+F открывает поиск из любой программы", "Ctrl+Alt+F hotkey opens search from any program"),
                    )
                    .changed()
                {
                    *cx.settings_dirty = true;
                }
            }
            ui.horizontal(|ui| {
                if ui.checkbox(&mut cx.settings.check_updates, tr("Проверять обновления при запуске", "Check for updates on start")).changed()
                {
                    *cx.settings_dirty = true;
                }
                check = ui.add(pill(tr("Проверить сейчас", "Check now"))).clicked();
            });
        });
        ui.add_space(6.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(format!("FilePilot {}", config::VERSION)).size(18.0).strong());
            ui.label(tr(
                "Поиск по содержимому файлов, дубликаты, карта диска и правила сортировки. Всё работает на вашем компьютере.",
                "Full-text search, duplicates, disk map and sorting rules. Everything runs on your computer.",
            ));
            ui.label(muted(format!("{} {}", tr("Данные:", "Data:"), config::data_dir().display())));
            if config::is_portable() {
                ui.label(muted(tr("Переносной режим: данные лежат рядом с программой.", "Portable mode: data lives next to the program.")));
            }
            ui.horizontal(|ui| {
                if ui
                    .add(pill(tr("Сообщить о проблеме", "Report a problem")))
                    .on_hover_text(tr(
                        "Откроет страницу GitHub с уже заполненной версией и системой",
                        "Opens a GitHub page with the version and system filled in",
                    ))
                    .clicked()
                {
                    shell::open(&filepilot::report::issue_url("dyrty11/filepilot", "FilePilot", config::VERSION));
                }
                if ui.add(pill(tr("Сайт", "Website"))).clicked() {
                    shell::open(config::SITE_URL);
                }
                if ui.add(pill(tr("Исходный код", "Source code"))).clicked() {
                    shell::open(config::REPO_URL);
                }
                if ui.add(pill(tr("Открыть папку с данными", "Open data folder"))).clicked() {
                    shell::open(&config::data_dir().to_string_lossy());
                }
            });
            ui.label(muted(tr("Лицензия MIT. Файлы, индекс и пути никуда не отправляются.", "MIT license. Files, index and paths are never sent anywhere.")));
        });
        check
    }
}
