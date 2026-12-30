# StatNova

**Suite analisis statistik desktop & CLI lintas platform, *offline-first*, berbasis 100% Pure Rust.**

[![Version](https://img.shields.io/badge/version-1.0.3-0F4C81.svg)](https://github.com/RDN-DevAPP/statnova/releases/latest)
[![Rust](https://img.shields.io/badge/Rust-2021%20Pure%20Rust-DEA584.svg?logo=rust)](https://www.rust-lang.org/)
[![Tauri](https://img.shields.io/badge/Tauri-v2-24C8DB.svg?logo=tauri)](https://v2.tauri.app/)
[![React](https://img.shields.io/badge/React-19-61DAFB.svg?logo=react)](https://react.dev/)
[![TypeScript](https://img.shields.io/badge/TypeScript-5.8-3178C6.svg?logo=typescript)](https://www.typescriptlang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS%20%7C%20Linux-475569.svg)](https://github.com/RDN-DevAPP/statnova/releases)
[![License](https://img.shields.io/badge/License-MIT-0F766E.svg)](LICENSE)

---

## Unduh & Pasang Sekali Klik (1-Click Install)

Klik langsung tombol di bawah untuk mengunduh **installer siap pasang** versi terbaru (**`v1.0.3`** — *tanpa perlu compile*):

<p align="left">
  <a href="https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-Windows-x64-Setup.exe">
    <img src="https://img.shields.io/badge/Download-Windows%20(Setup%20.exe)-0078D4?style=for-the-badge&logo=windows&logoColor=white" alt="Download StatNova Windows Setup" />
  </a>
  <a href="https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-macOS-AppleSilicon.dmg">
    <img src="https://img.shields.io/badge/Download-macOS%20(Apple%20Silicon)-000000?style=for-the-badge&logo=apple&logoColor=white" alt="Download StatNova macOS Apple Silicon" />
  </a>
  <a href="https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-Linux-x64.AppImage">
    <img src="https://img.shields.io/badge/Download-Linux%20(.AppImage)-FCC624?style=for-the-badge&logo=linux&logoColor=black" alt="Download StatNova Linux AppImage" />
  </a>
</p>

| Platform | Installer 1-Klik | Alternatif / CLI |
|---|---|---|
| **Windows (x64)** | [**`StatNova-Windows-x64-Setup.exe`**](https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-Windows-x64-Setup.exe) *(NSIS)* | [`StatNova-Windows-x64.msi`](https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-Windows-x64.msi) · [`CLI (.zip)`](https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-CLI-windows-x64.zip) |
| **macOS (Apple Silicon)** | [**`StatNova-macOS-AppleSilicon.dmg`**](https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-macOS-AppleSilicon.dmg) | [`CLI (.tar.gz)`](https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-CLI-macos-arm64.tar.gz) |
| **macOS (Intel)** | [**`StatNova-macOS-Intel.dmg`**](https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-macOS-Intel.dmg) | [`CLI (.tar.gz)`](https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-CLI-macos-x64.tar.gz) |
| **Linux (x64)** | [**`StatNova-Linux-x64.AppImage`**](https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-Linux-x64.AppImage) | [`StatNova-Linux-x64.deb`](https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-Linux-x64.deb) · [`CLI (.tar.gz)`](https://github.com/RDN-DevAPP/statnova/releases/latest/download/StatNova-CLI-linux-x64.tar.gz) |

> Lihat semua versi, catatan rilis, & checksum SHA-256 di halaman [**GitHub Releases**](https://github.com/RDN-DevAPP/statnova/releases/latest).

### Apa yang Baru di `v1.0.3`
- **Perbaikan Penuh `Don't Save` & `Save` pada Dialog Tutup Aplikasi:** Tombol **Don't Save** kini langsung menyembunyikan & menghancurkan jendela, membersihkan status *unsaved* dokumen yang dibuang (`clear_unsaved_for_window`), serta menjamin proses keluar bersih dengan *watchdog failsafe* dan fallback `plugin:process|exit`. Tombol **Save** kini mem-flush ketikan terbaru CodeMirror, menambahkan ekstensi file otomatis (`.sav`/`.sps`/`.snvo`) jika kosong, dan menampilkan error langsung di modal tanpa ditelan diam-diam.
- **Perbaikan Deadlock Windows WebView2 (Syntax Editor & Output Viewer) (`v1.0.2`):** Seluruh perintah pembuka jendela kini berjalan `async` + `spawn_blocking` di luar main UI thread sehingga jendela **Syntax Editor** dan **Output Viewer** terbuka instan tanpa *freeze* di Windows.
- **Tombol Close (`X`) Anti-Macet & Stabilitas Frontend (`v1.0.2`):** Emit event jendela bertarget (`app.emit_to`), *second-click failsafe*, `WindowErrorBoundary`, favicon lokal, `user-select: text` CodeMirror, serta capability & CSP bebas peringatan konsol.
- **Termasuk seluruh pembaruan `v1.0.1`:** Optimasi performa (lazy-loading 55+ dialog, `manualChunks`, AG Grid formatter JS murni), Find & Replace / Go to Line / Multi-line Comment di Syntax Editor, Database Import Wizard (SQLite), `Edit > Options...`, `Random Number Generators`, `Print`, dan *Recall Recently Used Dialogs*.

---

## Tentang StatNova

**StatNova** adalah aplikasi analisis statistik *desktop* dan *command-line* (*CLI*) yang dirancang sebagai alternatif modern, ringan, dan **100% offline** untuk alur kerja riset ala **IBM SPSS Statistics**.

- **100% Pure Rust Core:** Seluruh **95 prosedur statistik** dibangun murni di Rust (`polars`, `nalgebra`, `statrs`, `rayon`) tanpa ketergantungan wajib ke C/C++, Fortran, OpenBLAS, atau CUDA.
- **Kompatibel Format Riset:** Membaca dan menulis file SPSS (`.sav`, `.zsav`, `.por`), Excel, CSV, Stata, SAS, Parquet, JSON, SQLite, serta arsip proyek lossless `.snv` / `.snvo`.
- **Publikasi APA 7th & SPSS Classic:** Tabel Pivot 3D interaktif mendukung *1-click Copy APA Table* (tempel rapi langsung ke MS Word / Google Docs) dan ekspor Pure Rust ke HTML, DOCX, XLSX, PDF, LaTeX, Markdown, TXT, dan JSON.
- **Desktop + Headless CLI:** Alur kerja GUI 3 jendela (*Data Editor*, *Output Viewer*, *Syntax Editor*) berbagi mesin eksekusi yang sama persis dengan binary CLI `statnova` untuk otomasi batch `.sps` & `.spj`.

---

## Fitur Utama

### 1. Data Editor & Variable View
- **Data View** berbasis virtual scroll **AG Grid** ringan (formatter JS murni), edit sel langsung, *bulk paste* TSV/Excel, *Find & Replace*, *Go to Case/Variable*, *toggle* tampilan **Value Labels**, **Print** (`Ctrl+P`), **Recall Recently Used Dialogs**, **Options Preferences** (`Edit > Options...`), dan Undo/Redo penuh (`Ctrl+Z`/`Ctrl+Y`).
- **Variable View** dengan 11 kolom metadata lengkap (`Name`, `Type`, `Width`, `Decimals`, `Label`, `Values`, `Missing`, `Columns`, `Align`, `Measure`, `Role`) serta deteksi otomatis *Measurement Level for Unknown*.
- **Database Import Wizard (SQLite)** bawaan untuk menelusuri tabel/view dan mengimpor hasil query SQL langsung menjadi dataset aktif, dengan dukungan multi-dataset dalam satu sesi.

### 2. Transformasi & Manajemen Data (`stat-transform`)
- `Compute Variable` (parser ekspresi matematika/statistik + kondisi `IF`), `Count Values`, `Shift Values`, `Replace Missing Values`, dan **Random Number Generators** (Mersenne Twister seed + `RV.NORMAL`/`RV.UNIFORM`/`RV.BERNOULLI`/`RV.POISSON`).
- `Recode` (Same / Different Variables), `Automatic Recode`, `Create Dummy Variables`, `Visual Binning`, `Optimal Binning`, `Rank Cases`.
- `Sort Cases` / `Sort Variables`, `Transpose`, `Merge Files` (`Add Cases` / `Add Variables`), `Restructure` (Wide ↔ Long), `Aggregate`, `Split File`, `Select Cases`, `Weight Cases`, `Identify Duplicate / Unusual Cases`, `Validate Data`, dan `Automated Data Preparation (ADP)`.

### 3. Syntax Engine & Scripting (`stat-syntax`)
- Editor sintaks **CodeMirror 6** dengan *syntax highlighting* SPSS, *autocomplete* perintah & nama variabel, diagnostik *lint* langsung, *Command Outline*, **Find & Replace** inline (`Ctrl+F`/`Ctrl+H`), **Go to Line** (`Ctrl+G`), *multi-line toggle comment* (`Ctrl+/`), dan Undo/Redo/Clipboard/Select All native.
- Tombol **`Paste`** di seluruh dialog `Transform`, `Data`, `Analyze`, dan `Graphs` menghasilkan sintaks `.sps` siap pakai.
- **Production Facility** (`.spj`) dengan substitusi parameter `@KEY=VALUE` dan *subprocess bridge* opsional untuk blok `BEGIN PROGRAM PYTHON3.` / `BEGIN PROGRAM R.`.

### 4. Output Viewer & Eksportir (`stat-output`)
- Dua mode tampilan: **Classic Split-Pane Viewer** (Outline Tree + konten) dan **Workbook Mode** (sel catatan Markdown dengan `Ctrl+Enter`/`Esc`/auto-save + sel sintaks interaktif dengan `Shift+Enter`).
- **Interactive Pivot Table Editor** (drag-and-drop dimensi Row/Column/Layer 3D, preset gaya `APA Style`, `SPSS Classic`, `Compact`, `Academic`, Undo/Redo).
- **OMS (Output Management System)** & eksportir Pure Rust ke `.html`, `.docx`, `.xlsx`, `.pdf`, `.tex` (LaTeX `booktabs`/`threeparttable`), `.md`, `.txt`, `.json`, dan `.snvo`.

### 5. Modul Statistik (95 Prosedur Terdaftar)

| Crate | Jumlah | Cakupan Prosedur Utama |
|---|---:|---|
| **`stat-base`** | **23** | Frequencies, Descriptives (+ Z-scores), Explore (Shapiro-Wilk/KS/Levene), Crosstabs (Chi-Square/Fisher/OR), Ratio, P-P/Q-Q, Means, T-Tests (One/Independent/Paired), One-Way ANOVA (Welch + 14 Post-Hoc), Correlations (Pearson/Spearman/Kendall/Partial/Distances), Reliability (Cronbach's Alpha/ICC), MDS, Nonparametric (1-Sample/Independent/Related), Multiple Response, SPC Control Charts & Pareto. |
| **`stat-glm`** | **20** | Linear Regression (OLS/Stepwise/VIF/Durbin-Watson/HC0–HC3), Automatic Linear Modeling, Curve Estimation, PLS, Binary/Multinomial/Ordinal Logistic, Probit, Nonlinear (Levenberg-Marquardt), WLS, 2SLS, Quantile Regression, GLM Univariate/Multivariate/Repeated Measures (Type I–IV SS), Variance Components, GZLM, GEE, Linear Mixed Models (REML/ML) & GLMM. |
| **`stat-ml`** | **13** | Factor Analysis (PCA/PAF/ULS/GLS/ML + Varimax/Quartimax/Equamax/Oblimin/Promax), Correspondence (CA/MCA), CATPCA, CATREG, TwoStep/K-Means/Hierarchical Clustering (7 linkage + Dendrogram), Discriminant (LDA/QDA + LOO-CV), KNN, ROC/PR + Pairwise DeLong, Decision Trees (CHAID/Exhaustive CHAID/CRT/QUEST), MLP & RBF Neural Networks. |
| **`stat-addons`** | **39** | Survival (Life Tables, Kaplan-Meier, Cox Regression), Forecasting (ARIMA/ES/Expert, Decompose, ACF/PACF/CCF, Spectral, TCM Granger), Bayesian (JZS T-Test, ANOVA, Regression, Correlation, Counts), Resampling (Bootstrap BCa paralel `rayon` & Monte Carlo Exact), Missing Values (MVA Little's MCAR/EM & Multiple Imputation FCS + Rubin's Rules), Complex Samples (Taylor Linearization/DEFF — 5 prosedur), Custom Tables, Meta-Analysis (Continuous/Binary/Precalc/Meta-Regression + Forest/Funnel), Loglinear (General/Logit/Model Selection), Monte Carlo Simulation (Iman-Conover), Direct Marketing (RFM, Prospect/Control/Propensity, Orthogonal Design, Conjoint), Power Analysis, dan Geospatial (GeoJSON Moran's I/LISA, GWR, Spatiotemporal). |

### 6. Visualisasi & Ekstensi
- **Apache ECharts** (*canvas* & *SVG*): **Chart Builder** drag-and-drop, **Legacy Chart Dialogs**, **Interactive Chart Editor** (judul, skala linear/log, palet APA/SPSS/Okabe-Ito, Fit Line `linear`/`quadratic`/`loess`, anotasi teks, ekspor **PNG 300 DPI** & **SVG**), serta peta **GeoJSON Choropleth**.
- **Custom Dialog Builder** & **Offline Extension Hub** (`.sncd.json`): bangun dialog kustom berbasis template SPSS/Python/R, impor/ekspor, aktifkan/nonaktifkan, dan jalankan sepenuhnya offline.

### 7. Kesiapan Rilis & Keamanan
- **Native Rust Unsaved Changes Guard** pada seluruh jendela (`DataEditor`, `OutputViewer`, `SyntaxEditor`) dan `File > Exit` (`Save` / `Don't Save` / `Cancel`), menutup instan saat bersih.
- **Persistent File Logging** (`tracing` rotasi harian + pembersihan otomatis >30 hari + *panic hook*) di direktori log OS, dilengkapi tombol **Open Log Folder** di `Edit > Options...` dan `Help > Check Engine Health`.
- **File Associations** OS (`.sav`, `.zsav`, `.por`, `.snv`, `.snvo`, `.sps`, `.spj`) dengan *startup CLI argument handler*.

---

## Format File yang Didukung

| Kategori | Format / Ekstensi |
|---|---|
| **Dataset & Import** | `.sav`, `.zsav`, `.por` (SPSS), `.snv` (StatNova Project), `.csv`, `.tsv`, `.txt`, `.xlsx`, `.xls`, `.ods`, `.dta` (Stata), `.sas7bdat` (SAS), `.parquet`, `.json`/`.ndjson`, SQLite (`.db`/`.sqlite`/`.sqlite3`) & ODBC |
| **Syntax, Job & Output** | `.sps` (SPSS Syntax), `.spj` (Production Facility Job), `.snvo` (Output Document / Workbook), `.sncd.json` (Custom Dialog Extension) |
| **Export Laporan & Grafik** | `.html`, `.docx`, `.xlsx`, `.pdf`, `.tex` (LaTeX), `.md`, `.txt`, `.json`, `.png` (300 DPI), `.svg` |

---

## Arsitektur & Struktur Repositori

```text
StatNova/
├── apps/
│   └── desktop/               # Frontend React 19 + Vite + Tailwind + ECharts & Backend Tauri v2 (src-tauri/)
├── crates/
│   ├── stat-core/             # Dataset (Polars), VariableMetadata, OutputDocument, ProcedureRegistry
│   ├── stat-io/               # Parser/writer .sav/.zsav/.por/.xlsx/.csv/.dta/.sas7bdat/.parquet/.snv & DB
│   ├── stat-transform/        # Compute/IF, Recode, Binning, Sort/Merge/Restructure/Aggregate/ADP
│   ├── stat-output/           # Pivot Table Engine 3D, OMS, eksportir HTML/DOCX/XLSX/PDF/LaTeX/MD/JSON
│   ├── stat-syntax/           # Parser/Executor/Generator .sps, Production Facility .spj, Python/R bridge
│   ├── stat-base/             # 23 prosedur statistik dasar
│   ├── stat-glm/              # 20 prosedur regresi lanjutan, GLM, GZLM, GEE & Mixed Models
│   ├── stat-ml/               # 13 prosedur multivariat, klasifikasi, ROC, Trees & Neural Networks
│   ├── stat-addons/           # 39 prosedur spesialis (Survival, Forecasting, Bayesian, Meta, Geospatial, dll.)
│   ├── stat-validation/       # Suite validasi numerik NIST StRD, edge-case sweep 95 prosedur & benchmark 100k
│   └── stat-cli/              # Binary CLI headless `statnova`
├── docs/
│   └── ARCHITECTURE.md        # Diagram arsitektur, rincian crate & lokasi log/config lintas OS
├── uat/                       # Generator fixture & skrip UAT end-to-end (data lokal diabaikan via .gitignore)
└── .github/workflows/
    └── release.yml            # Workflow rilis multi-OS (Windows, macOS, Linux + statnova CLI)
```

Detail alur data, kontrak crate, dan lokasi direktori log/ekstensi lintas OS tersedia di [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

---

## Instalasi Pengguna Akhir

Unduh installer sesuai sistem operasi dari halaman [GitHub Releases](https://github.com/RDN-DevAPP/statnova/releases/latest):

- **Windows (x64):** Jalankan `StatNova-Windows-x64-Setup.exe` (NSIS) atau `StatNova-Windows-x64.msi` (WiX). *Catatan:* Jika rilis belum ditandatangani dengan sertifikat *code-signing* EV/OV, Windows Defender SmartScreen dapat menampilkan peringatan *"Windows protected your PC"* — klik **More info → Run anyway**.
- **macOS (Apple Silicon / Intel):** Buka `.dmg` dan seret `StatNova.app` ke folder `Applications`. Jika Gatekeeper memblokir aplikasi belum *notarized*, buka melalui klik kanan → **Open** (atau *System Settings → Privacy & Security*).
- **Linux (x64):** Gunakan paket `.deb` (`sudo apt install ./StatNova-Linux-x64.deb`) atau jalankan `.AppImage` (`chmod +x StatNova-Linux-x64.AppImage && ./StatNova-Linux-x64.AppImage`).
- **CLI (`statnova`):** Salin binary `statnova` (atau `statnova.exe` di Windows) ke direktori yang terdaftar di `PATH` sistem Anda.

---

## Penggunaan Cepat `statnova` CLI

Nama binary aktual yang dihasilkan crate `stat-cli` adalah **`statnova`** (`statnova.exe` di Windows):

```bash
# Tampilkan bantuan & daftar subcommand
statnova --help

# Inspeksi format, jumlah kasus, dan ringkasan variabel dataset
statnova inspect survey.sav --full

# Validasi sintaks .sps tanpa mengeksekusi
statnova check analysis.sps

# Jalankan skrip .sps secara headless dengan parameter & ekspor laporan HTML/JSON
statnova run analysis.sps --input survey.sav --param tag=2026 --format html --output report.html

# Konversi antar format data statistik (termasuk kompresi Zlib .zsav)
statnova convert survey.sav survey.parquet
statnova convert survey.csv survey.zsav --compression zlib

# Jalankan Production Facility job (.spj)
statnova job nightly.spj --output batch_report.html --format html
```

---

## Build & Pengembangan dari Source

### Prasyarat
- **Rust** toolchain `stable` (edition 2021) + Cargo.
- **Node.js** LTS (v20+) & `npm`.
- **Windows:** MSVC Build Tools + WebView2 Runtime (sudah terpasang di Windows 10/11).
- **Linux (Ubuntu/Debian):** `libwebkit2gtk-4.1-dev`, `libappindicator3-dev`, `librsvg2-dev`, `patchelf`.
- **macOS:** Xcode Command Line Tools.

### Perintah Pengembangan & Build
```bash
# 1. Pasang dependensi frontend
cd apps/desktop
npm ci

# 2. Jalankan aplikasi desktop dalam mode pengembangan (hot-reload)
npm run tauri dev

# 3. Build installer produksi Desktop (Tauri v2)
npm run tauri build

# 4. Build binary CLI rilis (dari root repositori)
cd ../..
cargo build --release -p stat-cli
```

---

## Pengujian & Validasi

Jalankan seluruh verifikasi frontend, formatting, unit/integration test, validasi numerik **NIST StRD**, dan linter Clippy:

```bash
# Frontend TypeScript & Vite production build
cd apps/desktop && npx tsc --noEmit && npm run build

# Rust workspace formatting, pengujian & Clippy strict
cd ../..
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

### Ringkasan Suite Validasi Terverifikasi
- **142+ test workspace lulus** lintas 12 crate (`stat-core`, `stat-io`, `stat-transform`, `stat-output`, `stat-syntax`, `stat-base`, `stat-glm`, `stat-ml`, `stat-addons`, `stat-validation`, `stat-cli`, `statnova-desktop`).
- **NIST StRD Numerical Suite (`crates/stat-validation/tests/nist_strd.rs`):** Memverifikasi akurasi `NumAcc1`–`NumAcc4`, `Michelso`, `Norris`, `Pontius`, `Longley` (dengan *column-equilibrated SVD*), `SmLs01`–`SmLs03` (offset hingga $10^7$), dan regresi nonlinear `Misra1a`.
- **Global Edge-Case Sweep:** Menguji seluruh **95 prosedur** pada dataset kosong (`0` baris), `1` baris, variabel konstan, dan semua `null` — lulus tanpa *panic* dan tanpa kebocoran nilai `NaN`/`Inf`.

---

## Dokumentasi Terkait

- [docs/USER_GUIDE.md](docs/USER_GUIDE.md) — Panduan instalasi Windows/macOS/Linux, PATH CLI, alur 3 jendela, dan lokasi log.
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Arsitektur sistem, pemetaan crate, dan lokasi log/ekstensi lintas OS.
- [docs/RELEASE_CHECKLIST.md](docs/RELEASE_CHECKLIST.md) — Daftar periksa signing, Secrets CI, dan publikasi rilis multi-OS.
- [CHANGELOG.md](CHANGELOG.md) — Catatan perubahan rilis (`v1.0.0` – `v1.0.3`).
- [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) — Atribusi lisensi seluruh dependensi Rust & NPM.
- [.github/workflows/release.yml](.github/workflows/release.yml) — Konfigurasi CI/CD rilis otomatis multi-OS (Desktop & CLI).

---

## Lisensi & Kontributor

Didistribusikan di bawah lisensi **MIT** — lihat [LICENSE](LICENSE) (`Copyright (c) 2026 M. Riduan (RDN-devApp)`).  
Repositori resmi: [https://github.com/RDN-DevAPP/statnova](https://github.com/RDN-DevAPP/statnova).
