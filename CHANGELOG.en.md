# Changelog (English)

Full history in Russian: [CHANGELOG.md](CHANGELOG.md).

## 2.6.2
- Ctrl+C and Ctrl+V work again in the search box and other fields (the window's clipboard support was switched off).

## 2.6.1
- The "Install X" button at the top of the window is easier to see: solid accent fill.

## 2.6.0
- A "Report a problem" button in settings: opens a new GitHub issue with the version, system and window language already filled in.

## 2.5.0
- Update check on every start, in the background. When a new version is out, an "Install X" button appears in the status bar; it opens the dialog with the release notes. The dialog no longer pops up by itself.
- Simpler releases: five files instead of eight (`FilePilotSetup.exe` installer, `FilePilot-Portable.zip`, `FilePilot-App.zip` for self-update, `fp.exe`, `SHA256SUMS.txt`).

## 2.4.0
- After you press "Later" in the update dialog, an "Install X" button stays in the status bar.
- When the app updates itself, the installer shows a small window: "Updating FilePilot...", a thin progress bar and a line about the current step (download, SHA-256 check, file replacement). It closes by itself; on an error it has a "Close" button and the log.

## 2.3.0
- Update dialog in the Argus style: "Current version" and "New version" cards, download size, SHA-256 verification, GitHub as the source, release notes and the buttons "View on GitHub", "Install and restart", "Later", "Skip this version". A progress bar while installing, then "Restart".
- "What's new" after an update looks the same: the version before the update, the current version and the changes from the changelog.

## 2.2.1
- File sizes in the English interface now use KB, MB, GB (they were КБ, МБ, ГБ).
- The FilePilotInstaller.exe installer follows the program window style: a start screen, setup, live speed cards while downloading, light and dark theme.

## 2.2.0
- The window is rebuilt after Argus: icon tabs on top (the selected one expands its label with an accent underline), a row of live cards below (Files, Size, Search, Indexing) with a big number and a smoothly moving chart. The last search time and the indexing speed are visible at once.
- Search results have a file type icon, size and date in a monospaced font; the details panel on the right fades in. A status bar at the bottom shows the version, file count and indexing progress. Tabs open with a smooth fade.

## 2.1.0
- New look in the style of Windows 11 (Fluent), like the Argus task manager. Light and dark themes follow the system and switch on the fly, the accent color comes from Windows settings. Segoe UI Variable font. 4 and 8 pixel corners, cards with a thin border.
- The selected menu item and the selected search result are highlighted with the accent color and a bar on the left. Charts and bars on the disk map use category colors.

## 2.0.0
- New search engine: tantivy instead of SQLite FTS5. Indexing is 2.5 times faster (20,000 files, 510 MB of text: 34 seconds before, 14 now), the index on disk is smaller (896 MB to 693 MB), search is twice as fast, and searches with type, size, date and folder filters no longer lose results.
- The index from the previous version is converted automatically on first start: files are not read again, the text already stored is reused (about 15 seconds for a 900 MB index). The index file shrinks afterwards.
- "ё" and "е" are treated as the same letter. AND, OR, NOT and quoted phrases work as before.

## 1.2.0
- Multi-select in search: Ctrl+click adds a file, Shift+click selects a range. A bar above the list offers Recycle Bin, move, copy to folder, copy paths, select all and clear.

## 1.1.0
- Console: `fp.exe` ships with the program (a separate file in the release and inside the portable zip). Commands `fp search`, `fp index`, `fp folders`, `fp stats`, `fp dups`, `fp optimize`; same index as the window. `fp search` understands the `ext:` `in:` `name:` operators and the flags `--ext`, `--in`, `--limit`, `--json`; exit code 2 when nothing is found. `fp dups` never deletes anything and has `--csv`.
- "What's new" window: after an update it shows the changes of the new versions once; reopen it with the button at the bottom left.

## 1.0.3
- Installer: the program no longer starts by itself after install, only with the "Launch" button on the last screen. The "Launch when finished" checkbox is gone. An in-app update still brings the program back.

## 1.0.2
- Search: buttons above the results set the order: relevance, name, size, date. Press again to flip the direction; the selected file stays selected.

## 0.10.2
- Hotkey Ctrl+Alt+F turns on by itself on the first start of this version (before, it was off and had to be found in the "Window" menu). Running in the tray is turned on with it, so the key keeps working after the window is closed. The status bar says the key is active; turn it off in the "Window" menu. If the combination is taken, the error code appears there.
- Duplicates: files of 100 KB and more are checked by default, so small configs and empty stubs (like `{}`) no longer show up. Change the limit in the "At least" box. The list now has a column with the modification date.

## 0.10.1
- Duplicates: files smaller than 1 KB are no longer checked by default. Tiny files such as Firefox's empty `{}` are almost always identical without being real copies. Change the limit in the "At least" box (0 includes everything); on the command line it is `--min-kb`.
- Hotkey Ctrl+Alt+F: turning it on now also turns on running in the tray; before, closing the window quit the program and the key stopped working. If the combination is taken, the status bar shows the error code.

## 0.10.0
- New Rust core: folder scanning, text extraction (txt, code, docx, xlsx, pptx, odt) and the file comparison behind duplicate search run in parallel on all CPU cores. If the core fails to load, FilePilot falls back to the previous code, just slower.
- Duplicates: only files with the same extension are compared by default. Before, `test.exe` and `test.bat` with identical content ended up in one group, and deleting such "copies" is unsafe. Untick "Same extension only" to widen the search; on the command line use `filepilot dupes --any-ext`.
- Hotkey Ctrl+Alt+F rewritten: a dedicated thread now listens for it and the window is forced to the foreground. Before, the key press might never reach the window.
- Faster index writing: bigger cache and larger batches.

## 0.9.0
- Tray icon: the "Window" menu > "Minimize to tray on close". The close button hides the window while indexing and the background refresh keep running. Click the icon to open the window; right-click gives "Open and search", "Index" and "Quit".
- Hotkey Ctrl+Alt+F (Windows, turned on in the "Window" menu): shows the FilePilot window and puts the cursor in the search box from any program. If another program already uses the combination, FilePilot tells you.
- Both features are off by default.
- File actions: right-click (or Delete) on a found file and in the "Largest files" list of the disk map. "Move to Recycle Bin" with confirmation (always the bin, never permanent), "Move to folder", "Copy to folder", "Rename". You can select several files at once. The index updates right away: a renamed or moved file is found at its new path without re-indexing.

## 0.8.0
- The `newer:7` operator in the search box: only files changed in the last 7 days (the counterpart of `older:`).
- The `name:invoice` operator searches the file name only, not the contents: `name:invoice ext:pdf`.
- Search results sort by clicking a column header (path, size, date): ascending, descending, then back to relevance. The choice is kept between searches.
- A "Compact index" button (and the `filepilot optimize` command): the index is compacted and free space goes back to the disk. The index size is shown in the status line and in `filepilot stats`.

## 0.7.0
- Indexing a whole drive is now safe and faster: system folders at the drive root (Windows, Program Files, ProgramData, Recycle Bin) and AppData are skipped, junctions are not followed, and cloud placeholders (OneDrive etc.) are not read so nothing gets downloaded.
- Folder scanning is faster: size and dates come straight from the scan with no extra disk calls (50,000 files are scanned in a fraction of a second). The progress counter no longer floods the UI, and a re-index shows a percentage based on the previous pass.
- Indexing runs at lower priority, so the computer stays responsive.
- Adding a whole drive now shows a warning about how long it takes and asks for confirmation.

## 0.6.0
- Operators in the search box: `ext:pdf,docx`, `in:"C:\Folder"`, `older:30`, `bigger:5mb`, `smaller:100kb`. They override the Filters panel; a quoted phrase is searched as is. They work in the command line too.
- Query history: Enter or Find saves the query (last 20), suggestions appear as you type.
- Drag folders from Explorer into the app window: they are added to the index and indexing starts by itself.
- CSV export for the duplicates list and the disk map table (opens in Excel right away, UTF-8 with BOM, `;` separator).
- README: install and quick start come first; running from source, command line and build moved to a "For developers" section.

## 0.5.0
- Index exclusions: in the Folders window you can exclude a whole folder or a name mask (`node_modules`, `*.tmp`, `~$*`). Files already indexed from excluded places are removed from the index on the next run. Command line: `filepilot exclude add|remove|list`.
- Search inside one folder: a "Folder" list in the Filters panel (default "All folders"). The choice is saved with saved searches. Command line: `filepilot search ... --folder <path>`.
