#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use dioxus::prelude::*;
use sidepos_core::model::*;
use sidepos_core::csvio::{parse_amount, CsvFormat, ImportOptions, ImportReport, RowAction};
use sidepos_core::categories::CategoryFilter;
use sidepos_core::tax::{rate_label, TaxSettings};
use sidepos_core::model::{ProductUpdate, RemoveOutcome};
use sidepos_core::refunds::{line_refund_amount, RefundLine, RefundableLine};
use sidepos_core::pay::{build_payments, parse_discount, PayMode};
use sidepos_core::reports::Grain;
use sidepos_core::users::{Permission, Role, User};
use sidepos_core::Database;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const CSS: &str = include_str!("../assets/style.css");

type Db = Arc<Mutex<Database>>;

/// A recovery code waiting to be shown once. Own type so it cannot collide with other `Signal<Option<String>>` contexts.
#[derive(Clone, Copy)]
struct RecoveryCode(Signal<Option<String>>);

// ---- interface language ----------------------------------------------------------------------
use sidepos_core::receipt::Lang;
use std::sync::atomic::{AtomicU8, Ordering};

/// Language chosen before the window opens (read from the database in `main`).
static INITIAL_LANG: AtomicU8 = AtomicU8::new(0);
static LANG: GlobalSignal<Lang> = Signal::global(|| lang_from_u8(INITIAL_LANG.load(Ordering::Relaxed)));

fn lang_from_u8(n: u8) -> Lang { match n { 1 => Lang::Fr, 2 => Lang::Ar, _ => Lang::En } }
fn lang_to_u8(l: Lang) -> u8 { match l { Lang::En => 0, Lang::Fr => 1, Lang::Ar => 2 } }

/// Translates a text (also messages that were already formatted, such as error texts).
/// Reading `LANG` here makes every component that calls it redraw when the language changes.
fn tr(key: &str) -> String { sidepos_core::i18n::tr(LANG(), key) }
/// Translates a text with `{0}`, `{1}` ... placeholders.
fn tf(key: &str, args: &[String]) -> String { sidepos_core::i18n::tf(LANG(), key, args) }

fn db_path() -> std::path::PathBuf {
    directories::ProjectDirs::from("", "", "sidePos")
        .map(|d| d.data_dir().join("sidepos.db"))
        .unwrap_or_else(|| "sidepos.db".into())
}

fn fmt_money(m: Money) -> String {
    format!("{}.{:02}", m / 100, (m % 100).abs())
}

/// Currency label shown next to headline amounts (set from Settings, default "DA").
static CURRENCY: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

fn fmt_cur(m: Money) -> String {
    let c = CURRENCY.read().map(|c| c.clone()).unwrap_or_default();
    if c.is_empty() { fmt_money(m) } else { format!("{} {}", fmt_money(m), c) }
}

fn parse_money(s: &str) -> Option<Money> {
    let s = s.trim().replace(',', ".");
    let v: f64 = s.parse().ok()?;
    if v < 0.0 { return None; }
    Some((v * 100.0).round() as Money)
}

fn new_key() -> String {
    let n = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("sale-{n}")
}

/// The sidePos mark, inline so it needs no file at runtime.
const LOGO_SVG: &str = include_str!("../assets/logo.svg");

/// Window / taskbar icon: 128x128 raw RGBA.
fn window_icon() -> Option<dioxus::desktop::tao::window::Icon> {
    dioxus::desktop::tao::window::Icon::from_rgba(include_bytes!("../assets/icon-128.rgba").to_vec(), 128, 128).ok()
}

fn main() {
    // The app is dark. On Linux the native <select> popup is drawn by GTK, which ignores page CSS, so
    // ask GTK for its dark variant too (unless the user already chose a theme). Must run before any
    // thread or window exists.
    #[cfg(target_os = "linux")]
    if std::env::var_os("GTK_THEME").is_none() {
        // SAFETY: first statement of main, single-threaded at this point.
        unsafe { std::env::set_var("GTK_THEME", "Adwaita:dark") };
    }
    let db = match Database::open(db_path()) {
        Ok(db) => db,
        Err(e) => {
            // No console on Windows: show the problem in a window instead of vanishing.
            let msg = format!("{}\n\n{}", tr_en_fr(&e.to_string()), db_path().display());
            let window = dioxus::desktop::WindowBuilder::new()
                .with_title("sidePos")
                .with_window_icon(window_icon())
                .with_inner_size(dioxus::desktop::LogicalSize::new(640.0, 360.0));
            let cfg = dioxus::desktop::Config::new().with_window(window).with_menu(None);
            LaunchBuilder::desktop().with_cfg(cfg).with_context(StartupError(msg)).launch(StartupErrorScreen);
            return;
        }
    };
    if let Ok(c) = db.get_setting("currency") { *CURRENCY.write().unwrap() = c; }
    INITIAL_LANG.store(lang_to_u8(db.ui_lang()), Ordering::Relaxed);
    let db: Db = Arc::new(Mutex::new(db));
    let window = dioxus::desktop::WindowBuilder::new()
        .with_title("sidePos")
        .with_window_icon(window_icon())
        .with_inner_size(dioxus::desktop::LogicalSize::new(1200.0, 780.0))
        .with_min_inner_size(dioxus::desktop::LogicalSize::new(900.0, 600.0));
    let cfg = dioxus::desktop::Config::new().with_window(window).with_menu(None);
    LaunchBuilder::desktop().with_cfg(cfg).with_context(db).launch(App);
}

#[derive(Clone)]
struct StartupError(String);

/// Before the database opens there is no language setting, so show English and French together.
fn tr_en_fr(msg: &str) -> String {
    let fr = sidepos_core::i18n::tr(sidepos_core::receipt::Lang::Fr, msg);
    if fr == msg { msg.to_string() } else { format!("{msg}\n{fr}") }
}

#[component]
fn StartupErrorScreen() -> Element {
    let StartupError(msg) = consume_context::<StartupError>();
    rsx! {
        style { {include_str!("../assets/style.css")} }
        div { class: "app", style: "padding:24px",
            h2 { "sidePos cannot start / sidePos ne peut pas démarrer" }
            pre { style: "white-space:pre-wrap", "{msg}" }
            p { class: "muted", "Your data was not changed. / Vos données n'ont pas été modifiées." }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab { Pos, Products, History, Customers, Purchasing, Reports, Settings, Users, Audit }

#[component]
fn App() -> Element {
    let mut tab = use_signal(|| Tab::Pos);
    // Bumped whenever data changes so lists re-read from the database.
    let refresh = use_signal(|| 0u32);
    use_context_provider(|| refresh);
    // Last shift-close report, shown on the "open shift" screen.
    let notice = use_signal(|| Option::<String>::None);
    use_context_provider(|| notice);
    // Sale id whose receipt preview is open.
    let receipt_id = use_signal(|| Option::<i64>::None);
    use_context_provider(|| receipt_id);
    // Shift id whose end-of-day report (Z, or X while open) is showing.
    let zreport_id = use_signal(|| Option::<i64>::None);
    use_context_provider(|| ZReportId(zreport_id));
    let pending_code = use_signal(|| Option::<String>::None);
    use_context_provider(|| RecoveryCode(pending_code));
    // Logged-in user (None = login screen).
    let mut user = use_signal(|| Option::<User>::None);
    use_context_provider(|| user);
    let db = consume_context::<Db>();
    let shift = use_memo({
        let db = db.clone();
        move || {
            let _ = refresh();
            db.lock().unwrap().current_shift().ok().flatten()
        }
    });
    let has_users = use_memo({
        let db = db.clone();
        move || {
            let _ = refresh();
            db.lock().unwrap().has_users().unwrap_or(false)
        }
    });

    // Owner without a recovery code (e.g. upgraded install): show a reminder banner.
    let needs_code = use_memo({
        let db = db.clone();
        move || {
            let _ = (refresh(), pending_code());
            match user() {
                Some(u) if u.role == Role::Owner => !db.lock().unwrap().has_recovery_code(u.id).unwrap_or(true),
                _ => false,
            }
        }
    });

    if !has_users() {
        return rsx! { style { "{CSS}" } div { class: "authwrap", dir: if LANG().is_rtl() { "rtl" } else { "ltr" }, lang: LANG().code(), div { class: "langbar", LanguagePicker {} } SetupOwner {} } };
    }
    let Some(me) = user() else {
        return rsx! { style { "{CSS}" } div { class: "authwrap", dir: if LANG().is_rtl() { "rtl" } else { "ltr" }, lang: LANG().code(), div { class: "langbar", LanguagePicker {} } Login {} } };
    };
    if let Some(code) = pending_code() {
        return rsx! { style { "{CSS}" } div { class: "authwrap", dir: if LANG().is_rtl() { "rtl" } else { "ltr" }, lang: LANG().code(), div { class: "langbar", LanguagePicker {} } CodeScreen { code } } };
    }
    let can = |p: Permission| me.role.can(p);

    rsx! {
        style { "{CSS}" }
        div { class: "app", dir: if LANG().is_rtl() { "rtl" } else { "ltr" }, lang: LANG().code(),
            nav { class: "nav",
                span { class: "brand", span { class: "logo", dangerous_inner_html: LOGO_SVG } "sidePos" }
                button { class: if tab() == Tab::Pos { "active" } else { "" }, onclick: move |_| tab.set(Tab::Pos), {tr("Checkout")} }
                if can(Permission::ManageProducts) {
                    button { class: if tab() == Tab::Products { "active" } else { "" }, onclick: move |_| tab.set(Tab::Products), {tr("Products")} }
                }
                button { class: if tab() == Tab::History { "active" } else { "" }, onclick: move |_| tab.set(Tab::History), {tr("History")} }
                if can(Permission::Sell) {
                    button { class: if tab() == Tab::Customers { "active" } else { "" }, onclick: move |_| tab.set(Tab::Customers), {tr("Customers")} }
                }
                if can(Permission::ManagePurchasing) {
                    button { class: if tab() == Tab::Purchasing { "active" } else { "" }, onclick: move |_| tab.set(Tab::Purchasing), {tr("Purchasing")} }
                }
                if can(Permission::ViewReports) {
                    button { class: if tab() == Tab::Reports { "active" } else { "" }, onclick: move |_| tab.set(Tab::Reports), {tr("Reports")} }
                }
                if can(Permission::ManageSettings) {
                    button { class: if tab() == Tab::Settings { "active" } else { "" }, onclick: move |_| tab.set(Tab::Settings), {tr("Settings")} }
                }
                if can(Permission::ManageUsers) {
                    button { class: if tab() == Tab::Users { "active" } else { "" }, onclick: move |_| tab.set(Tab::Users), {tr("Users")} }
                }
                if can(Permission::ViewAudit) {
                    button { class: if tab() == Tab::Audit { "active" } else { "" }, onclick: move |_| tab.set(Tab::Audit), {tr("Audit")} }
                }
                span { class: "badge", {format!("{} ({}) • {}", me.name, tr(me.role.as_str()), tr("offline"))} }
                button { onclick: {
                    let db = db.clone();
                    move |_| { let _ = db.lock().unwrap().logout(); user.set(None); tab.set(Tab::Pos); }
                }, {tr("Log out")} }
            }
            if needs_code() {
                div { class: "banner", {tr("No recovery code yet: if the owner PIN is forgotten there is no way back in. Create one in Settings > Security > Owner recovery code.")} }
            }
            if receipt_id().is_some() { ReceiptModal {} }
            if zreport_id().is_some() { ZReportModal {} }
            main { class: "main",
                match tab() {
                    Tab::Pos => match shift() {
                        Some(sh) => rsx! { ShiftBar { opening: sh.opening_cash } PosScreen {} },
                        None => rsx! { OpenShift {} },
                    },
                    Tab::Products => rsx! { ProductsScreen {} StockCountPanel {} LabelsPanel {} CategoriesPanel {} ProductCsv {} },
                    Tab::History => rsx! { HistoryScreen {} },
                    Tab::Customers => rsx! { CustomersScreen {} },
                    Tab::Purchasing => rsx! { PurchasingScreen {} },
                    Tab::Reports => rsx! { ReportsScreen {} DebtReport {} PayablesReport {} CategoryReport {} TaxReport {} SalesCsv {} },
                    Tab::Settings => rsx! { SettingsScreen {} },
                    Tab::Users => rsx! { UsersScreen {} },
                    Tab::Audit => rsx! { AuditScreen {} AuditCsv {} },
                }
            }
        }
    }
}

/// Distinct type so context lookup does not confuse it with the receipt id signal.
#[derive(Clone, Copy)]
struct ZReportId(Signal<Option<i64>>);

#[derive(Clone, PartialEq)]
struct CartItem { product: Product, qty: i64, discount: String }

#[component]
fn PosScreen() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let can_discount = consume_context::<Signal<Option<User>>>()()
        .map(|u| u.role.can(Permission::Discount))
        .unwrap_or(false);
    let mut query = use_signal(String::new);
    let mut scan = use_signal(String::new);
    let mut cart = use_signal(Vec::<CartItem>::new);
    let mut cat = use_signal(|| CategoryFilter::All);
    let mut mode = use_signal(|| PayMode::Cash);
    let mut tendered = use_signal(String::new);
    let mut card_in = use_signal(String::new);
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let mut key = use_signal(new_key);
    let mut receipt_id = consume_context::<Signal<Option<i64>>>();
    // Selling on account (credit): which customer, how much is paid now.
    let can_credit = consume_context::<Signal<Option<User>>>()()
        .map(|u| u.role.can(Permission::SellOnCredit))
        .unwrap_or(false);
    let mut on_account = use_signal(|| false);
    let mut cust_q = use_signal(String::new);
    let mut cust_id = use_signal(String::new);
    let mut paid_now = use_signal(String::new);
    let customers = {
        let db = db.clone();
        use_memo(move || {
            let _ = refresh();
            if on_account() { db.lock().unwrap().list_customers(&cust_q(), false).unwrap_or_default() } else { vec![] }
        })
    };

    let products = {
        let db = db.clone();
        use_memo(move || {
            let _ = refresh();
            db.lock().unwrap().search_products_in(&query(), cat()).unwrap_or_default()
        })
    };
    let categories = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().list_categories().unwrap_or_default() })
    };

    // Per line: (price x qty, discount or the reason it is invalid).
    let calc: Vec<(Money, Result<Money, String>)> = cart()
        .iter()
        .map(|l| { let g = l.product.price * l.qty; (g, parse_discount(g, &l.discount)) })
        .collect();
    let disc_error = calc.iter().find_map(|(_, d)| d.as_ref().err().cloned());
    let total: Money = calc.iter().map(|(g, d)| g - d.as_ref().copied().unwrap_or(0)).sum();

    // Live helper under the payment inputs.
    let chosen_customer = customers().into_iter().find(|c| c.id.to_string() == cust_id());
    let credit_hint: Option<String> = if on_account() {
        let now = parse_amount(&paid_now()).unwrap_or(0).max(0);
        let credit = (total - now).max(0);
        chosen_customer.as_ref().map(|c| {
            let mut t = tf("On account {0} • owes {1} after this sale", &[fmt_cur(credit), fmt_cur(c.balance + credit)]);
            if let Some(l) = c.credit_limit { t.push_str(&tf(" • limit {0}", &[fmt_cur(l)])); }
            t
        })
    } else { None };
    let hint: Option<String> = if on_account() { credit_hint } else { match mode() {
        PayMode::Cash => parse_amount(&tendered()).ok().filter(|t| *t >= total && total > 0)
            .map(|t| tf("Change to give: {0}", &[fmt_cur(t - total)])),
        PayMode::Card => Some(tf("Card will be charged {0}", &[fmt_cur(total)])),
        PayMode::Split => parse_amount(&card_in()).ok().filter(|c| *c > 0 && *c < total).map(|c| {
            let rest = total - c;
            match parse_amount(&tendered()).ok().filter(|t| *t >= rest) {
                Some(t) => tf("Cash due {0} • change to give {1}", &[fmt_cur(rest), fmt_cur(t - rest)]),
                None => tf("Cash due {0}", &[fmt_cur(rest)]),
            }
        }),
    } };

    let mut add = move |p: Product| {
        let mut c = cart.write();
        if let Some(line) = c.iter_mut().find(|l| l.product.id == p.id) {
            line.qty += 1;
        } else {
            c.push(CartItem { product: p, qty: 1, discount: String::new() });
        }
    };

    let on_scan = {
        let db = db.clone();
        move |e: KeyboardEvent| {
            if e.key() == Key::Enter {
                let code = scan().trim().to_string();
                if code.is_empty() { return; }
                let found = db.lock().unwrap().find_by_barcode(&code);
                match found {
                    Ok(Some(p)) => { add(p); msg.set(None); }
                    Ok(None) => msg.set(Some((false, tf("No product for '{0}'", &[code.to_string()])))),
                    Err(e) => msg.set(Some((false, tr(&e.to_string())))),
                }
                scan.set(String::new());
            }
        }
    };

    let pay = {
        let db = db.clone();
        move |_| {
            if on_account() {
                let Ok(cid) = cust_id().parse::<i64>() else { msg.set(Some((false, tr("Choose a customer")))); return; };
                let now = if paid_now().trim().is_empty() { 0 } else {
                    match parse_amount(&paid_now()) { Ok(v) => v, Err(e) => { msg.set(Some((false, format!("{}: {}", tr("paid now"), tr(&e))))); return; } }
                };
                if now < 0 || now >= total {
                    msg.set(Some((false, tr("Paid now must be less than the total (use Cash to be paid in full)")))); return;
                }
                let lines = cart().iter().map(|c| CartLine {
                    product_id: c.product.id,
                    qty: c.qty,
                    discount: parse_discount(c.product.price * c.qty, &c.discount).unwrap_or(0),
                }).collect();
                let payments = if now > 0 { vec![PaymentInput { method: PaymentMethod::Cash, amount: now }] } else { vec![] };
                let res = db.lock().unwrap().checkout_on_credit(CheckoutRequest { idempotency_key: key(), lines, payments }, cid, total - now);
                match res {
                    Ok(r) => {
                        msg.set(Some((true, tf("{0} saved. On account: {1}", &[r.receipt_no.clone(), fmt_cur(total - now)]))));
                        receipt_id.set(Some(r.sale_id));
                        cart.set(vec![]);
                        paid_now.set(String::new());
                        cust_id.set(String::new());
                        cust_q.set(String::new());
                        on_account.set(false);
                        key.set(new_key());
                        refresh += 1;
                    }
                    Err(e) => msg.set(Some((false, tr(&e.to_string())))),
                }
                return;
            }
            let amount = |s: String, what: &str| -> Result<Option<Money>, String> {
                if s.trim().is_empty() { Ok(None) } else { parse_amount(&s).map(Some).map_err(|e| format!("{what}: {}", tr(&e))) }
            };
            let tender = match amount(tendered(), &tr("cash received")) { Ok(v) => v, Err(e) => { msg.set(Some((false, e))); return; } };
            let card = match amount(card_in(), &tr("card amount")) { Ok(v) => v, Err(e) => { msg.set(Some((false, e))); return; } };
            let payments = match build_payments(mode(), total, card, tender) {
                Ok(p) => p,
                Err(e) => { msg.set(Some((false, tr(&e.to_string())))); return; }
            };
            let lines = cart().iter().map(|c| CartLine {
                product_id: c.product.id,
                qty: c.qty,
                discount: parse_discount(c.product.price * c.qty, &c.discount).unwrap_or(0),
            }).collect();
            let res = db.lock().unwrap().checkout(CheckoutRequest { idempotency_key: key(), lines, payments });
            match res {
                Ok(r) => {
                    msg.set(Some((true, tf("{0} paid. Change: {1}", &[r.receipt_no.clone(), fmt_cur(r.change)]))));
                    receipt_id.set(Some(r.sale_id));
                    cart.set(vec![]);
                    tendered.set(String::new());
                    card_in.set(String::new());
                    key.set(new_key());
                    refresh += 1;
                }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };

    rsx! {
        div { class: "pos",
            section { class: "panel",
                input { class: "scan", placeholder: tr("Scan barcode / SKU and press Enter"), autofocus: true,
                    value: "{scan}", oninput: move |e| scan.set(e.value()), onkeydown: on_scan }
                input { placeholder: tr("Search products…"), value: "{query}", oninput: move |e| query.set(e.value()) }
                if !categories().is_empty() {
                    div { class: "chips",
                        button { class: if cat() == CategoryFilter::All { "chip active" } else { "chip" }, onclick: move |_| cat.set(CategoryFilter::All), {tr("All")} }
                        for c in categories() {
                            button { key: "{c.id}", class: if cat() == CategoryFilter::Only(c.id) { "chip active" } else { "chip" },
                                onclick: { let id = c.id; move |_| cat.set(CategoryFilter::Only(id)) }, "{c.name}" }
                        }
                        button { class: if cat() == CategoryFilter::Uncategorized { "chip active" } else { "chip" }, onclick: move |_| cat.set(CategoryFilter::Uncategorized), {tr("Other")} }
                    }
                }
                div { class: "grid",
                    for p in products() {
                        button { key: "{p.id}", class: "tile", disabled: p.stock <= 0,
                            onclick: { let p = p.clone(); move |_| add(p.clone()) },
                            span { class: "tname", "{p.name}" }
                            span { class: "tprice", "{fmt_money(p.price)}" }
                            span { class: if p.stock <= p.low_stock_threshold { "tstock low" } else { "tstock" }, {tf("stock {0}", &[p.stock.to_string()])} }
                        }
                    }
                }
            }
            section { class: "panel cart",
                h2 { {tr("Cart")} }
                div { class: "lines",
                    for (i, l) in cart().into_iter().enumerate() {
                        div { key: "{l.product.id}", class: "lineblock",
                            div { class: "line",
                                span { class: "lname", "{l.product.name}" }
                                button { onclick: move |_| {
                                    let mut c = cart.write();
                                    if c[i].qty > 1 { c[i].qty -= 1 } else { c.remove(i); }
                                }, "−" }
                                span { "{l.qty}" }
                                button { onclick: move |_| { cart.write()[i].qty += 1; }, "+" }
                                span { class: "lsum", "{fmt_money(calc[i].0 - calc[i].1.as_ref().copied().unwrap_or(0))}" }
                            }
                            if can_discount {
                                input { class: "disc", placeholder: tr("Discount: 500 or 10%"), value: "{l.discount}",
                                    oninput: move |e| { cart.write()[i].discount = e.value(); } }
                            }
                        }
                    }
                }
                div { class: "total", span { {tr("Total")} } strong { "{fmt_cur(total)}" } }
                div { class: "row",
                    button { class: if !on_account() && mode() == PayMode::Cash { "active" } else { "" }, onclick: move |_| { on_account.set(false); mode.set(PayMode::Cash) }, {tr("Cash")} }
                    button { class: if !on_account() && mode() == PayMode::Card { "active" } else { "" }, onclick: move |_| { on_account.set(false); mode.set(PayMode::Card) }, {tr("Card")} }
                    button { class: if !on_account() && mode() == PayMode::Split { "active" } else { "" }, onclick: move |_| { on_account.set(false); mode.set(PayMode::Split) }, {tr("Split")} }
                    if can_credit {
                        button { class: if on_account() { "active" } else { "" }, onclick: move |_| on_account.set(true), {tr("On account")} }
                    }
                }
                if on_account() {
                    input { placeholder: tr("Search customers…"), value: "{cust_q}", oninput: move |e| cust_q.set(e.value()) }
                    select { onchange: move |e| cust_id.set(e.value()),
                        option { value: "", selected: cust_id().is_empty(), {tr("— choose customer —")} }
                        for c in customers() {
                            option { key: "{c.id}", value: "{c.id}", selected: cust_id() == c.id.to_string(),
                                {if c.balance > 0 { format!("{} ({})", c.name, fmt_money(c.balance)) } else { c.name.clone() }} }
                        }
                    }
                    input { placeholder: tr("Paid now in cash (optional)"), value: "{paid_now}", oninput: move |e| paid_now.set(e.value()) }
                }
                if !on_account() && mode() == PayMode::Split {
                    input { placeholder: tr("Card amount"), value: "{card_in}", oninput: move |e| card_in.set(e.value()) }
                }
                if !on_account() && mode() != PayMode::Card {
                    input { placeholder: if mode() == PayMode::Split { tr("Cash received (blank = exact rest)") } else { tr("Cash received (blank = exact)") },
                        value: "{tendered}", oninput: move |e| tendered.set(e.value()) }
                }
                if let Some(h) = hint { div { class: "muted", "{h}" } }
                if let Some(e) = disc_error { div { class: "msg err", "{e}" } }
                button { class: "primary", disabled: cart().is_empty() || total <= 0 || calc.iter().any(|(_, d)| d.is_err()) || (on_account() && cust_id().is_empty()), onclick: pay,
                    if on_account() { {tf("Put {0} on account", &[fmt_cur(total)])} } else { {tf("Charge {0}", &[fmt_cur(total)])} } }
                button { disabled: cart().is_empty(), onclick: move |_| { cart.set(vec![]); key.set(new_key()); }, {tr("Clear")} }
                if let Some((ok, text)) = msg() {
                    div { class: if ok { "msg ok" } else { "msg err" }, "{text}" }
                }
            }
        }
    }
}

#[component]
fn ProductsScreen() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let (mut name, mut sku, mut barcode) = (use_signal(String::new), use_signal(String::new), use_signal(String::new));
    let (mut price, mut cost, mut stock) = (use_signal(String::new), use_signal(String::new), use_signal(|| "0".to_string()));
    let mut low = use_signal(|| "5".to_string());
    let mut new_cat = use_signal(String::new);
    let mut new_tax = use_signal(String::new);
    let (mut new_brand, mut new_weight) = (use_signal(String::new), use_signal(String::new));
    let mut brand_filter = use_signal(String::new);
    let mut editing = use_signal(|| Option::<i64>::None);
    let mut confirm = use_signal(|| Option::<i64>::None);
    let mut show_archived = use_signal(|| false);
    let mut selected = use_signal(std::collections::HashSet::<i64>::new);
    let mut bulk_confirm = use_signal(|| false);
    let mut msg = use_signal(|| Option::<(bool, String)>::None);

    let products = {
        let db = db.clone();
        use_memo(move || {
            let _ = refresh();
            let bf = brand_filter();
            let all = db.lock().unwrap().list_products(show_archived()).unwrap_or_default();
            if bf.is_empty() { all } else if bf == "__none__" { all.into_iter().filter(|p| p.brand.is_empty()).collect() } else { all.into_iter().filter(|p| p.brand == bf).collect() }
        })
    };
    let brands = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().list_brands().unwrap_or_default() })
    };
    let categories = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().list_categories().unwrap_or_default() })
    };
    let tax_cfg = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().tax_settings().unwrap_or(TaxSettings { enabled: false, default_bp: 1900 }) })
    };

    // Selection helpers: what the ticked rows would act on right now.
    let ids_where = move |active: bool| -> Vec<i64> {
        products().iter().filter(|p| p.active == active && selected().contains(&p.id)).map(|p| p.id).collect()
    };
    let all_ticked = !products().is_empty() && products().iter().all(|p| selected().contains(&p.id));

    let mut clear_form = move || {
        for sig in [&mut name, &mut sku, &mut barcode, &mut price, &mut cost, &mut new_cat, &mut new_tax, &mut new_brand, &mut new_weight] { sig.set(String::new()); }
        stock.set("0".into());
        low.set("5".into());
        editing.set(None);
    };

    // Strict number parsing: a typo must be an error, never a silent zero.
    let money_field = |label: &str, text: String, blank_ok: bool| -> Result<Money, String> {
        if text.trim().is_empty() && blank_ok { return Ok(0); }
        parse_amount(&text).map_err(|e| format!("{label}: {}", tr(&e)))
    };
    let count_field = |label: &str, text: String| -> Result<i64, String> {
        let t = text.trim();
        if t.is_empty() { return Err(format!("{label}: {}", tr("enter a number"))); }
        t.parse::<i64>().ok().filter(|n| *n >= 0).ok_or_else(|| format!("{label}: {}", tf("'{0}' is not a whole number", &[t.to_string()])))
    };

    let save = {
        let db = db.clone();
        move |_| {
            let fields = (|| -> Result<(Money, Money, i64, i64), String> {
                Ok((money_field("price", price(), false)?, money_field("cost", cost(), true)?,
                    count_field("stock", stock())?, count_field("low-stock level", low())?))
            })();
            let (p, c, s, l) = match fields { Ok(v) => v, Err(e) => { msg.set(Some((false, e))); return; } };
            let cat = new_cat().parse::<i64>().ok();
            let tax_on = tax_cfg().enabled;
            let rate = new_tax().parse::<i64>().ok();
            let res: Result<String, sidepos_core::Error> = {
                let mut d = db.lock().unwrap();
                match editing() {
                    Some(id) => d
                        .update_product(id, ProductUpdate { sku: sku(), barcode: Some(barcode()), name: name(), price: p, cost: c, stock: s, low_stock_threshold: l })
                        .and_then(|_| d.set_product_category(id, cat))
                        .and_then(|_| d.set_product_details(id, &new_brand(), &new_weight()))
                        .and_then(|_| if tax_on { d.set_product_tax_rate(id, rate) } else { Ok(()) })
                        .map(|_| tr("Changes saved")),
                    None => d
                        .add_product(NewProduct { sku: sku(), barcode: Some(barcode()), name: name(), price: p, cost: c, stock: s, low_stock_threshold: l })
                        .and_then(|id| match cat { Some(c) => d.set_product_category(id, Some(c)).map(|_| id), None => Ok(id) })
                        .and_then(|id| if new_brand().trim().is_empty() && new_weight().trim().is_empty() { Ok(id) } else { d.set_product_details(id, &new_brand(), &new_weight()).map(|_| id) })
                        .and_then(|id| if tax_on && rate.is_some() { d.set_product_tax_rate(id, rate) } else { Ok(()) })
                        .map(|_| tr("Product added")),
                }
            };
            match res {
                Ok(text) => { clear_form(); msg.set(Some((true, text))); refresh += 1; }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };

    rsx! {
        div { class: "products",
            section { class: "panel form",
                h2 { if editing().is_some() { {tr("Edit product")} } else { {tr("New product")} } }
                input { placeholder: tr("Name"), value: "{name}", oninput: move |e| name.set(e.value()) }
                input { placeholder: tr("SKU"), value: "{sku}", oninput: move |e| sku.set(e.value()) }
                input { placeholder: tr("Barcode (optional)"), value: "{barcode}", oninput: move |e| barcode.set(e.value()) }
                input { placeholder: tr("Selling price"), value: "{price}", oninput: move |e| price.set(e.value()) }
                input { placeholder: tr("Cost price"), value: "{cost}", oninput: move |e| cost.set(e.value()) }
                label { class: "muted", if editing().is_some() { {tr("Stock in hand (changing it records an adjustment)")} } else { {tr("Opening stock")} } }
                input { value: "{stock}", oninput: move |e| stock.set(e.value()) }
                label { class: "muted", {tr("Low-stock alert at")} }
                input { value: "{low}", oninput: move |e| low.set(e.value()) }
                select { onchange: move |e| new_cat.set(e.value()),
                    option { value: "", selected: new_cat().is_empty(), {tr("No category")} }
                    for c in categories() { option { key: "{c.id}", value: "{c.id}", selected: new_cat() == c.id.to_string(), "{c.name}" } }
                }
                input { placeholder: tr("Brand (optional)"), list: "brand-list", value: "{new_brand}", oninput: move |e| new_brand.set(e.value()) }
                datalist { id: "brand-list", for b in brands() { option { key: "{b}", value: "{b}" } } }
                input { placeholder: tr("Weight or size, e.g. 500 g (optional)"), value: "{new_weight}", oninput: move |e| new_weight.set(e.value()) }
                if tax_cfg().enabled {
                    label { class: "muted", {tr("TVA rate")} }
                    select { onchange: move |e| new_tax.set(e.value()),
                        option { value: "", selected: new_tax().is_empty(), {tf("Default ({0}%)", &[rate_label(tax_cfg().default_bp)])} }
                        for (r, label) in [(1900i64, "19%"), (900, "9%"), (0, "0% (exempt)")] {
                            option { key: "{r}", value: "{r}", selected: new_tax() == r.to_string(), "{label}" }
                        }
                        if let Ok(r) = new_tax().parse::<i64>() {
                            if ![1900, 900, 0].contains(&r) { option { value: "{r}", selected: true, "{rate_label(r)}%" } }
                        }
                    }
                }
                button { class: "primary", onclick: save, if editing().is_some() { {tr("Save changes")} } else { {tr("Add product")} } }
                if editing().is_some() {
                    button { onclick: move |_| { clear_form(); msg.set(None); }, {tr("Cancel")} }
                }
                if let Some((ok, text)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{text}" } }
            }
            section { class: "panel",
                div { class: "row spread",
                    h2 { {tr("Catalog")} }
                    if !brands().is_empty() {
                        select { onchange: move |e| { brand_filter.set(e.value()); selected.write().clear(); },
                            option { value: "", selected: brand_filter().is_empty(), {tr("All brands")} }
                            option { value: "__none__", selected: brand_filter() == "__none__", {tr("No brand")} }
                            for b in brands() { option { key: "{b}", value: "{b}", selected: brand_filter() == b, "{b}" } }
                        }
                    }
                    label { class: "check",
                        input { r#type: "checkbox", checked: show_archived(), onchange: move |e| show_archived.set(e.checked()) }
                        {tr("Show archived")}
                    }
                }
                if !selected().is_empty() {
                    div { class: "bulkbar",
                        strong { {tf("{0} selected", &[selected().len().to_string()])} }
                        if !ids_where(true).is_empty() {
                            if bulk_confirm() {
                                span { class: "muted", {tf("Remove {0} products? Never-sold ones are deleted for good, the rest are archived.", &[ids_where(true).len().to_string()])} }
                                button { class: "danger", onclick: {
                                    let db = db.clone();
                                    move |_| {
                                        let ids = ids_where(true);
                                        let res = db.lock().unwrap().remove_products(&ids);
                                        bulk_confirm.set(false);
                                        match res {
                                            Ok(r) => {
                                                if editing().is_some_and(|e| ids.contains(&e)) { clear_form(); }
                                                selected.write().clear();
                                                let mut parts = vec![];
                                                if r.deleted > 0 { parts.push(tf("{0} deleted", &[r.deleted.to_string()])); }
                                                if r.archived > 0 { parts.push(tf("{0} archived (they have sales history; tick 'Show archived' to restore)", &[r.archived.to_string()])); }
                                                msg.set(Some((true, parts.join(", "))));
                                                refresh += 1;
                                            }
                                            Err(e) => msg.set(Some((false, tr(&e.to_string())))),
                                        }
                                    }
                                }, {tr("Yes, remove")} }
                                button { onclick: move |_| bulk_confirm.set(false), {tr("No")} }
                            } else {
                                button { onclick: move |_| bulk_confirm.set(true), {tf("Remove selected ({0})", &[ids_where(true).len().to_string()])} }
                            }
                        }
                        if !ids_where(false).is_empty() {
                            button { onclick: {
                                let db = db.clone();
                                move |_| {
                                    let ids = ids_where(false);
                                    let res = db.lock().unwrap().restore_products(&ids);
                                    match res {
                                        Ok(n) => { selected.write().clear(); msg.set(Some((true, tf("{0} restored", &[n.to_string()])))); refresh += 1; }
                                        Err(e) => msg.set(Some((false, tr(&e.to_string())))),
                                    }
                                }
                            }, {tf("Restore selected ({0})", &[ids_where(false).len().to_string()])} }
                        }
                        button { onclick: move |_| { selected.write().clear(); bulk_confirm.set(false); }, {tr("Clear selection")} }
                    }
                }
                table {
                    thead { tr {
                        th { class: "tick", input { r#type: "checkbox", checked: all_ticked, onchange: move |e| {
                            bulk_confirm.set(false);
                            if e.checked() { selected.set(products().iter().map(|p| p.id).collect()); } else { selected.write().clear(); }
                        } } }
                        th { {tr("Name")} } th { {tr("SKU")} } th { {tr("Brand")} } th { {tr("Weight")} } th { {tr("Category")} } th { {tr("Price")} } th { {tr("Stock")} } th { "" }
                    } }
                    tbody {
                        for p in products() {
                            tr { key: "{p.id}", class: if p.active { "" } else { "archived" },
                                td { class: "tick", input { r#type: "checkbox", checked: selected().contains(&p.id), onchange: {
                                    let id = p.id;
                                    move |e: FormEvent| {
                                        bulk_confirm.set(false);
                                        if e.checked() { selected.write().insert(id); } else { selected.write().remove(&id); }
                                    }
                                } } }
                                td { "{p.name}" } td { "{p.sku}" } td { "{p.brand}" } td { "{p.weight}" }
                                td {
                                    if p.active {
                                        select { onchange: {
                                            let db = db.clone(); let id = p.id;
                                            move |e: FormEvent| {
                                                let c = e.value().parse::<i64>().ok();
                                                let res = db.lock().unwrap().set_product_category(id, c);
                                                match res { Ok(_) => refresh += 1, Err(e) => msg.set(Some((false, tr(&e.to_string())))) }
                                            }
                                        },
                                            option { value: "", selected: p.category_id.is_none(), "—" }
                                            for c in categories() { option { key: "{c.id}", value: "{c.id}", selected: p.category_id == Some(c.id), "{c.name}" } }
                                        }
                                    } else { "archived" }
                                }
                                td { "{fmt_money(p.price)}" }
                                td { class: if p.stock <= p.low_stock_threshold { "low" } else { "" }, "{p.stock}" }
                                td { class: "actions",
                                    if !p.active {
                                        button { onclick: {
                                            let db = db.clone(); let id = p.id;
                                            move |_| {
                                                let res = db.lock().unwrap().restore_product(id);
                                                match res { Ok(_) => { msg.set(Some((true, tr("Product restored")))); refresh += 1 } Err(e) => msg.set(Some((false, tr(&e.to_string())))) }
                                            }
                                        }, {tr("Restore")} }
                                    } else if confirm() == Some(p.id) {
                                        span { class: "muted", {tr("Remove?")} }
                                        button { class: "danger", onclick: {
                                            let db = db.clone(); let id = p.id; let pname = p.name.clone();
                                            move |_| {
                                                let res = db.lock().unwrap().remove_product(id);
                                                confirm.set(None);
                                                match res {
                                                    Ok(RemoveOutcome::Deleted) => { msg.set(Some((true, tf("'{0}' deleted", &[pname.clone()])))); refresh += 1; }
                                                    Ok(RemoveOutcome::Archived) => { msg.set(Some((true, tf("'{0}' has sales history, so it was archived instead of deleted. Tick 'Show archived' to restore it.", &[pname.clone()])))); refresh += 1; }
                                                    Err(e) => msg.set(Some((false, tr(&e.to_string())))),
                                                }
                                            }
                                        }, {tr("Yes")} }
                                        button { onclick: move |_| confirm.set(None), {tr("No")} }
                                    } else {
                                        button { onclick: {
                                            let p = p.clone();
                                            move |_| {
                                                name.set(p.name.clone()); sku.set(p.sku.clone());
                                                barcode.set(p.barcode.clone().unwrap_or_default());
                                                price.set(fmt_money(p.price)); cost.set(fmt_money(p.cost));
                                                stock.set(p.stock.to_string()); low.set(p.low_stock_threshold.to_string());
                                                new_cat.set(p.category_id.map(|c| c.to_string()).unwrap_or_default());
                                                new_tax.set(p.tax_rate_bp.map(|r| r.to_string()).unwrap_or_default());
                                                new_brand.set(p.brand.clone()); new_weight.set(p.weight.clone());
                                                editing.set(Some(p.id)); msg.set(None); confirm.set(None);
                                            }
                                        }, {tr("Edit")} }
                                        button { onclick: {
                                            let db = db.clone(); let id = p.id;
                                            move |_| { let _ = db.lock().unwrap().adjust_stock(id, 10); refresh += 1; }
                                        }, "+10" }
                                        button { onclick: { let id = p.id; move |_| confirm.set(Some(id)) }, {tr("Remove")} }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn CategoriesPanel() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let mut new_name = use_signal(String::new);
    let mut editing = use_signal(|| Option::<(i64, String)>::None);
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let categories = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().list_categories().unwrap_or_default() })
    };
    let add = {
        let db = db.clone();
        move |_| {
            let res = db.lock().unwrap().add_category(&new_name());
            match res {
                Ok(_) => { new_name.set(String::new()); msg.set(None); refresh += 1; }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };
    rsx! {
        section { class: "panel spaced-top",
            h2 { {tr("Categories")} }
            p { class: "muted", {tr("They appear as filter buttons on the checkout screen. Deleting a category keeps its products.")} }
            div { class: "row",
                input { placeholder: tr("New category (e.g. Drinks)"), value: "{new_name}", oninput: move |e| new_name.set(e.value()) }
                button { onclick: add, {tr("Add")} }
            }
            if let Some((_, t)) = msg() { div { class: "msg err", "{t}" } }
            table {
                tbody {
                    for c in categories() {
                        tr { key: "{c.id}",
                            td {
                                if let Some((eid, text)) = editing().filter(|(eid, _)| *eid == c.id) {
                                    input { value: "{text}", oninput: move |e| editing.set(Some((eid, e.value()))) }
                                } else { "{c.name}" }
                            }
                            td { class: "muted", {tf("{0} products", &[c.products.to_string()])} }
                            td { class: "actions",
                                if let Some((eid, text)) = editing().filter(|(eid, _)| *eid == c.id) {
                                    button { onclick: {
                                        let db = db.clone();
                                        move |_| {
                                            let res = db.lock().unwrap().rename_category(eid, &text);
                                            match res {
                                                Ok(_) => { editing.set(None); msg.set(None); refresh += 1; }
                                                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
                                            }
                                        }
                                    }, {tr("Save")} }
                                    button { onclick: move |_| editing.set(None), {tr("Cancel")} }
                                } else {
                                    button { onclick: { let n = c.name.clone(); let id = c.id; move |_| editing.set(Some((id, n.clone()))) }, {tr("Rename")} }
                                    button { onclick: {
                                        let db = db.clone(); let id = c.id;
                                        move |_| {
                                            let res = db.lock().unwrap().delete_category(id);
                                            match res { Ok(_) => { msg.set(None); refresh += 1 } Err(e) => msg.set(Some((false, tr(&e.to_string())))) }
                                        }
                                    }, {tr("Delete")} }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn OpenShift() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let notice = consume_context::<Signal<Option<String>>>();
    let mut opening = use_signal(|| "0".to_string());
    let mut err = use_signal(|| Option::<String>::None);
    let open = move |_| {
        let Some(amount) = parse_money(&opening()) else { err.set(Some(tr("Invalid amount"))); return; };
        let res = db.lock().unwrap().open_shift(amount);
        match res {
            Ok(_) => { err.set(None); refresh += 1; }
            Err(e) => err.set(Some(e.to_string())),
        }
    };
    rsx! {
        section { class: "panel narrow",
            h2 { {tr("Open the register")} }
            p { class: "muted", {tr("Count the cash in the drawer and enter it to start a shift.")} }
            input { placeholder: tr("Opening cash"), value: "{opening}", oninput: move |e| opening.set(e.value()) }
            button { class: "primary", onclick: open, {tr("Open shift")} }
            if let Some(e) = err() { div { class: "msg err", "{e}" } }
            if let Some(n) = notice() { div { class: "msg ok", "{n}" } }
        }
    }
}

#[component]
fn ShiftBar(opening: Money) -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let mut notice = consume_context::<Signal<Option<String>>>();
    let mut counted = use_signal(String::new);
    let mut err = use_signal(|| Option::<String>::None);
    let mut zid = consume_context::<ZReportId>().0;
    let db2 = db.clone();
    let db3 = db.clone();
    let close = move |_| {
        let Some(c) = parse_money(&counted()) else { err.set(Some(tr("Enter the counted cash"))); return; };
        let res = db.lock().unwrap().close_shift(c);
        match res {
            Ok(s) => {
                let diff = if s.difference == 0 { tr("balanced") }
                    else if s.difference < 0 { tf("SHORT by {0}", &[fmt_money(-s.difference)]) }
                    else { tf("OVER by {0}", &[fmt_money(s.difference)]) };
                let mut text = tf(
                    "Shift closed. Expected {0}, counted {1} — {2}.",
                    &[fmt_money(s.expected_cash), fmt_money(s.counted_cash), diff],
                );
                if s.debt_cash > 0 {
                    text.push(' ');
                    text.push_str(&tf("Includes {0} received from customers paying their debt.", &[fmt_money(s.debt_cash)]));
                }
                if s.supplier_cash > 0 {
                    text.push(' ');
                    text.push_str(&tf("Includes {0} paid to suppliers in cash.", &[fmt_money(s.supplier_cash)]));
                }
                notice.set(Some(text));
                err.set(None);
                zid.set(Some(s.shift_id)); // show the end-of-day report, ready to print
                refresh += 1;
            }
            Err(e) => err.set(Some(e.to_string())),
        }
    };
    let can_close = consume_context::<Signal<Option<User>>>()()
        .map(|u| u.role.can(Permission::CloseShift))
        .unwrap_or(false);
    rsx! {
        div { class: "shiftbar",
            span { {tf("Shift open • opening cash {0}", &[fmt_money(opening)])} }
            if can_close {
                input { placeholder: tr("Counted cash to close"), value: "{counted}", oninput: move |e| counted.set(e.value()) }
                button { onclick: close, {tr("Close shift")} }
            }
            if can_close {
                button { onclick: move |_| {
                    match db2.lock().unwrap().current_shift() {
                        Ok(Some(sh)) => zid.set(Some(sh.id)),
                        _ => {}
                    }
                }, {tr("Shift report")} }
            }
            button { onclick: move |_| {
                let r = db3.lock().unwrap().print_settings().and_then(|c| c.open_drawer());
                match r { Ok(_) => err.set(None), Err(e) => err.set(Some(tr(&e.to_string()))) }
            }, {tr("Open drawer")} }
            if let Some(e) = err() { span { class: "err-inline", "{e}" } }
        }
    }
}

#[component]
fn HistoryScreen() -> Element {
    let db = consume_context::<Db>();
    let refresh = consume_context::<Signal<u32>>();
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let mut receipt_id = consume_context::<Signal<Option<i64>>>();
    let mut refunding = use_signal(|| Option::<i64>::None);
    let can_refund = consume_context::<Signal<Option<User>>>()()
        .map(|u| u.role.can(Permission::Refund))
        .unwrap_or(false);
    let sales = {
        let db = db.clone();
        use_memo(move || {
            let _ = refresh();
            db.lock().unwrap().recent_sales(100).unwrap_or_default()
        })
    };
    rsx! {
        ShiftReports {}
        section { class: "panel",
            h2 { {tr("Sales history")} }
            if let Some((ok, t)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
            if let Some(id) = refunding() {
                RefundPanel { key: "{id}", sale_id: id, msg, on_close: move |_| refunding.set(None) }
            }
            table {
                thead { tr { th { {tr("Receipt")} } th { {tr("Date (UTC)")} } th { {tr("Total")} } th { {tr("Customer")} } th { {tr("On account")} } th { {tr("Refunded")} } th { {tr("Status")} } th { "" } } }
                tbody {
                    for s in sales() {
                        tr { key: "{s.id}",
                            td { "{s.receipt_no}" } td { "{s.created_at}" } td { "{fmt_money(s.total)}" }
                            td { if let Some(c) = &s.customer { "{c}" } }
                            td { if s.credit > 0 { "{fmt_money(s.credit)}" } }
                            td { if s.refunded > 0 { "{fmt_money(s.refunded)}" } }
                            td { class: if s.status == "completed" && s.refunded == 0 { "" } else { "low" },
                                if s.status == "completed" && s.refunded > 0 { {tr("partly refunded")} } else { {tr(&s.status)} } }
                            td { class: "actions",
                                button { onclick: { let id = s.id; move |_| receipt_id.set(Some(id)) }, {tr("Receipt")} }
                                if s.status == "completed" && can_refund {
                                    button { onclick: { let id = s.id; move |_| { msg.set(None); refunding.set(Some(id)) } }, {tr("Refund…")} }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Pick how many units of each line to take back, see the money, then confirm.
#[component]
fn RefundPanel(sale_id: i64, msg: Signal<Option<(bool, String)>>, on_close: EventHandler<()>) -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let lines: Vec<RefundableLine> = use_hook({
        let db = db.clone();
        move || db.lock().unwrap().refundable_lines(sale_id).unwrap_or_default()
    });
    let mut qtys = use_signal({ let n = lines.len(); move || vec![0i64; n] });
    let mut reason = use_signal(String::new);

    let amount_of = |idx: usize, q: i64| -> Money {
        let l = &lines[idx];
        if q <= 0 { 0 } else { line_refund_amount(l.line_total, l.qty, l.refunded_amount, l.remaining_qty(), q) }
    };
    let chosen: Vec<RefundLine> = lines.iter().enumerate()
        .filter(|(i, _)| qtys()[*i] > 0)
        .map(|(i, l)| RefundLine { sale_item_id: l.sale_item_id, qty: qtys()[i] })
        .collect();
    let total: Money = (0..lines.len()).map(|i| amount_of(i, qtys()[i])).sum();

    let submit = {
        let db = db.clone();
        let chosen = chosen.clone();
        move |_| {
            let res = db.lock().unwrap().refund_items(sale_id, &chosen, &reason());
            match res {
                Ok(r) => {
                    let what = if r.complete { tr("Sale fully refunded") } else { tr("Items refunded") };
                    let text = if r.credit_amount > 0 {
                        tf("{0}: cash {1} / card {2} / debt cancelled {3}", &[what, fmt_cur(r.cash_amount), fmt_cur(r.card_amount), fmt_cur(r.credit_amount)])
                    } else {
                        tf("{0}: cash {1} / card {2}", &[what, fmt_cur(r.cash_amount), fmt_cur(r.card_amount)])
                    };
                    msg.set(Some((true, text)));
                    refresh += 1;
                    on_close.call(());
                }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };
    let all_left = {
        let lines = lines.clone();
        move |_| { qtys.set(lines.iter().map(|l| l.remaining_qty()).collect()); }
    };

    rsx! {
        div { class: "refundbox",
            h3 { {tr("Refund items")} }
            table {
                thead { tr { th { {tr("Item")} } th { {tr("Sold")} } th { {tr("Back already")} } th { {tr("Refund qty")} } th { {tr("Amount")} } } }
                tbody {
                    for (i, l) in lines.iter().cloned().enumerate() {
                        tr { key: "{l.sale_item_id}",
                            td { "{l.name}" } td { "{l.qty}" } td { "{l.refunded_qty}" }
                            td {
                                if l.remaining_qty() == 0 { "—" } else {
                                    button { onclick: move |_| { let q = &mut qtys.write()[i]; if *q > 0 { *q -= 1 } }, "−" }
                                    span { class: "qtybox", "{qtys()[i]}" }
                                    button { onclick: move |_| { let q = &mut qtys.write()[i]; if *q < l.remaining_qty() { *q += 1 } }, "+" }
                                }
                            }
                            td { "{fmt_money(amount_of(i, qtys()[i]))}" }
                        }
                    }
                }
            }
            input { placeholder: tr("Reason (optional)"), value: "{reason}", oninput: move |e| reason.set(e.value()) }
            div { class: "row",
                strong { {tf("Give back {0}", &[fmt_cur(total)])} }
                button { onclick: all_left, {tr("Everything left")} }
                button { class: "primary", disabled: chosen.is_empty(), onclick: submit, {tr("Refund selected")} }
                button { onclick: move |_| on_close.call(()), {tr("Cancel")} }
            }
        }
    }
}

/// Where a print job goes: the configured target, else the SIDEPOS_PRINTER device path
/// (kept for compatibility), else a file next to the database.
fn effective_target(cfg: &sidepos_core::printing::PrintSettings) -> (sidepos_core::printing::PrintTarget, String) {
    use sidepos_core::printing::PrintTarget;
    if let Some(t) = &cfg.target {
        return (t.clone(), "printer".into());
    }
    match std::env::var("SIDEPOS_PRINTER") {
        Ok(p) if !p.is_empty() => (PrintTarget::File(p.into()), "printer".into()),
        _ => (PrintTarget::File(db_path().with_file_name("last_receipt.bin")), "file".into()),
    }
}

#[component]
fn ReceiptModal() -> Element {
    use sidepos_core::receipt::{paper_cols, Row};
    let db = consume_context::<Db>();
    let mut receipt_id = consume_context::<Signal<Option<i64>>>();
    let mut status = use_signal(|| Option::<(bool, String)>::None);
    let Some(id) = receipt_id() else { return rsx! {} };
    let receipt = db.lock().unwrap().get_receipt(id);
    let Ok(receipt) = receipt else { return rsx! { div { class: "msg err", {tr("Receipt not found")} } } };
    let cfg = db.lock().unwrap().print_settings().unwrap_or(sidepos_core::printing::PrintSettings {
        target: None, paper_mm: 58, lang: sidepos_core::receipt::Lang::En,
    });
    let drawer_on = db.lock().unwrap().drawer_kick_enabled().unwrap_or(false);
    let lang = cfg.lang;
    let rows = receipt.layout(lang);
    let text = receipt.to_text_lang(paper_cols(cfg.paper_mm), lang);

    let print = {
        let receipt = receipt.clone();
        let cfg = cfg.clone();
        move |_| {
            let (target, label) = effective_target(&cfg);
            let kick = drawer_on && receipt.payments.iter().any(|(m, a)| m == "cash" && *a > 0);
            let res = cfg.render(&receipt).and_then(|mut bytes| {
                if kick { let mut k = sidepos_core::printing::DRAWER_KICK.to_vec(); k.extend(bytes); bytes = k; }
                sidepos_core::printing::send(&target, &bytes)
            });
            match res {
                Ok(_) => status.set(Some((true, tf("Sent to {0}: {1}", &[tr(&label), target.to_setting()])))),
                Err(e) => status.set(Some((false, tf("Print failed: {0}", &[tr(&e.to_string())])))),
            }
        }
    };

    rsx! {
        div { class: "overlay",
            div { class: "modal",
                if lang.is_rtl() {
                    div { class: "receipt receipt-ar", dir: "rtl",
                        for (i, r) in rows.iter().enumerate() {
                            match r {
                                Row::Rule => rsx! { div { key: "{i}", class: "rrule" } },
                                Row::Center(t) => rsx! { div { key: "{i}", class: "rcenter", "{t}" } },
                                Row::Text(t) => rsx! { div { key: "{i}", class: "rtext", "{t}" } },
                                Row::Pair(l, v) => rsx! { div { key: "{i}", class: "rpair", span { "{l}" } span { class: "rval", "{v}" } } },
                            }
                        }
                    }
                } else {
                    pre { class: "receipt", "{text}" }
                }
                div { class: "row",
                    button { class: "primary", onclick: print, {tr("Print")} }
                    button { onclick: move |_| receipt_id.set(None), {tr("Close")} }
                }
                if let Some((ok, t)) = status() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
            }
        }
    }
}

#[component]
fn PrintSettingsPanel() -> Element {
    use sidepos_core::printing::{list_printers, send, PrintSettings, PrintTarget};
    use sidepos_core::receipt::Lang;
    let db = consume_context::<Db>();
    let cur = { let db = db.clone(); db.lock().unwrap().print_settings().ok() };
    let mut target = use_signal({ let c = cur.clone(); move || c.and_then(|c| c.target).map(|t| t.to_setting()).unwrap_or_default() });
    let mut paper = use_signal({ let c = cur.clone(); move || c.as_ref().map(|c| c.paper_mm).unwrap_or(58).to_string() });
    let mut lang = use_signal({ let c = cur.clone(); move || c.as_ref().map(|c| c.lang.code()).unwrap_or("en").to_string() });
    let mut found = use_signal(|| Option::<Result<Vec<String>, String>>::None);
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let mut drawer = use_signal({ let db = db.clone(); move || db.lock().unwrap().drawer_kick_enabled().unwrap_or(false) });

    let form = move || -> Result<PrintSettings, String> {
        Ok(PrintSettings {
            target: PrintTarget::parse(&target()).map_err(|e| tr(&e.to_string()))?,
            paper_mm: if paper() == "80" { 80 } else { 58 },
            lang: Lang::parse(&lang()),
        })
    };
    let detect = move |_| found.set(Some(list_printers().map_err(|e| tr(&e.to_string()))));
    let save = {
        let db = db.clone();
        move |_| {
            let res = form().and_then(|f| {
                let mut d = db.lock().unwrap();
                d.set_print_settings(target().trim(), f.paper_mm, f.lang).map_err(|e| tr(&e.to_string()))?;
                d.set_drawer_kick(drawer()).map_err(|e| tr(&e.to_string()))
            });
            match res {
                Ok(_) => msg.set(Some((true, "Printing settings saved".into()))),
                Err(e) => msg.set(Some((false, e))),
            }
        }
    };
    let test = move |_| {
        let res = form().and_then(|f| {
            let (t, _) = effective_target(&f);
            let bytes = f.test_bytes().map_err(|e| tr(&e.to_string()))?;
            send(&t, &bytes).map_err(|e| tr(&e.to_string()))?;
            Ok(t.to_setting())
        });
        match res {
            Ok(t) => msg.set(Some((true, tf("Test page sent to {0}", &[t])))),
            Err(e) => msg.set(Some((false, tf("Test print failed: {0}", &[tr(&e)])))),
        }
    };
    rsx! {
        section { class: "panel spaced-top narrow-panel",
            h2 { {tr("Printing")} }
            p { class: "muted", {tr("Receipts are sent to thermal printers as raw ESC/POS, so no driver features are needed. Use a printer name (Windows: the name shown in Printers; Linux/macOS: the CUPS queue) or a device path such as /dev/usb/lp0. Leave empty to only save the last receipt to a file.")} }
            label { class: "muted", {tr("Printer")} }
            input { value: "{target}", placeholder: "printer:POS-58  or  /dev/usb/lp0", oninput: move |e| target.set(e.value()) }
            div { class: "row",
                button { onclick: detect, {tr("Detect printers")} }
            }
            match found() {
                None => rsx! {},
                Some(Err(e)) => rsx! { div { class: "msg err", "{e}" } },
                Some(Ok(v)) if v.is_empty() => rsx! { div { class: "muted", {tr("No printers found. Enter a device path instead.")} } },
                Some(Ok(v)) => rsx! {
                    div { class: "chips",
                        for name in v {
                            button { key: "{name}", class: "chip", onclick: { let n = name.clone(); move |_| target.set(format!("printer:{n}")) }, "{name}" }
                        }
                    }
                },
            }
            label { class: "muted", {tr("Paper width")} }
            select { value: "{paper}", onchange: move |e| paper.set(e.value()),
                option { value: "58", {tr("58 mm (32 columns)")} }
                option { value: "80", {tr("80 mm (48 columns)")} }
            }
            label { class: "muted", {tr("Receipt language")} }
            select { value: "{lang}", onchange: move |e| lang.set(e.value()),
                option { value: "en", "English" }
                option { value: "fr", "Français" }
                option { value: "ar", {format!("العربية ({})", tr("printed as an image"))} }
            }
            label { class: "check",
                input { r#type: "checkbox", checked: drawer(), onchange: move |e| drawer.set(e.checked()) }
                {tr("Open the cash drawer when a receipt with a cash payment is printed")}
            }
            p { class: "muted", {tr("Arabic receipts are drawn as a picture, because thermal printers cannot join Arabic letters themselves. They print a little slower than text.")} }
            div { class: "row",
                button { class: "primary", onclick: save, {tr("Save printing settings")} }
                button { onclick: test, {tr("Print test page")} }
            }
            if let Some((ok, t)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SettingsTab { General, Printing, Tax, Backup, Security }

/// Settings page: one small section at a time instead of one long scroll.
#[component]
fn SettingsScreen() -> Element {
    let mut sub = use_signal(|| SettingsTab::General);
    let items = [
        (SettingsTab::General, "General"),
        (SettingsTab::Printing, "Printing"),
        (SettingsTab::Tax, "TVA (VAT)"),
        (SettingsTab::Backup, "Backup & restore"),
        (SettingsTab::Security, "Security"),
    ];
    rsx! {
        div { class: "chips settings-nav",
            for (t, label) in items {
                button { key: "{label}", class: if sub() == t { "chip active" } else { "chip" }, onclick: move |_| sub.set(t), {tr(label)} }
            }
        }
        match sub() {
            SettingsTab::General => rsx! { GeneralSettings {} },
            SettingsTab::Printing => rsx! { PrintSettingsPanel {} },
            SettingsTab::Tax => rsx! { TaxSettingsPanel {} },
            SettingsTab::Backup => rsx! { BackupPanel {} },
            SettingsTab::Security => rsx! { SecurityPanel {} },
        }
    }
}

#[component]
fn GeneralSettings() -> Element {
    let db = consume_context::<Db>();
    let mut shop = use_signal({ let db = db.clone(); move || db.lock().unwrap().get_setting("shop_name").unwrap_or_default() });
    let mut footer = use_signal({ let db = db.clone(); move || db.lock().unwrap().get_setting("receipt_footer").unwrap_or_default() });
    let mut currency = use_signal({ let db = db.clone(); move || db.lock().unwrap().get_setting("currency").unwrap_or_default() });
    let mut refresh = consume_context::<Signal<u32>>();
    let mut msg = use_signal(|| Option::<String>::None);
    let save = move |_| {
        let mut d = db.lock().unwrap();
        let r = d.set_setting("shop_name", &shop())
            .and_then(|_| d.set_setting("receipt_footer", &footer()))
            .and_then(|_| d.set_setting("currency", currency().trim()));
        if r.is_ok() { *CURRENCY.write().unwrap() = currency().trim().to_string(); refresh += 1; }
        msg.set(Some(match r { Ok(_) => tr("Saved"), Err(e) => tr(&e.to_string()) }));
    };
    rsx! {
        section { class: "panel narrow-panel",
            h2 { {tr("Language")} }
            p { class: "muted", {tr("Changes the whole interface. Arabic switches the layout to right-to-left.")} }
            LanguagePicker {}
        }
        section { class: "panel spaced-top narrow-panel",
            h2 { {tr("Shop and receipt")} }
            input { placeholder: tr("Shop name"), value: "{shop}", oninput: move |e| shop.set(e.value()) }
            input { placeholder: tr("Receipt footer"), value: "{footer}", oninput: move |e| footer.set(e.value()) }
            input { placeholder: tr("Currency label (e.g. DA)"), value: "{currency}", oninput: move |e| currency.set(e.value()) }
            button { class: "primary", onclick: save, {tr("Save")} }
            if let Some(m) = msg() { div { class: "msg ok", "{m}" } }
        }
    }
}

/// Language buttons; the names stay in their own language so anyone can find theirs.
#[component]
fn LanguagePicker() -> Element {
    let db = consume_context::<Db>();
    rsx! {
        div { class: "chips",
            for (l, name) in [(Lang::En, "English"), (Lang::Fr, "Français"), (Lang::Ar, "العربية")] {
                button { key: "{name}", class: if LANG() == l { "chip active" } else { "chip" },
                    onclick: { let db = db.clone(); move |_| { let _ = db.lock().unwrap().set_ui_lang(l); *LANG.write() = l; } },
                    "{name}" }
            }
        }
    }
}

#[component]
fn SecurityPanel() -> Element {
    let db = consume_context::<Db>();
    let mut code_ctx = consume_context::<RecoveryCode>().0;
    let mut code_pin = use_signal(String::new);
    let mut code_err = use_signal(|| Option::<String>::None);
    let new_code = move |_| {
        let res = db.lock().unwrap().new_recovery_code(&code_pin());
        match res {
            Ok(c) => { code_pin.set(String::new()); code_err.set(None); code_ctx.set(Some(c)); }
            Err(e) => code_err.set(Some(tr(&e.to_string()))),
        }
    };
    rsx! {
        section { class: "panel narrow-panel",
            h2 { {tr("Owner recovery code")} }
            p { class: "muted", {tr("Creates a new code and cancels the old one. Enter your PIN to confirm.")} }
            input { r#type: "password", placeholder: tr("Your PIN"), value: "{code_pin}", oninput: move |e| code_pin.set(e.value()) }
            button { onclick: new_code, {tr("Create new recovery code")} }
            if let Some(e) = code_err() { div { class: "msg err", "{e}" } }
        }
    }
}

#[component]
fn BackupPanel() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let mut user = consume_context::<Signal<Option<User>>>();
    let mut notice = consume_context::<Signal<Option<String>>>();
    let mut backup_msg = use_signal(|| Option::<(bool, String)>::None);
    // Backup file waiting for the owner's confirmation, and a free-text path (e.g. a USB drive).
    let mut pending = use_signal(|| Option::<std::path::PathBuf>::None);
    let mut custom_path = use_signal(String::new);
    let mut restore_err = use_signal(|| Option::<String>::None);
    let backups = use_memo(move || {
        let _ = refresh();
        let mut v: Vec<std::path::PathBuf> = std::fs::read_dir(db_path().with_file_name("backups"))
            .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path())
                .filter(|p| p.extension().map(|x| x == "db").unwrap_or(false)).collect())
            .unwrap_or_default();
        v.sort();
        v.reverse();
        v
    });
    let restore = {
        let db = db.clone();
        move |_| {
            let Some(path) = pending() else { return };
            let res = db.lock().unwrap().restore_from_backup(&path, db_path().with_file_name("backups"));
            match res {
                Ok(out) => {
                    notice.set(Some(tf(
                        "Backup restored. Your previous data was saved to {0}. Please log in again.",
                        &[out.safety_copy.display().to_string()],
                    )));
                    pending.set(None);
                    user.set(None); // the restored database has its own users
                    refresh += 1;
                }
                Err(e) => { restore_err.set(Some(tr(&e.to_string()))); pending.set(None); }
            }
        }
    };
    let backup = move |_| {
        let dir = db_path().with_file_name("backups");
        let res = db.lock().unwrap().backup_auto(&dir);
        backup_msg.set(Some(match res {
            Ok(p) => (true, tf("Backup saved: {0}", &[p.display().to_string()])),
            Err(e) => (false, tf("Backup failed: {0}", &[tr(&e.to_string())])),
        }));
    };
    rsx! {
        section { class: "panel narrow-panel",
            h2 { {tr("Backup")} }
            p { class: "muted", {tr("Saves a verified copy of all business data. Copy the file to a USB drive or another computer.")} }
            button { onclick: backup, {tr("Back up now")} }
            if let Some((ok, t)) = backup_msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
        }
        section { class: "panel spaced-top narrow-panel",
            h2 { {tr("Restore")} }
            p { class: "muted", {tr("Replaces ALL current data with a backup. Your current data is saved to a safety file first.")} }
            if let Some(path) = pending() {
                div { class: "msg err",
                    p { {tf("Restore from {0}? Everything entered since that backup will be replaced. You will be logged out.", &[path.display().to_string()])} }
                    div { class: "row",
                        button { class: "primary", onclick: restore, {tr("Yes, restore")} }
                        button { onclick: move |_| pending.set(None), {tr("Cancel")} }
                    }
                }
            }
            for b in backups().into_iter().take(8) {
                div { key: "{b.display()}", class: "line",
                    span { class: "lname", "{b.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()}" }
                    button { onclick: { let b = b.clone(); move |_| { restore_err.set(None); pending.set(Some(b.clone())) } }, {tr("Restore")} }
                }
            }
            input { placeholder: tr("…or full path to a backup file (e.g. on a USB drive)"), value: "{custom_path}", oninput: move |e| custom_path.set(e.value()) }
            button { disabled: custom_path().trim().is_empty(),
                onclick: move |_| { restore_err.set(None); pending.set(Some(std::path::PathBuf::from(custom_path().trim()))) },
                {tr("Restore from this path")} }
            if let Some(e) = restore_err() { div { class: "msg err", "{e}" } }
        }
    }
}

fn do_login(db: &Db, mut user: Signal<Option<User>>, name: &str, pin: &str) -> Result<(), String> {
    match db.lock().unwrap().login(name, pin) {
        Ok(u) => { user.set(Some(u)); Ok(()) }
        Err(e) => Err(e.to_string()),
    }
}

#[component]
fn SetupOwner() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let user = consume_context::<Signal<Option<User>>>();
    let mut code_ctx = consume_context::<RecoveryCode>().0;
    let (mut name, mut pin, mut pin2) = (use_signal(String::new), use_signal(String::new), use_signal(String::new));
    let mut err = use_signal(|| Option::<String>::None);
    let create = move |_| {
        if pin() != pin2() { err.set(Some(tr("PINs do not match"))); return; }
        let res = db.lock().unwrap().create_user(&name(), &pin(), Role::Owner);
        match res {
            Ok(_) => match do_login(&db, user, &name(), &pin()) {
                Ok(()) => {
                    let code = db.lock().unwrap().new_recovery_code(&pin());
                    match code {
                        Ok(c) => code_ctx.set(Some(c)),
                        Err(e) => err.set(Some(e.to_string())),
                    }
                    refresh += 1;
                }
                Err(e) => err.set(Some(e)),
            },
            Err(e) => err.set(Some(e.to_string())),
        }
    };
    rsx! {
        section { class: "panel narrow",
            h2 { {tr("Welcome to sidePos")} }
            if let Some(n) = consume_context::<Signal<Option<String>>>()() { div { class: "msg ok", "{n}" } }
            p { class: "muted", {tr("Create the owner account. The PIN (4-8 digits) protects refunds, settings and users.")} }
            input { placeholder: tr("Owner name"), value: "{name}", oninput: move |e| name.set(e.value()) }
            input { r#type: "password", placeholder: tr("PIN"), value: "{pin}", oninput: move |e| pin.set(e.value()) }
            input { r#type: "password", placeholder: tr("Repeat PIN"), value: "{pin2}", oninput: move |e| pin2.set(e.value()) }
            button { class: "primary", onclick: create, {tr("Create owner")} }
            if let Some(e) = err() { div { class: "msg err", "{e}" } }
        }
    }
}

#[component]
fn Login() -> Element {
    let forgot = use_signal(|| false);
    if forgot() { rsx! { ForgotPin { forgot } } } else { rsx! { LoginForm { forgot } } }
}

#[component]
fn LoginForm(mut forgot: Signal<bool>) -> Element {
    let db = consume_context::<Db>();
    let user = consume_context::<Signal<Option<User>>>();
    let mut notice = consume_context::<Signal<Option<String>>>();
    let mut picked = use_signal(|| Option::<String>::None);
    let mut pin = use_signal(String::new);
    let mut err = use_signal(|| Option::<String>::None);
    let users = use_memo({ let db = db.clone(); move || db.lock().unwrap().list_users().unwrap_or_default() });

    let mut submit = {
        let db = db.clone();
        move || {
            let Some(n) = picked() else { return };
            match do_login(&db, user, &n, &pin()) {
                Ok(()) => notice.set(None),
                Err(e) => { err.set(Some(e)); pin.set(String::new()); }
            }
        }
    };
    let mut submit2 = submit.clone();

    rsx! {
        section { class: "panel narrow",
            h2 { {tr("Log in")} }
            div { class: "grid",
                for u in users().into_iter().filter(|u| u.active) {
                    button { key: "{u.id}", class: if picked().as_deref() == Some(u.name.as_str()) { "tile primary" } else { "tile" },
                        onclick: { let n = u.name.clone(); move |_| { picked.set(Some(n.clone())); err.set(None); } },
                        span { class: "tname", "{u.name}" }
                        span { class: "tstock", "{tr(u.role.as_str())}" }
                    }
                }
            }
            if let Some(n) = notice() { div { class: "msg ok", "{n}" } }
            input { r#type: "password", placeholder: tr("PIN"), value: "{pin}", autofocus: true,
                oninput: move |e| pin.set(e.value()),
                onkeydown: move |e| if e.key() == Key::Enter { submit() } }
            button { class: "primary", disabled: picked().is_none(), onclick: move |_| submit2(), {tr("Log in")} }
            button { class: "linkbtn", onclick: move |_| forgot.set(true), {tr("Forgot the owner PIN?")} }
            if let Some(e) = err() { div { class: "msg err", "{e}" } }
        }
    }
}

#[component]
fn UsersScreen() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let mut name = use_signal(String::new);
    let mut pin = use_signal(String::new);
    let mut role = use_signal(|| "cashier".to_string());
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let users = use_memo({ let db = db.clone(); move || { let _ = refresh(); db.lock().unwrap().list_users().unwrap_or_default() } });

    let add = {
        let db = db.clone();
        move |_| {
            let r = match role().as_str() { "owner" => Role::Owner, "manager" => Role::Manager, _ => Role::Cashier };
            let res = db.lock().unwrap().create_user(&name(), &pin(), r);
            match res {
                Ok(_) => { name.set(String::new()); pin.set(String::new()); msg.set(Some((true, tr("User created")))); refresh += 1; }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };

    rsx! {
        div { class: "products",
            section { class: "panel form",
                h2 { {tr("New user")} }
                input { placeholder: tr("Name"), value: "{name}", oninput: move |e| name.set(e.value()) }
                input { r#type: "password", placeholder: tr("PIN (4-8 digits)"), value: "{pin}", oninput: move |e| pin.set(e.value()) }
                select { value: "{role}", onchange: move |e| role.set(e.value()),
                    option { value: "cashier", {tr("Cashier: sell only")} }
                    option { value: "manager", {tr("Manager: + refunds, shifts, products")} }
                    option { value: "owner", {tr("Owner: everything")} }
                }
                button { class: "primary", onclick: add, {tr("Create user")} }
                if let Some((ok, t)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
            }
            section { class: "panel",
                h2 { {tr("Users")} }
                table {
                    thead { tr { th { {tr("Name")} } th { {tr("Role")} } th { {tr("Active")} } th { "" } } }
                    tbody {
                        for u in users() {
                            tr { key: "{u.id}",
                                td { "{u.name}" } td { "{tr(u.role.as_str())}" } td { if u.active { {tr("yes")} } else { {tr("no")} } }
                                td { button { onclick: {
                                    let db = db.clone(); let (id, active) = (u.id, u.active);
                                    move |_| {
                                        let res = db.lock().unwrap().set_user_active(id, !active);
                                        match res { Ok(_) => refresh += 1, Err(e) => msg.set(Some((false, tr(&e.to_string())))) }
                                    }
                                }, if u.active { {tr("Deactivate")} } else { {tr("Reactivate")} } } }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ReportsScreen() -> Element {
    let db = consume_context::<Db>();
    let refresh = consume_context::<Signal<u32>>();
    let mut grain = use_signal(|| Grain::Day);

    let dash = use_memo({ let db = db.clone(); move || { let _ = refresh(); db.lock().unwrap().dashboard().ok() } });
    let rows = use_memo({ let db = db.clone(); move || { let _ = refresh(); db.lock().unwrap().period_report(grain(), 60).unwrap_or_default() } });
    let top = use_memo({ let db = db.clone(); move || { let _ = refresh(); db.lock().unwrap().top_products(30, 10).unwrap_or_default() } });
    let days14 = use_memo({
        let db = db.clone();
        move || {
            let _ = refresh();
            let mut v = db.lock().unwrap().period_report(Grain::Day, 14).unwrap_or_default();
            v.reverse();
            v
        }
    });
    let max_rev = days14().iter().map(|r| r.revenue).max().unwrap_or(0).max(1);

    rsx! {
        div { class: "reports",
            if let Some(d) = dash() {
                div { class: "cards",
                    div { class: "card", span { class: "muted", {tr("Today revenue")} } strong { "{fmt_cur(d.today_revenue)}" } span { class: "muted", {tf("{0} sales", &[d.today_sales.to_string()])} } }
                    div { class: "card", span { class: "muted", {tr("Today profit")} } strong { "{fmt_cur(d.today_profit)}" } }
                    div { class: "card", span { class: "muted", {tr("This month")} } strong { "{fmt_cur(d.month_revenue)}" } span { class: "muted", {tf("profit {0}", &[fmt_money(d.month_profit)])} } }
                    div { class: "card", span { class: "muted", {tr("Stock value (cost)")} } strong { "{fmt_cur(d.stock_value)}" } }
                    div { class: if d.low_stock_count > 0 { "card warn" } else { "card" }, span { class: "muted", {tr("Low stock items")} } strong { "{d.low_stock_count}" } }
                }
            }
            section { class: "panel",
                h2 { {tr("Last 14 days")} }
                if days14().is_empty() { p { class: "muted", {tr("No sales yet.")} } }
                div { class: "bars",
                    for r in days14() {
                        div { key: "{r.period}", class: "bar", title: "{r.period}: {fmt_money(r.revenue)}",
                            div { class: "fill", style: "height: {r.revenue * 100 / max_rev}%" }
                            span { class: "blabel", "{&r.period[r.period.len() - 2..]}" }
                        }
                    }
                }
            }
            section { class: "panel",
                div { class: "row",
                    button { class: if grain() == Grain::Day { "active" } else { "" }, onclick: move |_| grain.set(Grain::Day), {tr("Daily")} }
                    button { class: if grain() == Grain::Month { "active" } else { "" }, onclick: move |_| grain.set(Grain::Month), {tr("Monthly")} }
                }
                table {
                    thead { tr { th { {tr("Period")} } th { {tr("Sales")} } th { {tr("Revenue")} } th { {tr("Profit")} } th { {tr("Cash")} } th { {tr("Card")} } th { {tr("On credit")} } th { {tr("Refunded")} } } }
                    tbody {
                        for r in rows() {
                            tr { key: "{r.period}",
                                td { "{r.period}" } td { "{r.sales}" } td { "{fmt_money(r.revenue)}" } td { "{fmt_money(r.profit)}" }
                                td { "{fmt_money(r.cash)}" } td { "{fmt_money(r.card)}" } td { "{fmt_money(r.credit)}" } td { "{fmt_money(r.refunded)}" }
                            }
                        }
                    }
                }
            }
            section { class: "panel",
                h2 { {tr("Top products (30 days)")} }
                table {
                    thead { tr { th { {tr("Product")} } th { {tr("Qty")} } th { {tr("Revenue")} } th { {tr("Profit")} } } }
                    tbody {
                        for t in top() {
                            tr { key: "{t.name}", td { "{t.name}" } td { "{t.qty}" } td { "{fmt_money(t.revenue)}" } td { "{fmt_money(t.profit)}" } }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ForgotPin(mut forgot: Signal<bool>) -> Element {
    let db = consume_context::<Db>();
    let user = consume_context::<Signal<Option<User>>>();
    let mut code_ctx = consume_context::<RecoveryCode>().0;
    let (mut name, mut code) = (use_signal(String::new), use_signal(String::new));
    let (mut pin, mut pin2) = (use_signal(String::new), use_signal(String::new));
    let mut err = use_signal(|| Option::<String>::None);
    let reset = move |_| {
        if pin() != pin2() { err.set(Some(tr("PINs do not match"))); return; }
        let res = db.lock().unwrap().reset_pin_with_recovery(&name(), &code(), &pin());
        match res {
            Ok(new_code) => match do_login(&db, user, &name(), &pin()) {
                Ok(()) => code_ctx.set(Some(new_code)),
                Err(e) => err.set(Some(e)),
            },
            Err(e) => err.set(Some(e.to_string())),
        }
    };
    rsx! {
        section { class: "panel narrow",
            h2 { {tr("Reset owner PIN")} }
            p { class: "muted", {tr("Enter the owner name, the recovery code you wrote down at setup, and a new PIN. The code can be used once; you will get a new one.")} }
            input { placeholder: tr("Owner name"), value: "{name}", oninput: move |e| name.set(e.value()) }
            input { placeholder: tr("Recovery code (XXXXX-XXXXX-XXXXX-XXXXX)"), value: "{code}", oninput: move |e| code.set(e.value()) }
            input { r#type: "password", placeholder: tr("New PIN (4-8 digits)"), value: "{pin}", oninput: move |e| pin.set(e.value()) }
            input { r#type: "password", placeholder: tr("Repeat new PIN"), value: "{pin2}", oninput: move |e| pin2.set(e.value()) }
            button { class: "primary", onclick: reset, {tr("Reset PIN and log in")} }
            button { class: "linkbtn", onclick: move |_| forgot.set(false), {tr("Back")} }
            if let Some(e) = err() { div { class: "msg err", "{e}" } }
        }
    }
}

#[component]
fn CodeScreen(code: String) -> Element {
    let mut code_ctx = consume_context::<RecoveryCode>().0;
    let mut saved = use_signal(|| false);
    rsx! {
        section { class: "panel narrow",
            h2 { {tr("Save your recovery code")} }
            p { class: "muted", {tr("This is the only way back in if the owner PIN is forgotten. It is shown once and not stored on this computer in readable form. Write it on paper and keep it somewhere safe, away from the till.")} }
            pre { class: "code", "{code}" }
            label { class: "check",
                input { r#type: "checkbox", checked: "{saved}", onchange: move |e| saved.set(e.checked()) }
                " I have written it down"
            }
            button { class: "primary", disabled: !saved(), onclick: move |_| code_ctx.set(None), {tr("Continue")} }
        }
    }
}

// ------------------------------------------------------------------ CSV import / export

/// Exports go to Documents/sidePos exports so they are easy to find (the webview has no save dialog).
fn exports_dir() -> std::path::PathBuf {
    directories::UserDirs::new()
        .and_then(|d| d.document_dir().map(|p| p.join("sidePos exports")))
        .unwrap_or_else(|| db_path().with_file_name("exports"))
}

fn save_export(db: &Db, prefix: &str, bytes: &[u8]) -> Result<std::path::PathBuf, String> {
    let stamp = db.lock().unwrap().local_stamp().map_err(|e| tr(&e.to_string()))?;
    let dir = exports_dir();
    std::fs::create_dir_all(&dir).map_err(|e| tf("cannot create {0}: {1}", &[dir.display().to_string(), tr(&e.to_string())]))?;
    let path = dir.join(format!("{prefix}-{stamp}.csv"));
    std::fs::write(&path, bytes).map_err(|e| tf("cannot write {0}: {1}", &[path.display().to_string(), tr(&e.to_string())]))?;
    Ok(path)
}

fn open_folder(path: &std::path::Path) {
    let opener = if cfg!(target_os = "windows") { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = std::process::Command::new(opener).arg(path).spawn();
}

#[component]
fn FormatPicker(mut fmt: Signal<CsvFormat>) -> Element {
    rsx! {
        select { onchange: move |e| fmt.set(if e.value() == "std" { CsvFormat::STANDARD } else { CsvFormat::EXCEL_FR }),
            option { value: "fr", selected: fmt() == CsvFormat::EXCEL_FR, {tr("Excel (French/Algeria): ; separator, 12,50")} }
            option { value: "std", selected: fmt() == CsvFormat::STANDARD, {tr("Standard: , separator, 12.50")} }
        }
    }
}

#[component]
fn ExportResult(msg: Signal<Option<(bool, String)>>) -> Element {
    rsx! {
        if let Some((ok, t)) = msg() {
            div { class: if ok { "msg ok" } else { "msg err" }, "{t}"
                if ok { button { class: "linkbtn", onclick: move |_| open_folder(&exports_dir()), {tr("Open exports folder")} } }
            }
        }
    }
}

#[component]
fn AuditScreen() -> Element {
    let db = consume_context::<Db>();
    let refresh = consume_context::<Signal<u32>>();
    let mut filter = use_signal(String::new);
    let mut limit = use_signal(|| 200i64);
    let kinds = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().audit_actions().unwrap_or_default() })
    };
    let entries = {
        let db = db.clone();
        use_memo(move || {
            let _ = refresh();
            let f = filter();
            db.lock().unwrap().audit_entries(if f.is_empty() { None } else { Some(f.as_str()) }, limit()).unwrap_or_default()
        })
    };
    rsx! {
        section { class: "panel",
            h2 { {tr("Audit log")} }
            p { class: "muted", {tr("Every sale, refund, stock change, login and settings change, with who did it. Entries cannot be edited or deleted from the app.")} }
            div { class: "row",
                select { onchange: move |e| filter.set(e.value()),
                    option { value: "", {tr("All events")} }
                    for k in kinds() { option { key: "{k}", value: "{k}", selected: filter() == k, "{k}" } }
                }
                span { class: "muted", {tf("showing {0}", &[entries().len().to_string()])} }
            }
            table {
                thead { tr { th { {tr("Time")} } th { {tr("User")} } th { {tr("Event")} } th { {tr("Details")} } } }
                tbody {
                    for e in entries() {
                        tr { key: "{e.id}",
                            td { "{e.at}" }
                            td { { e.actor.clone().unwrap_or_else(|| "—".to_string()) } }
                            td { "{tr(&e.action)}" }
                            td { class: "detail", "{e.detail}" }
                        }
                    }
                }
            }
            if entries().len() as i64 >= limit() {
                button { onclick: move |_| limit += 200, {tr("Show more")} }
            }
        }
    }
}

#[component]
fn AuditCsv() -> Element {
    let db = consume_context::<Db>();
    let fmt = use_signal(|| CsvFormat::EXCEL_FR);
    let mut from = use_signal({ let db = db.clone(); move || db.lock().unwrap().local_month_start().unwrap_or_default() });
    let mut to = use_signal({ let db = db.clone(); move || db.lock().unwrap().local_today().unwrap_or_default() });
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let export = {
        let db = db.clone();
        move |_| {
            let res = db.lock().unwrap().export_audit_csv(&from(), &to(), fmt());
            msg.set(Some(match res {
                Ok(bytes) => match save_export(&db, "audit-log", &bytes) {
                    Ok(p) => (true, tf("Saved: {0}", &[p.display().to_string()])),
                    Err(e) => (false, e),
                },
                Err(e) => (false, tr(&e.to_string())),
            }));
        }
    };
    rsx! {
        section { class: "panel spaced-top",
            h2 { {tr("Export audit log (CSV)")} }
            div { class: "row",
                input { r#type: "date", value: "{from}", oninput: move |e| from.set(e.value()) }
                input { r#type: "date", value: "{to}", oninput: move |e| to.set(e.value()) }
            }
            FormatPicker { fmt }
            div { class: "row", button { onclick: export, {tr("Export")} } }
            ExportResult { msg }
        }
    }
}

#[component]
fn TaxSettingsPanel() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let cfg = { let db = db.clone(); db.lock().unwrap().tax_settings().ok() };
    let mut on = use_signal(move || cfg.map(|c| c.enabled).unwrap_or(false));
    let mut rate = use_signal(move || cfg.map(|c| rate_label(c.default_bp)).unwrap_or_else(|| "19".into()));
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let save = {
        let db = db.clone();
        move |_| {
            let res = parse_amount(&rate()).map_err(|e| format!("{}: {}", tr("rate"), tr(&e))).and_then(|bp| {
                db.lock().unwrap().set_tax_settings(on(), bp).map_err(|e| tr(&e.to_string()))
            });
            match res {
                Ok(_) => { msg.set(Some((true, tr("TVA settings saved")))); refresh += 1; }
                Err(e) => msg.set(Some((false, e))),
            }
        }
    };
    rsx! {
        section { class: "panel spaced-top narrow-panel",
            h2 { {tr("TVA (VAT)")} }
            p { class: "muted", {tr("Your prices already include TVA, so turning this on never changes what customers pay. Receipts then show Total HT and TVA per rate, and Reports gets a TVA summary for your accountant. Sales made before are not changed.")} }
            label { class: "check",
                input { r#type: "checkbox", checked: on(), onchange: move |e| on.set(e.checked()) }
                {tr("Show and track TVA")}
            }
            label { class: "muted", {tr("Default rate (%)")} }
            input { value: "{rate}", oninput: move |e| rate.set(e.value()) }
            p { class: "muted", {tr("Algeria: 19% standard, 9% reduced. Pick a different rate per product in the product form.")} }
            button { class: "primary", onclick: save, {tr("Save TVA settings")} }
            if let Some((ok, t)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
        }
    }
}

#[component]
fn CategoryReport() -> Element {
    let db = consume_context::<Db>();
    let refresh = consume_context::<Signal<u32>>();
    let fmt = use_signal(|| CsvFormat::EXCEL_FR);
    let mut from = use_signal({ let db = db.clone(); move || db.lock().unwrap().local_month_start().unwrap_or_default() });
    let mut to = use_signal({ let db = db.clone(); move || db.lock().unwrap().local_today().unwrap_or_default() });
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let rows = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().category_report(&from(), &to()).map_err(|e| tr(&e.to_string())) })
    };
    let export = {
        let db = db.clone();
        move |_| {
            let res = db.lock().unwrap().export_category_csv(&from(), &to(), fmt());
            msg.set(Some(match res {
                Ok(bytes) => match save_export(&db, "sales-by-category", &bytes) {
                    Ok(p) => (true, tf("Saved: {0}", &[p.display().to_string()])),
                    Err(e) => (false, e),
                },
                Err(e) => (false, tr(&e.to_string())),
            }));
        }
    };
    rsx! {
        section { class: "panel spaced-top",
            h2 { {tr("Sales by category")} }
            p { class: "muted", {tr("Net of refunds. Uses each product's current category, so moving a product also moves its past sales.")} }
            div { class: "row",
                input { r#type: "date", value: "{from}", oninput: move |e| from.set(e.value()) }
                input { r#type: "date", value: "{to}", oninput: move |e| to.set(e.value()) }
            }
            match rows.read().clone() {
                Err(e) => rsx! { div { class: "msg err", "{e}" } },
                Ok(rows) if rows.is_empty() => rsx! { p { class: "muted", {tr("No sales in this period.")} } },
                Ok(rows) => {
                    let total: i64 = rows.iter().map(|r| r.revenue).sum();
                    rsx! {
                        table {
                            thead { tr { th { {tr("Category")} } th { {tr("Units")} } th { {tr("Revenue")} } th { {tr("Share")} } th { {tr("Profit")} } } }
                            tbody {
                                for r in rows.iter() {
                                    tr { key: "{r.category:?}",
                                        td { { r.category.clone().unwrap_or_else(|| "(no category)".to_string()) } }
                                        td { "{r.qty}" }
                                        td { "{fmt_cur(r.revenue)}" }
                                        td { { if total > 0 { format!("{:.1}%", r.revenue as f64 * 100.0 / total as f64) } else { "—".to_string() } } }
                                        td { "{fmt_cur(r.profit)}" }
                                    }
                                }
                                tr { td { strong { {tr("Total")} } }
                                    td { strong { "{rows.iter().map(|r| r.qty).sum::<i64>()}" } }
                                    td { strong { "{fmt_cur(total)}" } } td {}
                                    td { strong { "{fmt_cur(rows.iter().map(|r| r.profit).sum())}" } } }
                            }
                        }
                    }
                }
            }
            FormatPicker { fmt }
            div { class: "row", button { onclick: export, {tr("Export (CSV)")} } }
            ExportResult { msg }
        }
    }
}

#[component]
fn TaxReport() -> Element {
    let db = consume_context::<Db>();
    let refresh = consume_context::<Signal<u32>>();
    let fmt = use_signal(|| CsvFormat::EXCEL_FR);
    let mut from = use_signal({ let db = db.clone(); move || db.lock().unwrap().local_month_start().unwrap_or_default() });
    let mut to = use_signal({ let db = db.clone(); move || db.lock().unwrap().local_today().unwrap_or_default() });
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let enabled = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().tax_settings().map(|c| c.enabled).unwrap_or(false) })
    };
    let rows = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().tax_report(&from(), &to()).map_err(|e| tr(&e.to_string())) })
    };
    let export = {
        let db = db.clone();
        move |_| {
            let res = db.lock().unwrap().export_tax_csv(&from(), &to(), fmt());
            msg.set(Some(match res {
                Ok(bytes) => match save_export(&db, "tva-summary", &bytes) {
                    Ok(p) => (true, tf("Saved: {0}", &[p.display().to_string()])),
                    Err(e) => (false, e),
                },
                Err(e) => (false, tr(&e.to_string())),
            }));
        }
    };
    if !enabled() { return rsx! {}; }
    rsx! {
        section { class: "panel spaced-top",
            h2 { {tr("TVA summary")} }
            p { class: "muted", {tr("Per rate, for the dates below, after refunds. Sales made while TVA was off appear under 0%.")} }
            div { class: "row",
                input { r#type: "date", value: "{from}", oninput: move |e| from.set(e.value()) }
                input { r#type: "date", value: "{to}", oninput: move |e| to.set(e.value()) }
            }
            match rows.read().clone() {
                Err(e) => rsx! { div { class: "msg err", "{e}" } },
                Ok(rows) => rsx! {
                    table {
                        thead { tr { th { {tr("Rate")} } th { {tr("Base HT")} } th { {tr("TVA")} } th { {tr("Total TTC")} } } }
                        tbody {
                            for r in rows.iter() {
                                tr { key: "{r.rate_bp}", td { "{rate_label(r.rate_bp)}%" } td { "{fmt_money(r.base_ht)}" } td { "{fmt_money(r.tax)}" } td { "{fmt_money(r.ttc)}" } }
                            }
                            tr { td { strong { {tr("Total")} } }
                                td { strong { "{fmt_money(rows.iter().map(|r| r.base_ht).sum())}" } }
                                td { strong { "{fmt_money(rows.iter().map(|r| r.tax).sum())}" } }
                                td { strong { "{fmt_money(rows.iter().map(|r| r.ttc).sum())}" } } }
                        }
                    }
                },
            }
            FormatPicker { fmt }
            div { class: "row", button { onclick: export, {tr("Export TVA summary (CSV)")} } }
            ExportResult { msg }
        }
    }
}

#[component]
fn SalesCsv() -> Element {
    let db = consume_context::<Db>();
    let fmt = use_signal(|| CsvFormat::EXCEL_FR);
    let mut from = use_signal({ let db = db.clone(); move || db.lock().unwrap().local_month_start().unwrap_or_default() });
    let mut to = use_signal({ let db = db.clone(); move || db.lock().unwrap().local_today().unwrap_or_default() });
    let mut msg = use_signal(|| Option::<(bool, String)>::None);

    // kind: 0 = sales, 1 = sale lines, 2 = daily summary, 3 = monthly summary
    let export = move |kind: u8| {
        let db = db.clone();
        move |_| {
            let res = {
                let d = db.lock().unwrap();
                match kind {
                    0 => d.export_sales_csv(&from(), &to(), fmt()).map(|b| ("sales", b)),
                    1 => d.export_sale_lines_csv(&from(), &to(), fmt()).map(|b| ("sale-lines", b)),
                    2 => d.export_summary_csv(Grain::Day, fmt()).map(|b| ("daily-summary", b)),
                    _ => d.export_summary_csv(Grain::Month, fmt()).map(|b| ("monthly-summary", b)),
                }
            };
            msg.set(Some(match res {
                Ok((prefix, bytes)) => match save_export(&db, prefix, &bytes) {
                    Ok(p) => (true, tf("Saved: {0}", &[p.display().to_string()])),
                    Err(e) => (false, e),
                },
                Err(e) => (false, tr(&e.to_string())),
            }));
        }
    };

    rsx! {
        section { class: "panel spaced-top",
            h2 { {tr("Export for your accountant (CSV)")} }
            p { class: "muted", {tr("Opens in Excel or LibreOffice. Sales and lines use the dates below; summaries cover all time.")} }
            div { class: "row",
                input { r#type: "date", value: "{from}", oninput: move |e| from.set(e.value()) }
                input { r#type: "date", value: "{to}", oninput: move |e| to.set(e.value()) }
            }
            FormatPicker { fmt }
            div { class: "row",
                button { onclick: export(0), {tr("Sales")} }
                button { onclick: export(1), {tr("Sold items")} }
                button { onclick: export(2), {tr("Daily summary")} }
                button { onclick: export(3), {tr("Monthly summary")} }
            }
            ExportResult { msg }
        }
    }
}

#[derive(Clone)]
struct ImportState {
    file_name: String,
    bytes: Vec<u8>,
    report: ImportReport,
}


#[component]
fn ProductCsv() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let fmt = use_signal(|| CsvFormat::EXCEL_FR);
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let mut state = use_signal(|| Option::<ImportState>::None);
    let mut update_stock = use_signal(|| false);
    let mut input_gen = use_signal(|| 0u32); // remounts the file input so the same file can be picked again
    let mut done = use_signal(|| Option::<String>::None);

    let export = {
        let db = db.clone();
        move |_| {
            let res = db.lock().unwrap().export_products_csv(fmt());
            msg.set(Some(match res {
                Ok(b) => match save_export(&db, "products", &b) { Ok(p) => (true, tf("Saved: {0}", &[p.display().to_string()])), Err(e) => (false, e) },
                Err(e) => (false, tr(&e.to_string())),
            }));
        }
    };
    let template = {
        let db = db.clone();
        move |_| {
            msg.set(Some(match save_export(&db, "product-import-template", &[&[0xEF, 0xBB, 0xBF][..], sidepos_core::csvio::PRODUCT_IMPORT_TEMPLATE.as_bytes()].concat()) {
                Ok(p) => (true, tf("Sample file saved: {0}", &[p.display().to_string()])),
                Err(e) => (false, e),
            }));
        }
    };

    // Re-runs the dry run (used when a file is chosen and when the stock option changes).
    let preview = {
        let db = db.clone();
        move |name: String, bytes: Vec<u8>| {
            let res = db.lock().unwrap().preview_product_import(&bytes, ImportOptions { update_existing_stock: update_stock() });
            match res {
                Ok(report) => { msg.set(None); state.set(Some(ImportState { file_name: name, bytes, report })); }
                Err(e) => { state.set(None); msg.set(Some((false, tr(&e.to_string())))); }
            }
        }
    };
    let on_file = {
        let preview = preview.clone();
        move |e: FormEvent| {
            let mut preview = preview.clone();
            async move {
                done.set(None);
                if let Some(f) = e.files().into_iter().next() {
                    match f.read_bytes().await {
                        Ok(b) => preview(f.name(), b.to_vec()),
                        Err(err) => msg.set(Some((false, tf("Cannot read the file: {0}", &[err.to_string()])))),
                    }
                }
            }
        }
    };
    let run_import = {
        let db = db.clone();
        move |_| {
            let Some(st) = state() else { return };
            let res = db.lock().unwrap().import_products(&st.bytes, ImportOptions { update_existing_stock: update_stock() });
            match res {
                Ok(r) => {
                    done.set(Some(tf("Imported from {0}: {1} added, {2} updated, {3} unchanged, {4} rows skipped.", &[st.file_name.clone(), r.added.to_string(), r.updated.to_string(), r.unchanged.to_string(), r.errors.to_string()])));
                    state.set(None);
                    input_gen += 1;
                    refresh += 1;
                }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };

    rsx! {
        section { class: "panel spaced-top",
            h2 { {tr("Products: import and export (CSV)")} }
            p { class: "muted", {tr("Import a price/stock list from Excel (save as CSV). Products are matched by SKU: new ones are added, existing ones are updated. You see a preview before anything changes.")} }
            FormatPicker { fmt }
            div { class: "row",
                button { onclick: export, {tr("Export all products")} }
                button { onclick: template, {tr("Save a sample import file")} }
            }
            ExportResult { msg }
            h2 { class: "spaced", {tr("Import")} }
            input { key: "{input_gen}", r#type: "file", accept: ".csv,.txt,text/csv", onchange: on_file }
            if let Some(d) = done() { div { class: "msg ok", "{d}" } }
            if let Some(st) = state() {
                div { class: "importbox",
                    p { strong { "{st.file_name}" }
                        {tf(" : {0} to add, {1} to update, {2} unchanged, ", &[st.report.added.to_string(), st.report.updated.to_string(), st.report.unchanged.to_string()])}
                        span { class: if st.report.errors > 0 { "low" } else { "" }, {tf("{0} with errors (skipped)", &[st.report.errors.to_string()])} }
                    }
                    if st.report.assumed_windows_1252 { p { class: "muted", {tr("File was not UTF-8; read as Windows-1252 (older Excel). Check accents in the preview.")} } }
                    if !st.report.ignored_columns.is_empty() { p { class: "muted", {tf("Ignored columns: {0}", &[st.report.ignored_columns.join(", ")])} } }
                    label { class: "check",
                        input { r#type: "checkbox", checked: "{update_stock}", onchange: {
                            let st = st.clone(); let mut preview = preview.clone();
                            move |e: FormEvent| { update_stock.set(e.checked()); preview(st.file_name.clone(), st.bytes.clone()); }
                        } }
                        {tr("Also set stock for products that already exist")}
                    }
                    table {
                        thead { tr { th { {tr("Line")} } th { {tr("SKU")} } th { {tr("Name")} } th { {tr("Result")} } } }
                        tbody {
                            for r in st.report.rows.iter().filter(|r| matches!(r.action, RowAction::Error(_)) || !r.warnings.is_empty()).take(40) {
                                tr { key: "{r.line}-{r.sku}",
                                    td { "{r.line}" } td { "{r.sku}" } td { "{r.name}" }
                                    td { match &r.action {
                                        RowAction::Error(m) => rsx! { span { class: "low", {tf("Error: {0}", &[tr(m)])} } },
                                        _ => rsx! { span { class: "muted", "{r.warnings.join(\"; \")}" } },
                                    } }
                                }
                            }
                        }
                    }
                    div { class: "row",
                        button { class: "primary", disabled: st.report.added + st.report.updated == 0, onclick: run_import,
                            {tf("Import {0} products", &[(st.report.added + st.report.updated).to_string()])} }
                        button { onclick: move |_| { state.set(None); input_gen += 1; }, {tr("Cancel")} }
                    }
                }
            }
        }
    }
}


#[component]
fn CustomersScreen() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let me = consume_context::<Signal<Option<User>>>()();
    let can_manage = me.as_ref().map(|u| u.role.can(Permission::ManageCustomers)).unwrap_or(false);
    let mut q = use_signal(String::new);
    let mut show_hidden = use_signal(|| false);
    let (mut name, mut phone, mut note, mut limit) = (use_signal(String::new), use_signal(String::new), use_signal(String::new), use_signal(String::new));
    let mut editing = use_signal(|| Option::<i64>::None);
    let mut open = use_signal(|| Option::<i64>::None);
    let mut msg = use_signal(|| Option::<(bool, String)>::None);

    let list = {
        let db = db.clone();
        use_memo(move || {
            let _ = refresh();
            db.lock().unwrap().list_customers(&q(), show_hidden()).unwrap_or_default()
        })
    };
    let mut clear_form = move || {
        for sig in [&mut name, &mut phone, &mut note, &mut limit] { sig.set(String::new()); }
        editing.set(None);
    };
    let save = {
        let db = db.clone();
        move |_| {
            let credit_limit = if limit().trim().is_empty() { None } else {
                match parse_amount(&limit()) { Ok(v) => Some(v), Err(e) => { msg.set(Some((false, format!("{}: {}", tr("credit limit"), tr(&e))))); return; } }
            };
            let c = sidepos_core::customers::NewCustomer { name: name(), phone: phone(), note: note(), credit_limit };
            let res = {
                let mut d = db.lock().unwrap();
                match editing() {
                    Some(id) => d.update_customer(id, &c).map(|_| tr("Changes saved")),
                    None => d.add_customer(&c).map(|_| tr("Customer added")),
                }
            };
            match res {
                Ok(t) => { clear_form(); msg.set(Some((true, t))); refresh += 1; }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };

    rsx! {
        div { class: "products",
            if can_manage {
                section { class: "panel form",
                    h2 { if editing().is_some() { {tr("Edit customer")} } else { {tr("New customer")} } }
                    input { placeholder: tr("Name"), value: "{name}", oninput: move |e| name.set(e.value()) }
                    input { placeholder: tr("Phone"), value: "{phone}", oninput: move |e| phone.set(e.value()) }
                    input { placeholder: tr("Note (optional)"), value: "{note}", oninput: move |e| note.set(e.value()) }
                    input { placeholder: tr("Credit limit (blank = no limit)"), value: "{limit}", oninput: move |e| limit.set(e.value()) }
                    button { class: "primary", onclick: save, if editing().is_some() { {tr("Save changes")} } else { {tr("Add customer")} } }
                    if editing().is_some() { button { onclick: move |_| { clear_form(); msg.set(None); }, {tr("Cancel")} } }
                    if let Some((ok, t)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
                }
            }
            section { class: "panel",
                div { class: "row spread",
                    h2 { {tr("Customers")} }
                    if can_manage {
                        label { class: "check",
                            input { r#type: "checkbox", checked: show_hidden(), onchange: move |e| show_hidden.set(e.checked()) }
                            {tr("Show hidden")}
                        }
                    }
                }
                input { placeholder: tr("Search customers…"), value: "{q}", oninput: move |e| q.set(e.value()) }
                if !can_manage { if let Some((ok, t)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } } }
                if let Some(id) = open() {
                    AccountPanel { key: "{id}", customer_id: id, msg, on_close: move |_| open.set(None) }
                }
                if list().is_empty() { p { class: "muted", {tr("No customers yet.")} } }
                table {
                    thead { tr { th { {tr("Name")} } th { {tr("Phone")} } th { {tr("Owes")} } th { {tr("Limit")} } th { "" } } }
                    tbody {
                        for c in list() {
                            tr { key: "{c.id}", class: if c.active { "" } else { "muted" },
                                td { "{c.name}" if !c.active { " ({tr(\"hidden\")})" } }
                                td { "{c.phone}" }
                                td { class: if c.balance > 0 { "low" } else { "" }, "{fmt_money(c.balance)}" }
                                td { if let Some(l) = c.credit_limit { "{fmt_money(l)}" } }
                                td { class: "actions",
                                    button { onclick: { let id = c.id; move |_| { msg.set(None); open.set(Some(id)) } }, {tr("Account")} }
                                    if can_manage {
                                        button { onclick: { let c = c.clone(); move |_| {
                                            name.set(c.name.clone()); phone.set(c.phone.clone()); note.set(c.note.clone());
                                            limit.set(c.credit_limit.map(fmt_money).unwrap_or_default());
                                            editing.set(Some(c.id)); msg.set(None);
                                        } }, {tr("Edit")} }
                                        button { onclick: { let (id, active) = (c.id, c.active); let db = db.clone(); move |_| {
                                            let r = db.lock().unwrap().set_customer_active(id, !active);
                                            match r { Ok(_) => refresh += 1, Err(e) => msg.set(Some((false, tr(&e.to_string())))) }
                                        } }, if c.active { {tr("Hide")} } else { {tr("Show")} } }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One customer's statement, with the forms to take a payment (and, for the owner, adjust).
#[component]
fn AccountPanel(customer_id: i64, msg: Signal<Option<(bool, String)>>, on_close: EventHandler<()>) -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let me = consume_context::<Signal<Option<User>>>()();
    let can_receive = me.as_ref().map(|u| u.role.can(Permission::ReceivePayment)).unwrap_or(false);
    let can_adjust = me.as_ref().map(|u| u.role.can(Permission::AdjustDebt)).unwrap_or(false);
    let mut amount = use_signal(String::new);
    let mut by_card = use_signal(|| false);
    let mut pay_note = use_signal(String::new);
    let mut adj = use_signal(String::new);
    let mut adj_note = use_signal(String::new);

    let cust = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().get_customer(customer_id).ok() })
    };
    let stmt = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().customer_statement(customer_id).unwrap_or_default() })
    };
    let Some(c) = cust() else { return rsx! {}; };

    let receive = {
        let db = db.clone();
        move |_| {
            let a = match parse_amount(&amount()) { Ok(v) => v, Err(e) => { msg.set(Some((false, tr(&e)))); return; } };
            let m = if by_card() { PaymentMethod::Card } else { PaymentMethod::Cash };
            let r = db.lock().unwrap().receive_payment(customer_id, a, m, &pay_note());
            match r {
                Ok(left) => {
                    msg.set(Some((true, tf("Payment received. Still owes {0}", &[fmt_cur(left)]))));
                    amount.set(String::new()); pay_note.set(String::new());
                    refresh += 1;
                }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };
    let adjust = {
        let db = db.clone();
        move |_| {
            // Typing 5 adds 5 to the debt; -5 reduces it.
            let t = adj().trim().to_string();
            let (neg, digits) = match t.strip_prefix('-') { Some(r) => (true, r.trim().to_string()), None => (false, t) };
            let a = match parse_amount(&digits) { Ok(v) => v, Err(e) => { msg.set(Some((false, tr(&e)))); return; } };
            let r = db.lock().unwrap().adjust_debt(customer_id, if neg { -a } else { a }, &adj_note());
            match r {
                Ok(left) => {
                    msg.set(Some((true, tf("Debt adjusted. Now owes {0}", &[fmt_cur(left)]))));
                    adj.set(String::new()); adj_note.set(String::new());
                    refresh += 1;
                }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };

    rsx! {
        div { class: "refundbox",
            div { class: "row spread",
                h3 { {tf("{0} owes {1}", &[c.name.clone(), fmt_cur(c.balance)])} }
                button { onclick: move |_| on_close.call(()), {tr("Close")} }
            }
            if let Some((ok, t)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
            if can_receive && c.balance > 0 {
                div { class: "row",
                    input { placeholder: tr("Amount received"), value: "{amount}", oninput: move |e| amount.set(e.value()) }
                    button { onclick: move |_| amount.set(fmt_money(c.balance)), {tr("All")} }
                    button { class: if !by_card() { "active" } else { "" }, onclick: move |_| by_card.set(false), {tr("Cash")} }
                    button { class: if by_card() { "active" } else { "" }, onclick: move |_| by_card.set(true), {tr("Card")} }
                }
                div { class: "row",
                    input { placeholder: tr("Note (optional)"), value: "{pay_note}", oninput: move |e| pay_note.set(e.value()) }
                    button { class: "primary", onclick: receive, {tr("Receive payment")} }
                }
            }
            if can_adjust {
                div { class: "row",
                    input { placeholder: tr("Adjust debt: 500 adds, -500 reduces"), value: "{adj}", oninput: move |e| adj.set(e.value()) }
                    input { placeholder: tr("Reason (required)"), value: "{adj_note}", oninput: move |e| adj_note.set(e.value()) }
                    button { onclick: adjust, {tr("Adjust")} }
                }
            }
            table {
                thead { tr { th { {tr("Date (UTC)")} } th { {tr("Type")} } th { {tr("Amount")} } th { {tr("Balance")} } th { {tr("Note")} } } }
                tbody {
                    for e in stmt().into_iter().rev() {
                        tr { key: "{e.id}",
                            td { "{e.created_at}" }
                            td { {tr(&e.kind)} if let Some(r) = &e.receipt_no { " {r}" } if let Some(m) = &e.method { " ({tr(m)})" } }
                            td { class: if e.amount > 0 { "low" } else { "" }, {if e.amount > 0 { format!("+{}", fmt_money(e.amount)) } else { fmt_money(e.amount) }} }
                            td { "{fmt_money(e.balance_after)}" }
                            td { "{e.note}" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn DebtReport() -> Element {
    let db = consume_context::<Db>();
    let refresh = consume_context::<Signal<u32>>();
    let fmt = use_signal(|| CsvFormat::EXCEL_FR);
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let rep = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().debt_report().ok() })
    };
    let export = {
        let db = db.clone();
        move |_| {
            let res = db.lock().unwrap().export_debts_csv(fmt());
            msg.set(Some(match res {
                Ok(bytes) => match save_export(&db, "debts", &bytes) {
                    Ok(p) => (true, tf("Saved: {0}", &[p.display().to_string()])),
                    Err(e) => (false, e),
                },
                Err(e) => (false, tr(&e.to_string())),
            }));
        }
    };
    rsx! {
        section { class: "panel spaced-top",
            div { class: "row spread",
                h2 { {tr("Who owes me")} }
                if let Some(r) = rep() { strong { {tf("Total owed: {0}", &[fmt_cur(r.total)])} } }
            }
            match rep() {
                Some(r) if !r.rows.is_empty() => rsx! {
                    table {
                        thead { tr { th { {tr("Name")} } th { {tr("Phone")} } th { {tr("Owes")} } th { {tr("Limit")} } th { {tr("Last activity")} } } }
                        tbody {
                            for d in r.rows {
                                tr { key: "{d.customer_id}",
                                    td { "{d.name}" } td { "{d.phone}" }
                                    td { class: "low", "{fmt_money(d.balance)}" }
                                    td { if let Some(l) = d.credit_limit { "{fmt_money(l)}" } }
                                    td { "{d.last_activity}" }
                                }
                            }
                        }
                    }
                },
                _ => rsx! { p { class: "muted", {tr("Nobody owes anything.")} } },
            }
            FormatPicker { fmt }
            div { class: "row", button { onclick: export, {tr("Export debts (CSV)")} } }
            ExportResult { msg }
        }
    }
}


/// Price labels: pick products and copies, then print a sheet from the browser or use the thermal printer.
#[component]
fn LabelsPanel() -> Element {
    use sidepos_core::labels::{labels_escpos, labels_pdf, layout_by_key, LabelItem, LabelStyle, LAYOUTS};
    let db = consume_context::<Db>();
    let refresh = consume_context::<Signal<u32>>();
    let mut query = use_signal(String::new);
    let mut chosen = use_signal(Vec::<(Product, u32)>::new);
    let mut layout = use_signal(|| LAYOUTS[0].key.to_string());
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let saved_tagline = db.lock().unwrap().label_tagline();
    let mut tagline = use_signal(move || saved_tagline.clone());

    let found = {
        let db = db.clone();
        use_memo(move || {
            let _ = refresh();
            if query().trim().is_empty() { vec![] } else {
                db.lock().unwrap().search_products_in(&query(), CategoryFilter::All).unwrap_or_default().into_iter().take(8).collect()
            }
        })
    };
    let currency = || CURRENCY.read().map(|c| c.clone()).unwrap_or_default();
    let items = {
        let db = db.clone();
        move || -> Vec<LabelItem> {
            let cats = db.lock().unwrap().list_categories().unwrap_or_default();
            chosen().iter().map(|(p, n)| {
                let cat = p.category_id.and_then(|id| cats.iter().find(|c| c.id == id)).map(|c| c.name.clone());
                LabelItem::from_product(p, cat, *n)
            }).collect()
        }
    };
    let total: u32 = chosen().iter().map(|(_, n)| *n).sum();

    let add_all = {
        let db = db.clone();
        move |_| {
            let all = db.lock().unwrap().list_products(false).unwrap_or_default();
            chosen.set(all.into_iter().map(|p| (p, 1)).collect());
        }
    };
    let stock_copies = move |_| {
        for (p, n) in chosen.write().iter_mut() { *n = p.stock.clamp(1, 500) as u32; }
    };

    let sheet = {
        let db = db.clone();
        let items = items.clone();
        move |_| {
            let l = layout_by_key(&layout());
            // Build the items first: this reads the database, so it must happen before the lock below is taken.
            let label_items = items();
            let res: Result<std::path::PathBuf, String> = (|| {
                let mut d = db.lock().unwrap();
                d.set_label_tagline(&tagline()).map_err(|e| tr(&e.to_string()))?;
                let (shop, tag) = d.label_header();
                let style = LabelStyle { shop, tagline: tag, currency: currency(), lang: *LANG.read() };
                let pdf = labels_pdf(&label_items, l, &style).map_err(|e| tr(&e.to_string()))?;
                let stamp = d.local_stamp().map_err(|e| tr(&e.to_string()))?;
                let dir = exports_dir();
                std::fs::create_dir_all(&dir).map_err(|e| tf("cannot create {0}: {1}", &[dir.display().to_string(), tr(&e.to_string())]))?;
                let path = dir.join(format!("labels-{stamp}.pdf"));
                std::fs::write(&path, pdf).map_err(|e| tf("cannot write {0}: {1}", &[path.display().to_string(), tr(&e.to_string())]))?;
                Ok(path)
            })();
            match res {
                Ok(p) => { open_folder(&p); msg.set(Some((true, tf("Labels saved as a PDF and opened. File: {0}", &[p.display().to_string()])))); }
                Err(e) => msg.set(Some((false, e))),
            }
        }
    };
    let thermal = {
        let db = db.clone();
        move |_| {
            let cfg = db.lock().unwrap().print_settings().unwrap_or(sidepos_core::printing::PrintSettings {
                target: None, paper_mm: 58, lang: sidepos_core::receipt::Lang::En,
            });
            let (target, label) = effective_target(&cfg);
            let res = labels_escpos(&items(), cfg.paper_mm, &currency()).and_then(|b| sidepos_core::printing::send(&target, &b));
            match res {
                Ok(_) => msg.set(Some((true, tf("Sent to {0}: {1}", &[tr(&label), target.to_setting()])))),
                Err(e) => msg.set(Some((false, tf("Print failed: {0}", &[tr(&e.to_string())])))),
            }
        }
    };

    rsx! {
        section { class: "panel spaced-top",
            h2 { {tr("Price labels")} }
            p { class: "muted", {tr("Choose products and how many labels of each. The barcode uses the product's barcode, or its SKU if it has none.")} }
            div { class: "row",
                input { placeholder: tr("Search a product to add…"), value: "{query}", oninput: move |e| query.set(e.value()) }
                button { onclick: add_all, {tr("Add all products")} }
            }
            if !found().is_empty() {
                div { class: "chips",
                    for p in found() {
                        button { key: "{p.id}", class: "chip", onclick: { let p = p.clone(); move |_| {
                            let mut c = chosen.write();
                            if !c.iter().any(|(x, _)| x.id == p.id) { c.push((p.clone(), 1)); }
                        } }, "+ {p.name}" }
                    }
                }
            }
            if !chosen().is_empty() {
                table {
                    thead { tr { th { {tr("Item")} } th { {tr("Price")} } th { {tr("Labels")} } th { "" } } }
                    tbody {
                        for (i, (p, n)) in chosen().into_iter().enumerate() {
                            tr { key: "{p.id}",
                                td { "{p.name}" } td { "{fmt_money(p.price)}" }
                                td { class: "actions",
                                    button { onclick: move |_| { let c = &mut chosen.write()[i].1; if *c > 1 { *c -= 1 } }, "−" }
                                    span { class: "qtybox", "{n}" }
                                    button { onclick: move |_| { let c = &mut chosen.write()[i].1; if *c < 500 { *c += 1 } }, "+" }
                                }
                                td { class: "actions", button { onclick: move |_| { chosen.write().remove(i); }, {tr("Remove")} } }
                            }
                        }
                    }
                }
                div { class: "row",
                    button { onclick: stock_copies, {tr("One label per unit in stock")} }
                    button { onclick: move |_| chosen.set(vec![]), {tr("Clear")} }
                    strong { class: "grow", {tf("{0} labels", &[total.to_string()])} }
                }
                select { onchange: move |e| layout.set(e.value()),
                    for l in LAYOUTS { option { key: "{l.key}", value: "{l.key}", selected: layout() == l.key, {tr(l.title)} } }
                }
                div { class: "row",
                    input { placeholder: tr("Tagline (empty = receipt footer)"), value: "{tagline}", oninput: move |e| tagline.set(e.value()) }
                }
                p { class: "muted", {tr("The label header uses the shop name from Settings > General. The tagline is the receipt footer unless you type one above.")} }
                div { class: "row",
                    button { class: "primary", onclick: sheet, {tr("Save labels as PDF")} }
                    button { onclick: thermal, {tr("Print on receipt printer")} }
                }
            }
            if let Some((ok, t)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
        }
    }
}


// ───────────────────────── Purchasing (suppliers, purchase orders) ─────────────────────────

#[derive(Clone, PartialEq)]
struct PoRow { product_id: i64, label: String, qty: String, cost: String }

#[component]
fn PurchasingScreen() -> Element {
    let editing = use_signal(|| Option::<i64>::None);
    let msg = use_signal(|| Option::<(bool, String)>::None);
    rsx! {
        div { class: "stack",
            PurchaseEditor { editing, msg }
            PurchaseHistory { editing }
            SuppliersPanel {}
        }
    }
}

#[component]
fn PurchaseEditor(editing: Signal<Option<i64>>, msg: Signal<Option<(bool, String)>>) -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let me = consume_context::<Signal<Option<User>>>()();
    let can_pay = me.as_ref().map(|u| u.role.can(Permission::PaySuppliers)).unwrap_or(false);
    let mut supplier = use_signal(|| 0i64);
    let mut note = use_signal(String::new);
    let mut rows = use_signal(Vec::<PoRow>::new);
    let mut q = use_signal(String::new);
    let mut paid_now = use_signal(String::new);
    let mut by_bank = use_signal(|| false);

    let suppliers = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().list_suppliers("", false).unwrap_or_default() })
    };
    let found = {
        let db = db.clone();
        use_memo(move || {
            let t = q();
            if t.trim().is_empty() { return Vec::new(); }
            db.lock().unwrap().search_products(&t).unwrap_or_default().into_iter().take(8).collect::<Vec<_>>()
        })
    };

    // Opening a draft from the history list loads it into the form.
    {
        let db = db.clone();
        use_effect(move || {
            if let Some(id) = editing() {
                let po = db.lock().unwrap().get_purchase(id);
                if let Ok(po) = po {
                    supplier.set(po.supplier_id);
                    note.set(po.note.clone());
                    rows.set(po.lines.iter().map(|l| PoRow { product_id: l.product_id, label: format!("{} — {}", l.sku, l.name), qty: l.qty.to_string(), cost: fmt_money(l.unit_cost) }).collect());
                }
            }
        });
    }

    let mut reset = move || {
        supplier.set(0); note.set(String::new()); rows.set(Vec::new()); q.set(String::new());
        paid_now.set(String::new()); editing.set(None);
    };

    // Turn the typed rows into core inputs, or explain what is wrong.
    let build = move || -> Result<Vec<sidepos_core::purchasing::PurchaseLineInput>, String> {
        let mut out = Vec::new();
        for r in rows() {
            let qty = r.qty.trim().parse::<i64>().map_err(|_| tr("quantity must be at least 1"))?;
            let unit_cost = parse_amount(&r.cost).map_err(|e| tr(&e))?;
            out.push(sidepos_core::purchasing::PurchaseLineInput { product_id: r.product_id, qty, unit_cost });
        }
        Ok(out)
    };
    let total = move || -> Money {
        rows().iter().map(|r| r.qty.trim().parse::<i64>().unwrap_or(0).max(0) * parse_amount(&r.cost).unwrap_or(0).max(0)).sum()
    };

    let save_draft = {
        let db = db.clone();
        move |_| {
            if supplier() == 0 { msg.set(Some((false, tr("Choose a supplier")))); return; }
            let lines = match build() { Ok(l) => l, Err(e) => { msg.set(Some((false, e))); return; } };
            let res = {
                let mut d = db.lock().unwrap();
                match editing() {
                    Some(id) => d.update_purchase(id, supplier(), &note(), &lines).map(|_| id),
                    None => d.create_purchase(supplier(), &note(), &lines),
                }
            };
            match res {
                Ok(_) => { reset(); msg.set(Some((true, tr("Draft saved")))); refresh += 1; }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };
    let receive = {
        let db = db.clone();
        move |_| {
            if supplier() == 0 { msg.set(Some((false, tr("Choose a supplier")))); return; }
            let lines = match build() { Ok(l) => l, Err(e) => { msg.set(Some((false, e))); return; } };
            let paid = if paid_now().trim().is_empty() { 0 } else {
                match parse_amount(&paid_now()) { Ok(v) => v, Err(e) => { msg.set(Some((false, tr(&e)))); return; } }
            };
            let method = if by_bank() { sidepos_core::purchasing::SupplierPay::Bank } else { sidepos_core::purchasing::SupplierPay::Cash };
            let res = {
                let mut d = db.lock().unwrap();
                let id = match editing() {
                    Some(id) => d.update_purchase(id, supplier(), &note(), &lines).map(|_| id),
                    None => d.create_purchase(supplier(), &note(), &lines),
                };
                match id {
                    Ok(id) => { editing.set(Some(id)); d.receive_purchase(id, paid, method) }
                    Err(e) => Err(e),
                }
            };
            match res {
                Ok(t) => { reset(); msg.set(Some((true, tf("Stock received. Purchase total {0}", &[fmt_cur(t)])))); refresh += 1; }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };
    let cancel_draft = {
        let db = db.clone();
        move |_| {
            if let Some(id) = editing() {
                let r = db.lock().unwrap().cancel_purchase(id);
                match r {
                    Ok(_) => { reset(); msg.set(Some((true, tr("Purchase cancelled")))); refresh += 1; }
                    Err(e) => msg.set(Some((false, tr(&e.to_string())))),
                }
            }
        }
    };
    let add_low_stock = {
        let db = db.clone();
        move |_| {
            let sugg = db.lock().unwrap().reorder_suggestions().unwrap_or_default();
            if sugg.is_empty() { msg.set(Some((false, tr("Nothing is low on stock")))); return; }
            let mut cur = rows();
            for s in sugg {
                if cur.iter().any(|r| r.product_id == s.product.id) { continue; }
                cur.push(PoRow { product_id: s.product.id, label: format!("{} — {}", s.product.sku, s.product.name), qty: s.suggested_qty.to_string(), cost: fmt_money(s.product.cost) });
            }
            rows.set(cur);
            msg.set(None);
        }
    };

    rsx! {
        section { class: "panel",
            h2 { if let Some(id) = editing() { {tf("Purchase draft #{0}", &[id.to_string()])} } else { {tr("New purchase")} } }
            div { class: "row",
                select { value: "{supplier}", onchange: move |e| supplier.set(e.value().parse().unwrap_or(0)),
                    option { value: "0", {tr("Choose a supplier")} }
                    for s in suppliers() { option { key: "{s.id}", value: "{s.id}", "{s.name}" } }
                }
                input { placeholder: tr("Note (optional)"), value: "{note}", oninput: move |e| note.set(e.value()) }
                button { onclick: add_low_stock, {tr("Add low-stock items")} }
            }
            input { placeholder: tr("Search products to add…"), value: "{q}", oninput: move |e| q.set(e.value()) }
            if !found().is_empty() {
                div { class: "row chips",
                    for p in found() {
                        button { key: "{p.id}", onclick: {
                            let p = p.clone();
                            move |_| {
                                let mut cur = rows();
                                if !cur.iter().any(|r| r.product_id == p.id) {
                                    cur.push(PoRow { product_id: p.id, label: format!("{} — {}", p.sku, p.name), qty: "1".into(), cost: fmt_money(p.cost) });
                                    rows.set(cur);
                                }
                                q.set(String::new());
                            }
                        }, "{p.name}" }
                    }
                }
            }
            if rows().is_empty() { p { class: "muted", {tr("No products added yet.")} } } else {
                table {
                    thead { tr { th { {tr("Product")} } th { {tr("Qty")} } th { {tr("Unit cost")} } th { {tr("Line total")} } th { "" } } }
                    tbody {
                        for (i, r) in rows().into_iter().enumerate() {
                            tr { key: "{r.product_id}",
                                td { "{r.label}" }
                                td { input { class: "narrow-input", value: "{r.qty}", oninput: move |e| { let mut c = rows(); c[i].qty = e.value(); rows.set(c); } } }
                                td { input { class: "narrow-input", value: "{r.cost}", oninput: move |e| { let mut c = rows(); c[i].cost = e.value(); rows.set(c); } } }
                                td { "{fmt_money(r.qty.trim().parse::<i64>().unwrap_or(0).max(0) * parse_amount(&r.cost).unwrap_or(0).max(0))}" }
                                td { class: "actions", button { onclick: move |_| { let mut c = rows(); c.remove(i); rows.set(c); }, {tr("Remove")} } }
                            }
                        }
                    }
                }
            }
            div { class: "row spread",
                strong { {tf("Total: {0}", &[fmt_cur(total())])} }
                span { class: "muted", {tr("Receiving sets each product's cost to this unit cost.")} }
            }
            if can_pay {
                div { class: "row",
                    input { placeholder: tr("Paid now (optional)"), value: "{paid_now}", oninput: move |e| paid_now.set(e.value()) }
                    button { class: if !by_bank() { "active" } else { "" }, onclick: move |_| by_bank.set(false), {tr("Cash")} }
                    button { class: if by_bank() { "active" } else { "" }, onclick: move |_| by_bank.set(true), {tr("Bank")} }
                }
            }
            div { class: "row",
                button { onclick: save_draft, {tr("Save draft")} }
                button { class: "primary", onclick: receive, {tr("Receive stock")} }
                if editing().is_some() { button { onclick: cancel_draft, {tr("Cancel purchase")} } }
                if editing().is_some() || !rows().is_empty() { button { onclick: move |_| { reset(); msg.set(None); }, {tr("Clear")} } }
            }
            if let Some((ok, t)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
        }
    }
}

#[component]
fn PurchaseHistory(editing: Signal<Option<i64>>) -> Element {
    let db = consume_context::<Db>();
    let refresh = consume_context::<Signal<u32>>();
    let mut viewing = use_signal(|| Option::<i64>::None);
    let list = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().list_purchases(None, 60).unwrap_or_default() })
    };
    let detail = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); viewing().and_then(|id| db.lock().unwrap().get_purchase(id).ok()) })
    };
    rsx! {
        section { class: "panel",
            h2 { {tr("Purchases")} }
            if list().is_empty() { p { class: "muted", {tr("No purchases yet.")} } }
            table {
                thead { tr { th { {tr("No.")} } th { {tr("Date (UTC)")} } th { {tr("Supplier")} } th { {tr("Status")} } th { {tr("Total")} } th { "" } } }
                tbody {
                    for p in list() {
                        tr { key: "{p.id}", class: if p.status == "cancelled" { "muted" } else { "" },
                            td { "{p.number}" } td { "{p.created_at}" } td { "{p.supplier}" }
                            td { {tr(&p.status)} }
                            td { "{fmt_money(p.total)}" }
                            td { class: "actions",
                                if p.status == "draft" {
                                    button { onclick: { let id = p.id; move |_| { viewing.set(None); editing.set(Some(id)); } }, {tr("Open")} }
                                } else {
                                    button { onclick: { let id = p.id; move |_| viewing.set(Some(id)) }, {tr("View")} }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(po) = detail() {
                div { class: "refundbox",
                    div { class: "row spread",
                        h3 { {tf("{0} — {1}", &[po.number.clone(), po.supplier.clone()])} }
                        button { onclick: move |_| viewing.set(None), {tr("Close")} }
                    }
                    table {
                        thead { tr { th { {tr("Product")} } th { {tr("Qty")} } th { {tr("Unit cost")} } th { {tr("Line total")} } } }
                        tbody {
                            for l in po.lines.iter() {
                                tr { key: "{l.product_id}", td { "{l.sku} — {l.name}" } td { "{l.qty}" } td { "{fmt_money(l.unit_cost)}" } td { "{fmt_money(l.qty * l.unit_cost)}" } }
                            }
                        }
                    }
                    strong { {tf("Total: {0}", &[fmt_cur(po.total)])} }
                }
            }
        }
    }
}

#[component]
fn SuppliersPanel() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let mut q = use_signal(String::new);
    let mut show_hidden = use_signal(|| false);
    let (mut name, mut phone, mut note) = (use_signal(String::new), use_signal(String::new), use_signal(String::new));
    let mut editing = use_signal(|| Option::<i64>::None);
    let mut open = use_signal(|| Option::<i64>::None);
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let list = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().list_suppliers(&q(), show_hidden()).unwrap_or_default() })
    };
    let mut clear_form = move || { for s in [&mut name, &mut phone, &mut note] { s.set(String::new()); } editing.set(None); };
    let save = {
        let db = db.clone();
        move |_| {
            let s = sidepos_core::purchasing::NewSupplier { name: name(), phone: phone(), note: note() };
            let res = {
                let mut d = db.lock().unwrap();
                match editing() {
                    Some(id) => d.update_supplier(id, &s).map(|_| tr("Changes saved")),
                    None => d.add_supplier(&s).map(|_| tr("Supplier added")),
                }
            };
            match res {
                Ok(t) => { clear_form(); msg.set(Some((true, t))); refresh += 1; }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };
    rsx! {
        section { class: "panel",
            div { class: "row spread",
                h2 { {tr("Suppliers")} }
                label { class: "check",
                    input { r#type: "checkbox", checked: show_hidden(), onchange: move |e| show_hidden.set(e.checked()) }
                    {tr("Show hidden")}
                }
            }
            div { class: "row",
                input { placeholder: tr("Name"), value: "{name}", oninput: move |e| name.set(e.value()) }
                input { placeholder: tr("Phone"), value: "{phone}", oninput: move |e| phone.set(e.value()) }
                input { placeholder: tr("Note (optional)"), value: "{note}", oninput: move |e| note.set(e.value()) }
                button { class: "primary", onclick: save, if editing().is_some() { {tr("Save changes")} } else { {tr("Add supplier")} } }
                if editing().is_some() { button { onclick: move |_| { clear_form(); msg.set(None); }, {tr("Cancel")} } }
            }
            input { placeholder: tr("Search suppliers…"), value: "{q}", oninput: move |e| q.set(e.value()) }
            if let Some((ok, t)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
            if let Some(id) = open() { SupplierAccount { key: "{id}", supplier_id: id, msg, on_close: move |_| open.set(None) } }
            if list().is_empty() { p { class: "muted", {tr("No suppliers yet.")} } }
            table {
                thead { tr { th { {tr("Name")} } th { {tr("Phone")} } th { {tr("We owe")} } th { "" } } }
                tbody {
                    for s in list() {
                        tr { key: "{s.id}", class: if s.active { "" } else { "muted" },
                            td { "{s.name}" if !s.active { " ({tr(\"hidden\")})" } }
                            td { "{s.phone}" }
                            td { class: if s.balance > 0 { "low" } else { "" }, "{fmt_money(s.balance)}" }
                            td { class: "actions",
                                button { onclick: { let id = s.id; move |_| { msg.set(None); open.set(Some(id)) } }, {tr("Account")} }
                                button { onclick: { let s = s.clone(); move |_| { name.set(s.name.clone()); phone.set(s.phone.clone()); note.set(s.note.clone()); editing.set(Some(s.id)); msg.set(None); } }, {tr("Edit")} }
                                button { onclick: { let (id, active) = (s.id, s.active); let db = db.clone(); move |_| {
                                    let r = db.lock().unwrap().set_supplier_active(id, !active);
                                    match r { Ok(_) => refresh += 1, Err(e) => msg.set(Some((false, tr(&e.to_string())))) }
                                } }, if s.active { {tr("Hide")} } else { {tr("Show")} } }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// One supplier's statement, with the forms to pay them (and, for the owner, adjust).
#[component]
fn SupplierAccount(supplier_id: i64, msg: Signal<Option<(bool, String)>>, on_close: EventHandler<()>) -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let me = consume_context::<Signal<Option<User>>>()();
    let can_pay = me.as_ref().map(|u| u.role.can(Permission::PaySuppliers)).unwrap_or(false);
    let can_adjust = me.as_ref().map(|u| u.role.can(Permission::AdjustDebt)).unwrap_or(false);
    let mut amount = use_signal(String::new);
    let mut by_bank = use_signal(|| false);
    let mut pay_note = use_signal(String::new);
    let mut adj = use_signal(String::new);
    let mut adj_note = use_signal(String::new);
    let sup = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().get_supplier(supplier_id).ok() })
    };
    let stmt = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().supplier_statement(supplier_id).unwrap_or_default() })
    };
    let Some(s) = sup() else { return rsx! {}; };
    let pay = {
        let db = db.clone();
        move |_| {
            let a = match parse_amount(&amount()) { Ok(v) => v, Err(e) => { msg.set(Some((false, tr(&e)))); return; } };
            let m = if by_bank() { sidepos_core::purchasing::SupplierPay::Bank } else { sidepos_core::purchasing::SupplierPay::Cash };
            let r = db.lock().unwrap().pay_supplier(supplier_id, a, m, &pay_note());
            match r {
                Ok(left) => { msg.set(Some((true, tf("Payment recorded. We still owe {0}", &[fmt_cur(left)])))); amount.set(String::new()); pay_note.set(String::new()); refresh += 1; }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };
    let adjust = {
        let db = db.clone();
        move |_| {
            // Typing 5 adds 5 to what we owe; -5 reduces it.
            let t = adj().trim().to_string();
            let (neg, digits) = match t.strip_prefix('-') { Some(r) => (true, r.trim().to_string()), None => (false, t) };
            let a = match parse_amount(&digits) { Ok(v) => v, Err(e) => { msg.set(Some((false, tr(&e)))); return; } };
            let r = db.lock().unwrap().adjust_supplier_debt(supplier_id, if neg { -a } else { a }, &adj_note());
            match r {
                Ok(left) => { msg.set(Some((true, tf("Adjusted. We now owe {0}", &[fmt_cur(left)])))); adj.set(String::new()); adj_note.set(String::new()); refresh += 1; }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };
    rsx! {
        div { class: "refundbox",
            div { class: "row spread",
                h3 { {tf("We owe {0}: {1}", &[s.name.clone(), fmt_cur(s.balance)])} }
                button { onclick: move |_| on_close.call(()), {tr("Close")} }
            }
            if can_pay && s.balance > 0 {
                div { class: "row",
                    input { placeholder: tr("Amount paid"), value: "{amount}", oninput: move |e| amount.set(e.value()) }
                    button { onclick: move |_| amount.set(fmt_money(s.balance)), {tr("All")} }
                    button { class: if !by_bank() { "active" } else { "" }, onclick: move |_| by_bank.set(false), {tr("Cash")} }
                    button { class: if by_bank() { "active" } else { "" }, onclick: move |_| by_bank.set(true), {tr("Bank")} }
                }
                div { class: "row",
                    input { placeholder: tr("Note (optional)"), value: "{pay_note}", oninput: move |e| pay_note.set(e.value()) }
                    button { class: "primary", onclick: pay, {tr("Pay supplier")} }
                }
            }
            if can_adjust {
                div { class: "row",
                    input { placeholder: tr("Adjust: 500 adds, -500 reduces"), value: "{adj}", oninput: move |e| adj.set(e.value()) }
                    input { placeholder: tr("Reason (required)"), value: "{adj_note}", oninput: move |e| adj_note.set(e.value()) }
                    button { onclick: adjust, {tr("Adjust")} }
                }
            }
            table {
                thead { tr { th { {tr("Date (UTC)")} } th { {tr("Type")} } th { {tr("Amount")} } th { {tr("Balance")} } th { {tr("Note")} } } }
                tbody {
                    for e in stmt().into_iter().rev() {
                        tr { key: "{e.id}",
                            td { "{e.created_at}" }
                            td { {tr(&e.kind)} if let Some(r) = &e.purchase_number { " {r}" } if let Some(m) = &e.method { " ({tr(m)})" } }
                            td { class: if e.amount > 0 { "low" } else { "" }, {if e.amount > 0 { format!("+{}", fmt_money(e.amount)) } else { fmt_money(e.amount) }} }
                            td { "{fmt_money(e.balance_after)}" }
                            td { "{e.note}" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn PayablesReport() -> Element {
    let db = consume_context::<Db>();
    let refresh = consume_context::<Signal<u32>>();
    let fmt = use_signal(|| CsvFormat::EXCEL_FR);
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let rep = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().payables_report().ok() })
    };
    let export = {
        let db = db.clone();
        move |_| {
            let res = db.lock().unwrap().export_payables_csv(fmt());
            msg.set(Some(match res {
                Ok(bytes) => match save_export(&db, "payables", &bytes) {
                    Ok(p) => (true, tf("Saved: {0}", &[p.display().to_string()])),
                    Err(e) => (false, e),
                },
                Err(e) => (false, tr(&e.to_string())),
            }));
        }
    };
    rsx! {
        section { class: "panel spaced-top",
            div { class: "row spread",
                h2 { {tr("What I owe suppliers")} }
                if let Some(r) = rep() { strong { {tf("Total we owe: {0}", &[fmt_cur(r.total)])} } }
            }
            match rep() {
                Some(r) if !r.rows.is_empty() => rsx! {
                    table {
                        thead { tr { th { {tr("Supplier")} } th { {tr("Phone")} } th { {tr("We owe")} } th { {tr("Last activity")} } } }
                        tbody {
                            for d in r.rows {
                                tr { key: "{d.supplier_id}", td { "{d.name}" } td { "{d.phone}" } td { class: "low", "{fmt_money(d.balance)}" } td { "{d.last_activity}" } }
                            }
                        }
                    }
                },
                _ => rsx! { p { class: "muted", {tr("We owe nothing to any supplier.")} } },
            }
            FormatPicker { fmt }
            div { class: "row", button { onclick: export, {tr("Export payables (CSV)")} } }
            ExportResult { msg }
        }
    }
}


// ───────────────────────── Stock count (inventaire) ─────────────────────────

#[component]
fn StockCountPanel() -> Element {
    let db = consume_context::<Db>();
    let mut refresh = consume_context::<Signal<u32>>();
    let mut note = use_signal(String::new);
    let mut open = use_signal(|| Option::<i64>::None);
    let mut q = use_signal(String::new);
    let mut only_open = use_signal(|| false);
    let mut confirm = use_signal(|| false);
    let mut msg = use_signal(|| Option::<(bool, String)>::None);
    let fmt = use_signal(|| CsvFormat::EXCEL_FR);

    let counts = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); db.lock().unwrap().list_counts(8).unwrap_or_default() })
    };
    // A count in progress is shown right away, so nobody loses it by switching tabs.
    let draft_id = counts().iter().find(|c| c.status == "draft").map(|c| c.id);
    let shown = open().or(draft_id);
    let detail = {
        let db = db.clone();
        use_memo(move || {
            let _ = refresh();
            let id = open().or_else(|| db.lock().unwrap().list_counts(8).ok()?.iter().find(|c| c.status == "draft").map(|c| c.id))?;
            db.lock().unwrap().get_count(id).ok()
        })
    };

    let start = {
        let db = db.clone();
        move |_| {
            let r = db.lock().unwrap().start_count(&note());
            match r {
                Ok(id) => { note.set(String::new()); open.set(Some(id)); msg.set(None); refresh += 1; }
                Err(e) => msg.set(Some((false, tr(&e.to_string())))),
            }
        }
    };

    rsx! {
        section { class: "panel spaced-top",
            div { class: "row spread",
                h2 { {tr("Stock count")} }
                if shown.is_some() && open().is_some() && draft_id != open() {
                    button { onclick: move |_| { open.set(None); confirm.set(false); msg.set(None); }, {tr("Close")} }
                }
            }
            if let Some((ok, t)) = msg() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
            match detail() {
                None => rsx! {
                    p { class: "muted", {tr("Count what is on the shelves, enter the quantities, and sidePos corrects the stock and lists what is missing or extra.")} }
                    div { class: "row",
                        input { placeholder: tr("Note (optional)"), value: "{note}", oninput: move |e| note.set(e.value()) }
                        button { class: "primary", onclick: start, {tr("Start a stock count")} }
                    }
                },
                Some(c) => {
                    let is_draft = c.status == "draft";
                    let res = c.result();
                    let total_lines = c.lines.len();
                    let counted_n = c.lines.iter().filter(|l| l.counted.is_some()).count();
                    let needle = q().trim().to_lowercase();
                    let visible: Vec<_> = c.lines.iter()
                        .filter(|l| needle.is_empty() || l.name.to_lowercase().contains(&needle) || l.sku.to_lowercase().contains(&needle))
                        .filter(|l| !(is_draft && only_open()) || l.counted.is_none())
                        .filter(|l| is_draft || l.difference().unwrap_or(0) != 0 || !only_open())
                        .cloned().collect();
                    let hidden_rows = visible.len().saturating_sub(200);
                    let id = c.id;
                    rsx! {
                        div { class: "row spread",
                            h3 { {tf("{0} — {1}", &[c.number.clone(), tr(&c.status)])} }
                            span { class: "muted", "{c.created_at}" }
                        }
                        if !c.note.is_empty() { p { class: "muted", "{c.note}" } }
                        div { class: "row spread",
                            strong { {tf("{0} of {1} products counted", &[counted_n.to_string(), total_lines.to_string()])} }
                            span { {tf("Extra: +{0} units ({1}) · Missing: −{2} units ({3})", &[res.units_over.to_string(), fmt_cur(res.value_over), res.units_short.to_string(), fmt_cur(res.value_short)])} }
                        }
                        div { class: "row",
                            input { placeholder: tr("Search products…"), value: "{q}", oninput: move |e| q.set(e.value()) }
                            label { class: "check",
                                input { r#type: "checkbox", checked: only_open(), onchange: move |e| only_open.set(e.checked()) }
                                if is_draft { {tr("Only products not counted yet")} } else { {tr("Only differences")} }
                            }
                        }
                        table {
                            thead { tr { th { {tr("SKU")} } th { {tr("Product")} } th { {tr("Expected")} } th { {tr("Counted")} } th { {tr("Difference")} } } }
                            tbody {
                                for l in visible.into_iter().take(200) {
                                    tr { key: "{l.product_id}",
                                        td { "{l.sku}" } td { "{l.name}" } td { "{l.expected}" }
                                        td {
                                            if is_draft {
                                                input { class: "narrow-input", value: "{l.counted.map(|c| c.to_string()).unwrap_or_default()}",
                                                    onchange: {
                                                        let db = db.clone(); let pid = l.product_id;
                                                        move |e| {
                                                            let t = e.value(); let t = t.trim();
                                                            let v = if t.is_empty() { None } else {
                                                                match t.parse::<i64>() { Ok(v) => Some(v), Err(_) => { msg.set(Some((false, tr("Enter a whole number")))); return; } }
                                                            };
                                                            let r = db.lock().unwrap().set_counted(id, pid, v);
                                                            match r { Ok(_) => { msg.set(None); refresh += 1; } Err(e) => msg.set(Some((false, tr(&e.to_string())))) }
                                                        }
                                                    } }
                                            } else { {l.counted.map(|c| c.to_string()).unwrap_or_default()} }
                                        }
                                        td { class: if l.difference().unwrap_or(0) < 0 { "low" } else { "" },
                                            {match l.difference() { Some(d) if d > 0 => format!("+{d}"), Some(d) => d.to_string(), None => String::new() }}
                                        }
                                    }
                                }
                            }
                        }
                        if hidden_rows > 0 { p { class: "muted", {tf("{0} more products: use the search to find them", &[hidden_rows.to_string()])} } }
                        if is_draft {
                            if confirm() {
                                div { class: "refundbox",
                                    p { {tf("Apply this count? {0} products will change (+{1} / −{2} units). This cannot be undone.", &[res.adjusted_lines.to_string(), res.units_over.to_string(), res.units_short.to_string()])} }
                                    div { class: "row",
                                        button { class: "primary", onclick: {
                                            let db = db.clone();
                                            move |_| {
                                                let r = db.lock().unwrap().apply_count(id);
                                                confirm.set(false);
                                                match r {
                                                    Ok(r) => { open.set(Some(id)); msg.set(Some((true, tf("Stock count applied: {0} products adjusted", &[r.adjusted_lines.to_string()])))); refresh += 1; }
                                                    Err(e) => msg.set(Some((false, tr(&e.to_string())))),
                                                }
                                            }
                                        }, {tr("Yes, apply")} }
                                        button { onclick: move |_| confirm.set(false), {tr("Back")} }
                                    }
                                }
                            } else {
                                div { class: "row",
                                    button { onclick: {
                                        let db = db.clone();
                                        move |_| {
                                            let r = db.lock().unwrap().count_rest_as_expected(id);
                                            match r { Ok(n) => { msg.set(Some((true, tf("{0} products set to the expected quantity", &[n.to_string()])))); refresh += 1; } Err(e) => msg.set(Some((false, tr(&e.to_string())))) }
                                        }
                                    }, {tr("Count the rest as expected")} }
                                    button { class: "primary", onclick: move |_| { msg.set(None); confirm.set(true); }, {tr("Apply count")} }
                                    button { onclick: {
                                        let db = db.clone();
                                        move |_| {
                                            let r = db.lock().unwrap().cancel_count(id);
                                            match r { Ok(_) => { open.set(None); msg.set(Some((true, tr("Stock count cancelled")))); refresh += 1; } Err(e) => msg.set(Some((false, tr(&e.to_string())))) }
                                        }
                                    }, {tr("Cancel count")} }
                                }
                            }
                        }
                        FormatPicker { fmt }
                        div { class: "row",
                            button { onclick: {
                                let db = db.clone();
                                move |_| {
                                    let res = db.lock().unwrap().export_count_csv(id, true, fmt());
                                    msg.set(Some(match res {
                                        Ok(bytes) => match save_export(&db, "stock-count", &bytes) {
                                            Ok(p) => (true, tf("Saved: {0}", &[p.display().to_string()])),
                                            Err(e) => (false, e),
                                        },
                                        Err(e) => (false, tr(&e.to_string())),
                                    }));
                                }
                            }, {tr("Export differences (CSV)")} }
                        }
                    }
                },
            }
            if !counts().is_empty() {
                h3 { {tr("Previous counts")} }
                table {
                    thead { tr { th { {tr("No.")} } th { {tr("Date (UTC)")} } th { {tr("Status")} } th { {tr("Counted")} } th { "" } } }
                    tbody {
                        for c in counts() {
                            tr { key: "{c.id}", class: if c.status == "cancelled" { "muted" } else { "" },
                                td { "{c.number}" } td { "{c.created_at}" } td { {tr(&c.status)} }
                                td { "{c.counted}/{c.lines}" }
                                td { class: "actions", button { onclick: { let id = c.id; move |_| { confirm.set(false); msg.set(None); open.set(Some(id)); } }, if c.status == "draft" { {tr("Open")} } else { {tr("View")} } } }
                            }
                        }
                    }
                }
            }
        }
    }
}


// ───────────────────────── End-of-day report (Z) ─────────────────────────

#[component]
fn ZReportModal() -> Element {
    use sidepos_core::receipt::{paper_cols, Row};
    let db = consume_context::<Db>();
    let mut zid = consume_context::<ZReportId>().0;
    let mut status = use_signal(|| Option::<(bool, String)>::None);
    let Some(id) = zid() else { return rsx! {} };
    let report = db.lock().unwrap().z_report(id);
    let report = match report {
        Ok(r) => r,
        Err(e) => return rsx! { div { class: "overlay", div { class: "modal",
            div { class: "msg err", {tr(&e.to_string())} }
            button { onclick: move |_| zid.set(None), {tr("Close")} }
        } } },
    };
    let cfg = db.lock().unwrap().print_settings().unwrap_or(sidepos_core::printing::PrintSettings {
        target: None, paper_mm: 58, lang: sidepos_core::receipt::Lang::En,
    });
    let lang = cfg.lang;
    let rows = report.layout(lang);
    let text = report.to_text(paper_cols(cfg.paper_mm), lang);
    let print = {
        let report = report.clone();
        let cfg = cfg.clone();
        move |_| {
            let (target, label) = effective_target(&cfg);
            let res = report.to_print_bytes(cfg.paper_mm, cfg.lang).and_then(|b| sidepos_core::printing::send(&target, &b));
            match res {
                Ok(_) => status.set(Some((true, tf("Sent to {0}: {1}", &[tr(&label), target.to_setting()])))),
                Err(e) => status.set(Some((false, tf("Print failed: {0}", &[tr(&e.to_string())])))),
            }
        }
    };
    rsx! {
        div { class: "overlay",
            div { class: "modal",
                if lang.is_rtl() {
                    div { class: "receipt receipt-ar", dir: "rtl",
                        for (i, r) in rows.iter().enumerate() {
                            match r {
                                Row::Rule => rsx! { div { key: "{i}", class: "rrule" } },
                                Row::Center(t) => rsx! { div { key: "{i}", class: "rcenter", "{t}" } },
                                Row::Text(t) => rsx! { div { key: "{i}", class: "rtext", "{t}" } },
                                Row::Pair(l, v) => rsx! { div { key: "{i}", class: "rpair", span { "{l}" } span { class: "rval", "{v}" } } },
                            }
                        }
                    }
                } else {
                    pre { class: "receipt", "{text}" }
                }
                div { class: "row",
                    button { class: "primary", onclick: print, {tr("Print report")} }
                    button { onclick: move |_| zid.set(None), {tr("Close")} }
                }
                if let Some((ok, t)) = status() { div { class: if ok { "msg ok" } else { "msg err" }, "{t}" } }
            }
        }
    }
}

/// Past shifts, each with its end-of-day report ready to view and reprint.
#[component]
fn ShiftReports() -> Element {
    let db = consume_context::<Db>();
    let refresh = consume_context::<Signal<u32>>();
    let mut zid = consume_context::<ZReportId>().0;
    let can = consume_context::<Signal<Option<User>>>()().map(|u| u.role.can(Permission::CloseShift)).unwrap_or(false);
    let list = {
        let db = db.clone();
        use_memo(move || { let _ = refresh(); if can { db.lock().unwrap().list_shifts(30).unwrap_or_default() } else { Vec::new() } })
    };
    if !can || list().is_empty() { return rsx! {}; }
    rsx! {
        section { class: "panel",
            h2 { {tr("End-of-day reports")} }
            table {
                thead { tr { th { {tr("Shift")} } th { {tr("Opened (local)")} } th { {tr("Closed (local)")} } th { {tr("Expected cash")} } th { {tr("Counted cash")} } th { "" } } }
                tbody {
                    for s in list() {
                        tr { key: "{s.id}",
                            td { "#{s.id}" } td { "{s.opened_at}" }
                            td { if let Some(c) = &s.closed_at { "{c}" } else { {tr("Still open")} } }
                            td { if let Some(e) = s.expected_cash { "{fmt_money(e)}" } }
                            td { if let Some(c) = s.counted_cash { "{fmt_money(c)}" } }
                            td { class: "actions", button { onclick: { let id = s.id; move |_| zid.set(Some(id)) }, {tr("View report")} } }
                        }
                    }
                }
            }
        }
    }
}
