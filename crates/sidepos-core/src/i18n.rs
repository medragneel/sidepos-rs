//! Interface translation: English text is the key, French and Arabic come from a table.
//! Missing entries fall back to English, and a test makes sure none are missing for any
//! text the app asks for. Placeholders are numbered (`{0}`, `{1}`) so that translations
//! can reorder them.

use crate::receipt::Lang;

include!("i18n_data.rs");

fn column(lang: Lang, e: &(&'static str, &'static str, &'static str)) -> &'static str {
    match lang {
        Lang::En => e.0,
        Lang::Fr => e.1,
        Lang::Ar => e.2,
    }
}

/// Translates a fixed text. Unknown texts come back unchanged.
pub fn tr(lang: Lang, key: &str) -> String {
    if lang == Lang::En {
        return key.to_string();
    }
    match TABLE.iter().find(|e| e.0 == key) {
        Some(e) => column(lang, e).to_string(),
        None => tr_pattern(lang, key).unwrap_or_else(|| key.to_string()),
    }
}

/// Translates a text with `{0}`, `{1}` ... placeholders and fills them in.
pub fn tf(lang: Lang, key: &str, args: &[String]) -> String {
    let base = match TABLE.iter().find(|e| e.0 == key) {
        Some(e) => column(lang, e).to_string(),
        None => key.to_string(),
    };
    fill(&base, args)
}

fn fill(template: &str, args: &[String]) -> String {
    let mut out = template.to_string();
    for (i, a) in args.iter().enumerate() {
        out = out.replace(&format!("{{{i}}}"), a);
    }
    out
}

/// Splits a key such as `only {0} left on line {1}` into literal parts around placeholders.
fn parts(key: &str) -> Option<Vec<&str>> {
    if !key.contains("{0}") {
        return None;
    }
    let mut out = Vec::new();
    let mut rest = key;
    let mut i = 0;
    loop {
        let ph = format!("{{{i}}}");
        match rest.find(&ph) {
            Some(pos) => {
                out.push(&rest[..pos]);
                rest = &rest[pos + ph.len()..];
                i += 1;
            }
            None => {
                out.push(rest);
                return Some(out);
            }
        }
    }
}

/// Matches an already formatted message (e.g. an error text) against the templates in the table
/// and returns its translation with the same values filled in.
fn tr_pattern(lang: Lang, msg: &str) -> Option<String> {
    for e in TABLE.iter() {
        let Some(lits) = parts(e.0) else { continue };
        // Templates that start with a placeholder ("{0} sales") would match almost anything.
        if lits[0].is_empty() {
            continue;
        }
        let mut rest = msg;
        let mut args: Vec<String> = Vec::new();
        let mut ok = true;
        // first literal must be a prefix
        if !rest.starts_with(lits[0]) {
            continue;
        }
        rest = &rest[lits[0].len()..];
        for (k, lit) in lits.iter().enumerate().skip(1) {
            let last = k == lits.len() - 1;
            if last {
                // the final literal must end the message
                if lit.is_empty() {
                    args.push(rest.to_string());
                    rest = "";
                } else if let Some(v) = rest.strip_suffix(lit) {
                    args.push(v.to_string());
                    rest = "";
                } else {
                    ok = false;
                }
            } else if lit.is_empty() {
                ok = false; // two placeholders in a row cannot be told apart
            } else if let Some(pos) = rest.find(lit) {
                args.push(rest[..pos].to_string());
                rest = &rest[pos + lit.len()..];
            } else {
                ok = false;
            }
            if !ok {
                break;
            }
        }
        if ok && rest.is_empty() && args.len() == lits.len() - 1 {
            // translate nested messages too (e.g. "permission denied: {0}" with a known reason)
            let args: Vec<String> = args.into_iter().map(|a| tr(lang, &a)).collect();
            return Some(fill(column(lang, e), &args));
        }
    }
    None
}

/// Every key in the table (for tests and tooling).
pub fn all() -> &'static [(&'static str, &'static str, &'static str)] {
    TABLE
}

impl crate::Database {
    /// Interface language. Defaults to English until someone chooses one.
    pub fn ui_lang(&self) -> Lang {
        Lang::parse(&self.get_setting("ui_lang").unwrap_or_default())
    }

    /// Saving the language needs no login: it is a display preference, and the login and
    /// first-run screens must be usable in French or Arabic before any account exists.
    pub fn set_ui_lang(&self, lang: Lang) -> crate::Result<()> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('ui_lang', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [lang.code()],
        )?;
        Ok(())
    }
}
