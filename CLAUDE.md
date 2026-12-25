# Контекст проекта: FilePilot

Windows-приложение (Rust, egui/eframe 0.38, MIT), владелец dyrty11. Язык общения: русский, коротко. Делать и выпускать, небольшими этапами.

## Устройство (папка `rs/`)
- Библиотека `src/lib.rs`: `db` (SQLite + FTS5, индекс совместим с прежней Python-версией, `%APPDATA%\FilePilot`), `indexer`, `scan`, `extract` (txt, docx, xlsx, pdf и др.), `search` (операторы `ext: in: name: older: newer: bigger: smaller:`, сортировка `sort_hits`), `duplicates`, `diskmap`, `rules`, `fileops` (всегда в корзину), `settings`, `update` (самообновление, SHA-256), `i18n`.
- Консоль: `src/cli.rs` (логика, тесты) и `src/bin/cli.rs` (бинарник `fp`, собирать для проверки `cargo build --no-default-features --bin fp`); в релиз кладётся `fp.exe` отдельным файлом и в Portable. Окно «Что нового»: `src/changelog.rs` + `include_str!` обоих CHANGELOG (при релизе запись версии в CHANGELOG.md и .en.md обязательна).
- Окно: `src/bin/filepilot-gui` (вкладки поиск, дубликаты, карта диска, правила, индекс, настройки). В окне не использовать значки Юникода (стрелки и др.): шрифт их не содержит.
- Релиз: workflow `rust-release.yml` по кнопке (ввод версии = `rs/Cargo.toml`): `gh api -X POST repos/dyrty11/filepilot/actions/workflows/rust-release.yml/dispatches -f ref=main -f 'inputs[version]=X.Y.Z'`. Теги не пушить. Установщик берётся из репозитория macropilot (`installer/`), старый `FilePilotSetup.exe` на Inno Setup оставлен ради самообновления старых версий.
- Проверка в песочнице: `cd rs && cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test --lib`. На Windows сборку и тесты делает GitHub Actions. Запустить окно на Linux нельзя без заглушки Windows-функций (как в MacroPilot).
- При каждом релизе: CHANGELOG.md и CHANGELOG.en.md, затем на сайте dyrty11.github.io `scripts/add-update.py "FilePilot" ...`; обновлять память (`/areas/macro-app.md`).

## Замеры индексации (24.12.2026, 2 ядра, 20 000 файлов по 13 КБ, 270 МБ текста)
- Чтение и разбор файлов: 0,5 с. Запись в SQLite без FTS: 0,6 с. Запись с FTS5: 17 с. То есть около 95% времени индексации это FTS5. Размер базы 440 МБ (текст лежит и в таблице, и в индексе).
- Поиск (200 результатов со сниппетами): 50–110 мс.
- Прототип tantivy 0.25 на том же тексте: индексация 6,5 с (в 2,6 раза быстрее), индекс 39 МБ, запрос микросекунды. Вывод: переход оправдан, но это переписывание `db`, `indexer`, `search` (запрос FTS5 → программный запрос tantivy, фильтры ext/size/date/folder как быстрые поля, переименование и удаление по id, оптимизация), перенос существующих индексов невозможен, их нужно строить заново. Не сделано: нужна проверка на Windows и согласие владельца на перестроение индекса.

## Не сделано
- Замена FTS5 на tantivy (см. замеры).
- Выбор нескольких файлов, подпись exe, проверка на настоящей Windows.
