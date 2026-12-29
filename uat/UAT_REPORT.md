# StatNova — Laporan UAT & Validasi Silang Data Nyata (Tahap 14)

- **Tanggal:** 2026-12-29
- **Binary Diuji:** `target/release/statnova.exe` (`statnova 1.0.0`, Pure Rust)
- **Runtime Pembanding:** **R 4.4.3** (`stats`, `survival`, `jsonlite`) + Python 3.14.6 (generator fixture & validator OpenXML/PDF/HTML/LaTeX)
- **Suite Sintaks:** `uat/run_uat_suite.sps` (`statnova check`: `OK`, `statnova run`: **44 / 44 succeeded, 0 failed**, `176 ms`)

---

## 1. Validasi Silang Numerik: StatNova vs R 4.4.3 (**35 / 35 PASS**)

| Kelompok Uji | Metrik Diuji | Jumlah | Toleransi | Selisih Maks Aktual | Status |
|---|---|---:|---:|---:|---|
| **Deskriptif** | Mean (`usia` tanpa user-missing `99`, `X1_TOT`), SD, Variance, Skewness `G1`, Kurtosis `G2`, Pearson `r` & Spearman `rho` *(listwise N=192)* | 8 / 8 | `≤ 1e-5` | `3.553e-14` | **PASS** |
| **Reliabilitas** | Cronbach's Alpha (6 item + `x1_bad`), Corrected Item-Total `x1_bad` (negatif), Alpha if `x1_bad` Deleted (naik ke `0.9429`) | 3 / 3 | `≤ 1e-5` | `2.220e-16` | **PASS** |
| **Uji Beda** | One-Sample `t`, Independent Student `t`, Welch `t` & `df`, Paired `t`, One-Way ANOVA `F` | 6 / 6 | `≤ 1e-4` | `1.421e-14` | **PASS** |
| **Kontingensi** | Pearson Chi-Square (tanpa Yates correction sesuai SPSS) & Fisher Exact 2×2 | 2 / 2 | `≤ 1e-4` | `2.448e-13` | **PASS** |
| **Regresi Linear** | `B` (Intercept, `X1_TOT`), `SE`, Standardized `Beta`, `R²`, Adj `R²`, `VIF`, Durbin-Watson | 8 / 8 | `≤ 1e-5` | `4.441e-15` | **PASS** |
| **Lanjutan (Logistic)** | Binary Logistic `B` & `Exp(B)` (`X1_TOT`) | 2 / 2 | `≤ 1e-3` | `4.614e-10` | **PASS** |
| **Nonparametrik** | Shapiro-Wilk `W`, Mann-Whitney `U`, Kruskal-Wallis `H` | 3 / 3 | `≤ 1e-3` | `5.684e-14` | **PASS** |
| **Multivariat (PCA)** | Initial Eigenvalue #1 (`FACTOR /EXTRACTION=PCA /ROTATION=VARIMAX`) | 1 / 1 | `≤ 1e-3` | `2.664e-15` | **PASS** |
| **Survival** | Kaplan-Meier Log-Rank $\chi^2$, Cox Regression `Exp(B)` (Breslow ties) | 2 / 2 | `≤ 1e-3` | `5.180e-09` | **PASS** |

*Catatan perbedaan konvensi:* Default `ExecutionContext::missing_handling` pada `statnova` adalah `Listwise` (sehingga `CORRELATIONS X1_TOT X2_TOT Y_TOT` memakai `N = 192` kasus lengkap; pada R digunakan `use = "complete.obs"` agar definisi sampel setara). Untuk 2×2 Chi-Square, StatNova mengikuti konvensi SPSS (`correct = FALSE`).

---

## 2. Integritas 6 Format Ekspor OMS & Roundtrip File

| Pemeriksaan | Hasil Aktual | Status |
|---|---|---|
| `report.docx` | Valid ZIP OpenXML + `word/document.xml` valid XML (`18,067` bytes) | **PASS** |
| `report.xlsx` | Valid ZIP OpenXML + `xl/workbook.xml` valid XML (`35,011` bytes) | **PASS** |
| `report.pdf` | Berawal `%PDF-1.4` & berakhir `%%EOF` (`180,926` bytes) | **PASS** |
| `report.html` | Memuat inline CSS `border-collapse:collapse` & `<table>` APA (`314,148` bytes) | **PASS** |
| `report.tex` | Memuat `\begin{table}` & `\toprule` dengan escaping karakter bersih (`55,395` bytes) | **PASS** |
| `report.json` | Valid JSON (`965,720` bytes) | **PASS** |
| **Roundtrip `.zsav` → `.snv` → `.sav` → `.xlsx`** | 200 kasus × 29 variabel utuh; `Value Labels` (`Barat`/`Tengah`/`Timur`) & `Missing Values` (`usia=99`, valid `N=190`) tetap terjaga | **PASS** |

---

## 3. Performa Dataset `50.000 Baris × 12 Kolom` (`perf_50k`, Release CLI)

| Operasi (`statnova.exe` end-to-end termasuk I/O & startup) | Durasi Aktual | Status |
|---|---:|---|
| Import `perf_50k.csv` → `.snv` (`convert`) | `251.6 ms` | **PASS** |
| Import `perf_50k.zsav` + `inspect --full` | `206.0 ms` | **PASS** |
| `SORT CASES BY x1 (A)` (`50k` baris) | `222.8 ms` | **PASS** |
| `DESCRIPTIVES` (8 variabel numerik, `50k` baris) | `216.5 ms` | **PASS** |
| `REGRESSION` ($y \sim x_1 + x_2 + x_3$, `50k` baris) | `242.2 ms` | **PASS** |

---

## 4. Bug Nyata yang Ditemukan & Diperbaiki Selama UAT
1. **`crates/stat-cli/src/main.rs` (`Commands::Run`):** Memperbaiki *double-join* path relatif (`session.base_dir` + `script_paths`) saat menjalankan `statnova run subdir/script.sps` dengan melakukan canonicalize path skrip dan output.
2. **`crates/stat-syntax/src/parser.rs` (`LOGISTIC REGRESSION`):** Menambahkan dukungan sintaks standar SPSS `LOGISTIC REGRESSION VARIABLES dep /METHOD=ENTER x1 x2.` (mengabaikan keyword opsional `VARIABLES` dan mengekstrak covariates dari `/METHOD=ENTER`).
3. **`crates/stat-syntax/src/parser.rs` (`parse_generic_procedure`):** Menambahkan dukungan nama subcommand bertanda hubung (`/M-W=`, `/K-W=`) pada `NPAR TESTS`.
4. **Regression Test & Re-verifikasi:** Menambahkan unit test `stage14_regression_tests::logistic_variables_method_and_npar_hyphenated_subcommands`; `cargo fmt --all -- --check`, `cargo test --workspace` (**141 / 141 PASS**), `cargo clippy --workspace --all-targets -- -D warnings`, dan `cargo build --release -p stat-cli` seluruhnya lulus exit code `0`.
