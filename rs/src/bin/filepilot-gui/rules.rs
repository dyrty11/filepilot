//! Вкладка «Правила»: перенос, архивация и корзина по условиям. «Пробный запуск» показывает результат до применения.

use super::app::Cx;
use super::jobs::Job;
use super::shell;
use super::theme::*;
use eframe::egui::{self, RichText};
use filepilot::config::human_size;
use filepilot::db::Db;
use filepilot::i18n::tr;
use filepilot::rules::{self, Action, Done, Rule};

type RunResult = Result<Vec<Done>, String>;

pub struct RulesTab {
    rules: Vec<Rule>,
    sel: Option<usize>,
    edit: Rule,
    ext_text: String,
    older: u32,
    job: Job<(bool, RunResult)>,
    result: Option<(bool, RunResult)>,
    confirm: bool,
    auto: bool,
}

fn action_label(a: Action) -> &'static str {
    match a {
        Action::Move => tr("Переместить", "Move"),
        Action::Archive => tr("Архивировать (zip)", "Archive (zip)"),
        Action::Trash => tr("В корзину", "Recycle Bin"),
    }
}

impl RulesTab {
    pub fn new() -> RulesTab {
        RulesTab {
            rules: rules::load_rules(),
            sel: None,
            edit: Rule::default(),
            ext_text: String::new(),
            older: 0,
            job: Job::default(),
            result: None,
            confirm: false,
            auto: std::env::var_os("FILEPILOT_AUTORUN").is_some(),
        }
    }

    fn load_edit(&mut self, i: Option<usize>) {
        self.sel = i;
        self.edit = i.and_then(|i| self.rules.get(i).cloned()).unwrap_or_default();
        self.ext_text = self.edit.ext.join(", ");
        self.older = self.edit.older_than_days.unwrap_or(0);
        self.result = None;
        self.confirm = false;
    }

    /// Правка из полей формы собирается в правило.
    fn built(&self) -> Rule {
        let mut r = self.edit.clone();
        r.ext = filepilot::search::parse_exts(&self.ext_text);
        r.older_than_days = Some(self.older).filter(|v| *v > 0);
        r.pattern = r.pattern.filter(|p| !p.trim().is_empty());
        r
    }

    fn save(&mut self, cx: &mut Cx) -> bool {
        let r = self.built();
        if let Some(e) = r.validate() {
            cx.say(e, true);
            return false;
        }
        match self.sel {
            Some(i) if i < self.rules.len() => self.rules[i] = r,
            _ => {
                self.rules.push(r);
                self.sel = Some(self.rules.len() - 1);
            }
        }
        match rules::save_rules(&self.rules) {
            Ok(()) => cx.say(tr("Правило сохранено.", "Rule saved."), false),
            Err(e) => cx.say(e.to_string(), true),
        }
        true
    }

    fn run(&mut self, cx: &mut Cx, dry: bool) {
        let rule = self.built();
        self.confirm = false;
        self.result = None;
        self.job.start(cx.ctx, move |cancel, report| {
            let r = match Db::open_default() {
                Ok(mut db) => rules::apply(&mut db, &rule, dry, cancel, &mut |d, t| report(d as u64, t as u64, "")),
                Err(e) => Err(e.to_string()),
            };
            (dry, r)
        });
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        if let Some(r) = self.job.take() {
            if !r.0 {
                *cx.data_gen += 1;
            }
            self.result = Some(r);
        }
        if std::mem::take(&mut self.auto) && !self.rules.is_empty() {
            self.load_edit(Some(0));
            if std::env::var("FILEPILOT_AUTORUN").as_deref() != Ok("select") {
                self.run(cx, true);
            }
        }
        ui.label(title(tr("Правила автосортировки", "Sorting rules")));
        ui.label(muted(tr(
            "Постоянного удаления нет: самое жёсткое действие — корзина. Сначала нажмите «Пробный запуск».",
            "There is no permanent deletion: the harshest action is the Recycle Bin. Start with “Dry run”.",
        )));
        ui.horizontal_top(|ui| {
            egui::Frame::new().fill(pal().side).corner_radius(8).inner_margin(12.0).show(ui, |ui| {
                ui.set_width(240.0);
                ui.set_min_height(ui.available_height());
                ui.vertical(|ui| {
                    if ui.add(primary(tr("Новое правило", "New rule"))).clicked() {
                        self.load_edit(None);
                    }
                    let mut pick = None;
                    let mut toggled = false;
                    for (i, r) in self.rules.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            toggled |= ui.checkbox(&mut r.enabled, "").changed();
                            let on = self.sel == Some(i);
                            if ui
                                .add(
                                    egui::Button::new(RichText::new(&r.name).color(if on { pal().text } else { pal().text2 }))
                                        .fill(if on { pal().accent_soft } else { egui::Color32::TRANSPARENT })
                                        .stroke(egui::Stroke::NONE)
                                        .min_size(egui::vec2(180.0, 28.0)),
                                )
                                .clicked()
                            {
                                pick = Some(i);
                            }
                        });
                    }
                    if toggled {
                        let _ = rules::save_rules(&self.rules);
                    }
                    if let Some(i) = pick {
                        self.load_edit(Some(i));
                    }
                    if self.rules.is_empty() {
                        ui.label(muted(tr("Правил пока нет.", "No rules yet.")));
                    }
                });
            });
            ui.vertical(|ui| {
                card().show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::Grid::new("rule-form").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        ui.label(tr("Название", "Name"));
                        ui.add(egui::TextEdit::singleline(&mut self.edit.name).desired_width(260.0));
                        ui.end_row();
                        ui.label(tr("Действие", "Action"));
                        egui::ComboBox::from_id_salt("act").selected_text(action_label(self.edit.action)).show_ui(ui, |ui| {
                            for a in Action::ALL {
                                ui.selectable_value(&mut self.edit.action, a, action_label(a));
                            }
                        });
                        ui.end_row();
                        ui.label(tr("Папка-источник", "Source folder"));
                        folder_field(ui, &mut self.edit.folder);
                        ui.end_row();
                        ui.label(tr("Расширения", "Extensions"));
                        ui.add(egui::TextEdit::singleline(&mut self.ext_text).hint_text("pdf, docx").desired_width(260.0));
                        ui.end_row();
                        ui.label(tr("Шаблон имени", "Name pattern"));
                        let mut pat = self.edit.pattern.clone().unwrap_or_default();
                        if ui.add(egui::TextEdit::singleline(&mut pat).hint_text("отчёт*").desired_width(260.0)).changed() {
                            self.edit.pattern = Some(pat);
                        }
                        ui.end_row();
                        ui.label(tr("Старше", "Older than"));
                        ui.add(egui::DragValue::new(&mut self.older).range(0..=36500).suffix(tr(" дн", " d")));
                        ui.end_row();
                        if self.edit.action != Action::Trash {
                            ui.label(tr("Папка назначения", "Destination"));
                            folder_field(ui, &mut self.edit.dest);
                            ui.end_row();
                        }
                    });
                    ui.horizontal(|ui| {
                        let busy = self.job.running();
                        if ui.add(primary(tr("Сохранить", "Save"))).clicked() {
                            self.save(cx);
                        }
                        if ui.add_enabled(!busy, pill(tr("Пробный запуск", "Dry run"))).clicked() && self.built().validate().is_none() {
                            self.run(cx, true);
                        }
                        if self.confirm {
                            if ui.add(danger(tr("Да, выполнить", "Yes, run"))).clicked() {
                                self.run(cx, false);
                            }
                            if ui.add(pill(tr("Отмена", "Cancel"))).clicked() {
                                self.confirm = false;
                            }
                        } else if ui.add_enabled(!busy, pill(tr("Выполнить…", "Run…"))).clicked() && self.built().validate().is_none() {
                            self.confirm = true;
                        }
                        if let Some(i) = self.sel {
                            if ui.add(pill(tr("Удалить правило", "Delete rule"))).clicked() {
                                self.rules.remove(i);
                                let _ = rules::save_rules(&self.rules);
                                self.load_edit(None);
                            }
                        }
                        if busy {
                            ui.add(egui::Spinner::new());
                            if ui.add(pill(tr("Остановить", "Stop"))).clicked() {
                                self.job.stop();
                            }
                        }
                    });
                });
                self.result_ui(ui);
            });
        });
    }

    fn result_ui(&mut self, ui: &mut egui::Ui) {
        let Some((dry, res)) = &self.result else { return };
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            match res {
                Err(e) => {
                    ui.colored_label(pal().warn, e);
                }
                Ok(items) => {
                    let errs = items.iter().filter(|d| d.error.is_some()).count();
                    let total: u64 = items.iter().map(|d| d.size).sum();
                    ui.label(
                        RichText::new(format!(
                            "{} {} · {} · {} {}",
                            if *dry {
                                tr("Пробный запуск, файлов:", "Dry run, files:")
                            } else {
                                tr("Выполнено, файлов:", "Done, files:")
                            },
                            items.len(),
                            human_size(total),
                            tr("ошибок:", "errors:"),
                            errs
                        ))
                        .strong(),
                    );
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for d in items.iter().take(300) {
                            let dest = d.dest.as_deref().map(|x| format!("  ->  {x}")).unwrap_or_default();
                            let name = std::path::Path::new(&d.file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| d.file.clone());
                            let text = format!("{name}{dest}");
                            match &d.error {
                                Some(e) => ui.add(egui::Label::new(RichText::new(format!("{text}  ({e})")).color(pal().warn)).truncate()),
                                None => ui.add(egui::Label::new(text).truncate()),
                            };
                        }
                        if items.len() > 300 {
                            ui.label(muted(format!("… {}", items.len() - 300)));
                        }
                    });
                }
            }
        });
    }
}

fn folder_field(ui: &mut egui::Ui, value: &mut Option<String>) {
    ui.horizontal(|ui| {
        let mut t = value.clone().unwrap_or_default();
        if ui.add(egui::TextEdit::singleline(&mut t).desired_width(190.0)).changed() {
            *value = Some(t);
        }
        if ui.add(pill(tr("Обзор…", "Browse…"))).clicked() {
            if let Some(f) = shell::pick_folder() {
                *value = Some(f);
            }
        }
    });
}
