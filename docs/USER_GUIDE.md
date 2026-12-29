# Panduan Pengguna StatNova (Windows, macOS & Linux)

## 1. Instalasi Aplikasi Desktop

Unduh installer dari halaman [GitHub Releases](https://github.com/RDN-DevAPP/statnova/releases).

### Windows (x64)
- Jalankan `StatNova_1.0.0_x64-setup.exe` (NSIS, mode *currentUser* tanpa wajib Admin) atau `StatNova_1.0.0_x64_en-US.msi` (WiX).
- **Catatan SmartScreen (rilis tanpa code signing):** Jika Windows Defender SmartScreen menampilkan *"Windows protected your PC"*, klik **More info → Run anyway**.

### macOS (Apple Silicon `arm64` & Intel `x64`)
- Buka file `.dmg` lalu seret `StatNova.app` ke folder `Applications`.
- **Catatan Gatekeeper (rilis tanpa notarization):** Jika macOS memblokir saat dibuka pertama kali, buka **System Settings → Privacy & Security → Open Anyway**, atau jalankan di Terminal:
  ```bash
  xattr -cr /Applications/StatNova.app
  ```

### Linux (x64)
- **AppImage:** Beri izin eksekusi lalu jalankan (beberapa distro modern memerlukan `libfuse2`):
  ```bash
  chmod +x StatNova_*.AppImage
  ./StatNova_*.AppImage
  ```
- **Debian / Ubuntu (`.deb`):**
  ```bash
  sudo dpkg -i StatNova_*.deb
  sudo apt-get install -f
  ```

---

## 2. Memasang `statnova` CLI ke `PATH`

- **Windows:** Ekstrak `StatNova-CLI-windows-x64.zip`, salin `statnova.exe` ke folder pilihan (mis. `C:\Tools\StatNova\`), lalu tambahkan folder tersebut ke **System Properties → Environment Variables → Path**.
- **macOS & Linux:** Ekstrak arsip `.tar.gz`, beri izin eksekusi, lalu pindahkan ke `/usr/local/bin`:
  ```bash
  chmod +x statnova
  sudo mv statnova /usr/local/bin/statnova
  statnova --help
  ```

---

## 3. Alur Kerja 3 Jendela & Migrasi dari SPSS

1. **Data Editor (`Data View` & `Variable View`):** Buka file `.sav`, `.zsav`, `.por`, `.xlsx`, `.csv`, `.dta`, `.sas7bdat`, `.parquet`, atau `.snv` (bisa langsung via *double-click* dari Explorer/Finder/File Manager). Kelola 11 kolom metadata termasuk *Value Labels* dan *Missing Values*.
2. **Analyze, Transform & Tombol `Paste`:** Jalankan salah satu dari **95 prosedur statistik**. Klik **`Paste`** pada dialog mana pun untuk mengirim sintaks SPSS (`.sps`) yang setara ke **Syntax Editor** demi keterulangan riset (*reproducibility*).
3. **Syntax Editor & Production Facility:** Edit `.sps` dengan *autocomplete* & validasi langsung, tekan `Ctrl+R` untuk menjalankan, atau jadwalkan batch otomatis memakai `.spj` / `statnova job`.
4. **Output Viewer (Classic & Workbook Mode):**
   - Double-click tabel untuk membuka **Interactive Pivot Table Editor** (3D Row/Column/Layer + preset `APA Style` / `SPSS Classic`).
   - Klik **Copy APA Table** untuk menempel tabel rapi langsung ke **Microsoft Word** atau **LibreOffice Writer**.
   - Ekspor dokumen output penuh via `File > Export` ke `.docx`, `.xlsx`, `.pdf`, `.html`, `.tex` (LaTeX), `.md`, `.txt`, atau `.json`.
   - Double-click grafik ECharts untuk membuka **Chart Editor** (edit judul, skala log/linear, Fit Line, palet warna, anotasi, serta ekspor **PNG 300 DPI** dan **SVG**).

---

## 4. Lokasi Folder Log Aplikasi

StatNova menyimpan log rotasi harian secara lokal (tidak pernah mencatat baris data mentah pengguna) dan dapat dibuka langsung dari **`Help > Check Engine Health → Open Log Folder`**:

- **Windows:** `%LOCALAPPDATA%\com.statnova.desktop\logs\`
- **macOS:** `~/Library/Logs/com.statnova.desktop/`
- **Linux:** `~/.local/share/com.statnova.desktop/logs/`
