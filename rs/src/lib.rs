//! Ядро FilePilot: индекс, поиск, дубликаты, карта диска, правила. Работает без окна и без Windows.

pub mod changelog;
pub mod cli;
pub mod config;
pub mod db;
pub mod diskmap;
pub mod duplicates;
pub mod extract;
pub mod fileops;
pub mod fts;
pub mod hash;
pub mod i18n;
pub mod indexer;
pub mod report;
pub mod rules;
pub mod scan;
pub mod search;
pub mod settings;
pub mod sys_win;
pub mod update;
