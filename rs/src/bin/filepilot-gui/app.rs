//! Окно: боковая панель, вкладки, фоновая индексация, общие окна запросов (переименовать, куда перенести, в корзину).

use super::fx::{self, Metric, Series};
use super::icons::Icon;
use super::theme::*;
use super::update_ui;
use super::{disk, dupes, jobs::Job, rules, search, settings_tab, shell};
use eframe::egui::{self, RichText};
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
    /// Окно обновления закрыто кнопкой «Позже».
    later: bool,
    /// Проверка при запуске уже сделана.
    update_checked: bool,
    /// Прежняя версия для окна «Что нового».
    news_from: String,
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
    files_s: Series,
    ms_s: Series,
    idx_s: Series,
    rate: f32,
    rate_n: u64,
    rate_t: Instant,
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
        let mut news_from = settings.last_seen_version.clone();
        let mut whats_new = whats_new;
        if std::env::var("FILEPILOT_NEWS").is_ok() {
            // Только для снимков экрана.
            whats_new = changelog::since(changelog_text(), "2.1.9", config::VERSION, 3);
            news_from = "2.1.9".into();
        }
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
            new_release: std::env::var("FILEPILOT_FAKE_UPDATE").ok().map(|_| Release {
                version: "9.9.9".into(),
                notes: "## Что нового\n- Пример строки из журнала изменений.\n- Ещё одна строка с описанием.".into(),
                zip_url: String::new(),
                sums_url: String::new(),
                size: 14_680_064,
                date: "2026-12-29".into(),
            }),
            restart: false,
            // окно обновления открывается по кнопке в строке состояния, а не само
            later: true,
            update_checked: false,
            news_from,
            tray: None,
            hotkey: None,
            tray_on: false,
            hotkey_on: false,
            logo,
            search: search::SearchTab::with_query(std::env::var("FILEPILOT_QUERY").unwrap_or_default()),
            dupes: dupes::DupesTab::default(),
            disk: disk::DiskTab::default(),
            set: settings_tab::SettingsTab::default(),
            files_s: Series::new(),
            ms_s: Series::new(),
            idx_s: Series::new(),
            rate: 0.0,
            rate_n: 0,
            rate_t: Instant::now(),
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
        // проверка при каждом запуске в фоне, дальше раз в сутки, пока окно открыто
        if self.settings.check_updates
            && !self.check.running()
            && self.new_release.is_none()
            && (!self.update_checked || config::now() - self.settings.last_update_check > 86400.0)
        {
            self.update_checked = true;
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

    /// Окно обновления в стиле Argus: плашки версий, размер, SHA-256, примечания, кнопки.
    fn update_dialog(&mut self, ctx: &egui::Context) -> bool {
        use super::update_ui::{Dialog, Reply};
        let en = i18n::is_en();
        let logo = self.logo.clone();
        let installing = self.install.running();
        let rel = self.new_release.clone();
        if (!self.restart && rel.is_none()) || (self.later && !installing) {
            return false;
        }
        let done = self.restart;
        let ver = rel.as_ref().map(|r| r.version.clone()).unwrap_or_else(|| self.settings.last_seen_version.clone());
        let mut facts = Vec::new();
        if let (Some(r), false) = (&rel, done) {
            let size = update_ui::megabytes(r.size, en);
            if !size.is_empty() {
                facts.push((Icon::Download, size, false));
            }
            facts.push((Icon::Shield, tr("Сумма SHA-256 проверяется", "SHA-256 is verified").to_string(), true));
            facts.push((Icon::Code, tr("Источник: GitHub", "Source: GitHub").to_string(), false));
        }
        let notes = rel.as_ref().map(|r| r.notes.clone()).unwrap_or_default();
        let d = Dialog {
            icon: logo.as_ref(),
            title: if done {
                format!("FilePilot {ver} {}", tr("установлен", "is installed"))
            } else {
                format!("FilePilot {ver} {}", tr("готов", "is ready"))
            },
            subtitle: match rel.as_ref().map(|r| r.date.as_str()) {
                Some(date) if !date.is_empty() => format!("{} · {date}", tr("Стабильная версия", "Stable release")),
                _ => tr("Стабильная версия", "Stable release").to_string(),
            },
            from_label: tr("Текущая версия", "Current version").into(),
            from: config::VERSION.into(),
            to_label: tr("Новая версия", "New version").into(),
            to: ver.clone(),
            facts,
            notes: &notes,
            busy: installing.then(|| tr("Скачиваю и проверяю…", "Downloading and verifying…").to_string()),
            primary: (!installing).then(|| {
                if done {
                    tr("Перезапустить", "Restart").to_string()
                } else {
                    tr("Установить и перезапустить", "Install and restart").to_string()
                }
            }),
            secondary: (!installing).then(|| tr("Позже", "Later").to_string()),
            tertiary: (!installing && !done).then(|| tr("Пропустить версию", "Skip this version").to_string()),
            link: Some(tr("Посмотреть на GitHub", "View on GitHub").to_string()),
        };
        match update_ui::show(ctx, &d) {
            Reply::Primary => {
                if done {
                    if let Some(exe) = update::exe_path() {
                        let _ = std::process::Command::new(exe).spawn();
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else if let Some(r) = rel {
                    self.install.start(ctx, move |_, _| update::install(&r));
                }
            }
            Reply::Secondary => self.later = true,
            Reply::Tertiary => {
                if let Some(r) = rel {
                    self.settings.skipped_version = r.version.clone();
                    self.settings_dirty = true;
                    self.new_release = None;
                }
            }
            Reply::Link => ctx.open_url(egui::OpenUrl::new_tab(format!("https://github.com/dyrty11/filepilot/releases/tag/v{ver}"))),
            Reply::None => {}
        }
        true
    }

    /// «Что нового» после обновления: до и после, изменения из журнала.
    fn whats_new_window(&mut self, ctx: &egui::Context) {
        use super::update_ui::{Dialog, Reply};
        if self.whats_new.is_empty() {
            return;
        }
        let mut notes = String::new();
        for e in &self.whats_new {
            notes.push_str(&format!("## {} {}\n", tr("Версия", "Version"), e.version));
            for l in &e.lines {
                notes.push_str(&format!("- {l}\n"));
            }
            notes.push('\n');
        }
        let from = if self.news_from.is_empty() { "-".to_string() } else { self.news_from.clone() };
        let d = Dialog {
            icon: self.logo.as_ref(),
            title: format!("{} FilePilot {}", tr("Что нового в", "What's new in"), config::VERSION),
            subtitle: tr("Программа обновлена", "The app was updated").to_string(),
            from_label: tr("До обновления", "Before the update").into(),
            from,
            to_label: tr("Текущая версия", "Current version").into(),
            to: config::VERSION.into(),
            facts: Vec::new(),
            notes: &notes,
            busy: None,
            primary: Some(tr("Закрыть", "Close").to_string()),
            secondary: None,
            tertiary: None,
            link: Some(tr("Посмотреть на GitHub", "View on GitHub").to_string()),
        };
        match update_ui::show(ctx, &d) {
            Reply::Primary => self.whats_new.clear(),
            Reply::Link => ctx.open_url(egui::OpenUrl::new_tab(format!("https://github.com/dyrty11/filepilot/releases/tag/v{}", config::VERSION))),
            _ => {}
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

impl App {
    /// Скорость индексации (файлов в секунду) и точки графиков.
    fn sample(&mut self) {
        let running = self.index.running();
        let (done, total, _) = self.index.progress();
        let dt = self.rate_t.elapsed().as_secs_f32();
        if dt >= 0.25 {
            let now = if running { (done.saturating_sub(self.rate_n)) as f32 / dt } else { 0.0 };
            self.rate = if running { self.rate * 0.5 + now * 0.5 } else { 0.0 };
            self.rate_n = if running { done } else { 0 };
            self.rate_t = Instant::now();
        }
        self.files_s.tick(self.rate);
        let frac = if running {
            if total > 0 {
                (done as f32 / total as f32).clamp(0.0, 1.0).max(0.05)
            } else {
                0.5
            }
        } else {
            0.0
        };
        self.idx_s.tick(frac);
        let ms = self.search.last_ms().unwrap_or(0.0);
        self.ms_s.tick(if self.search.recent() { ms } else { 0.0 });
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        egui::Panel::top("nav").frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 14, right: 14, top: 8, bottom: 2 })).show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(t) = &self.logo {
                    ui.add(egui::Image::new(t).fit_to_exact_size(egui::vec2(28.0, 28.0)).corner_radius(6));
                }
                ui.add_space(6.0);
                fx::nav(
                    ui,
                    &mut self.tab,
                    &[
                        (Tab::Search, Icon::Search, Tab::Search.label()),
                        (Tab::Dupes, Icon::Copy, Tab::Dupes.label()),
                        (Tab::Disk, Icon::Pie, Tab::Disk.label()),
                        (Tab::Rules, Icon::Funnel, Tab::Rules.label()),
                        (Tab::Index, Icon::Database, Tab::Index.label()),
                        (Tab::Settings, Icon::Gear, Tab::Settings.label()),
                    ],
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let pending = match (&self.new_release, self.restart) {
                        (_, true) if self.later => Some(tr("Перезапустить для обновления", "Restart to update").to_string()),
                        (Some(r), false) if self.later => Some(format!("{} {}", tr("Установить", "Install"), r.version)),
                        _ => None,
                    };
                    if let Some(t) = pending {
                        if ui
                            .add(
                                egui::Button::new(RichText::new(t).size(13.0).strong().color(p.on_accent))
                                    .fill(p.accent)
                                    .stroke(egui::Stroke::NONE)
                                    .corner_radius(10)
                                    .min_size(egui::vec2(0.0, 24.0)),
                            )
                            .clicked()
                        {
                            self.later = false;
                        }
                    }
                    if self.index.running() {
                        if ui.add(pill(tr("Остановить", "Stop"))).clicked() {
                            self.index.stop();
                        }
                    } else if ui.add_enabled(!self.settings.folders.is_empty(), primary(tr("Индексировать", "Index now"))).clicked() {
                        self.start_index = true;
                    }
                    if ui.add(pill(tr("Что нового", "What's new"))).clicked() {
                        self.whats_new = changelog::since(changelog_text(), "0", config::VERSION, 5);
                    }
                });
            });
        });
    }

    fn band(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let ctx = ui.ctx().clone();
        let running = self.index.running();
        let (done, total, _) = self.index.progress();
        let files = fx::anim(&ctx, "files", self.stats.files as f32).round() as u64;
        let (size_n, size_u) = {
            let t = human_size(self.stats.bytes);
            match t.split_once(' ') {
                Some((a, b)) => (a.to_string(), b.to_string()),
                None => (t, String::new()),
            }
        };
        let (ms_big, ms_unit) = match self.search.last_ms() {
            Some(ms) if ms >= 10.0 => (format!("{ms:.0}"), tr("мс", "ms").to_string()),
            Some(ms) => (format!("{ms:.1}"), tr("мс", "ms").to_string()),
            None => ("—".to_string(), String::new()),
        };
        let found = self.search.found();
        let (idx_big, idx_unit, idx_sub) = if running {
            if total > 0 {
                (format!("{:.0}", (done as f32 / total as f32 * 100.0).min(100.0)), "%".to_string(), format!("{} {done}", tr("Просмотрено:", "Scanned:")))
            } else {
                ("…".to_string(), String::new(), format!("{} {done}", tr("Просмотрено:", "Scanned:")))
            }
        } else {
            (tr("Готов", "Idle").to_string(), String::new(), tr("ничего не делает", "nothing running").to_string())
        };
        let rate_scale = self.files_s.max().max(20.0);
        let ms_scale = self.ms_s.max().max(30.0);
        egui::Panel::top("band").frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 14, right: 14, top: 6, bottom: 10 })).show(ui, |ui| {
            fx::band(
                ui,
                96.0,
                &[
                    Metric {
                        label: tr("Файлы", "Files"),
                        color: PALETTE[0],
                        big: files.to_string(),
                        unit: String::new(),
                        sub: format!("{} {}", self.settings.folders.len(), tr("папок под наблюдением", "folders watched")),
                        scale: if running { format!("{:.0}/{}", self.rate, tr("с", "s")) } else { String::new() },
                        series: Some((&self.files_s, rate_scale)),
                    },
                    Metric {
                        label: tr("Объём", "Size"),
                        color: PALETTE[2],
                        big: size_n,
                        unit: size_u,
                        sub: format!("{} {}", tr("индекс", "index"), human_size(self.stats.db_bytes)),
                        scale: String::new(),
                        series: None,
                    },
                    Metric {
                        label: tr("Поиск", "Search"),
                        color: PALETTE[1],
                        big: ms_big,
                        unit: ms_unit,
                        sub: format!("{} {found}", tr("найдено:", "found:")),
                        scale: String::new(),
                        series: Some((&self.ms_s, ms_scale)),
                    },
                    Metric {
                        label: tr("Индексация", "Indexing"),
                        color: PALETTE[3],
                        big: idx_big,
                        unit: idx_unit,
                        sub: idx_sub,
                        scale: String::new(),
                        series: Some((&self.idx_s, 1.0)),
                    },
                ],
            );
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        egui::Panel::bottom("note").frame(egui::Frame::new().fill(p.side).inner_margin(egui::Margin::symmetric(16, 6))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(muted(format!("v{}", config::VERSION)));
                ui.label(muted("·"));
                ui.label(muted(format!("{} {}", self.stats.files, tr("файлов", "files"))));
                ui.label(muted("·"));
                let (text, bad) = &self.note;
                ui.label(
                    RichText::new(if text.is_empty() {
                        tr("Всё остаётся на вашем компьютере.", "Everything stays on your computer.")
                    } else {
                        text.as_str()
                    })
                    .color(if *bad { p.warn } else { p.muted }),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.index.running() {
                        let (d, t, _) = self.index.progress();
                        let bar = if t > 0 { egui::ProgressBar::new((d as f32 / t as f32).min(1.0)) } else { egui::ProgressBar::new(0.0).animate(true) };
                        ui.add(bar.desired_width(140.0).desired_height(8.0).corner_radius(3).fill(p.accent));
                    }
                });
            });
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        super::theme::sync(&ctx);
        self.poll(&ctx);
        self.sample();
        self.header(ui);
        self.band(ui);
        self.status_bar(ui);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().bg).inner_margin(egui::Margin { left: 14, right: 14, top: 6, bottom: 12 })).show(
            ui,
            |ui| {
                fx::enter(ui, self.tab as u64);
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
            },
        );
        self.prompt_window(&ctx);
        if !self.update_dialog(&ctx) {
            self.whats_new_window(&ctx);
        }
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
