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
        assert_eq!(
            trf("{n} of {total} selected · {dur}", &[("n", "2".into()), ("total", "3".into()), ("dur", "00:01:00".into())]),
            "2 de 3 seleccionados · 00:01:00"
        );
        set(Lang::En);
        assert_eq!(trf("{n} clips", &[("n", "3".into())]), "3 clips");
    }

    #[test]
    fn resolves_settings() {
        assert_eq!(resolve("es"), Lang::Es);
        assert_eq!(resolve("en"), Lang::En);
    }

    // ---- every string passed to tr()/trf() in the sources must have a Spanish translation

    /// All the sources that use translations.
    const SOURCES: &[(&str, &str)] = &[
        ("app.rs", include_str!("app.rs")),
        ("capture.rs", include_str!("capture.rs")),
        ("capture_view.rs", include_str!("capture_view.rs")),
        ("devices.rs", include_str!("devices.rs")),
        ("editor_view.rs", include_str!("editor_view.rs")),
        ("events.rs", include_str!("events.rs")),
        ("export.rs", include_str!("export.rs")),
        ("recorder.rs", include_str!("recorder.rs")),
        ("session.rs", include_str!("session.rs")),
        ("timeline.rs", include_str!("timeline.rs")),
        ("ui.rs", include_str!("ui.rs")),
    ];

    /// Read a Rust string literal starting at `s[0] == '"'`; returns (unescaped text, bytes used).
    fn read_literal(s: &str) -> Option<(String, usize)> {
        let mut out = String::new();
        let mut chars = s.char_indices().skip(1);
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => return Some((out, i + 1)),
                '\\' => match chars.next()?.1 {
                    'n' => out.push('\n'),
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '\'' => out.push('\''),
                    other => panic!("unsupported escape \\{other} in a translated string"),
                },
                c => out.push(c),
            }
        }
        None
    }

    /// The strings used with `tr(` and `trf(` in `src`. For `tr(` every literal inside the
    /// parentheses counts (so `tr(if a { "x" } else { "y" })` yields both); for `trf(` only the first.
    fn used_keys(src: &str) -> Vec<String> {
        let mut keys = vec![];
        for call in ["tr(", "trf("] {
            let mut from = 0;
            while let Some(at) = src[from..].find(call) {
                let start = from + at;
                from = start + call.len();
                let prev = src[..start].chars().next_back();
                if prev.map(|c| c.is_alphanumeric() || c == '_').unwrap_or(false) {
                    continue; // e.g. `str(` or `ctr(`
                }
                let body = &src[from..];
                let mut depth = 1;
                let mut i = 0;
                while i < body.len() && depth > 0 {
                    let c = body[i..].chars().next().unwrap();
                    match c {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        '"' => {
                            let (lit, used) = read_literal(&body[i..]).expect("unterminated literal");
                            keys.push(lit);
                            i += used;
                            if call == "trf(" {
                                break;
                            }
                            continue;
                        }
                        _ => {}
                    }
                    i += c.len_utf8();
                }
            }
        }
        keys
    }

    fn placeholders(s: &str) -> Vec<String> {
        let mut v: Vec<String> = s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(n, _)| n.to_string())).collect();
        v.sort();
        v
    }

    #[test]
    fn every_string_in_the_code_has_a_spanish_translation() {
        let mut missing = vec![];
        let mut mismatched = vec![];
        for (file, src) in SOURCES {
            // skip the test code of each file
            let code = src.split("#[cfg(test)]").next().unwrap();
            for key in used_keys(code) {
                match ES.binary_search_by_key(&key.as_str(), |(k, _)| *k) {
                    Err(_) => missing.push(format!("{file}: {key:?}")),
                    Ok(i) if placeholders(&key) != placeholders(ES[i].1) => mismatched.push(format!("{file}: {key:?}")),
                    Ok(_) => {}
                }
            }
        }
        assert!(missing.is_empty(), "UNTRANSLATED:\n  {}", missing.join("\n  "));
        assert!(mismatched.is_empty(), "DIFFERENT PLACEHOLDERS:\n  {}", mismatched.join("\n  "));
    }

    #[test]
    fn the_literal_reader_handles_escapes() {
        assert_eq!(read_literal(r#""a\nb\"c" tail"#), Some(("a\nb\"c".to_string(), 9)));
        assert_eq!(
            used_keys(r#"x(tr("One"), trf("Two {n}", &[("n", 1)]), tr(if a { "Three" } else { "Four" }))"#),
            ["One", "Three", "Four", "Two {n}"]
        );
    }
}
