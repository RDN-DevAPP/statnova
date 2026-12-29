# Changelog

Semua perubahan penting pada **StatNova** dicatat dalam dokumen ini mengikuti format [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) dan [Semantic Versioning](https://semver.org/).

## [1.0.1] - 2026-12-29

### Fixed
- **Penutupan Jendela Native (`X`):** Memindahkan intercept `CloseRequested` ke sisi Rust (`CloseGuardState` + `confirm_close_window`) sehingga klik tombol `X` langsung menutup aplikasi tanpa terblokir ketika tidak ada perubahan yang belum disimpan, serta menjalankan shutdown bersih di luar thread IPC WebView2 saat konfirmasi keluar.
- **Performa & Responsivitas UI:** Memindahkan seluruh operasi berat Rust (prosedur statistik, buka/simpan dataset, eksekusi sintaks, ekspor dokumen, paging data) ke `async` + `spawn_blocking`, memisahkan bundle frontend (`React.lazy` untuk 55+ dialog & jendela, `manualChunks` Vite untuk AG Grid/ECharts/CodeMirror), mengganti renderer sel React AG Grid dengan formatter JS murni, dan membatasi sinkronisasi snapshot per-jendela.
- **Text Editor (Syntax Editor & Workbook):** Memperbaiki bug ketikan tertimpa / kursor melompat akibat self-echo debounce `updateSyntaxContent`, menambahkan Find & Replace inline (`Ctrl+F` / `Ctrl+H`), Go to Line (`Ctrl+G`), multi-line toggle comment (`Ctrl+/`), Undo/Redo/Cut/Copy/Paste/Select All yang terhubung langsung ke CodeMirror 6, serta perbaikan pergantian tema & auto-save pada Workbook Syntax/Note cell.
- **MenuBar, Shortcut & Output Viewer:** Merutekan shortcut `Ctrl+N/O/S/Shift+S/P/F/H/G/Z/Y` dan menu `Edit` sesuai jendela aktif (Data Editor, Syntax Editor, atau Output Viewer) sehingga tidak lagi salah mengeksekusi aksi Data Editor.

### Added
- **Database Import Wizard (SQLite):** Implementasi perintah `File > Import Data > Database > New Query (SQLite)...` beserta command backend `list_sqlite_tables` & `import_sqlite_query`.
- **Options Preferences (`Edit > Options...`):** Dialog pengaturan tema, mode output, gridlines, value labels, toolbar/status bar, dan akses folder log.
- **Random Number Generators (`Transform > Random Number Generators...`):** Pengaturan seed Mersenne Twister dan generator variabel acak (`RV.NORMAL`, `RV.UNIFORM`, `RV.BERNOULLI`, `RV.POISSON`) lengkap dengan Paste ke Syntax.
- **Toolbar Print & Recall Dialogs:** Mengaktifkan tombol `Print` (`Ctrl+P` + `@media print`) dan dropdown `Recall Recently Used Dialogs` yang tersimpan di `localStorage`, serta mengaktifkan seluruh menu Data/Transform yang sebelumnya masih placeholder (`Define Variable Properties`, `Set Measurement Level for Unknown`, `Copy Data Properties`, `Define Dates and Times`, `Date and Time Wizard`, `Create Time Series`).

## [1.0.0] - 2026-12-29

### Added
- **95 Prosedur Statistik 100% Pure Rust** di 4 modul: `stat-base` (23), `stat-glm` (20), `stat-ml` (13), dan `stat-addons` (39), dengan paralelisasi deterministik `rayon` untuk Bootstrap dan *column-equilibrated SVD* untuk ketelitian regresi NIST StRD.
- **Desktop App Lintas Platform (Tauri v2 + React 19 + TypeScript):** 3 jendela independen (*Data Editor* AG Grid, *Output Viewer* Classic + Workbook Mode, *Syntax Editor* CodeMirror 6) dengan Undo/Redo penuh.
- **Visualisasi Interaktif Apache ECharts:** Chart Builder drag-and-drop, Legacy Chart Dialogs, Interactive Chart Editor (Fit Line linear/quadratic/LOESS, 4 palet warna, anotasi, ekspor PNG 300 DPI & SVG), serta peta GeoJSON Choropleth.
- **Custom Dialog Builder & Offline Extension Hub (`.sncd.json`):** Rakitan dialog kustom berbasis SPSS Syntax, Python 3, atau R yang bekerja 100% offline.
- **Headless CLI (`statnova`):** Subcommand `run`, `job`, `check`, `convert`, dan `inspect` untuk otomasi batch `.sps` dan `.spj`.
- **I/O & Ekspor Lengkap:** Baca/tulis `.sav`, `.zsav`, `.por`, `.snv`, `.snvo`, `.xlsx`, `.xls`, `.ods`, `.csv`, `.tsv`, `.dta`, `.sas7bdat`, `.parquet`, `.json`, SQLite/ODBC, plus ekspor laporan Pure Rust ke HTML, DOCX, XLSX, PDF, LaTeX, Markdown, TXT, dan JSON.
- **Kesiapan Rilis Multi-OS:** Unsaved changes guard pada 3 jendela + `File > Exit`, persistent daily file logging (`tracing`) + panic hook, `fileAssociations` + startup file handler (Windows/Linux CLI args & macOS `RunEvent::Opened`), `tauri-plugin-updater` offline-safe, `LICENSE` (MIT), `THIRD_PARTY_NOTICES.md`, dan matriks GitHub Actions Windows/macOS/Linux.
- **Validasi Numerik:** Suite offline NIST StRD (`NumAcc1–4`, `Michelso`, `Norris`, `Pontius`, `Longley`, `SmLs01–03`, `Misra1a`) dan *global edge-case sweep* seluruh 95 prosedur (140/140 test lulus).
