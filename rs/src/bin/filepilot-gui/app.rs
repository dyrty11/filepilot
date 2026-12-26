//! Окно: боковая панель, вкладки, фоновая индексация, общие окна запросов (переименовать, куда перенести, в корзину).

use super::theme::*;
use super::{disk, dupes, jobs::Job, rules, search, settings_tab, shell};
use eframe::egui::{self, Color32, RichText};
use filepilot::changelog::{self, Entry};
use filepilot::config::{self, human_size};
use filepilot::db::{Db, Stats};
use filepilot::fileops;
use filepilot::i18n::{self, tr};
use filepilot::indexer::{self, IndexStats};
use filepilot::settings::Settings;
use filepilot::sys_win::{self, Hotkey};
use filepilot::update::{self, Release};
use std::time::{Duration, Instant};

pub fn run() -> eframe::Result {
    let settings = Settings::load();
    i18n::set_en(i18n::resolve(&settings.language));
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([1120.0, 720.0]).with_min_inner_size([900.0, 560.0]).with_title("FilePilot");
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../../../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("FilePilot", options, Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, settings)))))
}

#[derive(PartialEq, Clone, Copy)]
pub enum Tab {
    Search,
    Dupes,
    Disk,
    Rules,
    Index,
    Settings,
}

impl Tab {
    const ALL: [Tab; 6] = [Tab::Search, Tab::Dupes, Tab::Disk, Tab::Rules, Tab::Index, Tab::Settings];
    fn label(self) -> &'static str {
        match self {
            Tab::Search => tr("Поиск", "Search"),
            Tab::Dupes => tr("Дубликаты", "Duplicates"),
            Tab::Disk => tr("Карта диска", "Disk map"),
            Tab::Rules => tr("Правила", "Rules"),
            Tab::Index => tr("Индекс", "Index"),
            Tab::Settings => tr("Настройки", "Settings"),
        }
    }
}

/// Окно с вопросом поверх вкладки.
pub enum Prompt {
    Rename { path: String, text: String },
    Dest { paths: Vec<String>, text: String, copy: bool },
    Trash { paths: Vec<String> },
}

/// Общее состояние, которое нужно вкладкам.
pub struct Cx<'a> {
    pub ctx: &'a egui::Context,
    pub settings: &'a mut Settings,
    pub db: &'a mut Db,
    pub note: &'a mut (String, bool),
    pub prompt: &'a mut Option<Prompt>,
    /// Растёт, когда данные индекса изменились (индексация, перенос, удаление): вкладки обновляют показанное.
    pub data_gen: &'a mut u64,
    pub settings_dirty: &'a mut bool,
    pub start_index: &'a mut bool,
}

impl Cx<'_> {
    pub fn say(&mut self, text: impl Into<String>, bad: bool) {
        *self.note = (text.into(), bad);
    }
}

pub struct App {
    settings: Settings,
    db: Db,
    tab: Tab,
    note: (String, bool),
    prompt: Option<Prompt>,
    data_gen: u64,
    settings_dirty: bool,
    start_index: bool,
    index: Job<Result<IndexStats, String>>,
    last_index: Instant,
    stats: Stats,
    check: Job<Result<Option<Release>, String>>,
    install: Job<Result<Vec<String>, String>>,
    manual_check: bool,
    new_release: Option<Release>,
    restart: bool,
    whats_new: Vec<Entry>,
    tray: Option<super::tray::Tray>,
    hotkey: Option<Hotkey>,
    tray_on: bool,
    hotkey_on: bool,
    logo: Option<egui::TextureHandle>,
    search: search::SearchTab,
    dupes: dupes::DupesTab,
    disk: disk::DiskTab,
    rules: rules::RulesTab,
    set: settings_tab::SettingsTab,
}

impl App {
    fn new(ctx: &egui::Context, settings: Settings) -> App {
        apply_theme(ctx);
        let db = Db::open_default().unwrap_or_else(|_| Db::memory().expect("память"));
        let stats = db.stats();
        let logo = eframe::icon_data::from_png_bytes(include_bytes!("../../../../assets/icon.png")).ok().map(|i| {
            ctx.load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba), egui::TextureOptions::LINEAR)
        });
        if let Some(d) = update::install_dir() {
            update::cleanup_old(&d);
        }
        let mut settings = settings;
        if cfg!(windows) && !settings.hotkey_seen {
            // горячая клавиша раньше была выключена и казалась неработающей: один раз включаем сами
            settings.hotkey = true;
            settings.hotkey_seen = true;
            let _ = settings.save();
        }
        // индекс старой версии (FTS5) один раз переводится на новый поиск: из уже сохранённого текста, файлы заново не читаются
        let start_index = (settings.auto_index && !settings.folders.is_empty()) || db.needs_rebuild;
        // после обновления один раз показываем, что изменилось; при первой установке окно не нужно
        let whats_new = changelog::since(changelog_text(), &settings.last_seen_version, config::VERSION, 5);
        if settings.last_seen_version != config::VERSION {
            settings.last_seen_version = config::VERSION.to_string();
            let _ = settings.save();
        }
        App {
            whats_new,
            rules: rules::RulesTab::new(),
            settings,
            db,
            tab: match std::env::var("FILEPILOT_TAB").as_deref() {
                Ok("dupes") => Tab::Dupes,
                Ok("disk") => Tab::Disk,
                Ok("rules") => Tab::Rules,
                Ok("index") => Tab::Index,
                Ok("settings") => Tab::Settings,
                _ => Tab::Search,
            },
            note: (String::new(), false),
            prompt: None,
            data_gen: 0,
            settings_dirty: false,
            start_index,
            index: Job::default(),
            last_index: Instant::now(),
            stats,
            check: Job::default(),
            install: Job::default(),
            manual_check: false,
            new_release: None,
            restart: false,
            tray: None,
            hotkey: None,
            tray_on: false,
            hotkey_on: false,
            logo,
            search: search::SearchTab::with_query(std::env::var("FILEPILOT_QUERY").unwrap_or_default()),
            dupes: dupes::DupesTab::default(),
            disk: disk::DiskTab::default(),
            set: settings_tab::SettingsTab::default(),
        }
    }

    fn begin_index(&mut self, ctx: &egui::Context) {
        if self.index.running() || (self.settings.folders.is_empty() && !self.db.needs_rebuild) {
            return;
        }
        let (folders, exclude) = (self.settings.folders.clone(), self.settings.exclude.clone());
        self.last_index = Instant::now();
        self.index.start(ctx, move |cancel, report| {
            indexer::lower_priority();
            let mut db = Db::open_default().map_err(|e| e.to_string())?;
            indexer::index_folders(&mut db, &folders, &exclude, cancel, &mut |d, t, n| report(d, t, n)).map_err(|e| e.to_string())
        });
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(r) = self.index.take() {
            self.db.needs_rebuild = false;
            self.stats = self.db.stats();
            self.data_gen += 1;
            self.note = match r {
                Ok(s) if s.cancelled => (tr("Индексация остановлена.", "Indexing stopped.").into(), false),
                Ok(s) => (
                    format!(
                        "{} {} · {} {} · {} {} · {} {}",
                        tr("Файлов:", "Files:"),
                        s.total,
                        tr("новых", "new"),
                        s.added,
                        tr("обновлено", "updated"),
                        s.updated,
                        tr("убрано", "removed"),
                        s.removed
                    ),
                    false,
                ),
                Err(e) => (format!("{} {e}", tr("Ошибка индексации:", "Indexing error:")), true),
            };
        }
        self.poll_updates(ctx);
        if self.settings.tray != self.tray_on {
            self.tray_on = self.settings.tray;
            self.tray = if self.tray_on { super::tray::create() } else { None };
            if self.tray_on && self.tray.is_none() {
                self.settings.tray = false;
                self.tray_on = false;
                self.settings_dirty = true;
            }
        }
        if self.settings.hotkey != self.hotkey_on {
            self.hotkey_on = self.settings.hotkey;
            let c = ctx.clone();
            self.hotkey = if self.hotkey_on {
                Hotkey::register(move || {
                    sys_win::show_main_window();
                    c.request_repaint();
                })
            } else {
                None
            };
            if self.hotkey_on && self.hotkey.is_none() && cfg!(windows) {
                self.note = (tr("Ctrl+Alt+F занято другой программой.", "Ctrl+Alt+F is taken by another program.").into(), true);
            }
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.tray.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            sys_win::hide_main_window();
        }
        let every = self.settings.reindex_minutes as u64;
        if every > 0 && !self.index.running() && self.last_index.elapsed() >= Duration::from_secs(every * 60) {
            self.start_index = true;
        }
        if every > 0 {
            ctx.request_repaint_after(Duration::from_secs(30));
        }
        if std::mem::take(&mut self.start_index) {
            self.begin_index(ctx);
        }
        // перетаскивание папок из Проводника
        let dropped: Vec<String> = ctx
            .input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| p.is_dir()).map(|p| p.to_string_lossy().into_owned()).collect());
        if !dropped.is_empty() {
            let mut added = 0;
            for d in dropped {
                if self.settings.add_folder(&d) {
                    added += 1;
                }
            }
            if added > 0 {
                self.settings_dirty = true;
                self.start_index = true;
                self.note = (tr("Папка добавлена, индексация началась.", "Folder added, indexing started.").into(), false);
            }
        }
        if self.settings_dirty {
            self.settings_dirty = false;
            if let Err(e) = self.settings.save() {
                self.note = (format!("{} {e}", tr("Не удалось сохранить настройки:", "Could not save settings:")), true);
            }
        }
    }

    fn begin_check(&mut self, ctx: &egui::Context, manual: bool) {
        self.manual_check = manual;
        self.settings.last_update_check = config::now();
        self.settings_dirty = true;
        self.check.start(ctx, |_, _| update::check());
    }

    fn poll_updates(&mut self, ctx: &egui::Context) {
        if self.settings.check_updates && self.settings.last_update_check == 0.0
            || (self.settings.check_updates && config::now() - self.settings.last_update_check > 86400.0 && !self.check.running() && self.new_release.is_none())
        {
            if std::env::var_os("FILEPILOT_NO_UPDATE_CHECK").is_none() {
                self.begin_check(ctx, false);
            } else {
                self.settings.last_update_check = config::now();
            }
        }
        if let Some(r) = self.check.take() {
            let manual = self.manual_check;
            match r {
                Ok(Some(rel)) if manual || self.settings.skipped_version != rel.version => self.new_release = Some(rel),
                Ok(_) if manual => self.note = (tr("Установлена последняя версия.", "You have the latest version.").into(), false),
                Err(e) if manual => self.note = (format!("{} {e}", tr("Обновления:", "Updates:")), true),
                _ => {}
            }
        }
        if let Some(r) = self.install.take() {
            match r {
                Ok(_) => {
                    self.new_release = None;
                    self.restart = true;
                }
                Err(e) => self.note = (format!("{} {e}", tr("Обновление не удалось:", "Update failed:")), true),
            }
        }
    }

    fn update_banner(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.restart {
            card().fill(ACCENT_DIM).inner_margin(12.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("Обновление установлено. Перезапустите программу.", "Update installed. Restart the program.")).strong());
                    if ui.add(primary(tr("Перезапустить", "Restart"))).clicked() {
                        if let Some(exe) = update::exe_path() {
                            let _ = std::process::Command::new(exe).spawn();
                        }
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
            ui.add_space(6.0);
            return;
        }
        let Some(rel) = self.new_release.clone() else { return };
        let installing = self.install.running();
        card().fill(ACCENT_DIM).inner_margin(12.0).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{} {}", tr("Доступна версия", "Version available:"), rel.version)).strong());
                if installing {
                    ui.add(egui::Spinner::new());
                    ui.label(tr("Скачиваю и проверяю…", "Downloading and verifying…"));
                } else {
                    if ui.add(primary(tr("Обновить", "Update"))).clicked() {
                        let r = rel.clone();
                        self.install.start(ctx, move |_, _| update::install(&r));
                    }
                    if ui.add(pill(tr("Пропустить версию", "Skip this version"))).clicked() {
                        self.settings.skipped_version = rel.version.clone();
                        self.settings_dirty = true;
                        self.new_release = None;
                    }
                    if ui.add(pill(tr("Позже", "Later"))).clicked() {
                        self.new_release = None;
                    }
                }
            });
            if !rel.notes.trim().is_empty() {
                ui.label(muted(super::widgets::clip(rel.notes.trim(), 300)));
            }
        });
        ui.add_space(6.0);
    }

    fn side(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::Panel::left("nav").resizable(false).exact_size(230.0).frame(egui::Frame::new().fill(DEEP).inner_margin(16.0)).show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(t) = &self.logo {
                    ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(40.0, 40.0)).corner_radius(10));
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new("FilePilot").size(20.0).strong());
                    ui.label(muted(format!("{} {}", tr("версия", "version"), config::VERSION)));
                });
            });
            ui.add_space(10.0);
            for t in Tab::ALL {
                let on = self.tab == t;
                let btn = egui::Button::new(RichText::new(t.label()).size(15.0).color(if on { Color32::WHITE } else { Color32::from_gray(200) }))
                    .fill(if on { ACCENT } else { Color32::TRANSPARENT })
                    .corner_radius(20)
                    .min_size(egui::vec2(ui.available_width(), 38.0));
                if ui.add(btn).clicked() {
                    self.tab = t;
                }
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                let running = self.index.running();
                if running {
                    let (d, t, _) = self.index.progress();
                    if t > 0 {
                        ui.add(egui::ProgressBar::new((d as f32 / t as f32).min(1.0)).desired_height(10.0).corner_radius(5).fill(ACCENT));
                    } else {
                        ui.add(egui::ProgressBar::new(0.0).animate(true).desired_height(10.0).corner_radius(5).fill(ACCENT));
                    }
                    ui.label(muted(format!("{} {d}", tr("Просмотрено:", "Scanned:"))));
                    if ui.add(pill(tr("Остановить", "Stop"))).clicked() {
                        self.index.stop();
                    }
                } else if ui.add_enabled(!self.settings.folders.is_empty(), primary(tr("Индексировать", "Index now"))).clicked() {
                    self.start_index = true;
                }
                ui.add_space(8.0);
                theme_card_stats(ui, &self.stats, self.settings.folders.len());
                ui.add_space(6.0);
                if ui.add(pill(tr("Что нового", "What's new"))).clicked() {
                    self.whats_new = changelog::since(changelog_text(), "0", config::VERSION, 5);
                }
                let _ = ctx;
            });
        });
    }

    fn whats_new_window(&mut self, ctx: &egui::Context) {
        if self.whats_new.is_empty() {
            return;
        }
        let mut open = true;
        let mut close = false;
        egui::Window::new(tr("Что нового", "What's new"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(520.0);
                egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                    for e in &self.whats_new {
                        ui.label(RichText::new(format!("{} {}", tr("Версия", "Version"), e.version)).size(16.0).strong());
                        for l in &e.lines {
                            ui.horizontal_top(|ui| {
                                ui.label("•");
                                ui.add(egui::Label::new(l.as_str()).wrap());
                            });
                        }
                        ui.add_space(10.0);
                    }
                });
                if ui.add(primary(tr("Понятно", "Got it"))).clicked() {
                    close = true;
                }
            });
        if !open || close {
            self.whats_new.clear();
        }
    }

    fn prompt_window(&mut self, ctx: &egui::Context) {
        let Some(p) = self.prompt.take() else { return };
        let mut keep: Option<Prompt> = None;
        let mut action: Option<Prompt> = None;
        match p {
            Prompt::Rename { path, mut text } => {
                let mut open = true;
                let mut cancel = false;
                egui::Window::new(tr("Переименовать", "Rename")).collapsible(false).resizable(false).open(&mut open).show(ctx, |ui| {
                    ui.label(muted(&path));
                    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(420.0));
                    let enter = r.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.add(primary(tr("Переименовать", "Rename"))).clicked() || enter {
                            action = Some(Prompt::Rename { path: path.clone(), text: text.clone() });
                        }
                        if ui.add(pill(tr("Отмена", "Cancel"))).clicked() {
                            cancel = true;
                        }
                    });
                });
                if action.is_none() && open && !cancel {
                    keep = Some(Prompt::Rename { path, text });
                }
            }
            Prompt::Dest { paths, mut text, copy } => {
                let mut open = true;
                let mut cancel = false;
                let title = if copy {
                    tr("Копировать в папку", "Copy to folder")
                } else {
                    tr("Переместить в папку", "Move to folder")
                };
                egui::Window::new(title).collapsible(false).resizable(false).open(&mut open).show(ctx, |ui| {
                    ui.label(muted(format!("{} {}", tr("Файлов:", "Files:"), paths.len())));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut text).desired_width(340.0).hint_text(tr("Папка назначения", "Destination folder")));
                        if ui.add(pill(tr("Обзор…", "Browse…"))).clicked() {
                            if let Some(f) = shell::pick_folder() {
                                text = f;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!text.trim().is_empty(), primary(title)).clicked() {
                            action = Some(Prompt::Dest { paths: paths.clone(), text: text.clone(), copy });
                        }
                        if ui.add(pill(tr("Отмена", "Cancel"))).clicked() {
                            cancel = true;
                        }
                    });
                });
                if action.is_none() && open && !cancel {
                    keep = Some(Prompt::Dest { paths, text, copy });
                }
            }
            Prompt::Trash { paths } => {
                let mut open = true;
                let mut cancel = false;
                egui::Window::new(tr("В корзину?", "Move to Recycle Bin?")).collapsible(false).resizable(false).open(&mut open).show(ctx, |ui| {
                    ui.label(if paths.len() == 1 { paths[0].clone() } else { format!("{} {}", tr("Файлов:", "Files:"), paths.len()) });
                    ui.label(muted(tr("Файлы можно восстановить из корзины.", "Files can be restored from the Recycle Bin.")));
                    ui.horizontal(|ui| {
                        if ui.add(danger(tr("В корзину", "Move to Recycle Bin"))).clicked() {
                            action = Some(Prompt::Trash { paths: paths.clone() });
                        }
                        if ui.add(pill(tr("Отмена", "Cancel"))).clicked() {
                            cancel = true;
                        }
                    });
                });
                if action.is_none() && open && !cancel {
                    keep = Some(Prompt::Trash { paths });
                }
            }
        }
        self.prompt = keep;
        if let Some(a) = action {
            self.apply_prompt(a);
        }
    }

    fn apply_prompt(&mut self, a: Prompt) {
        let report = |errs: &[(String, String)]| errs.first().map(|(p, e)| format!("{p}: {e}"));
        match a {
            Prompt::Rename { path, text } => match fileops::rename(&mut self.db, &path, text.trim()) {
                Ok(_) => {
                    self.note = (tr("Переименовано.", "Renamed.").into(), false);
                    self.data_gen += 1;
                }
                Err(e) => {
                    self.note = (e, true);
                    self.prompt = Some(Prompt::Rename { path, text });
                }
            },
            Prompt::Dest { paths, text, copy } => {
                let (done, errs) = if copy { fileops::copy_files(&paths, text.trim()) } else { fileops::move_files(&mut self.db, &paths, text.trim()) };
                self.note = match report(&errs) {
                    Some(e) => (e, true),
                    None => (format!("{} {}", if copy { tr("Скопировано:", "Copied:") } else { tr("Перенесено:", "Moved:") }, done.len()), false),
                };
                self.data_gen += 1;
            }
            Prompt::Trash { paths } => {
                let (done, errs) = fileops::trash_files(&mut self.db, &paths);
                self.note = match report(&errs) {
                    Some(e) => (e, true),
                    None => (format!("{} {}", tr("В корзину:", "Trashed:"), done.len()), false),
                };
                self.data_gen += 1;
            }
        }
        self.stats = self.db.stats();
    }
}

fn theme_card_stats(ui: &mut egui::Ui, s: &Stats, folders: usize) {
    card().inner_margin(12.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(format!("{} {}", s.files, tr("файлов", "files"))).strong());
        ui.label(muted(format!("{} · {} {}", human_size(s.bytes), folders, tr("папок", "folders"))));
        ui.label(muted(format!("{} {}", tr("Индекс:", "Index:"), human_size(s.db_bytes))));
    });
}

/// Текст истории изменений на языке интерфейса (вшит в exe при сборке).
fn changelog_text() -> &'static str {
    if i18n::is_en() {
        include_str!("../../../../CHANGELOG.en.md")
    } else {
        include_str!("../../../../CHANGELOG.md")
    }
}

fn apply_theme(ctx: &egui::Context) {
    super::theme::apply(ctx);
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.side(ui, &ctx);
        egui::Panel::bottom("note").frame(egui::Frame::new().fill(DEEP).inner_margin(egui::Margin::symmetric(16, 8))).show(ui, |ui| {
            let (text, bad) = &self.note;
            ui.label(
                RichText::new(if text.is_empty() {
                    tr("Всё остаётся на вашем компьютере.", "Everything stays on your computer.")
                } else {
                    text.as_str()
                })
                .color(if *bad { ORANGE } else { MUTED }),
            );
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(18.0)).show(ui, |ui| {
            self.update_banner(ui, &ctx);
            let mut cx = Cx {
                ctx: &ctx,
                settings: &mut self.settings,
                db: &mut self.db,
                note: &mut self.note,
                prompt: &mut self.prompt,
                data_gen: &mut self.data_gen,
                settings_dirty: &mut self.settings_dirty,
                start_index: &mut self.start_index,
            };
            match self.tab {
                Tab::Search => self.search.ui(ui, &mut cx),
                Tab::Dupes => self.dupes.ui(ui, &mut cx),
                Tab::Disk => self.disk.ui(ui, &mut cx),
                Tab::Rules => self.rules.ui(ui, &mut cx),
                Tab::Index | Tab::Settings => {
                    let busy = self.index.running();
                    if self.set.ui(ui, &mut cx, self.tab == Tab::Index, busy, &self.stats) {
                        self.begin_check(&ctx, true);
                    }
                }
            }
        });
        self.prompt_window(&ctx);
        self.whats_new_window(&ctx);
    }
}

/// Меню действий над одним файлом (правый щелчок и кнопки).
pub fn file_menu(ui: &mut egui::Ui, cx: &mut Cx, path: &str) {
    if ui.button(tr("Открыть", "Open")).clicked() {
        shell::open(path);
        ui.close();
    }
    if ui.button(tr("Показать в папке", "Show in folder")).clicked() {
        shell::reveal(path);
        ui.close();
    }
    if ui.button(tr("Копировать путь", "Copy path")).clicked() {
        cx.ctx.copy_text(path.to_string());
        ui.close();
    }
    ui.separator();
    if ui.button(tr("Переместить…", "Move…")).clicked() {
        *cx.prompt = Some(Prompt::Dest { paths: vec![path.to_string()], text: String::new(), copy: false });
        ui.close();
    }
    if ui.button(tr("Копировать в…", "Copy to…")).clicked() {
        *cx.prompt = Some(Prompt::Dest { paths: vec![path.to_string()], text: String::new(), copy: true });
        ui.close();
    }
    if ui.button(tr("Переименовать…", "Rename…")).clicked() {
        let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        *cx.prompt = Some(Prompt::Rename { path: path.to_string(), text: name });
        ui.close();
    }
    if ui.button(tr("В корзину…", "Move to Recycle Bin…")).clicked() {
        *cx.prompt = Some(Prompt::Trash { paths: vec![path.to_string()] });
        ui.close();
    }
}
