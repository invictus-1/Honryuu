//! Finds every text a person can read in the code of the window, the program and the setup, and compares them with
//! the language files: none is missing, none is left over, the places are the same, the forms are complete.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::{keep_language, language, words, LANGUAGE, LANGUAGES};

/// Of a counted text: how many forms the languages have, in the order of LANGUAGES.
const FORMS: [usize; 6] = [2, 2, 3, 1, 1, 1];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().into()
}

fn read(file: &str) -> String {
    fs::read_to_string(root().join(file)).unwrap().replace("\r\n", "\n")
}

/// The string that starts at `s[0] == '"'`, and what comes after it.
fn literal(s: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut c = s.strip_prefix('"')?.char_indices();
    while let Some((i, x)) = c.next() {
        match x {
            '"' => return Some((out, &s[i + 2..])),
            '\\' => match c.next()?.1 {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '0' => out.push('\0'),
                'u' => {
                    let hex: String = c.by_ref().map(|(_, h)| h).skip_while(|h| *h == '{').take_while(|h| *h != '}').collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                // Rust: the text goes on in the next line.
                '\n' => {
                    let rest = c.as_str();
                    let blank = rest.len() - rest.trim_start().len();
                    c.by_ref().take(rest[..blank].chars().count()).for_each(drop);
                }
                other => out.push(other),
            },
            x => out.push(x),
        }
    }
    None
}

/// What follows each call of `name(`, but not of `other_name(`.
fn calls<'a>(code: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("{name}(");
    code.match_indices(&open).filter(|(i, _)| !code[..*i].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.')).map(|(i, _)| &code[i + open.len()..]).collect()
}

/// Every string in Rust code, without comments and tests.
fn strings(code: &str) -> Vec<String> {
    let (mut s, mut out) = (code, Vec::new());
    while let Some(c) = s.chars().next() {
        if s.starts_with("//") {
            s = s.find('\n').map_or("", |i| &s[i..]);
        } else if s.starts_with("#[cfg(test)]\nmod ") && s[..s.find('\n').unwrap() + 200.min(s.len() - 13)].contains(" {\n") {
            s = s.find("\n}\n").map_or("", |i| &s[i + 3..]);
        } else if s.starts_with("r\"") || s.starts_with("r#\"") {
            let end = if s.starts_with("r#") { "\"#" } else { "\"" };
            let from = s.find('"').unwrap() + 1;
            s = &s[from + s[from..].find(end).unwrap() + end.len()..];
        } else if c == '"' {
            let (text, rest) = literal(s).expect("a string without an end");
            out.push(text);
            s = rest;
        } else if c == '\'' {
            // A sign, or only the name of a lifetime.
            let sign = s[1..].starts_with('\\').then(|| s[3..].find('\'').map(|i| i + 4)).flatten();
            let plain = s[1..].chars().next().filter(|x| s[1 + x.len_utf8()..].starts_with('\'')).map(|x| 2 + x.len_utf8());
            s = &s[sign.or(plain).unwrap_or(1)..];
        } else if c.is_alphanumeric() || c == '_' {
            // A whole word at once, so that the r of `for"` isn't taken for a raw string.
            let end = s.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(s.len());
            s = &s[end.max(1)..];
        } else {
            s = &s[c.len_utf8()..];
        }
    }
    out
}

/// Without the names of its places: the code writes `{}` where the language files have `{name}`.
fn bones(text: &str) -> String {
    let (mut out, mut inside) = (String::new(), false);
    for c in plain(text).chars() {
        inside &= c != '}';
        if !inside {
            out.push(c);
        }
        inside |= c == '{';
    }
    out
}

fn plain(key: &str) -> &str {
    key.split("||").next().unwrap()
}

fn places(text: &str) -> BTreeSet<&str> {
    text.split('{').skip(1).filter_map(|p| p.split_once('}')).map(|(n, _)| n).filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_lowercase())).collect()
}

/// The texts of a page: what the scripts give to T, TN and `around`, what stands in the page itself, the names of the waters.
fn page(html: &str, scripts: &[String]) -> (BTreeSet<String>, BTreeSet<String>) {
    let (mut one, mut counted) = (BTreeSet::new(), BTreeSet::new());
    for s in scripts {
        for call in calls(s, "T").into_iter().chain(calls(s, "around")) {
            one.extend(literal(call).map(|(t, _)| t));
        }
        for call in calls(s, "TN") {
            if call.starts_with("n, one") {
                continue; // where it's made
            }
            // The number comes first, and can have commas of its own.
            let mut deep = 0;
            let at = call.find(|c| {
                deep += i32::from("([{".contains(c)) - i32::from(")]}".contains(c));
                c == ',' && deep == 0
            });
            let (_, rest) = literal(call[at.unwrap() + 1..].trim_start()).unwrap_or_else(|| panic!("no text: TN({}", &call[..60.min(call.len())]));
            let (many, _) = literal(rest.trim_start_matches([',', ' '])).unwrap();
            counted.insert(many);
        }
    }
    let html = &html[html.find("<body").unwrap()..];
    let mut bits: Vec<String> = Vec::new();
    for a in ["title=\"", "aria-label=\"", "placeholder=\""] {
        bits.extend(html.split(a).skip(1).map(|x| x.split('"').next().unwrap().to_string()));
    }
    bits.extend(html.split('>').skip(1).map(|x| x.split('<').next().unwrap().trim().to_string()));
    one.extend(bits.into_iter().filter(|t| t != "Honryuu" && t.chars().filter(char::is_ascii_alphabetic).count() > 1));
    for l in read("app/ui/waters.js").split("name: ").skip(1) {
        let Some((name, rest)) = literal(l) else { continue };
        if let Some((says, _)) = rest.strip_prefix(", says: ").and_then(literal) {
            one.extend([name, says]);
        }
    }
    (one, counted)
}

fn scripts(dir: &str) -> Vec<String> {
    let mut all: Vec<_> = fs::read_dir(root().join(dir)).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "js")).collect();
    all.sort();
    all.iter().map(|p| fs::read_to_string(p).unwrap()).collect()
}

fn rust(dirs: &[&str]) -> Vec<(String, String)> {
    let mut all = Vec::new();
    for d in dirs {
        for f in fs::read_dir(root().join(d)).unwrap().flatten() {
            let name = f.file_name().into_string().unwrap();
            if name.ends_with(".rs") && !name.contains("test") {
                all.push((name.clone(), read(&format!("{d}/{name}"))));
            }
        }
    }
    all
}

fn part(l: usize, part: &str) -> Map<String, Value> {
    serde_json::from_str::<Value>(LANGUAGES[l]).unwrap()[part].as_object().unwrap().clone()
}

fn same(part: &str, code: &BTreeSet<String>, wrong: &mut Vec<String>) {
    for l in 0..LANGUAGES.len() {
        let file: BTreeSet<String> = self::part(l, part).keys().cloned().collect();
        wrong.extend(code.difference(&file).map(|t| format!("{} {part}: missing {t:?}", words::TAGS[l + 1])));
        wrong.extend(file.difference(code).map(|t| format!("{} {part}: nobody says {t:?}", words::TAGS[l + 1])));
    }
}

fn none(wrong: Vec<String>) {
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn every_text_of_the_pages_is_there() {
    let mut wrong = Vec::new();
    let (mut one, counted) = page(&read("app/ui/index.html"), &scripts("app/ui"));
    one.extend(counted.iter().cloned());
    assert!(one.len() > 650, "{}", one.len());
    same("words", &one, &mut wrong);
    let (mut one, more) = page(&read("installer/ui/index.html"), &scripts("installer/ui"));
    one.extend(more.iter().cloned());
    // The setup's own windows and messages.
    for (_, code) in rust(&["installer/src"]) {
        for call in calls(&code, "tr").into_iter().chain(calls(&code, "fill")) {
            one.extend(literal(call.trim_start()).map(|(t, _)| t));
        }
    }
    let known = part(0, "setup");
    // What its page gets told in English, and looks up there.
    let said: BTreeSet<String> = rust(&["installer/src"]).iter().flat_map(|(_, c)| strings(c)).map(|t| bones(&t)).collect();
    one.extend(known.keys().filter(|k| said.contains(&bones(k))).cloned());
    same("setup", &one, &mut wrong);
    // A number in it: always all the forms, in words and in the setup.
    for (what, all) in [("words", counted), ("setup", more)] {
        for l in 0..LANGUAGES.len() {
            let file = part(l, what);
            wrong.extend(all.iter().filter(|t| file.get(*t).is_some_and(|v| v.as_array().is_none_or(|f| f.len() != FORMS[l]))).map(|t| format!("{} {what}: forms of {t:?}", words::TAGS[l + 1])));
        }
    }
    none(wrong);
}

#[test]
fn every_text_of_windows_own_windows_is_there() {
    let mut code = BTreeSet::new();
    for (name, text) in rust(&["app/src"]) {
        if name != "words.rs" {
            for call in calls(&text, "tr").into_iter().chain(calls(&text, "fill")) {
                code.extend(literal(call.trim_start()).map(|(t, _)| t));
            }
        }
    }
    let mut wrong = Vec::new();
    // Chosen first and translated then: the texts of the icon's states.
    let whole: BTreeSet<String> = rust(&["app/src"]).iter().flat_map(|(_, c)| strings(c)).collect();
    let known = part(0, "native");
    code.extend(known.keys().filter(|k| whole.contains(*k)).cloned());
    same("native", &code, &mut wrong);
    none(wrong);
}

/// Said in pieces by the code: the whole text, and a piece the code has to have.
const PIECES: [(&str, &str); 18] = [
    ("{n} more files", "{n} more file{}"),
    ("1 more file", "{n} more file{}"),
    ("From your watched folder: {name}. It waits until you've chosen its files.", "From your watched folder: {one}. It waits until you've chosen its files.{harm}"),
    ("From your watched folder: {name}. It waits until you've chosen its files. One file in there can harm your PC if you open it.", " One file in there can harm your PC if you open it."),
    ("From your watched folder: {name}. It waits until you've chosen its files. Some files in there can harm your PC if you open them.", " Some files in there can harm your PC if you open them."),
    ("{n} torrents came from your watched folder. They wait until you've chosen their files.", "{} torrents came from your watched folder. They wait until you've chosen their files.{harm}"),
    ("{n} torrents came from your watched folder. They wait until you've chosen their files. One file in there can harm your PC if you open it.", " One file in there can harm your PC if you open it."),
    ("{n} torrents came from your watched folder. They wait until you've chosen their files. Some files in there can harm your PC if you open them.", " Some files in there can harm your PC if you open them."),
    ("“{text}” isn't a tracker address. It starts with udp://, http:// or https://, and has no spaces.", "“{shown}” isn't a {what} address. It starts with {}, and has no spaces."),
    ("“{text}” isn't a web seed address. It starts with http:// or https://, and has no spaces.", "http:// or https://"),
    ("At most {n} trackers.", "At most {MOST_ADDRESSES} {what}s."),
    ("At most {n} web seeds.", "web seed"),
    ("At most {most} torrents can start past the queue, so that the others get a place too. One waits for its turn.", "One waits for its"),
    ("At most {most} torrents can start past the queue, so that the others get a place too. {n} wait for their turn.", "{waits} wait for their"),
    ("“{name}” finished more than {days} days ago and left the list. Its files stay where they are.", "“{name}” finished more than {days} days ago and left the list. Its files stay where they are.{kept}"),
    ("“{name}” finished more than {days} days ago and left the list. Its files stay where they are. History still has it, to add again.", " History still has {it}, to add again."),
    ("{n} finished torrents left the list. Their files stay where they are.", "{} finished torrents left the list. Their files stay where they are.{kept}"),
    ("{n} finished torrents left the list. Their files stay where they are. History still has them, to add again.", " History still has {it}, to add again."),
];
/// Whole sentences that nobody gets to read in the window: the log for tests, the engine's own commands, a rule's description in
/// Windows, the problem report.
const NOT_SHOWN: [&str; 7] = [
    "Honryuu download part {} starting (process {}). VPN: \"{}\". Only through the VPN: {}.",
    "FAILED: the VPN is there but downloading doesn't work. Trying again every minute.",
    "FAILED: listening on the VPN, but nobody answers. Is the VPN connected to the internet?",
    "The worker only runs inside its box. Start `honryuu-engine run` instead.",
    "The extra firewall lock was seen whole.\n",
    "Keeps Honryuu's download part off wired and Wi-Fi connections.",
    "{HEAD}\r\nNo names of your files or folders, and nothing you typed. {APP} never sends this anywhere.\r\n",
];

/// The program tells its page in English what happened, and the page looks for it among these.
#[test]
fn everything_the_program_tells_the_page_is_there() {
    let mut wrong = Vec::new();
    let code: BTreeSet<String> = rust(&["src", "app/src"]).iter().flat_map(|(_, c)| strings(c)).collect();
    let bare: BTreeSet<String> = code.iter().map(|t| bones(t)).collect();
    let said = part(0, "said");
    same("said", &said.keys().cloned().collect(), &mut wrong); // the same ones in every language
    for k in said.keys().filter(|k| !bare.contains(&bones(k))) {
        match PIECES.iter().find(|(whole, _)| whole == k) {
            Some((_, piece)) if code.contains(*piece) => {}
            _ => wrong.push(format!("said: nobody says {k:?}")),
        }
    }
    // The other way round: whatever reads like a sentence has a translation.
    let known: BTreeSet<String> = ["said", "native", "words"].iter().flat_map(|p| part(0, p).into_iter().map(|(k, _)| bones(&k))).chain(PIECES.iter().map(|(_, piece)| bones(piece))).chain(NOT_SHOWN.iter().map(|t| bones(t))).collect();
    let sentence = |t: &str| t.contains(' ') && t.trim_end().ends_with(['.', '?', '!']) && t.starts_with(|c: char| c.is_ascii_uppercase() || "“{".contains(c)) && t.chars().filter(|c| c.is_ascii_lowercase()).count() > 5;
    wrong.extend(code.iter().filter(|t| sentence(t) && !known.contains(&bones(t)) && !t.contains("{who} turn.")).map(|t| format!("said: missing {t:?}")));
    none(wrong);
}

#[test]
fn places_and_forms_fit() {
    let mut wrong = Vec::new();
    for l in 0..LANGUAGES.len() {
        for p in ["words", "said", "native", "setup"] {
            for (key, v) in part(l, p) {
                let forms: Vec<&str> = v.as_array().map_or_else(|| vec![v.as_str().unwrap()], |a| a.iter().map(|f| f.as_str().unwrap()).collect());
                let mut say = |what: &str| wrong.push(format!("{} {p}: {what} {key:?}", words::TAGS[l + 1]));
                if v.is_array() && forms.len() != FORMS[l] {
                    say("forms of");
                }
                let want = places(plain(&key));
                for f in &forms {
                    // "1 Datei": the form for one can do without the number.
                    let mut less = want.clone();
                    less.remove("n");
                    if places(f) != want && !(forms.len() > 1 && places(f) == less) {
                        say("places in");
                    }
                    if f.trim() != *f || f.is_empty() || f.contains("||") || f.contains("  ") && !key.contains("  ") {
                        say("spaces or a hint in");
                    }
                }
                // For the forms Windows' own windows can't choose between.
                if p == "native" && v.is_array() {
                    say("only the pages count, not");
                }
            }
        }
    }
    none(wrong);
}

/// The same English word is the same word everywhere, also in the page, the program and the setup.
#[test]
fn one_text_has_one_translation() {
    let mut wrong = Vec::new();
    for l in 0..LANGUAGES.len() {
        let mut seen: BTreeMap<String, Value> = BTreeMap::new();
        for p in ["words", "said", "native", "setup"] {
            for (key, v) in part(l, p) {
                if let Some(other) = seen.insert(key.clone(), v.clone()).filter(|o| *o != v) {
                    wrong.push(format!("{}: {key:?} is {other} and {v}", words::TAGS[l + 1]));
                }
            }
        }
    }
    none(wrong);
}

#[test]
fn the_choice_is_kept_and_a_damaged_one_is_windows_own() {
    let home = std::env::temp_dir().join(format!("honryuu-language-{}", std::process::id()));
    fs::create_dir_all(&home).unwrap();
    assert_eq!(language(&home), "");
    for l in words::TAGS {
        keep_language(&home, l).unwrap();
        assert_eq!(language(&home), l);
    }
    keep_language(&home, "").unwrap();
    assert!(!home.join(LANGUAGE).exists());
    keep_language(&home, "").unwrap();
    for bad in [&b"xx"[..], b"", b"\xff\xfe\x00", b"de de", b"DEUTSCH"] {
        fs::write(home.join(LANGUAGE), bad).unwrap();
        assert_eq!(language(&home), "", "{bad:?}");
    }
    fs::write(home.join(LANGUAGE), "ru\r\n").unwrap();
    assert_eq!(language(&home), "ru");
    fs::remove_dir_all(&home).unwrap();
}

/// Strings are found the way the tests above need it.
#[test]
fn strings_are_found() {
    let code = "let a = \"One\\u{2026} \\\n        two\"; // \"no\"\nlet b = '\"'; let c: &'static str = r\"no\"; f(\"{}: \\\"x\\\"\");\n#[cfg(test)]\nmod tests {\n    \"no\"\n}\nlet d = b'\\''; for x in \"yes\" {}";
    assert_eq!(strings(code), ["One… two", "{}: \"x\"", "yes"]);
    assert_eq!(bones("{name}: {n} files||a hint"), "{}: {} files");
    assert_eq!(places("{a} and {b}, not { c }"), ["a", "b"].into());
}
