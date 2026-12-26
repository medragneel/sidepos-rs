# Installing sidePos on Windows

## For shop owners

1. Get `sidepos-setup-X.Y.Z.exe` (from the GitHub Actions run, artifact **sidepos-windows-installer**, or from whoever supports you). Copy it to the shop computer with a USB stick if needed: **sidePos itself never needs internet.**
2. Double-click it. Windows 10/11, 64-bit. No administrator rights are needed; it installs for the current user. If Windows says "unknown publisher", click *More info → Run anyway* (see "Code signing" below to remove this warning).
3. Choose English, French or Arabic, optionally tick the desktop shortcut, finish. A Start-menu entry is created.

### Updating to a new version
Run the newer `sidepos-setup-…exe` on top. It closes sidePos if it is open, replaces the program and keeps everything else:

- Your products, sales, customers and users are **not** in the install folder, so they are untouched.
- If the new version changes the database format, sidePos first saves a copy in `%APPDATA%\sidePos\data\pre-upgrade-backups\` (the newest five are kept), then upgrades. If something ever looks wrong after an update, that copy is the old data exactly as it was.
- Installing an *older* version over a newer one is refused safely: sidePos shows "database … is newer than this app" and does not touch the data.

### Uninstalling
*Settings → Apps → sidePos → Uninstall*. At the end it asks whether to also delete the business data. **No** (the default) keeps it: reinstalling brings everything back. Backups and exports in your Documents folder are never deleted.

### Where things are
| What | Where |
|---|---|
| Program | `%LOCALAPPDATA%\Programs\sidePos` (or `C:\Program Files\sidePos` if installed for all users) |
| Business data | `%APPDATA%\sidePos\data\sidepos.db` |
| Safety copies before upgrades | `%APPDATA%\sidePos\data\pre-upgrade-backups\` |
| Backups, CSV and PDF exports | `Documents\sidePos exports` |

Back up the data folder or use *Settings → Backup & restore* regularly, and keep a copy off the computer (USB stick).

### Requirements
- Windows 10 or later, 64-bit.
- **Microsoft Edge WebView2 Runtime** (draws the screens). It is part of Windows 11 and of up-to-date Windows 10. The installer warns you if it is missing; on such a computer install it once from Microsoft, then sidePos works offline.

## For the developer

- `installer/sidepos.iss` is the Inno Setup 6 script. The GitHub Actions *windows* job builds the release exe, then the installer (`dist/sidepos-setup-<version>.exe`, version read from `crates/sidepos-app/Cargo.toml`) and uploads both the installer and the portable zip.
- Locally on Windows: `cargo build --release -p sidepos-app` then `ISCC.exe /DAppVersion=0.22.0 installer\sidepos.iss`.
- Silent install for scripted deployments: `sidepos-setup-X.Y.Z.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART` (add `/CURRENTUSER` or `/ALLUSERS`).
- The AppId GUID in the script must never change: it is how an upgrade recognises the existing installation.

### "Auto-update"
sidePos is offline by design, so it does not phone home. The update path is: run the newer installer (it upgrades in place, safely). If a shop has occasional internet, a future option is an opt-in "Check for updates" that only *tells* the owner a newer installer exists; it is not built, because it would be the first network feature.

### Code signing (optional, untested)
Without a certificate Windows SmartScreen shows "unknown publisher" the first times. To sign:
1. Buy a code-signing certificate (OV or EV) and export it as a `.pfx`.
2. In the GitHub repo: *Settings → Secrets and variables → Actions* add `WINDOWS_CERT_PFX_BASE64` (the .pfx encoded with `certutil -encode` / `base64`, without header lines) and `WINDOWS_CERT_PASSWORD`.
3. Re-run the workflow. When both secrets exist it signs `sidepos.exe` and the installer with SHA-256 and a timestamp. These steps were written without a certificate to test with, so expect to adjust them on the first signed run.

### Known limits
- The installer wizard is English, French and Arabic (right-to-left). Inno Setup ships no official Arabic translation, so `installer/Arabic.isl` translates the main wizard texts and shop-specific messages; any other dialog falls back to English. `sidepos.exe` carries the sidePos icon, so Explorer, the taskbar and "Apps" show the logo.
- The `.exe` file itself has no embedded icon yet (the shortcuts and the window do). Embedding one needs a Windows resource compiler step in the build.
- Not tested on real Windows by me: the script was written and checked by reading, not run. First run on the CI, then on a clean machine (see `VALIDATION.md`).
