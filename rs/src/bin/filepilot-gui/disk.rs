//! Вкладка «Карта диска»: кольцо по типам файлов, папки по размеру, самые крупные файлы.

use super::app::{file_menu, Cx};
use super::jobs::Job;
use super::theme::*;
use super::widgets::{bar, stat};
use eframe::egui::{self, Color32, RichText, Sense, Stroke};
use filepilot::config::{format_time, human_size};
use filepilot::db::{Db, Stats};
use filepilot::diskmap::{self, FolderRow, TypeRow, NO_EXT_LABEL, ROOT_LABEL};
use filepilot::i18n::tr;
use filepilot::search::Hit;

#[derive(Default, Clone)]
pub struct DiskData {
    stats: Stats,
    types: Vec<TypeRow>,
    folders: Vec<FolderRow>,
    top: Vec<Hit>,
}

#[derive(Default)]
pub struct DiskTab {
    job: Job<DiskData>,
    data: Option<DiskData>,
    seen_gen: Option<u64>,
}

fn ring(ui: &mut egui::Ui, parts: &[(f64, Color32)], size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    let (c, r) = (rect.center(), size / 2.0 - 12.0);
    let total: f64 = parts.iter().map(|p| p.0).sum::<f64>().max(1.0);
    let mut a0 = -std::f32::consts::FRAC_PI_2;
    for (v, col) in parts {
        let span = (*v / total) as f32 * std::f32::consts::TAU;
        let steps = ((span / 0.05).ceil() as usize).max(2);
        let pts: Vec<egui::Pos2> = (0..=steps)
            .map(|i| {
                let a = a0 + span * i as f32 / steps as f32;
                c + egui::vec2(a.cos(), a.sin()) * r
            })
            .collect();
        ui.painter().add(egui::Shape::line(pts, Stroke::new(22.0, *col)));
        a0 += span;
    }
}

fn dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 5.0, color);
}

fn type_name(ext: &str) -> String {
    if ext == NO_EXT_LABEL {
        tr("(без расширения)", "(no extension)").to_string()
    } else {
        ext.to_string()
    }
}

impl DiskTab {
    fn start(&mut self, cx: &mut Cx) {
        let roots = cx.settings.folders.clone();
        self.job.start(cx.ctx, move |_, _| match Db::open_default() {
            Ok(db) => DiskData {
                stats: db.stats(),
                types: diskmap::by_type(&db, 30),
                folders: diskmap::by_folder(&db, &roots, 40),
                top: diskmap::top_files(&db, 100, 0),
            },
            Err(_) => DiskData::default(),
        });
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, cx: &mut Cx) {
        if let Some(d) = self.job.take() {
            self.data = Some(d);
        }
        if self.seen_gen != Some(*cx.data_gen) {
            self.seen_gen = Some(*cx.data_gen);
            self.start(cx);
        }
        ui.horizontal(|ui| {
            ui.label(title(tr("Карта диска", "Disk map")));
            if self.job.running() {
                ui.add(egui::Spinner::new());
            }
        });
        let Some(d) = self.data.clone() else { return };
        if d.stats.files == 0 {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(muted(tr("Индекс пуст: добавьте папки на вкладке «Индекс».", "The index is empty: add folders on the Index tab.")))
            });
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.horizontal(|ui| {
                stat(ui, d.stats.files.to_string(), tr("файлов в индексе", "files indexed"));
                ui.add_space(24.0);
                stat(ui, human_size(d.stats.bytes), tr("общий размер", "total size"));
            });
            ui.add_space(6.0);
            ui.horizontal_top(|ui| {
                let w = (ui.available_width() - 12.0) / 2.0;
                ui.allocate_ui(egui::vec2(w, 0.0), |ui| {
                    ui.vertical(|ui| {
                        card().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(tr("По типам файлов", "By file type")).strong());
                            let items: Vec<(String, u64)> = d.types.iter().map(|t| (type_name(&t.ext), t.size)).collect();
                            let (top, rest) = diskmap::group_top(&items, 7);
                            let mut parts: Vec<(f64, Color32)> = top.iter().enumerate().map(|(i, t)| (t.1 as f64, PALETTE[i % 7])).collect();
                            if rest > 0 {
                                parts.push((rest as f64, PALETTE[7]));
                            }
                            ui.horizontal(|ui| {
                                ring(ui, &parts, 170.0);
                                ui.vertical(|ui| {
                                    for (i, t) in top.iter().enumerate() {
                                        ui.horizontal(|ui| {
                                            dot(ui, PALETTE[i % 7]);
                                            ui.label(format!("{}  {}", t.0, human_size(t.1)));
                                        });
                                    }
                                    if rest > 0 {
                                        ui.horizontal(|ui| {
                                            dot(ui, PALETTE[7]);
                                            ui.label(format!("{}  {}", tr("прочее", "other"), human_size(rest)));
                                        });
                                    }
                                });
                            });
                        });
                    })
                });
                ui.allocate_ui(egui::vec2(ui.available_width(), 0.0), |ui| {
                    ui.vertical(|ui| {
                        card().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(tr("Папки по размеру", "Folders by size")).strong());
                            for (i, f) in d.folders.iter().take(9).enumerate() {
                                let name = f.folder.replace(ROOT_LABEL, tr("(файлы в корне)", "(files in root)"));
                                ui.add(egui::Label::new(name).truncate());
                                ui.horizontal(|ui| {
                                    bar(ui, f.share as f32, PALETTE[i % 7], (ui.available_width() - 150.0).max(60.0));
                                    ui.label(muted(format!("{} · {}", human_size(f.size), f.files)));
                                });
                            }
                        });
                    })
                });
            });
            ui.add_space(8.0);
            card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(tr("Самые крупные файлы", "Largest files")).strong());
                for h in d.top.iter().take(50) {
                    let r = ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(egui::vec2(90.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.label(RichText::new(human_size(h.size)).strong())
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(muted(format_time(h.mtime)));
                            ui.add(egui::Label::new(h.path.as_str()).truncate());
                        });
                    });
                    let path = h.path.clone();
                    r.response.interact(Sense::click()).context_menu(|ui| file_menu(ui, cx, &path));
                }
                ui.label(muted(tr("Правый щелчок по файлу открывает действия.", "Right-click a file for actions.")));
            });
        });
    }
}
