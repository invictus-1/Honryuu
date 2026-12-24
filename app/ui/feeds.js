// SPDX-License-Identifier: GPL-3.0-or-later
// Feeds with rules, in Settings. The boxed download part reads the feeds,
// through the VPN only; this page never opens anything from a feed. It gets no
// links at all, only the sites' names, and every text from a feed is put in as
// text, never as HTML. Uses the helpers in app.js.
"use strict";

let feedsNow = null, feedsTimer = 0, feedsRowDraw = null;
const feedsDo = ask => invoke("feeds_do", { ask });
const FEED_KIND = { m: T("Magnet link"), t: ".torrent", "": T("No magnet or .torrent link") };

async function feedsState() {
  const s = await invoke("feeds_state", { since: feedsNow?.rev || 0 });
  if (!s.same) feedsNow = s;
  return !s.same;
}
const feedDate = t => t > 0 ? new Date(t * 1000).toLocaleString(LOCALE, { day: "numeric", month: "short", year: "numeric", hour: "numeric", minute: "2-digit" }) : T("no date");
const feedAgo = t => { const s = Date.now() / 1000 - t; return s < 90 ? T("Read just now") : s < 5400 ? TN(Math.round(s / 60), "Read 1 minute ago", "Read {n} minutes ago") : s < 129600 ? TN(Math.round(s / 3600), "Read 1 hour ago", "Read {n} hours ago") : T("Read on {date}", { date: feedDate(t) }); };
const feedSize = n => n > 0 ? bytes(n) : T("size unknown");
/** What a feed's entry says, as plain text: size, date, and what kind of link. */
const feedWhat = (size, date, kind) => [feedSize(size), feedDate(date), FEED_KIND[kind] ?? FEED_KIND[""]].join(" · ");

function feedsSays(s) {
  if (!s.running) return ["red", T("The download part isn't running. Feeds are read only while it runs.")];
  if (!s.on) return ["", T("Off. Nothing is read.")];
  if (s.vpn === "unguarded") return ["red", T("Not read: “Only download through a VPN” is off. Feeds are read only through your VPN.")];
  if (s.vpn === "direct") return ["", TN(s.minutes, "Read every minute.", "Read every {n} minutes.")];
  if (s.vpn === "offline") return ["red", T("Not read now: there's no internet connection.")];
  if (s.vpn !== "up") return ["red", T("Not read now: your VPN isn't connected. Without it, no feed is read.")];
  return ["", TN(s.minutes, "Read every minute, through your VPN.", "Read every {n} minutes, through your VPN.")];
}

/** The part in Settings. */
function feedsRow() {
  const b = h("button.switch", { role: "switch", "aria-label": T("Read feeds"), "aria-checked": "false", disabled: true });
  const note = h("small"), all = h("div", {}, h("div.set", {}, h("span", {}, T("Read feeds"), h("small", {}, T("Torrents from the feeds of sites you choose, picked by your rules.")), note), h("div.put", {}, b)),
    set(T("Feeds and rules"), null, h("button.plain", { onclick: () => showFeeds() }, T("Show"))));
  const draw = () => {
    const s = feedsNow;
    b.disabled = !s?.running;
    b.setAttribute("aria-checked", String(!!s?.on));
    const wait = s ? s.found.filter(f => f.state === "waiting").length : 0;
    note.textContent = s ? sentences(feedsSays(s)[1], wait && TN(wait, "1 find waits for your OK.", "{n} finds wait for your OK.")) : "";
  };
  b.addEventListener("click", async () => {
    b.disabled = true;
    try { await feedsDo({ do: "switch", on: !feedsNow.on }); await feedsState(); } catch (e) { bad(e); }
    draw();
  });
  feedsRowDraw = draw;
  feedsState().then(draw, bad);
  return all;
}

/** Feeds, rules and what they found. Stays current while it's open. */
function showFeeds() {
  const status = h("p"), found = h("div.feedlist"), feeds = h("div.feedlist"), rules = h("div.feedlist");
  const open = new Set();
  const url = h("input.field.wide", { type: "text", placeholder: "https://…", "aria-label": T("Address of a feed"), spellcheck: false, autocomplete: "off" });
  const wrong = h("p.wrong");
  const onOff = h("button.switch", { role: "switch", "aria-label": T("Read feeds") }), start = h("button.switch", { role: "switch", "aria-label": T("Start what rules find at once") });
  const minutes = h("input.field", { type: "number", min: 15, max: 1440, "aria-label": T("Minutes between readings") });
  const busy = async (what, el) => {
    if (el) el.disabled = true;
    try { await feedsDo(what); await feedsState(); draw(); return true; } catch (e) { bad(e); return false; } finally { if (el) el.disabled = false; }
  };
  onOff.addEventListener("click", () => busy({ do: "switch", on: !feedsNow.on }, onOff));
  start.addEventListener("click", () => busy({ do: "start", on: !feedsNow.start }, start));
  minutes.addEventListener("change", () => busy({ do: "minutes", n: Math.max(15, Math.min(1440, Math.round(Number(minutes.value) || 30))) }));
  const add = async () => {
    wrong.textContent = "";
    if (!url.value.trim()) return;
    try { await feedsDo({ do: "add_feed", url: url.value.trim() }); url.value = ""; await feedsState(); draw(); } catch (e) { wrong.textContent = S(e); }
  };
  url.addEventListener("keydown", ev => { if (ev.key === "Enter") { ev.preventDefault(); add(); } });

  const draw = () => {
    const s = feedsNow;
    if (!s) return;
    const [kind, says] = feedsSays(s);
    status.className = kind === "red" ? "feedsay red" : "feedsay";
    status.textContent = says;
    for (const b of [onOff, start, minutes, url]) b.disabled = !s.running;
    onOff.setAttribute("aria-checked", String(s.on));
    start.setAttribute("aria-checked", String(s.start));
    if (document.activeElement !== minutes) minutes.value = s.minutes;

    found.replaceChildren(...s.found.map(f => h("div.feeditem" + (f.state === "failed" ? ".failed" : ""), {},
      h("div.words", {}, h("b", {}, f.title || T("No title")), h("span", {}, [feedWhat(f.size, f.date, f.kind), f.host, f.rule && T("rule “{rule}”", { rule: f.rule })].filter(Boolean).join(" · ")),
        f.state === "failed" && h("span.why", {}, S(f.said)), f.state === "adding" && h("span", {}, T("Being added…"))),
      h("div.put", {},
        f.state === "waiting" && h("button.go", { onclick: ev => busy({ do: "take", n: f.n }, ev.currentTarget), disabled: !s.running }, T("Add")),
        f.state !== "adding" && h("button.plain", { onclick: ev => busy({ do: "skip", n: f.n }, ev.currentTarget), disabled: !s.running }, T("Skip"))))));
    if (!s.found.length) found.append(h("p.hint", {}, s.start ? T("What your rules find starts by itself and shows up in your list.") : T("Nothing waits. What your rules find waits here for your OK.")));
    if (s.found.some(f => f.state === "failed")) found.append(h("div.acts", {}, h("button.plain", { onclick: ev => busy({ do: "clear" }, ev.currentTarget) }, T("Clear the ones that failed"))));

    feeds.replaceChildren(...s.feeds.map(f => {
      const sw = h("button.switch", { role: "switch", "aria-label": T("Read {name}||a switch: read this feed", { name: f.host }), "aria-checked": String(f.on), disabled: !s.running, onclick: ev => busy({ do: "feed_on", id: f.id, on: !f.on }, ev.currentTarget) });
      const seen = open.has(f.id), line = f.busy ? T("Being read…") : f.said ? S(f.said) : f.ok ? `${feedAgo(f.ok)} · ${TN(f.entries.length, "1 entry", "{n} entries")}` : f.on ? T("Not read yet.") : T("Off.");
      return h("div.feeditem" + (f.said && !f.busy ? ".failed" : ""), {},
        h("div.words", {}, h("b", {}, f.host), h("span" + (f.said && !f.busy ? ".why" : ""), {}, line),
          h("div.acts", {},
            f.entries.length > 0 && h("button.plain", { "aria-expanded": String(seen), onclick: () => { seen ? open.delete(f.id) : open.add(f.id); draw(); } }, seen ? T("Hide entries") : T("Entries")),
            h("button.plain", { disabled: !s.running || !s.on || !f.on || f.busy, onclick: ev => busy({ do: "read_now", id: f.id }, ev.currentTarget) }, T("Read now")),
            h("button.plain", { disabled: !s.running, onclick: ev => busy({ do: "remove_feed", id: f.id }, ev.currentTarget) }, T("Remove"))),
          seen && h("div.entries", {}, f.entries.map(([title, size, date, kind, page]) => h("div.entry", {}, h("b", {}, title || T("No title")), h("span", {}, feedWhat(size, date, kind)), page && h("span.weblink", {}, page))))),
        h("div.put", {}, sw));
    }));
    if (!s.feeds.length) feeds.append(h("p.hint", {}, T("No feed yet. Add one by its address below.")));

    rules.replaceChildren(...s.rules.map(r => {
      const sw = h("button.switch", { role: "switch", "aria-label": T("Rule {name}", { name: r.name || r.must }), "aria-checked": String(r.on), disabled: !s.running, onclick: ev => busy({ do: "save_rule", rule: { ...r, on: !r.on } }, ev.currentTarget) });
      return h("div.feeditem", {},
        h("div.words", {}, h("b", {}, r.name || r.must || T("Everything")), h("span", {}, ruleSays(r, s)),
          h("div.acts", {}, h("button.plain", { disabled: !s.running, onclick: () => editRule(r) }, T("Change")), h("button.plain", { disabled: !s.running, onclick: ev => busy({ do: "remove_rule", id: r.id }, ev.currentTarget) }, T("Remove")))),
        h("div.put", {}, sw));
    }));
    if (!s.rules.length) rules.append(h("p.hint", {}, T("No rule yet. Without one, nothing is taken.")));
  };

  const { close } = box(close => [
    h("h2", {}, T("Feeds")),
    status,
    h("div.inside.sets", {},
      set(T("Read feeds"), light.none ? T("Only https addresses. Only magnet links and https .torrent links are used; other links are shown as text and never opened.") : T("Only https addresses, only through your VPN. Only magnet links and https .torrent links are used; other links are shown as text and never opened."), onOff),
      set(T("Start what rules find at once"), T("Off: it waits below for your OK. Either way, one with a file that can run something waits until you've chosen its files."), start),
      set(T("Read every"), T("At least 15 minutes."), minutes, T("minutes||behind a number to fill in")),
      h("h3", {}, T("Found by feeds")), found,
      h("h3", {}, T("Feeds")), feeds,
      h("div.addfeed", {}, url, h("button.plain", { onclick: add }, T("Add"))), wrong,
      h("p.hint", {}, T("An address can hold a personal key. Honryuu keeps it only in its settings file and shows only the site's name.")),
      h("h3", {}, T("Rules")), rules,
      h("div.acts", {}, h("button.plain", { disabled: !feedsNow?.running, onclick: () => editRule(null) }, T("New rule")))),
    h("footer", {}, h("span.left"), h("button.go", { onclick: close }, T("Done"))),
  ], { wide: true, onclose: () => { clearInterval(feedsTimer); feedsRowDraw?.(); } });
  clearInterval(feedsTimer);
  feedsTimer = setInterval(() => feedsState().then(changed => { if (changed) draw(); }).catch(() => {}), 1500);
  feedsState().then(draw, bad);
  draw();
  return close;
}

/** A rule in words. */
function ruleSays(r, s) {
  const out = [];
  out.push(!r.must ? T("Every title") : r.whole ? T("Words: {words}", { words: r.must }) : T("Letters: {words}", { words: r.must }));
  if (r.not) out.push(T("not: {words}", { words: r.not }));
  if (r.min || r.max) out.push(r.max ? `${r.min || 0}–${r.max} ${UNITS[1]}` : T("from {size}", { size: `${r.min} ${UNITS[1]}` }));
  out.push(r.feeds.length ? r.feeds.map(id => s.feeds.find(f => f.id === id)?.host).filter(Boolean).join(LIST) || T("no feed") : T("all feeds"));
  out.push(T("at most {n} a day", { n: r.day }));
  if (r.doubles) out.push(T("no doubles"));
  if (!r.on) out.push(T("off||a rule"));
  return out.join(" · ");
}

/** A rule, with what it would have taken from what the feeds have now. */
function editRule(old) {
  const s = feedsNow, r = old ? { ...old, feeds: [...old.feeds] } : { id: 0, on: false, name: "", must: "", not: "", whole: true, feeds: [], min: 0, max: 0, day: 5, doubles: true };
  const text = (k, label, hint) => {
    const i = h("input.field.wide", { type: "text", value: r[k], "aria-label": label, spellcheck: false, autocomplete: "off" });
    i.addEventListener("input", () => { r[k] = i.value; soon(); });
    return h("div.ruleline", {}, h("span", {}, label, hint && h("small", {}, hint)), i);
  };
  const num = (k, max, min = 0) => {
    const i = h("input.field", { type: "number", min, max, value: r[k], "aria-label": k === "day" ? T("At most a day") : k === "min" ? T("Smallest size in MB") : T("Largest size in MB") });
    i.addEventListener("input", () => { r[k] = Math.max(min, Math.min(max, Math.round(Number(i.value) || 0))); soon(); });
    return i;
  };
  const tick = (k, label) => {
    const b = h("button.switch", { role: "switch", "aria-label": label, "aria-checked": String(r[k]) });
    b.addEventListener("click", () => { r[k] = !r[k]; b.setAttribute("aria-checked", r[k]); soon(); });
    return b;
  };
  const which = h("div.feedpick", {}, s.feeds.map(f => h("label.check", {}, h("input", { type: "checkbox", checked: r.feeds.includes(f.id), onchange: ev => { r.feeds = ev.target.checked ? [...r.feeds, f.id] : r.feeds.filter(x => x !== f.id); soon(); } }), h("span", {}, f.host))));
  const preview = h("div.feedlist.preview"), sum = h("p.hint"), wrong = h("p.wrong");
  let timer = 0, asked = 0;
  const soon = () => { clearTimeout(timer); timer = setTimeout(look, 300); };
  const look = async () => {
    const n = ++asked;
    let list;
    try { list = await feedsDo({ do: "preview", rule: r }); } catch (e) { if (n === asked) wrong.textContent = S(e); return; }
    if (n !== asked) return;
    wrong.textContent = "";
    sum.textContent = list.length > r.day ? TN(list.length, "From what the feeds have now, it would have taken this one; at most {day} a day, the first ones first:", "From what the feeds have now, it would have taken these {n}; at most {day} a day, the first ones first:", { day: r.day }) : list.length ? TN(list.length, "From what the feeds have now, it would have taken this one:", "From what the feeds have now, it would have taken these {n}:") : T("From what the feeds have now, it would take nothing.");
    preview.replaceChildren(...list.slice(0, 200).map(([host, title, size, date, kind]) => h("div.entry", {}, h("b", {}, title || T("No title")), h("span", {}, `${feedWhat(size, date, kind)} · ${host}`))));
  };
  const save = async on => {
    try { await feedsDo({ do: "save_rule", rule: { ...r, on } }); await feedsState(); close(); } catch (e) { wrong.textContent = S(e); }
  };
  const { close } = box(() => [
    h("h2", {}, old ? T("Change the rule") : T("New rule")),
    h("p", {}, T("Before you switch it on, you see what it would have taken. Once on, it takes only what's newer than that moment.")),
    h("div.inside.sets", {},
      text("name", T("Name"), T("Only for you.")),
      text("must", T("Must contain"), T("All of these words, in any order.")),
      text("not", T("Must not contain"), T("None of these words.")),
      set(T("Whole words only"), T("Off: “cat” is also found in “catalog”."), tick("whole", T("Whole words only"))),
      set(T("From these feeds"), r.feeds.length ? null : T("None ticked: all of them.")), which,
      set(T("Size"), T("0 means no limit. Entries that don't say their size are left out when there is a limit."), num("min", 1 << 30), T("to||between two numbers or times"), num("max", 1 << 30), UNITS[1]),
      set(T("At most a day"), T("Never more than 50."), num("day", 50, 1)),
      set(T("No doubles"), T("Not the same torrent twice, and not one with the same title as one taken before."), tick("doubles", T("No doubles"))),
      h("h3", {}, T("What it would have taken")), sum, preview, wrong),
    h("footer", {}, h("span.left"), h("button.plain", { onclick: () => close() }, T("Cancel")), h("button.plain", { onclick: () => save(old ? old.on : false) }, old?.on ? T("Save") : T("Save, still off")), !old?.on && h("button.go", { onclick: () => save(true) }, T("Save and switch on"))),
  ], { wide: true });
  look();
}
