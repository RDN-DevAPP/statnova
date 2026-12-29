# Arsitektur StatNova

Dokumen ini merangkum arsitektur **StatNova v0.1.0** — suite analisis statistik *offline-first* berbasis **Pure Rust**, **Tauri v2**, dan **React 19 + TypeScript**.

## 1. Alur Sistem (Desktop & CLI)

```mermaid
flowchart LR
  UI["React 19 + TypeScript\n(Data Editor, Output Viewer, Syntax Editor, ECharts)"]
  IPC["Tauri v2 IPC Commands\n(apps/desktop/src-tauri)"]
  CLI["statnova CLI\n(crates/stat-cli)"]
  SYN["stat-syntax\n(.sps Parser, Executor, Paste, .spj)"]
  CORE["stat-core\n(Dataset/Polars, Metadata, OutputDocument, ProcedureRegistry)"]
  IO["stat-io & stat-transform\n(.sav/.zsav/.xlsx/.csv/.parquet/SQLite/ODBC)"]
  ENG["Statistical Engines\nstat-base (23) · stat-glm (20) · stat-ml (13) · stat-addons (39)"]
  OUT["stat-output\n(3D Pivot Engine, OMS, HTML/DOCX/XLSX/PDF/LaTeX/MD/JSON)"]

  UI <--> IPC
  IPC --> SYN
  IPC --> CORE
  IPC --> IO
  IPC --> ENG
  IPC --> OUT
  CLI --> SYN
  CLI --> IO
  CLI --> ENG
  CLI --> OUT
  SYN --> CORE
  ENG --> CORE
  OUT --> CORE
```

- **Frontend (`apps/desktop/src/`):** Menyajikan 3 jendela independen bergaya SPSS (`DataEditorWindow`, `OutputViewerWindow`, `SyntaxEditorWindow`), state terpusat Zustand (`useAppStore`), virtual grid **AG Grid**, editor sintaks **CodeMirror 6**, dan visualisasi **Apache ECharts** (Chart Builder, Legacy Charts, Chart Editor + GeoJSON).
- **Desktop Backend (`apps/desktop/src-tauri/`):** Mengelola `AppState` multi-dataset dengan `EditHistory` & `OutputEditHistory` (Undo/Redo), `StartupArgsState` untuk *file associations*, *persistent file logging* (`tracing-subscriber` + `tracing-appender`), serta *panic hook* ke `AppData`.
- **Headless CLI (`crates/stat-cli` → binary `statnova`):** Menggunakan engine yang persis sama dengan aplikasi desktop tanpa ketergantungan GUI/WebView untuk otomasi batch `.sps` dan Production Facility `.spj`.

## 2. Daftar Crate Workspace

| Path | Peran Utama |
|---|---|
| `crates/stat-core` | Model `Dataset` (berbasis Polars), 11 atribut `VariableMetadata`, `PivotTable`, `ChartSpec`, kontrak `StatisticalProcedure` & `ProcedureRegistry`. |
| `crates/stat-io` | Baca/tulis `.sav`, `.zsav`, `.por`, `.snv`, `.csv`/`.tsv`, `.xlsx`/`.xls`/`.ods`, `.dta`, `.sas7bdat`, `.parquet`, `.json`, plus koneksi SQLite & ODBC. |
| `crates/stat-transform` | Compute/IF expression parser, Recode, Auto Recode, Dummy, Binning, Rank, Sort/Split/Select/Weight, Merge, Restructure, Aggregate, Validasi & ADP. |
| `crates/stat-output` | `OutputDocument` (`.snvo`), mesin Pivot Table 3D, Workbook Mode, OMS, serta eksportir Pure Rust (`HTML`, `DOCX`, `XLSX`, `PDF`, `LaTeX`, `Markdown`, `TXT`, `JSON`). |
| `crates/stat-syntax` | Lexer/Parser/Executor sintaks SPSS (`.sps`), generator tombol `Paste`, Production Facility (`.spj`), dan *subprocess bridge* opsional ke Python 3 & R. |
| `crates/stat-base` | 23 prosedur statistik dasar (Deskriptif, Compare Means, Korelasi, Reliabilitas/MDS, Nonparametrik, Multiple Response, SPC/Pareto). |
| `crates/stat-glm` | 20 prosedur regresi lanjutan, GLM (Type I–IV SS), GZLM, GEE, dan Mixed Models (REML/ML). |
| `crates/stat-ml` | 13 prosedur Multivariat & ML (Factor Analysis, CA/MCA, CATPCA/CATREG, Cluster, Discriminant, KNN, ROC/DeLong, Decision Trees, MLP & RBF). |
| `crates/stat-addons` | 39 prosedur spesialis (Survival, Forecasting/ARIMA/TCM, Bayesian, Bootstrap `rayon`/Exact, MVA/MI Rubin, Complex Samples, Custom Tables, Meta-Analysis, Loglinear, Monte Carlo, RFM/Conjoint, Power, Geospatial). |
| `crates/stat-validation` | Suite validasi numerik **NIST StRD** (`NumAcc1–4`, `Michelso`, `Norris`, `Pontius`, `Longley`, `SmLs01–03`, `Misra1a`), *edge-case sweep* 95 prosedur, dan benchmark `100k × 10`. |
| `crates/stat-cli` | Binary CLI `statnova` untuk `run`, `job`, `check`, `convert`, dan `inspect`. |
| `apps/desktop/src-tauri` | Shell desktop Tauri v2, IPC commands, multi-window manager, logging, dan konfigurasi bundle installer. |

## 3. Lokasi Log, Konfigurasi & Ekstensi Lintas OS

StatNova menyimpan data aplikasi lokal secara *offline* melalui direktori standar OS (`identifier: com.statnova.desktop`):

| OS | Direktori Log (`app_log_dir`) | Direktori Ekstensi Custom Dialog (`app_data_dir/extensions/`) |
|---|---|---|
| **Windows** | `%LOCALAPPDATA%\com.statnova.desktop\logs\statnova.log.*` | `%APPDATA%\com.statnova.desktop\extensions\custom_dialogs.json` |
| **macOS** | `~/Library/Logs/com.statnova.desktop/statnova.log.*` | `~/Library/Application Support/com.statnova.desktop/extensions/custom_dialogs.json` |
| **Linux** | `~/.local/share/com.statnova.desktop/logs/statnova.log.*` | `~/.local/share/com.statnova.desktop/extensions/custom_dialogs.json` |

Log berotasi harian (`tracing_appender::rolling::daily`), file yang lebih tua dari 30 hari dibersihkan otomatis saat startup, dan `RUST_LOG` (mis. `RUST_LOG=statnova=debug`) dapat dipakai untuk mengatur verbositas.
