//! Minimal English/Spanish translations. The strings in the code are English; `i18n_es` translates them.
//!
//! `tr("Text")` returns the translation (or the English text if there is none). `trf` also fills in
//! `{name}` placeholders. The language setting is "auto" (the system language), "en" or "es".

use crate::i18n_es::ES;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Es,
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// The language of the operating system; anything that is not Spanish falls back to English.
pub fn system_language() -> Lang {
    let loc = sys_locale::get_locale().unwrap_or_default().to_lowercase();
    if loc.starts_with("es") {
        Lang::Es
    } else {
        Lang::En
    }
}

/// Turn the stored setting ("auto" | "en" | "es") into a language.
pub fn resolve(setting: &str) -> Lang {
    match setting {
        "en" => Lang::En,
        "es" => Lang::Es,
        _ => system_language(),
    }
}

pub fn set(lang: Lang) {
    CURRENT.store(if lang == Lang::Es { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn current() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == 1 {
        Lang::Es
    } else {
        Lang::En
    }
}

/// Translate a string.
pub fn tr(text: &'static str) -> &'static str {
    if current() == Lang::Es {
        if let Ok(i) = ES.binary_search_by_key(&text, |(k, _)| *k) {
            return ES[i].1;
        }
    }
    text
}

/// Translate a string and replace each `{name}` with its value.
pub fn trf(text: &'static str, args: &[(&str, String)]) -> String {
    let mut out = tr(text).to_string();
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // The language is global state, so the tests that change it must not run at the same time.
    static LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn table_is_sorted_for_binary_search() {
        assert!(ES.windows(2).all(|w| w[0].0 < w[1].0), "ES must be sorted by key");
    }

    #[test]
    fn translates_and_falls_back() {
        let _g = LOCK.lock().unwrap();
        set(Lang::Es);
        assert_eq!(tr("Record"), "Grabar");
        assert_eq!(tr("not in the table"), "not in the table");
        set(Lang::En);
        assert_eq!(tr("Record"), "Record");
    }

    #[test]
    fn fills_placeholders() {
        let _g = LOCK.lock().unwrap();
        set(Lang::Es);
        assert_eq!(trf("Saved: {path}", &[("path", "/a/b.mp4".into())]), "Guardado: /a/b.mp4");
        set(Lang::En);
        assert_eq!(trf("{n} clips", &[("n", "3".into())]), "3 clips");
    }

    #[test]
    fn resolves_settings() {
        assert_eq!(resolve("es"), Lang::Es);
        assert_eq!(resolve("en"), Lang::En);
    }
}
