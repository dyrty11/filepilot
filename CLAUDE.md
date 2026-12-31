# Контекст проекта: FilePilot

Windows-приложение (Rust, egui/eframe 0.38, MIT), владелец dyrty11. Язык общения: русский, коротко. Делать и выпускать, небольшими этапами.

## Оформление (с 2.1.0, по просьбе владельца)
- Как у Argus (Windows 11, Fluent): `rs/src/bin/filepilot-gui/theme.rs` (тот же код, что в MacroPilot `theme.rs`): палитра `pal()` для светлой и тёмной темы, обновляется `theme::sync` в начале кадра; акцент из реестра Windows; радиусы 4 и 8; `selection_bar`, `card()`, `primary()`. С 2.2.0 окно как у Argus: `fx.rs` (`nav` значки сверху, `band` ряд живых карточек с графиками `Series`, `tile`, `enter`, `anim`) и `icons.rs` — те же файлы, что в MacroPilot (значки File, Sheet и др. только для FilePilot). Боковой панели нет; индексация, версия и заметка — в верхнем ряду и строке состояния (`header`, `band`, `status_bar` в `app.rs`). Цвета брать только из `pal()`, своих констант не заводить. Для снимков `FILEPILOT_THEME=light|dark`. Изменения темы вносить в оба репозитория.

## Устройство (папка `rs/`)
- Библиотека `src/lib.rs`: `db` (SQLite: файлы и их текст, `%APPDATA%\FilePilot\index.db`) и `fts` (tantivy, обратный индекс в `index.tv` рядом; номер документа = `files.id`, текст в индексе не хранится), `indexer`, `scan`, `extract` (txt, docx, xlsx, pdf и др.), `search` (операторы `ext: in: name: older: newer: bigger: smaller:`, сортировка `sort_hits`), `duplicates`, `diskmap`, `rules`, `fileops` (всегда в корзину), `settings`, `update` (самообновление, SHA-256), `i18n`.
- Консоль: `src/cli.rs` (логика, тесты) и `src/bin/cli.rs` (бинарник `fp`, собирать для проверки `cargo build --no-default-features --bin fp`); в релиз кладётся `fp.exe` отдельным файлом и в Portable. Окно «Что нового»: `src/changelog.rs` + `include_str!` обоих CHANGELOG (при релизе запись версии в CHANGELOG.md и .en.md обязательна).
- Установщик `FilePilotSetup.exe` в том же стиле Argus (начальный экран, настройка, живые карточки), исходники берутся из macropilot по закреплённому коммиту в `rust-release.yml`; при изменении установщика обновлять `ref` и выпускать новый релиз (отдельный workflow `installer.yml` удалён 30.12.2026). Любое новое приложение владельца: и окно, и установщик в этом стиле.
- Окно: `src/bin/filepilot-gui` (вкладки поиск, дубликаты, карта диска, правила, индекс, настройки). В окне не использовать значки Юникода (стрелки и др.): шрифт их не содержит.
- Релиз: workflow `rust-release.yml` по кнопке (ввод версии = `rs/Cargo.toml`): `gh api -X POST repos/dyrty11/filepilot/actions/workflows/rust-release.yml/dispatches -f ref=main -f 'inputs[version]=X.Y.Z'`. Теги не пушить. Установщик берётся из репозитория macropilot (`installer/`), старый `FilePilotSetup.exe` на Inno Setup оставлен ради самообновления старых версий.
- Проверка в песочнице: `cd rs && cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test --lib`. На Windows сборку и тесты делает GitHub Actions. Запустить окно на Linux нельзя без заглушки Windows-функций (как в MacroPilot).
- При каждом релизе: CHANGELOG.md и CHANGELOG.en.md, затем на сайте dyrty11.github.io `scripts/add-update.py "FilePilot" ...`; обновлять память (`/areas/macro-app.md`).

## Поиск на tantivy (2.0.0, 26.12.2026)
- SQLite остаётся источником правды (метаданные и текст), tantivy только слова → `files.id`; фильтры ext/size/mtime/папка лежат в индексе быстрыми полями (папка: все предки файла как термы поля `dirs`). Выдержки (`search::make_snippet`) строятся из текста в SQLite, сортировка по релевантности, «ё»=«е» (`fts::fold`).
- Запись: SQLite-транзакция с `RETURNING id`, затем `Fts::put` пачкой (писатель берётся на одну пачку, при занятости ждёт до 30 с). Таблица и поиск могут разойтись при сбое между двумя коммитами: `Db::ensure_fts`/`rebuild_fts` перестраивают поиск из текста в SQLite, `index_folders` вызывает это в начале.
- Старый индекс (FTS5, `PRAGMA user_version` < 2) открывается с `needs_rebuild`; окно запускает перестройку фоном (`start_index`), консоль при `search`/`dups`/`optimize`. После неё таблица `files_fts` и триггеры удаляются, файл сжимается (`VACUUM`). Тест `old_fts5_index_is_migrated`.
- Записи в тестах вставлять через `Db::add_record` (пишет и в таблицу, и в поиск), а не `conn.execute`.
- Замер (2 ядра, 20 000 файлов, 510 МБ текста, слова случайные): индексация 14 с против 34,5 с у FTS5 (измерено сборкой 1.2.0 на тех же файлах), на диске 693 МБ против 896 МБ, поиск слова с 200 результатами и выдержками 0,12 с против 0,32 с (с запуском процесса). Индекс tantivy около 180 МБ, текст в SQLite 510 МБ. Перенос старого индекса в 896 МБ: 15 с.

## Прежние замеры FTS5 (24.12.2026, 270 МБ текста)
- Запись с FTS5: 17 с против 0,6 с без неё; база 440 МБ; поиск 50–110 мс.

## Не сделано
- Подпись exe, проверка на настоящей Windows (в том числе перенос большого старого индекса и блокировки файлов tantivy на Windows).

- Окно обновления и «Что нового» (2.3.0, как у Argus): `rs/src/bin/filepilot-gui/update_ui.rs` (тот же файл, что в MacroPilot, `theme::pal` вместо `cur`), вызов `update_dialog`/`whats_new_window` в `app.rs`. Кнопки: «Установить и перезапустить», «Позже», «Пропустить версию». Снимки: `FILEPILOT_FAKE_UPDATE=1`, `FILEPILOT_NEWS=1`. `update::Release` с `size` и `date`.

- 2.4.0: кнопка «Установить X» в строке состояния после «Позже»; установщик (закреплён на коммите macropilot b1b6447 в `rust-release.yml`) при `/SILENT` показывает малое окно.

- 2.5.0 (30.12.2026): в релизе пять файлов: `FilePilotSetup.exe`, `FilePilot-Portable.zip`, `FilePilot-App.zip` (самообновление), `fp.exe`, `SHA256SUMS.txt`. Убраны `FilePilotInstaller.exe` (дубликат) и `FilePilotSetup-X.exe` (нужен был только Python-версии до 1.0). Старые релизы не трогали. Проверка обновлений при каждом запуске; окно обновления открывается по кнопке «Установить X» в строке состояния, само не выскакивает.

- 2.6.0 (31.12.2026): кнопка «Сообщить о проблеме» в настройках (`rs/src/report.rs`, тот же файл, что в MacroPilot; адрес новой заявки с версией, системой, языком).

- 2.6.1 (31.12.2026): кнопка «Установить X» сплошная акцентная (заметнее).
