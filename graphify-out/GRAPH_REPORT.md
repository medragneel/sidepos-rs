# Graph Report - sidepos  (2026-12-22)

## Corpus Check
- Corpus is ~35,347 words - fits in a single context window. You may not need a graph.

## Summary
- 580 nodes · 1282 edges · 27 communities (22 shown, 5 thin omitted)
- Extraction: 93% EXTRACTED · 7% INFERRED · 0% AMBIGUOUS · INFERRED: 85 edges (avg confidence: 0.74)
- Token cost: 0 input · 0 output

## Community Hubs (Navigation)
- Audit Logging & Database
- Application UI & Main App
- Models & Checkout Requests
- Database & Backup Management
- Product & Bulk Operations
- Security & Recovery Codes
- CSV Import & Export IO
- GitHub CI/CD Workflows
- CSV Tests & Validation
- Receipt Printing & ESC/POS
- Tax Calculation & Tests
- Refunds & Audit Tests
- Checkout & Barcode Tests
- Categories & Validation Tests
- Permissions & Audit Entries
- Recovery Code Tests
- Refunds & Refund Items
- Error Types & Credentials
- Backup Restore Tests
- Category Filters & Models
- UI Tabs & Views
- Core Errors & Sales/Shifts
- Sales Statistics & Database
- Shifts & Shift Management
- Packaging & Installation
- Packaging & Uninstallation
- Package Metadata

## God Nodes (most connected - your core abstractions)
1. `Database` - 65 edges
2. `Role` - 24 edges
3. `Permission` - 22 edges
4. `Result` - 17 edges
5. `PaymentInput` - 15 edges
6. `CsvFormat` - 14 edges
7. `sale()` - 14 edges
8. `parse_amount()` - 13 edges
9. `Product` - 13 edges
10. `product()` - 13 edges

## Surprising Connections (you probably didn't know these)
- `TaxSettingsPanel()` --references--> `on`  [INFERRED]
  crates/sidepos-app/src/main.rs → .github/workflows/release.yml
- `ambiguous_negative_and_garbage_amounts_are_rejected()` --calls--> `parse_amount()`  [INFERRED]
  crates/sidepos-core/tests/csv.rs → crates/sidepos-core/src/csvio.rs
- `amounts_parse_in_every_common_style()` --calls--> `parse_amount()`  [INFERRED]
  crates/sidepos-core/tests/csv.rs → crates/sidepos-core/src/csvio.rs
- `PosScreen()` --calls--> `build_payments()`  [INFERRED]
  crates/sidepos-app/src/main.rs → crates/sidepos-core/src/pay.rs
- `PosScreen()` --calls--> `parse_discount()`  [INFERRED]
  crates/sidepos-app/src/main.rs → crates/sidepos-core/src/pay.rs

## Import Cycles
- 1-file cycle: `crates/sidepos-core/src/error.rs -> crates/sidepos-core/src/error.rs`

## Communities (27 total, 5 thin omitted)

### Community 0 - "Audit Logging & Database"
Cohesion: 0.06
Nodes (31): Database, clean_name(), Database, get_or_create(), key_of(), Cell, Int, Money (+23 more)

### Community 1 - "Application UI & Main App"
Cohesion: 0.07
Nodes (41): App(), AuditCsv(), AuditScreen(), CartItem, CategoriesPanel(), CodeScreen(), CSS, CURRENCY (+33 more)

### Community 2 - "Models & Checkout Requests"
Cohesion: 0.07
Nodes (41): CartLine, CheckoutRequest, Money, PaymentInput, PaymentMethod, Card, Cash, SaleReceipt (+33 more)

### Community 3 - "Database & Backup Management"
Cohesion: 0.07
Nodes (22): Database, MIGRATIONS, Database, invalid(), RestoreOutcome, validate_backup(), csv_export_has_bom_header_user_and_neutralises_formulas(), entries_name_the_user_newest_first_and_can_be_filtered() (+14 more)

### Community 4 - "Product & Bulk Operations"
Cohesion: 0.10
Nodes (24): BulkRemoveReport, NewProduct, Product, ProductUpdate, RemoveOutcome, Archived, Deleted, Database (+16 more)

### Community 5 - "Security & Recovery Codes"
Cohesion: 0.09
Nodes (15): Database, MAX_RECOVERY_ATTEMPTS, normalize(), RECOVERY_LOCK_MINUTES, Database, hash_pin(), LOCK_SECONDS, MAX_ATTEMPTS (+7 more)

### Community 6 - "CSV Import & Export IO"
Cohesion: 0.10
Nodes (28): ImportState, ALIASES, apply_rows(), Cols, decode_cp1252(), detect_delimiter(), fmt_money(), ImportOptions (+20 more)

### Community 7 - "GitHub CI/CD Workflows"
Cohesion: 0.10
Nodes (25): jobs, linux, macos, windows, runs-on, steps, runs-on, steps (+17 more)

### Community 8 - "CSV Tests & Validation"
Cohesion: 0.17
Nodes (22): ambiguous_negative_and_garbage_amounts_are_rejected(), amounts_parse_in_every_common_style(), bad_rows_are_reported_and_skipped_while_good_rows_import(), cashier_cannot_import_or_export_but_manager_can(), db_with_sales(), excel_fr_format_has_bom_semicolons_and_decimal_commas(), existing_products_update_but_keep_live_stock_unless_asked(), french_excel_file_with_accents_headers_and_decimal_commas_imports() (+14 more)

### Community 9 - "Receipt Printing & ESC/POS"
Cohesion: 0.16
Nodes (11): money(), Receipt, ReceiptLine, row(), write_raw(), escpos_has_init_codepage_cut_and_accents(), receipt_data_matches_sale(), refunded_sale_receipt_is_marked() (+3 more)

### Community 10 - "Tax Calculation & Tests"
Cohesion: 0.31
Nodes (15): TaxRow, csv_export_has_a_row_per_rate_and_a_total(), mixed_rates_split_on_the_receipt_and_add_up_to_the_total(), product(), receipt_and_report_agree_even_with_awkward_amounts(), report_is_net_of_refunds_and_excludes_fully_refunded_sales(), report_respects_the_date_range_and_validates_it(), row() (+7 more)

### Community 11 - "Refunds & Audit Tests"
Cohesion: 0.48
Nodes (16): audit_log_distinguishes_partial_from_complete_refunds(), bad_requests_are_rejected_and_change_nothing(), cashier_cannot_refund_partially(), discounted_line_refunds_pro_rata_and_the_pieces_add_up_exactly(), line_id(), partial_refund_restocks_only_what_came_back_and_sale_stays_open_until_empty(), pay(), refund_sale_after_a_partial_refunds_only_the_rest() (+8 more)

### Community 12 - "Checkout & Barcode Tests"
Cohesion: 0.36
Nodes (14): backup_auto_creates_verified_timestamped_copy(), barcode_lookup_search_and_low_stock(), cash(), checkout_deducts_stock_and_records_everything(), data_survives_reopen_and_backup_restores(), discount_applies_and_cannot_exceed_line(), insufficient_stock_rolls_back_everything(), product() (+6 more)

### Community 13 - "Categories & Validation Tests"
Cohesion: 0.20
Nodes (6): deleting_a_category_keeps_the_products(), export_includes_the_category_and_round_trips(), filter_by_category_uncategorized_and_all_combined_with_search(), names(), np(), v8_database_upgrades_and_existing_products_start_uncategorized()

### Community 14 - "Permissions & Audit Entries"
Cohesion: 0.14
Nodes (13): AuditEntry, Permission, CloseShift, Discount, ManageProducts, ManageSettings, ManageUsers, OpenShift (+5 more)

### Community 15 - "Recovery Code Tests"
Cohesion: 0.26
Nodes (9): code_has_expected_shape_and_differs_each_time(), code_is_accepted_in_any_case_and_without_dashes(), code_is_never_stored_in_clear_and_audit_records_reset(), invalid_new_pin_does_not_consume_the_code(), locked_out_owner_can_still_recover(), owner_db(), recovery_resets_pin_and_rotates_the_code(), unknown_user_non_owner_and_no_code_all_get_the_same_generic_error() (+1 more)

### Community 16 - "Refunds & Refund Items"
Cohesion: 0.29
Nodes (5): Database, line_refund_amount(), RefundableLine, RefundLine, RefundReceipt

### Community 17 - "Error Types & Credentials"
Cohesion: 0.17
Nodes (12): Error, BadCredentials, BadRecovery, Db, Forbidden, InsufficientStock, Integrity, Invalid (+4 more)

### Community 18 - "Backup Restore Tests"
Cohesion: 0.32
Nodes (10): backup_from_a_newer_app_version_is_rejected(), bad_files_are_rejected_and_live_data_is_untouched(), corrupted_backup_is_rejected(), old_schema_backup_is_upgraded_on_restore(), product(), restore_rolls_data_back_and_keeps_a_safety_copy_of_the_replaced_data(), restore_survives_reopen(), restoring_the_live_file_onto_itself_is_refused() (+2 more)

### Community 19 - "Category Filters & Models"
Cohesion: 0.20
Nodes (6): Category, CategoryFilter, All, Only, Uncategorized, MAX_CATEGORY_NAME

### Community 20 - "UI Tabs & Views"
Cohesion: 0.25
Nodes (8): Tab, Audit, History, Pos, Products, Reports, Settings, Users

### Community 23 - "Shifts & Shift Management"
Cohesion: 0.40
Nodes (3): Database, Shift, ShiftSummary

## Knowledge Gaps
- **55 isolated node(s):** `sidepos-app`, `Pos`, `Products`, `History`, `Reports` (+50 more)
  These have ≤1 connection - possible missing edges. (Counts symbols only; 150 node(s) total have ≤1 connection when file, concept and rationale nodes are included.)
- **5 thin communities (<3 nodes) omitted from report** — run `graphify query` to explore isolated nodes.

## Suggested Questions
_Questions this graph is uniquely positioned to answer:_

- **Why does `Database` connect `Database & Backup Management` to `Audit Logging & Database`, `Application UI & Main App`, `Models & Checkout Requests`, `Product & Bulk Operations`, `Security & Recovery Codes`, `CSV Import & Export IO`, `CSV Tests & Validation`, `Receipt Printing & ESC/POS`, `Tax Calculation & Tests`, `Refunds & Audit Tests`, `Checkout & Barcode Tests`, `Categories & Validation Tests`, `Permissions & Audit Entries`, `Recovery Code Tests`, `Refunds & Refund Items`, `Backup Restore Tests`, `Category Filters & Models`, `Core Errors & Sales/Shifts`?**
  _High betweenness centrality (0.349) - this node is a cross-community bridge._
- **What connects `sidepos-app`, `Pos`, `Products` to the rest of the system?**
  _55 weakly-connected nodes found - possible missing edges._
- **Should `Audit Logging & Database` be split into smaller, more focused modules?**
  _Cohesion score 0.05721153846153846 - nodes in this community are weakly interconnected._
- **Why does `Error` connect `Error Types & Credentials` to `Audit Logging & Database`, `Models & Checkout Requests`, `Database & Backup Management`, `Product & Bulk Operations`, `Security & Recovery Codes`, `CSV Import & Export IO`, `CSV Tests & Validation`, `Receipt Printing & ESC/POS`, `Tax Calculation & Tests`, `Refunds & Audit Tests`, `Checkout & Barcode Tests`, `Categories & Validation Tests`, `Recovery Code Tests`, `Refunds & Refund Items`, `Backup Restore Tests`, `Category Filters & Models`, `Core Errors & Sales/Shifts`?**
  _High betweenness centrality (0.122) - this node is a cross-community bridge._
- **Should `Application UI & Main App` be split into smaller, more focused modules?**
  _Cohesion score 0.06779661016949153 - nodes in this community are weakly interconnected._
- **Why does `Permission` connect `Permissions & Audit Entries` to `Audit Logging & Database`, `Application UI & Main App`, `Database & Backup Management`, `Security & Recovery Codes`, `CSV Import & Export IO`, `Refunds & Refund Items`, `Category Filters & Models`?**
  _High betweenness centrality (0.088) - this node is a cross-community bridge._
- **Should `Models & Checkout Requests` be split into smaller, more focused modules?**
  _Cohesion score 0.07142857142857142 - nodes in this community are weakly interconnected._