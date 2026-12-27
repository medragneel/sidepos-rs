# sidePos

Offline-first, cross-platform Point of Sale in Rust + Dioxus. All data is local (SQLite); no network is ever required.

## Layout
- `crates/sidepos-core` – domain + SQLite (migrations, products, atomic checkout, backup, integrity check). UI-free and fully tested.
- `crates/sidepos-app` – Dioxus 0.7 desktop UI (Checkout, Products, History screens; open/close shift).

## Run
```
cargo test -p sidepos-core
cargo run -p sidepos-app
```
Linux build deps:
- Debian/Ubuntu: `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev libxdo-dev libayatana-appindicator3-dev`
- Arch: `sudo pacman -S --needed webkit2gtk-4.1 gtk3 xdotool libayatana-appindicator base-devel openssl`
  (blank window / EGL errors: try `WEBKIT_DISABLE_DMABUF_RENDERER=1 cargo run -p sidepos-app --release`)
Windows uses WebView2 (preinstalled on Win 10/11 updated); macOS uses WKWebView.

Data file: per-user app data dir (`sidePos/sidepos.db`).

## Design rules implemented so far
- Money is integer minor units, never floats.
- Checkout is one `BEGIN IMMEDIATE` transaction: sale, items, payments, stock movements, stock deduction, audit entry.
- Idempotency key per cart: retries cannot create duplicate sales.
- WAL + `synchronous=FULL`, foreign keys on, versioned migrations via `PRAGMA user_version`.
- `verify_integrity()` and `backup_to()` (VACUUM INTO) exposed for the backup/restore screen.

- Shifts: one open shift at a time (enforced by a unique index). Closing computes expected cash = opening + cash taken (net of change) - cash refunds and reports the difference.
- Refunds: full-sale refund, atomic, once only; restocks items and returns money to the original methods (cash/card split).

- Receipts: `Database::get_receipt` -> `Receipt::to_text(cols)` / `to_escpos(cols)` (CP858 so French accents print; init, partial cut). 32 cols = 58 mm paper, 48 = 80 mm (`PAPER_COLS` in the app).
- Printing: raw bytes written to the path in env `SIDEPOS_PRINTER` (e.g. `/dev/usb/lp0` on Linux). If unset, saved to `last_receipt.bin` in the data dir. Not yet tested on a physical printer. Windows needs a raw-spooler path (planned).
- Arabic is not supported by the ESC/POS text path yet (needs printer-specific code pages or raster printing).

- Users and roles: first launch creates the owner (PIN 4-8 digits, hashed with Argon2id). Roles: owner (everything), manager (sell, shifts, refunds, products), cashier (sell, open shift). Permissions are enforced in the core, not only hidden in the UI. 5 wrong PINs lock the account for 60 s. The last active owner cannot be deactivated. Sales, refunds and audit rows record who did them.
- Owner PIN recovery (no cloud): at first setup the owner gets a one-time recovery code (`XXXXX-XXXXX-XXXXX-XXXXX`, 80 random bits) shown once and stored only as an Argon2 hash. Login screen > "Forgot the owner PIN?" takes name + code + new PIN, clears any lockout and issues a fresh code (the used one dies). 5 wrong codes lock recovery for 15 minutes. A bad new PIN does not burn the code. Owners who upgraded get a banner until they create a code in Settings (needs their PIN). Managers/cashiers are reset by the owner in Users. If both PIN and code are lost, the only way in is restoring a backup whose PIN is known.

- Reports (owner/manager only): dashboard (today/month revenue and profit, stock value at cost, low-stock count), daily and monthly tables with cash/card split and refunds, 14-day chart, top products. Profit = line total minus cost snapshot taken at sale time, so later cost changes never rewrite history. Refunded sales are excluded from revenue; refunds are shown on the day they were issued. Days follow the computer's local time zone.
- Backup: Settings > "Back up now" writes a verified `sidepos-YYYYMMDD-HHMMSS.db` into `backups/` next to the database.

- Restore (owner only): Settings > Restore lists `backups/`, or accepts a path (e.g. a USB drive). The file is validated read-only first (real sidePos database, integrity check, not from a newer app); the current data is saved to a verified `before-restore-*.db`; then the data is copied in with SQLite's atomic backup API. Older backups are upgraded to the current schema. The session ends afterwards because the restored database has its own users. Bad, damaged or newer files are refused and live data stays untouched.

## CSV export and import
- **Export** (Reports screen, owner/manager): sales (one row per sale: date, receipt, status, cashier, total, cash, card, profit, refunded), sold items (one row per line), daily and monthly summaries, and the full product list (Products screen). Files are saved to `Documents/sidePos exports/` with an "Open folder" button. Two styles: Excel French/Algeria (`;` separator, `12,50`) and Standard (`,` and `12.50`). Always UTF-8 with a BOM so accents and Arabic display correctly in Excel. Text cells starting with `=`, `+`, `-` or `@` are prefixed with `'` so a product name can never run as a spreadsheet formula.
- **Import** (Products screen, owner/manager): choose a CSV, review a preview, then import. Products are matched by SKU: new ones are added, existing ones updated (name, price, cost, barcode, threshold). Stock of existing products is left alone unless you tick "Also set stock", which is recorded as a stock adjustment. Required columns: sku, name, price (also accepts ref/reference, nom/designation, prix/prix_vente; cost/prix_achat, stock/quantite, barcode/code-barres, seuil). Delimiter (`,` `;` tab) and encoding (UTF-8 or older Windows-1252 Excel files) are detected. Numbers: `1250`, `1250,50`, `1 250,50`, `1.250,50`, `1,250.50` and a trailing DA/DZD are understood; an ambiguous value like `1,250` is rejected instead of guessed. Bad rows (empty name, duplicate SKU in the file, barcode already used by another product, ...) are listed and skipped; the good rows import in one transaction. The preview runs the same code as the real import and then rolls back.

## Payments, discounts and currency

- Checkout supports **Cash**, **Card** and **Split** (card amount + cash for the rest). Change is only ever given from cash; card can never overpay.
- Per-line **discounts** (`500`, `12,50`, `10%`) need the *Discount* permission: Manager and Owner. Cashiers do not see the field, and the core refuses a discounted sale from a cashier anyway.
- A **currency label** (default `DA`) is set in Settings and shown on totals, change, the dashboard and receipts. Amounts are still stored as integer minor units.
- The payment plan and discount parsing live in `sidepos-core::pay` and are unit tested.

## Partial refunds

- **History → Refund…** opens a panel with every line of the sale: pick how many units come back, see the amount, confirm. "Everything left" refunds the remainder in one click.
- A sale can be refunded several times. It stays `completed` (shown as *partly refunded*) until every unit is back, then becomes `refunded`.
- Money is pro-rata per line (half up); the last units of a line take the exact remainder, so the pieces always add up to what was paid. Card is refunded first (never more than was paid by card), the rest in cash.
- Stock, refund ledger, audit log and sale status change in one transaction. Reports, dashboard, top products and the shift's expected cash are all net of partial refunds.
- Migration 007 rebuilds the `refunds` table (old refunds are kept) and adds `refund_items`.

## Audit log

- **Audit** tab (owner only): every sale, refund, stock change, login, user change, backup/restore and import, with the user and local time. Filter by event, show more, export to CSV for a date range.
- The table is **append-only**: migration 008 adds triggers that reject any `UPDATE`/`DELETE` on it (the only allowed change is the automatic actor stamp). Honest limit: someone with the database file and SQLite skills could still drop the triggers, so this stops accidents and casual tampering, not a determined attacker. Keep backups off the machine.

## Categories

- Products can belong to one category. Manage them under **Products → Categories** (add, rename, delete; deleting keeps the products). Names are unique ignoring case and accents-case ("Épicerie" = "épicerie").
- The checkout screen shows filter buttons (*All*, each category, *Other* for uncategorized) that combine with the search box. Cashiers can use them; only people with product rights can change categories.
- CSV: exports have a `category` column; import accepts `category` / `catégorie` / `famille` / `rayon` and creates missing categories. A blank cell or a missing column never clears an existing category. The preview creates nothing.
- Not built yet: reports by category.

## Editing and removing products

- **Edit** (Products tab) loads a product into the form: name, SKU, barcode, prices, stock, low-stock level and category. Changing the stock records an adjustment, so the stock ledger always adds up. Typos in numbers are errors, never silent zeros.
- **Remove** asks for confirmation. A product that was never sold is deleted; one with sales history is **archived** (hidden from checkout and the catalog, receipts/reports/refunds untouched) and can be restored with *Show archived → Restore*.
- Old receipts keep the name and price they were sold at; edits only affect future sales.
- **Bulk remove:** tick products (or the header box for everything shown), then *Remove selected*. One confirmation, one transaction: if anything fails nothing changes. Same rule per product (delete if never sold, archive otherwise). Archived products can be bulk-restored the same way. The audit log gets one row per product plus a summary row.

## TVA (VAT)

- **Prices are tax-inclusive** (TTC), as on Algerian shelves, so enabling TVA never changes what a customer pays. Turn it on under **Settings → TVA** and set the default rate (19% standard; 9% reduced is a per-product choice in the product form; 0% = exempt).
- Per line, the tax is extracted from the amount actually charged (after discount) and rounded half up. The rate is **copied onto each sale line**, so changing rates later never rewrites old receipts or reports. Sales made before TVA was enabled count as 0%.
- Receipts show *Total HT* and one *TVA x%* row per rate (exempt lines add no row). The paper total is unchanged.
- **Reports → TVA summary**: base HT, TVA and TTC per rate for any date range, net of refunds (partial refunds reduce it, fully refunded sales drop out), with CSV export for your accountant. Receipts and this report use the same per-line figures, so they always agree.
- Not covered: CSV product import/export does not carry the TVA rate yet; the sales CSV has no tax column (use the TVA summary); no per-customer or stamp-duty rules. This is bookkeeping support, not a certified fiscal system, so check local requirements before relying on it for official filings.

## Reports by category
- **Reports → Sales by category**: quantity, revenue (with share %) and profit per category for any date range, net of refunds, completed sales only, with a TOTAL row and CSV export. Products without a category appear as "(none)".
- Sales are grouped by the product's **current** category, so moving a product to another category also moves its past sales in this report.

## Printing and receipts
- **Settings → Printing**: pick the printer, paper width (58 mm = 32 columns / 384 dots, 80 mm = 48 columns / 576 dots) and receipt language, with a **Print test page** button.
- Printer values: `printer:NAME` sends raw ESC/POS bytes through the operating system's print queue (Windows spooler with datatype RAW; CUPS `lp -o raw` on Linux/macOS). **Detect printers** lists the queues. A plain path (e.g. `/dev/usb/lp0`, or a file) is written directly. Empty = only save `last_receipt.bin` next to the database. The old `SIDEPOS_PRINTER` environment variable still works when nothing is configured.
- **Languages: English, Français, العربية.** French and English print as text (CP858). Arabic is drawn as a **picture** (letters shaped and joined, right-to-left, numbers kept left-to-right, long names wrapped) using a bundled DejaVu Sans font and sent as an ESC/POS raster image, because thermal printers cannot shape Arabic themselves. It prints somewhat slower than text. The on-screen preview of an Arabic receipt is right-to-left.
- Tested: the bytes sent (exact, including all 256 byte values through a fake `lp`), error messages, settings, and the Arabic bitmap (rendered and inspected). **Not tested on real hardware**, and the Windows spooler code could not even be compiled in my sandbox (no Windows toolchain): treat the first Windows build as the first test. Some printers need a code page or raster-density tweak I can't know without the device.
- Arabic text on 58 mm paper uses 22 px letters; if your printer is 180 dpi or has a different printable width, tell me and I will adjust.

## Languages (English, Français, العربية)
- **Settings → General → Language** switches the whole interface; the choice is saved and also available on the first-run and login screens. Arabic flips the layout right-to-left. Receipts follow the interface language until you pick a receipt language in Settings → Printing.
- Settings is now split into sections: General, Printing, TVA, Backup & restore, Security.
- How it works: the English text is the key and `crates/sidepos-core/src/i18n_data.rs` holds the French and Arabic. A missing translation shows English. Placeholders are numbered (`{0}`, `{1}`) so a translation can reorder them. Error messages from the core are translated too, with their values filled in.
- Tests fail if any text the app asks to translate, or any fixed core error message, is missing from the table, or if a translation drops a placeholder. To add a language or fix a phrase, edit the table.
- Not translated: product names and other data you type, audit-log detail lines (technical), CSV column headers (kept stable for your accountant's spreadsheets), file names.
- Numbers stay in Western digits (0-9). The Arabic text was written by me, not a professional translator: please have a native speaker read it, especially the accounting terms (TVA, HT, TTC).

## Customers and credit (dette)

- **Customers tab**: name, phone (unique when given), note and an optional credit limit. Customers are never deleted, only hidden, so old sales keep their name.
- **Selling on account**: at checkout choose *On account*, pick the customer and optionally enter what they pay now in cash. The rest becomes debt in one atomic transaction with the sale and the stock movement. A credit limit is checked against what they already owe.
- **Payments**: on a customer's *Account* you can receive cash or card against their debt. Paying more than is owed is refused. Cash payments count in the open shift's expected cash, so the drawer still balances; card payments do not.
- **Refunds** of a credit sale cancel the debt first; only the rest goes back as card or cash. A debt can never go negative.
- **Ledger**: every change is an append-only line (sale, payment, refund, adjustment) that cannot be edited or deleted, even with raw SQL; the debt is always the sum of the ledger. The owner can adjust a debt (write-off, correction) with a mandatory reason; it is audited.
- **Who owes me** (Reports): everyone with a balance, biggest first, total, CSV export for the accountant.
- **Permissions**: owner everything; manager can sell on credit, manage customers and receive payments; cashier can sell, open shifts and receive payments (no credit sales, no customer editing). Only the owner adjusts debts.
- Receipts show the customer and the amount on account. Reports' revenue includes credit sales while the cash/card columns exclude them.
- Limitations: no interest, no instalment plans, no SMS reminders (fully offline by design).

## Suppliers and purchases

The **Purchasing** tab (Owner and Manager) holds suppliers, purchase orders and what the shop owes.

- A purchase starts as a **draft** (supplier, products, quantity, unit cost). A draft changes nothing: no stock, no debt. **Add low-stock items** fills it from products at or below their low-stock level.
- **Receive stock** books the whole delivery in one transaction: stock goes up, a `purchase` stock movement is written, the product's cost becomes this unit cost (last cost, not an average; past sales keep the cost they were sold at), and the total is added to what you owe the supplier. You can enter an amount **paid now** (cash or bank).
- A received or cancelled purchase is frozen by database triggers. Mistakes are fixed with a payment or an owner adjustment, never by editing history.
- The supplier account is an append-only ledger. **Pay supplier** cannot exceed what is owed. Only the Owner can adjust a balance, with a reason.
- Cash paid to suppliers while a shift is open comes out of that shift's expected cash; bank payments do not. The shift-close message says how much.
- Reports has **What I owe suppliers** with a CSV export.
- Suppliers are hidden, never deleted. Cashiers have no access to purchasing.

Not included yet: partial deliveries, weighted-average cost, returns to suppliers.

## Reports: credit column

The daily and monthly tables (and their CSV exports, and the sales CSV) have an **On credit** column: what was sold on account (dette), net of debt cancelled by refunds. Revenue = cash + card + credit. "Refunded" is still money handed back.

## End-of-day report (rapport Z) and cash drawer

- **Z report:** closing a shift now opens the report straight away, ready to print on the receipt printer (58 or 80 mm, in the receipt language: English, French or Arabic). It shows sales (cash, card, on credit), refunds, TVA by rate, debt payments received, supplier payments, and the cash drawer reconciliation: opening cash, expected cash, counted cash and the difference.
- **X report:** while a shift is open, **Shift report** in the shift bar shows the same report so far. It changes nothing.
- **Reprint:** History > **End-of-day reports** lists past shifts; **View report** rebuilds any of them from the database. Owner and Manager only.
- The expected cash on the report always equals what the shift-close message said.
- **Cash drawer:** Settings > Printing > "Open the cash drawer when a receipt with a cash payment is printed" sends the standard ESC/POS pulse (`ESC p 0 25 250`) before the receipt. **Open drawer** in the shift bar opens it without a sale. It needs a drawer plugged into the printer's drawer port and has not been tested on real hardware; some drawers need a different pin or pulse time.
- Times on the report are local time; receipts and History still show UTC.

## Stock count (inventaire)

Products tab > **Stock count** (Owner and Manager).

- **Start a stock count** snapshots what the system expects (and the cost) for every active product. Only one count can be open at a time, and it stays open until you apply or cancel it, even if you close the app.
- Type the counted quantity per product (search by name or SKU; blank = not counted yet). **Count the rest as expected** fills the products that matched.
- **Apply count** writes one `adjustment` stock movement per difference, in a single transaction, and shows the totals: extra units, missing units and their value at cost. Products never counted are left alone. If any product would end up negative, nothing is changed and you are asked to recount.
- The difference is applied on top of the current stock, so sales rung up while you were counting are not lost.
- Applied and cancelled counts are frozen (database triggers) and kept in "Previous counts". **Export differences (CSV)** lists what was missing or extra with a total.

## Brand and weight

- Each product has an optional **brand** (marque) and a free-text **weight or size** ("500 g", "1.5 L"). Set them in the product form; the brand field suggests the brands you already use.
- The catalog shows both columns and has an **All brands / No brand / one brand** filter. Product search (catalog and checkout) also matches the brand.
- **Labels**: the 70 x 37 and 50 x 30 labels show the brand on the start side and "Weight : ..." (Poids / الوزن) on the end side under the product name; the small 38 x 21 and 40 x 25 labels append the weight to the name (the name is shortened first if too long); the receipt-printer label prints a "brand  weight" line.
- **CSV**: export and import have `brand` and `weight` columns (also read as marque, poids, contenance). A blank cell on import means "not provided" and never clears a value already in the database. Limits: brand 60 characters, weight 30.
- **TVA in the CSV**: export and import also have a `tva` column (also read as vat, tax, taux). Values: `19`, `9`, `0`, `19%`, `9,5`, or the word `default` for the shop's default rate (what export writes for products without their own rate). A blank cell on import leaves the product's rate untouched; a value outside 0-100 is a row error.

## Price labels

- **Products tab, Price labels**: search products (or add them all), choose how many labels of each (or one per unit in stock) and a layout: A4 sheet with 3 or 5 columns, or a label roll (50 x 30 mm, 40 x 25 mm).
- **Save labels as PDF**: builds a PDF (A4 pages filled with labels, or one page per label for a roll) and opens it in your PDF viewer; print from there. Each label has the shop name (the same setting as the receipt), a tagline (the receipt footer unless you type one), category, ref (SKU), product name, Code 128 barcode, price. Arabic interface mirrors the label. The PDF is also kept in your documents folder under sidePos exports.
- **Receipt printer**: prints one label per cut on the printer configured in Settings > Printing, using the printer's own Code 128 barcode (Arabic names are sent as an image).
- The barcode encodes the product's barcode, or its SKU when it has none. Limits: 500 labels per product, 2000 per job.
- Not hardware-tested: the thermal barcode command is standard ESC/POS (GS k 73) but some cheap printers lack it; use the sheet/roll option then.

## Windows installer

`installer/sidepos.iss` builds `sidepos-setup-<version>.exe` in CI (artifact *sidepos-windows-installer*): per-user install, Start-menu and optional desktop shortcut, uninstaller that keeps your data unless you say otherwise, in-place upgrades, and a WebView2 check. Before any database upgrade the app saves a copy in `pre-upgrade-backups` (newest 5 kept). See [INSTALL-WINDOWS.md](INSTALL-WINDOWS.md).

## Packaging
- **Any Linux, no root:** `cargo build --release -p sidepos-app && packaging/install.sh` installs the `sidepos` binary, icon and menu entry into `~/.local`. `packaging/uninstall.sh` removes them and never touches your data. Tested (install, run, uninstall).
- **Debian/Ubuntu:** `cargo install cargo-deb --locked && cargo deb -p sidepos-app` produces `target/debian/sidepos_<version>_amd64.deb` (about 1.8 MB, system WebKit/GTK declared as dependencies). Contents inspected; installing it on a clean machine is not yet tested.
- **Windows:** see "Windows installer" above.
- **macOS:** the workflow builds `sidePos-<version>-macos-arm64.dmg` (Apple Silicon) and `...-x86_64.dmg` (Intel) with `installer/make-dmg.sh`, both on one Intel runner (the arm64 app is cross-compiled there, and CI checks it contains an arm64 binary but cannot run it): it assembles `sidePos.app` (Info.plist, `.icns` from the logo), signs it ad-hoc and wraps it in a disk image with an Applications shortcut. Download from the run's Artifacts. On a Mac you can also run `cargo build --release -p sidepos-app && installer/make-dmg.sh`. **Not yet run on a Mac.** The app is not notarized (that needs a paid Apple Developer account), so the first launch is blocked by Gatekeeper: right-click the app > Open > Open, or run `xattr -dr com.apple.quarantine /Applications/sidePos.app`. To sign properly later, add the repo secret `MACOS_SIGN_IDENTITY` (a "Developer ID Application" identity installed on the runner).
- The window opens at 1200x780 titled "sidePos"; the app icon is `packaging/sidepos.svg`.

## Next
Purchase orders/suppliers, customers, TVA in the product CSV, a tax column in the sales CSV, a cash-drawer kick command, code signing.
