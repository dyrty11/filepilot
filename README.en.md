# FilePilot

[Русский](README.md) · **English**

A local Windows app: search inside your files, find duplicates, see what takes up disk space, and auto-sort files with rules.
Everything runs on your computer and the index is stored locally. Open source, MIT license.

**[Download the installer](https://github.com/dyrty11/filepilot/releases/latest/download/FilePilotSetup.exe)** · [Portable version (.zip)](https://github.com/dyrty11/filepilot/releases/latest/download/FilePilot-Portable.zip) · [Project page on my site](https://dyrty11.github.io/project-filepilot.html) · [All releases](../../releases)

![Content search](docs/screenshots/search-en.png)

## Features

- **Full-text search** (txt, code, pdf, docx, xlsx, pptx, odt and more): filters by extension, size and age, operators right in the query (`ext:pdf bigger:5mb`), query history, a view of the found text with highlighting, saved searches, CSV export.
- **Duplicates**: compared by content, list export to CSV. Choose which copy to keep (oldest, newest, shortest path). Files only go to the Recycle Bin, and at least one copy always stays in every group.
- **File actions**: right-click a found file or one in "Largest files": Recycle Bin (with confirmation), move, copy, rename. The index updates immediately.
- **Disk map**: largest files, folders and file types, with a donut chart.
- **Auto-sorting rules**: move, archive to zip or send to the Recycle Bin by folder, extension, name pattern and file age. "Dry run" shows the result before you apply it. There is no permanent delete.
- **Tray and hotkey** Ctrl+Alt+F (Settings): closing hides the window in the tray, the hotkey opens search from any program.
- **Index**: add folders by dragging them into the window, auto-index on start, background refresh on a timer (15 minutes, hour, 6 hours), exclusions (folders and name masks), cancel, clear and compact. A whole drive is safe to index: system folders, AppData and OneDrive placeholders are skipped, and priority is low.
- **Russian and English interface**: chosen by system language or in Settings.
- **Updates**: a daily check, one-click install with SHA-256 verification.
- **Privacy**: files, index and paths are never sent anywhere. The only network request is the update check on GitHub (can be turned off).

Version 1.0 is a from-scratch rewrite in Rust: one small exe, no Python or Qt. The index and settings of earlier versions are picked up automatically. Command-line commands (`filepilot search` and others) are not in 1.0 yet.

| Duplicates | Disk map |
|---|---|
| ![Duplicates](docs/screenshots/duplicates-en.png) | ![Disk map](docs/screenshots/diskmap-en.png) |
| **Rules** | **Rule dry run** |
| ![Rules](docs/screenshots/rules-en.png) | ![Dry run](docs/screenshots/rules-dry-en.png) |

## Console

`fp.exe` from the release uses the same index as the window:

```
fp index D:\Documents
fp search contract --ext pdf,docx --limit 10
fp search "ext:txt in:D:\Work report" --json
fp dups --min-kb 100 --csv duplicates.csv
fp stats
```

`fp help` lists every command. Exit code 2 means "nothing found". The console only lists duplicates; they are deleted in the window, always to the Recycle Bin.

## Install (Windows 10/11)

Download from the [site](https://dyrty11.github.io/project-filepilot.html) or the [Releases](../../releases) page:

- [`FilePilotSetup.exe`](https://github.com/dyrty11/filepilot/releases/latest/download/FilePilotSetup.exe): installer (Russian and English, upgrades version 0.1 in place);
- [`FilePilot-Portable.zip`](https://github.com/dyrty11/filepilot/releases/latest/download/FilePilot-Portable.zip): portable version, unzip and run `FilePilot.exe`. Data is kept in the `FilePilotData` folder next to the program.

SHA-256 checksums are in [`SHA256SUMS.txt`](https://github.com/dyrty11/filepilot/releases/latest/download/SHA256SUMS.txt) in the same release. Check in PowerShell:

```
Get-FileHash .\FilePilotSetup.exe -Algorithm SHA256
```

Windows SmartScreen may say "Windows protected your PC". That happens with any exe that has no paid digital signature and does not mean there is a virus inside. Compare the hash, then click "More info" → "Run anyway". The source code is open and the exe is built by GitHub Actions from this repository.

## Quick start

1. Drag a folder from Explorer into the app window (or "Folders" → "Add"). Indexing starts by itself.
2. Type a word or phrase on the "Search" tab. Enter saves the query; the down arrow shows your history.
3. Narrow the search right in the query box:

| Operator | What it does | Example |
|---|---|---|
| `ext:` | extensions, comma-separated | `contract ext:pdf,docx` |
| `in:` | search inside a folder | `in:"C:\Work" report` |
| `name:` | search in the file name only | `name:invoice ext:pdf` |
| `older:` | files older than N days | `older:30` |
| `newer:` | changed in the last N days | `newer:7` |
| `bigger:` / `smaller:` | size (`kb`, `mb`, `gb`, megabytes by default) | `bigger:5mb` |

Operators override the "Filters" panel. A quoted phrase is searched as is: `"ext:pdf"` finds that text.

## Updates

Once a day (can be turned off in Settings) the program makes one request to GitHub and offers to install a new version if there is one. The archive is downloaded only from github.com, checked against the SHA-256 in `SHA256SUMS.txt`, then the exe is replaced and the program asks for a restart. Your data is untouched.

## For developers

The code is in `rs/`. The core (`rs/src/*.rs`: SQLite and tantivy index, search, duplicates, disk map, rules, updates) runs without a window and without Windows; the window is built with egui (`rs/src/bin/filepilot-gui`).

```
cd rs
cargo test --lib --no-default-features   # core
cargo run                                # window (Windows, Linux)
```

Releases are built by `.github/workflows/rust-release.yml` (manual run, the version must match `rs/Cargo.toml`): `FilePilot-App.zip`, `FilePilot-Portable.zip`, the installer and `SHA256SUMS.txt`. The `filepilot/` and `native/` folders are the earlier Python version (up to 0.10.2), kept for history.

## License

MIT, see [LICENSE](LICENSE). Rust libraries: see `cargo tree`; the earlier Python version used PySide6 (LGPLv3), see [THIRD_PARTY.md](THIRD_PARTY.md).
