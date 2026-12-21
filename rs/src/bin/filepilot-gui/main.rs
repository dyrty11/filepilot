#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod disk;
mod dupes;
mod jobs;
mod rules;
mod search;
mod settings_tab;
mod shell;
mod theme;
mod tray;
mod widgets;

fn main() -> eframe::Result {
    app::run()
}
