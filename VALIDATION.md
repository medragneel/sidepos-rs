# sidePos validation checklist

Goal: find what could not be tested in the build sandbox. Send results back (a short list is enough).
Anything that fails is useful information, not a problem with you.

## 1. Windows build (about 20 minutes, mostly waiting)
1. Put the project on GitHub, open **Actions > release > Run workflow**.
2. The Windows job runs `cargo test -p sidepos-core` and then builds `sidepos.exe`. This is the first time the Windows printing code is compiled. **If the job fails, copy the red error lines and send them to me.** That alone is a useful result.
3. Download the artifact `sidepos-windows-portable` (a zip with `sidepos.exe`, not an installer yet) and run it on a clean Windows 10/11 PC. Windows needs the WebView2 runtime (already present on up-to-date systems).
4. Check: the window opens, no internet needed, create the owner, sell something, close and reopen: data is still there.

## 2. Printer (highest value)
Note the printer **model**, connection (USB/network) and **paper width (58 or 80 mm)**.
1. Windows: install the printer in Settings > Printers. Use its exact name.
2. In sidePos: Settings > Printing. Click **Detect printers** and click yours (or type `printer:NAME`). Pick the paper width.
3. Click **Print test page**. Expect: a short text page and a paper cut. Write down what happens (nothing, garbage characters, works).
4. Make a sale, open the receipt, click **Print**, once for each language (English, Francais, Arabic):
   - French: accents (e, e, a, c) should print correctly. If they look wrong, tell me the printer model (it may need a different code page).
   - Arabic: letters must be joined and read right to left. Tell me if it is **too small, too large, cut at the edge, light/faint, or slow**. A photo of the paper helps a lot.
5. If your printer has a cash drawer, tell me (a drawer-kick command is a small next feature).

## 3. Screen pass in French and Arabic (30 minutes)
Settings > General > Language. For **each** of: Checkout, Products, History, Reports, Settings (all 5 sections), Users, Audit:
- Take a screenshot in French and one in Arabic (the login and first-run screens too).
- Note anything: cut off text, overlapping, wrong alignment, buttons in the wrong place in Arabic, English text still showing.
Also check the select dropdowns (category, TVA rate, role) are readable in the dark theme. This was never confirmed on a real desktop.

## 4. Native review of the translations
Give `translations-review.csv` to someone fluent. Open it in Excel (semicolon-separated, UTF-8). They fill the column "Reviewer" with OK or the corrected text. The accounting words matter most: TVA, HT, TTC, the shift/cash terms and the audit event names.
Send the file back and I will apply the corrections.

## Report template
- Windows CI: passed / failed (paste errors)
- Windows app runs: yes / no (what happened)
- Printer model, width, connection:
- Test page: ...
- French receipt: ...
- Arabic receipt: ... (size, joining, edges)
- Screens: list of problems + screenshots
- Translation review: file attached / not yet


## Windows installer checklist (v0.22)

On a clean Windows 10/11 machine (a VM is fine), offline:
1. Run `sidepos-setup-X.Y.Z.exe`: it installs without asking for admin rights; Start-menu entry exists; app starts.
2. Create a product and a sale. Close sidePos.
3. Run the *next* installer version over it: no "already installed" problem, shortcuts kept, product and sale still there. If the version changed the database format, a file appears in `%APPDATA%\sidePos\data\pre-upgrade-backups`.
4. Start sidePos and leave it open, run the installer again: it offers to close sidePos.
5. Uninstall, answer **No** to deleting data, reinstall: data is back. Uninstall again, answer **Yes**: `%APPDATA%\sidePos` is gone.
6. On a PC without WebView2 (rare): the installer warns before installing.

### Windows icon and Arabic installer (v0.23.2)
- [ ] In Explorer, `sidepos.exe` (portable zip and installed) shows the SP logo, not the default icon.
- [ ] Installer language dialog lists English, Français, العربية; choosing Arabic gives a right-to-left wizard with Arabic buttons and texts.
- [ ] If the Arabic wizard looks wrong or Inno refuses `Arabic.isl`, tell me the exact error line.

### Z report and cash drawer (v0.25)
- [ ] Close a shift: the report appears; Print gives a readable ticket (French and Arabic too) and the numbers match the shift-close message.
- [ ] History > End-of-day reports: an old shift reprints with the same numbers.
- [ ] Settings > Printing > drawer option ticked: printing a cash receipt opens the drawer; a card-only receipt does not; "Open drawer" opens it without a sale.
- [ ] If the drawer does not open, say which printer and drawer model: the pulse pin or timing may need changing.
