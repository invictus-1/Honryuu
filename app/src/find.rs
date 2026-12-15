//! Search through the sources the user added (honryuu::search). The window gets the results as
//! plain text and a number each: their links stay here, and a source's address is never shown,
//! only its site's name, because it can hold a personal key.

use std::path::Path;
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::Duration;

use honryuu::search::{self, Got};
use honryuu::view::{Command, Source};
use serde_json::{json, Value};
use tauri::State;

use crate::{lock, plain, App, Res};

/// The last search's links, by the number the window has.
static LINKS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The sources as the window sees them.
pub fn sources(home: &Path) -> Value {
    search::load(home).iter().map(|s| json!({ "id": s.id, "on": s.on, "name": search::name(&s.url), "here": matches!(search::place(&s.url), Ok(search::Place::Here(_))) })).collect()
}

#[tauri::command(async)]
pub fn search(app: State<App>, words: String) -> Res<Value> {
    let (tx, rx) = mpsc::channel();
    app.send(Command::Search { words, reply: tx })?;
    let answers = rx.recv_timeout(Duration::from_secs(search::SECONDS + 15)).map_err(|_| "No answer came. Try again.".to_string())??;
    let mut links = lock(&LINKS);
    links.clear();
    let mut out = Vec::new();
    for (name, r) in answers {
        match r {
            Ok(entries) => {
                let rows: Vec<Value> = entries
                    .into_iter()
                    .map(|e| {
                        let n = if e.link.is_empty() {
                            Value::Null
                        } else {
                            links.push(e.link.clone());
                            json!(links.len() - 1)
                        };
                        json!({ "title": e.title, "size": e.size, "date": e.date, "seeders": e.seeders, "n": n, "magnet": e.link.starts_with("magnet:") })
                    })
                    .collect();
                out.push(json!({ "source": name, "results": rows }));
            }
            Err(e) => out.push(json!({ "source": name, "problem": e })),
        }
    }
    Ok(json!(out))
}

/// Adds a result the usual way: a magnet link waits for its files, a .torrent shows them first.
#[tauri::command(async)]
pub fn search_add(app: State<App>, n: usize, title: String) -> Res<Value> {
    let link = lock(&LINKS).get(n).cloned().ok_or("Search again: that result is gone.")?;
    // A source on this PC may take its time: longer than the usual wait for an answer.
    let (tx, rx) = mpsc::channel();
    app.send(Command::SearchGet { link, reply: tx })?;
    let got = rx.recv_timeout(Duration::from_secs(search::SECONDS + 15)).map_err(|_| "No answer came. Try again.".to_string())??;
    match got {
        Got::Magnet(m) => {
            app.ask(|reply| Command::Add { source: Source::Magnet(m), paused: false, in_order: false, prio: vec![], choose: true, labels: vec![], reply }).map_err(|e| plain(&e))?;
            Ok(json!({ "added": true }))
        }
        Got::Torrent(b) => Ok(json!({ "look": app.look_bytes(&title, b) })),
    }
}

#[tauri::command(async)]
pub fn search_source_add(app: State<App>, url: String) -> Res<Value> {
    search::add(&app.home, &url)?;
    Ok(sources(&app.home))
}

#[tauri::command(async)]
pub fn search_source_set(app: State<App>, id: u32, on: bool) -> Res<Value> {
    let mut all = search::load(&app.home);
    all.iter_mut().filter(|s| s.id == id).for_each(|s| s.on = on);
    if !search::save(&app.home, &all) {
        return Err("It couldn't be saved. Is the drive full?".into());
    }
    Ok(sources(&app.home))
}

#[tauri::command(async)]
pub fn search_source_remove(app: State<App>, id: u32) -> Res<Value> {
    let mut all = search::load(&app.home);
    all.retain(|s| s.id != id);
    if !search::save(&app.home, &all) {
        return Err("It couldn't be saved. Is the drive full?".into());
    }
    Ok(sources(&app.home))
}
