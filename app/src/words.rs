//! What Honryuu says, in the language of whoever reads it. The English text is the key; one that's missing stays
//! English. `app/lang/*.json` hold the rest, in four parts: "words" for the page, "said" for what the program tells the
//! page (it does so in English, and the page puts it into the language: `S` in words.js), "native" for Windows' own
//! windows, menus and the icon, and "setup". In a key, `{n}` is a place to fill, and what follows `||` is a hint that
//! nobody sees. `words_test.rs` finds every text and checks them all.
//!
//! The setup uses this file too, with its own part.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::OnceLock;

use serde_json::{json, Map, Value};

/// English first. In the order of `crate::LANGUAGES`, the texts, which has none for English.
pub const TAGS: [&str; 7] = ["en", "de", "es", "ru", "zh", "ja", "ko"];
static NOW: AtomicUsize = AtomicUsize::new(0);

/// `de`, `de-AT` or `zh_Hans_CN`. English for one that Honryuu doesn't speak.
#[cfg(test)]
pub fn from_tag(tag: &str) -> usize {
    let first = tag.split(['-', '_', '.']).next().unwrap_or("");
    TAGS.iter().position(|t| t.eq_ignore_ascii_case(first)).unwrap_or(0)
}

fn from_id(id: u16) -> usize {
    // The lower ten bits are the language, the others where it's spoken.
    match id & 0x3ff {
        0x07 => 1,
        0x0a => 2,
        0x19 => 3,
        0x04 => 4,
        0x11 => 5,
        0x12 => 6,
        _ => 0,
    }
}

/// The language that was chosen, or else the one Windows itself is shown in.
pub fn speak(chosen: &str) {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // The tests look for English texts, whatever this PC speaks.
    let system = || if cfg!(feature = "testing") { 0 } else { from_id(unsafe { GetUserDefaultUILanguage() }) };
    NOW.store(TAGS.iter().position(|t| *t == chosen).unwrap_or_else(system), Relaxed);
}

pub fn now() -> usize {
    NOW.load(Relaxed)
}

fn all(l: usize) -> Map<String, Value> {
    if l == 0 { Map::new() } else { serde_json::from_str(crate::LANGUAGES[l - 1]).unwrap_or_default() }
}

/// What is shown of a key in English.
fn plain(key: &str) -> &str {
    key.split_once("||").map_or(key, |(text, _)| text)
}

pub fn tr(key: &'static str) -> &'static str {
    tr_in(now(), key)
}

fn tr_in(l: usize, key: &'static str) -> &'static str {
    // Each read once, when its language is first used, and then kept.
    static TABLES: [OnceLock<HashMap<String, String>>; TAGS.len()] = [const { OnceLock::new() }; TAGS.len()];
    let table = TABLES[l].get_or_init(|| {
        let part = all(l).remove(crate::PART).unwrap_or_default();
        part.as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()
    });
    table.get(key).map_or_else(|| plain(key), |t| t.as_str())
}

/// Fills the one place of a text.
#[allow(dead_code)]
pub fn fill(key: &'static str, place: &str, with: &str) -> String {
    tr(key).replace(&format!("{{{place}}}"), with)
}

/// What stands in the page's words-now.js: the language and its texts, and what was chosen in the settings.
pub fn page(chosen: &str, words: &str, said: &str) -> Vec<u8> {
    let mut a = all(now());
    let v = json!({ "lang": TAGS[now()], "choice": chosen, "words": a.remove(words), "said": a.remove(said) });
    format!("window.WORDS = {v};\n").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_found() {
        for (tag, l) in [("de-AT", "de"), ("zh-TW", "zh"), ("zh_Hans_CN", "zh"), ("KO", "ko"), ("en-GB", "en"), ("pt-BR", "en"), ("", "en"), ("deu", "en")] {
            assert_eq!(TAGS[from_tag(tag)], l, "{tag}");
        }
        for (id, l) in [(0x0409, "en"), (0x0c07, "de"), (0x080a, "es"), (0x0419, "ru"), (0x0804, "zh"), (0x0404, "zh"), (0x0411, "ja"), (0x0412, "ko"), (0x0416, "en")] {
            assert_eq!(TAGS[from_id(id)], l);
        }
    }

    #[test]
    fn a_text_in_every_language() {
        for l in 1..TAGS.len() {
            // In the app's part and in the setup's: both use this file.
            assert_ne!(tr_in(l, "Open Honryuu"), "Open Honryuu");
            assert_eq!(tr_in(l, "Nobody has||this one"), "Nobody has");
        }
        assert_eq!(tr_in(0, "{amount}/s||a speed"), "{amount}/s");
        if crate::PART == "native" {
            assert_eq!(tr_in(3, "{amount}/s||a speed"), "{amount}/с");
        }
    }
}
