//! Вкладка «Дубликаты»: сравнение по содержимому, выбор копий, отправка в корзину (одна копия в группе остаётся всегда).

use super::app::Cx;
use super::jobs::Job;
use super::shell;
use super::theme::*;
use eframe::egui::{self, RichText};
use filepilot::config::human_size;
use filepilot::db::Db;
use filepilot::duplicates::{self, choose_keep, Group, Keep};
use filepilot::i18n::tr;
use std::collections::HashSet;

const MAX_GROUPS: usize = 200;

pub struct DupesTab {
    min_kb: u64,
    any_ext: bool,
    job: Job<Vec<Group>>,
    groups: Vec<Group>,
    selected: HashSet<String>,
    searched: bool,
    confirm: bool,
    auto: bool,
}

impl Default for DupesTab {
    fn default() -> Self {
        DupesTab {
            min_kb: 100,
            any_ext: false,
            job: Job::default(),
            groups: vec![],
            selected: HashSet::new(),
            searched: false,
            confirm: false,
            auto: std::env::var_os("FILEPILOT_AUTORUN").is_some(),
        }
    }
}

impl DupesTab {
    fn start(&mut self, cx: &mut Cx) {
        let (min, same) = (self.min_kb * 1024, !self.any_ext);
        self.confirm = false;
        self.job.start(cx.ctx, move |cancel, report| match Db::open_default() {
            Ok(db) => duplicates::find_duplicates(&db, min, same, cancel, &mut |d, t| report(d as u64, t as u64, "")).unwrap_or_default(),
            Err(_) => vec![],
        });
    }

    fn keep_all_but(&mut self, g: &Group, keep: &str) {
        for f in &g.files {
            if f == keep {
                self.selected.remove(f);
            } else {
                self.selected.insert(f.clone());
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        if let Some(g) = self.job.take() {
            self.groups = g;
            self.selected.clear();
            self.searched = true;
        }
        if std::mem::take(&mut self.auto) {
            self.min_kb = 0;
            self.start(cx);
        }
        ui.label(title(tr("Дубликаты", "Duplicates")));
        ui.label(muted(tr(
            "Файлы сравниваются по содержимому. В корзину уходит только то, что вы отметили, и в каждой группе остаётся хотя бы одна копия.",
            "Files are compared by content. Only what you tick goes to the Recycle Bin, and each group keeps at least one copy.",
        )));
        let running = self.job.running();
        ui.horizontal(|ui| {
            ui.label(tr("Файлы от", "Files from"));
            ui.add_enabled(!running, egui::DragValue::new(&mut self.min_kb).range(0..=10_000_000).suffix(tr(" КБ", " KB")));
            ui.add_enabled(!running, egui::Checkbox::new(&mut self.any_ext, tr("искать среди разных форматов", "match across formats")));
            if running {
                let (d, t, _) = self.job.progress();
                ui.add(egui::ProgressBar::new(if t > 0 { d as f32 / t as f32 } else { 0.0 }).desired_width(180.0).fill(pal().accent));
                if ui.add(pill(tr("Остановить", "Stop"))).clicked() {
                    self.job.stop();
                }
            } else if ui.add(primary(tr("Найти дубликаты", "Find duplicates"))).clicked() {
                self.start(cx);
            }
        });
        if self.groups.is_empty() {
            ui.add_space(30.0);
            if self.searched && !running {
                ui.vertical_centered(|ui| ui.label(muted(tr("Дубликатов не найдено.", "No duplicates found."))));
            }
            return;
        }
        let waste: u64 = self.groups.iter().map(|g| g.waste()).sum();
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("{} {} · {} {}", tr("Групп:", "Groups:"), self.groups.len(), tr("можно освободить", "can free"), human_size(waste)))
                    .strong(),
            );
            if ui.add(pill(tr("Оставить старейшие", "Keep oldest"))).clicked() {
                self.selected.clear();
                for g in self.groups.clone() {
                    if let Some(k) = choose_keep(&g.files, Keep::Oldest) {
                        self.keep_all_but(&g, &k);
                    }
                }
            }
            if ui.add(pill(tr("Снять выбор", "Clear selection"))).clicked() {
                self.selected.clear();
            }
            if ui.add(pill(tr("В CSV", "To CSV"))).clicked() {
                if let Some(p) = shell::save_csv("filepilot-duplicates.csv") {
                    match duplicates::export_csv(&self.groups, std::path::Path::new(&p)) {
                        Ok(n) => cx.say(format!("{} {n} → {p}", tr("Сохранено строк:", "Rows saved:")), false),
                        Err(e) => cx.say(e.to_string(), true),
                    }
                }
            }
            let n = self.selected.len();
            if self.confirm {
                ui.label(RichText::new(format!("{} {n}?", tr("В корзину файлов:", "Move to Recycle Bin:"))).color(pal().warn));
                if ui.add(danger(tr("Да, в корзину", "Yes, move"))).clicked() {
                    let lists: Vec<Vec<String>> = self.groups.iter().map(|g| g.files.clone()).collect();
                    let (done, errs) = duplicates::trash_selected(cx.db, &lists, &self.selected);
                    let gone: HashSet<&String> = done.iter().collect();
                    for g in &mut self.groups {
                        g.files.retain(|f| !gone.contains(f));
                    }
                    self.groups.retain(|g| g.files.len() > 1);
                    self.selected.clear();
                    self.confirm = false;
                    *cx.data_gen += 1;
                    match errs.first() {
                        Some((p, e)) => cx.say(format!("{p}: {e}"), true),
                        None => cx.say(format!("{} {}", tr("В корзину:", "Trashed:"), done.len()), false),
                    }
                }
                if ui.add(pill(tr("Отмена", "Cancel"))).clicked() {
                    self.confirm = false;
                }
            } else if ui.add_enabled(n > 0, danger(&format!("{} ({n})", tr("Выбранные в корзину", "Selected to Recycle Bin")))).clicked() {
                self.confirm = true;
            }
        });
        ui.add_space(4.0);
        let mut keep_cmd: Option<(usize, Keep)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (gi, g) in self.groups.iter().take(MAX_GROUPS).enumerate() {
                card().inner_margin(12.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("{} × {}", g.files.len(), human_size(g.size))).strong());
                        ui.label(muted(format!("{} {}", tr("можно освободить", "can free"), human_size(g.waste()))));
                        ui.menu_button(tr("Оставить…", "Keep…"), |ui| {
                            for (k, label) in [
                                (Keep::Oldest, tr("старую", "oldest")),
                                (Keep::Newest, tr("новую", "newest")),
                                (Keep::Shortest, tr("с коротким путём", "shortest path")),
                                (Keep::First, tr("первую по алфавиту", "first alphabetically")),
                            ] {
                                if ui.button(label).clicked() {
                                    keep_cmd = Some((gi, k));
                                    ui.close();
                                }
                            }
                        });
                    });
                    for f in &g.files {
                        ui.horizontal(|ui| {
                            let mut on = self.selected.contains(f);
                            if ui.checkbox(&mut on, "").changed() {
                                if on {
                                    self.selected.insert(f.clone());
                                } else {
                                    self.selected.remove(f);
                                }
                            }
                            let r = ui.add(egui::Label::new(f.as_str()).truncate().sense(egui::Sense::click()));
                            if r.double_clicked() {
                                shell::open(f);
                            }
                            r.on_hover_text(tr("Двойной щелчок открывает файл", "Double-click opens the file"));
                        });
                    }
                });
                ui.add_space(4.0);
            }
            if self.groups.len() > MAX_GROUPS {
                ui.label(muted(format!("{} {MAX_GROUPS} {} {}", tr("Показаны первые", "Showing the first"), tr("групп из", "groups of"), self.groups.len())));
            }
        });
        if let Some((gi, k)) = keep_cmd {
            let g = self.groups[gi].clone();
            if let Some(keep) = choose_keep(&g.files, k) {
                self.keep_all_but(&g, &keep);
            }
        }
    }
}
