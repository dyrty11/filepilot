//! Ядро FilePilot: индекс, поиск, дубликаты, карта диска, правила. Работает без окна и без Windows.

pub mod config;
pub mod db;
pub mod diskmap;
pub mod duplicates;
pub mod extract;
pub mod fileops;
pub mod hash;
pub mod indexer;
pub mod rules;
pub mod scan;
pub mod search;
pub mod settings;
