# Panduan UAT & Pengujian Dataset `.sav` Pribadi (`uat/local/`)

Folder `uat/local/` dan `uat/out/` sudah dimasukkan ke `.gitignore` sehingga dataset pribadi/responden asli tidak akan pernah ikut ter-commit ke Git.

## 1. Menjalankan Ulang Suite UAT Otomatis
```powershell
python uat\generate_fixtures.py
.\target\release\statnova.exe check uat\run_uat_suite.sps
.\target\release\statnova.exe run uat\run_uat_suite.sps --seed 42 --format json --output uat\out\statnova_report.json
Rscript uat\cross_validate.R
python uat\audit_roundtrip_and_perf.py
```

## 2. Menguji File `.sav` / `.zsav` Pribadi Anda di `uat/local/`
Letakkan file Anda di `uat/local/data_anda.sav`, lalu jalankan **1 perintah** berikut untuk inspeksi metadata atau eksekusi skrip `.sps` Anda:

```powershell
# Inspeksi cepat metadata, jumlah kasus, dan daftar variabel
.\target\release\statnova.exe inspect uat\local\data_anda.sav --full

# Atau jalankan skrip .sps terhadap data pribadi Anda dan ekspor laporan HTML
.\target\release\statnova.exe run uat\local\analisis.sps --input uat\local\data_anda.sav --format html --output uat\out\hasil_lokal.html
```
