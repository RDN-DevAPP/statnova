# Release Checklist — StatNova Multi-OS (`v1.0.0`)

Panduan maintainer sebelum menerbitkan rilis resmi Windows, macOS, Linux, dan `statnova` CLI di GitHub Releases.

## 1. Generate Signing Keypair Tauri Updater (Di Luar Repo)
Jangan pernah menyimpan private key di dalam folder repositori Git:
```bash
mkdir -p ~/.tauri
npx --prefix apps/desktop tauri signer generate -w ~/.tauri/statnova.key
```
Salin isi public key (`~/.tauri/statnova.key.pub`) ke `apps/desktop/src-tauri/tauri.conf.json` → `plugins.updater.pubkey`.

## 2. Konfigurasi GitHub Repository Secrets
Buka **Settings → Secrets and variables → Actions** di `RDN-DevAPP/statnova` dan tambahkan:
- `TAURI_SIGNING_PRIVATE_KEY`: isi penuh file `~/.tauri/statnova.key`.
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`: passphrase key (kosongkan jika tidak memakai password).

*(Opsional — Code Signing OS):*
- **Windows Authenticode:** `WINDOWS_CERTIFICATE` (PFX base64) & `WINDOWS_CERTIFICATE_PASSWORD`.
- **macOS Signing & Notarization:** `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`.

## 3. Verifikasi Lokal Sebelum Tag
```bash
cd apps/desktop && npx tsc --noEmit && npm run build
cd ../.. && cargo fmt --all -- --check && cargo check --workspace --all-targets && cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings
```
Pastikan versi di `Cargo.toml`, `apps/desktop/package.json`, `apps/desktop/src-tauri/Cargo.toml`, dan `apps/desktop/src-tauri/tauri.conf.json` sinkron (`1.0.0`).

## 4. Push Tag & Verifikasi Draft Release
```bash
git tag v1.0.0
git push origin v1.0.0
```
Pantau workflow **Release Desktop & CLI** di GitHub Actions hingga seluruh 4 target matrix (`windows-x64`, `macos-arm64`, `macos-x64`, `linux-x64`) hijau.

## 5. Audit Artifact Draft Release Sebelum Publish
Pastikan seluruh file berikut ada di *Draft Release*:
- Windows: `StatNova_1.0.0_x64_en-US.msi`, `StatNova_1.0.0_x64-setup.exe`, `.sig`, `StatNova-CLI-windows-x64.zip` + `.sha256`.
- macOS: `.dmg` & `.app.tar.gz` (`aarch64` & `x64`), `.sig`, `StatNova-CLI-macos-arm64.tar.gz` + `.sha256`, `StatNova-CLI-macos-x64.tar.gz` + `.sha256`.
- Linux: `.AppImage`, `.deb`, `.sig`, `StatNova-CLI-linux-x64.tar.gz` + `.sha256`.
- Updater manifest: `latest.json` memuat entri valid untuk seluruh platform aktif.

Setelah terverifikasi, klik **Publish release**.
