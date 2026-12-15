//! Feeds with rules, for the window: what the download part shows of them,
//! and the changes the window asks for. Links are never sent to the window:
//! a feed's address can hold a personal key, so it sees only the site's name.

use honryuu::feeds::{Answer, Ask, Board, Rule};
use honryuu::view::Command;
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;

use crate::{lock, App, Res};

fn board_json(b: &Board, running: bool) -> Value {
    let feeds: Vec<Value> = b
        .feeds
        .iter()
        .map(|f| {
            let entries: Vec<Value> = f.entries.iter().map(|e| json!([e.title, e.size, e.date, e.kind, e.page])).collect();
            json!({ "id": f.id, "on": f.on, "host": f.host, "busy": f.busy, "ok": f.last_ok, "said": f.said, "entries": entries })
        })
        .collect();
    let rules: Vec<Value> = b.rules.iter().map(rule_json).collect();
    let found: Vec<Value> = b.found.iter().map(|f| json!({ "n": f.n, "host": f.host, "rule": f.rule, "at": f.at, "title": f.title, "size": f.size, "date": f.date, "kind": f.kind, "state": f.state, "said": f.said })).collect();
    json!({
        "rev": b.rev, "running": running, "on": b.on, "start": b.start, "minutes": b.minutes, "vpn": b.vpn,
        "feeds": feeds, "rules": rules, "found": found,
    })
}

fn rule_json(r: &Rule) -> Value {
    json!({
        "id": r.id, "on": r.on, "name": r.name, "must": r.must, "not": r.must_not, "whole": r.whole, "feeds": r.feeds,
        "min": r.min_mb, "max": r.max_mb, "day": r.per_day, "doubles": r.no_doubles,
    })
}

/// Everything, if it changed since `since`; otherwise only that nothing did.
#[tauri::command]
pub fn feeds_state(app: State<App>, since: u64) -> Value {
    let running = lock(&app.engine).is_some();
    let v = lock(&app.view);
    if v.feeds.rev == since && since != 0 && running {
        return json!({ "same": true });
    }
    board_json(&v.feeds, running)
}

#[derive(Deserialize)]
pub struct RuleIn {
    #[serde(default)]
    id: u32,
    #[serde(default)]
    on: bool,
    #[serde(default)]
    name: String,
    #[serde(default)]
    must: String,
    #[serde(default)]
    not: String,
    #[serde(default)]
    whole: bool,
    #[serde(default)]
    feeds: Vec<u32>,
    #[serde(default)]
    min: u64,
    #[serde(default)]
    max: u64,
    #[serde(default)]
    day: u32,
    #[serde(default)]
    doubles: bool,
}

impl RuleIn {
    fn rule(self) -> Rule {
        // Up to a million GB, and never more feeds than there can be.
        let mb = |v: u64| v.min(1 << 30);
        Rule {
            id: self.id,
            on: self.on,
            name: self.name.chars().take(200).collect(),
            must: self.must.chars().take(600).collect(),
            must_not: self.not.chars().take(600).collect(),
            whole: self.whole,
            feeds: self.feeds.into_iter().take(honryuu::feeds::MOST_FEEDS).collect(),
            min_mb: mb(self.min),
            max_mb: mb(self.max),
            per_day: self.day,
            no_doubles: self.doubles,
            since: 0,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum AskIn {
    Switch { on: bool },
    Start { on: bool },
    Minutes { n: u32 },
    AddFeed { url: String },
    RemoveFeed { id: u32 },
    FeedOn { id: u32, on: bool },
    ReadNow { id: u32 },
    SaveRule { rule: RuleIn },
    RemoveRule { id: u32 },
    Preview { rule: RuleIn },
    Take { n: u64 },
    Skip { n: u64 },
    Clear,
}

/// A change. A preview answers with what the rule would have taken.
#[tauri::command(async)]
pub fn feeds_do(app: State<App>, ask: AskIn) -> Res<Value> {
    let ask = match ask {
        AskIn::Switch { on } => Ask::Switch(on),
        AskIn::Start { on } => Ask::Start(on),
        AskIn::Minutes { n } => Ask::Minutes(n),
        AskIn::AddFeed { url } => {
            if url.len() > 4096 {
                return Err("That address is too long.".into());
            }
            Ask::AddFeed(url)
        }
        AskIn::RemoveFeed { id } => Ask::RemoveFeed(id),
        AskIn::FeedOn { id, on } => Ask::FeedOn(id, on),
        AskIn::ReadNow { id } => Ask::ReadNow(id),
        AskIn::SaveRule { rule } => Ask::SaveRule(rule.rule()),
        AskIn::RemoveRule { id } => Ask::RemoveRule(id),
        AskIn::Preview { rule } => Ask::Preview(rule.rule()),
        AskIn::Take { n } => Ask::Take(n),
        AskIn::Skip { n } => Ask::Skip(n),
        AskIn::Clear => Ask::Clear,
    };
    match app.ask(|reply| Command::Feeds { ask, reply })? {
        Answer::Done => Ok(json!(null)),
        // Without links: what it would take, as plain text.
        Answer::Preview(shown) => Ok(json!(shown.iter().take(1000).map(|s| json!([s.host, s.entry.title, s.entry.size, s.entry.date, s.entry.kind()])).collect::<Vec<_>>())),
    }
}
