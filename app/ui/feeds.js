// SPDX-License-Identifier: GPL-3.0-or-later
// Feeds with rules, in Settings. The boxed download part reads the feeds,
// through the VPN only; this page never opens anything from a feed. It gets no
// links at all, only the sites' names, and every text from a feed is put in as
// text, never as HTML. Uses the helpers in app.js.
"use strict";

let feedsNow = null, feedsTimer = 0, feedsRowDraw = null;
const feedsDo = ask => invoke("feeds_do", { ask });
const FEED_KIND = { m: "Magnet link", t: ".torrent", "": "No magnet or .torrent link" };

async function feedsState() {
  const s = await invoke("feeds_state", { since: feedsNow?.rev || 0 });
  if (!s.same) feedsNow = s;
  return !s.same;
}
const feedDate = t => t > 0 ? new Date(t * 1000).toLocaleString([], { day: "numeric", month: "short", year: "numeric", hour: "numeric", minute: "2-digit" }) : "no date";
const feedAgo = t => { const s = Date.now() / 1000 - t; return s < 90 ? "just now" : s < 5400 ? `${Math.round(s / 60)} minutes ago` : s < 129600 ? `${Math.round(s / 3600)} hours ago` : feedDate(t); };
const feedSize = n => n > 0 ? bytes(n) : "size unknown";
/** What a feed's entry says, as plain text: size, date, and what kind of link. */
const feedWhat = (size, date, kind) => [feedSize(size), feedDate(date), FEED_KIND[kind] ?? FEED_KIND[""]].join(" · ");

function feedsSays(s) {
  if (!s.running) return ["red", "The download part isn't running. Feeds are read only while it runs."];
  if (!s.on) return ["", "Off. Nothing is read."];
  if (s.vpn === "unguarded") return ["red", "Not read: “Only download through a VPN” is off. Feeds are read only through your VPN."];
  if (s.vpn === "direct") return ["", `Read every ${s.minutes} minutes.`];
  if (s.vpn === "offline") return ["red", "Not read now: there's no internet connection."];
  if (s.vpn !== "up") return ["red", "Not read now: your VPN isn't connected. Without it, no feed is read."];
  return ["", `Read every ${s.minutes} minutes, through your VPN.`];
}

/** The part in Settings. */
function feedsRow() {
  const b = h("button.switch", { role: "switch", "aria-label": "Read feeds", "aria-checked": "false", disabled: true });
  const note = h("small"), all = h("div", {}, h("div.set", {}, h("span", {}, "Read feeds", h("small", {}, "Torrents from the feeds of sites you choose, picked by your rules."), note), h("div.put", {}, b)),
    set("Feeds and rules", null, h("button.plain", { onclick: () => showFeeds() }, "Show")));
  const draw = () => {
    const s = feedsNow;
    b.disabled = !s?.running;
    b.setAttribute("aria-checked", String(!!s?.on));
    note.textContent = s ? feedsSays(s)[1] + (s.found.some(f => f.state === "waiting") ? ` ${count(s.found.filter(f => f.state === "waiting").length, "find waits", "finds wait")} for your OK.` : "") : "";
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
  const url = h("input.field.wide", { type: "text", placeholder: "https://…", "aria-label": "Address of a feed", spellcheck: false, autocomplete: "off" });
  const wrong = h("p.wrong");
  const onOff = h("button.switch", { role: "switch", "aria-label": "Read feeds" }), start = h("button.switch", { role: "switch", "aria-label": "Start what rules find at once" });
  const minutes = h("input.field", { type: "number", min: 15, max: 1440, "aria-label": "Minutes between readings" });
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
    try { await feedsDo({ do: "add_feed", url: url.value.trim() }); url.value = ""; await feedsState(); draw(); } catch (e) { wrong.textContent = String(e); }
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
      h("div.words", {}, h("b", {}, f.title || "No title"), h("span", {}, [feedWhat(f.size, f.date, f.kind), f.host, f.rule && `rule “${f.rule}”`].filter(Boolean).join(" · ")),
        f.state === "failed" && h("span.why", {}, f.said), f.state === "adding" && h("span", {}, "Being added…")),
      h("div.put", {},
        f.state === "waiting" && h("button.go", { onclick: ev => busy({ do: "take", n: f.n }, ev.currentTarget), disabled: !s.running }, "Add"),
        f.state !== "adding" && h("button.plain", { onclick: ev => busy({ do: "skip", n: f.n }, ev.currentTarget), disabled: !s.running }, "Skip")))));
    if (!s.found.length) found.append(h("p.hint", {}, s.start ? "What your rules find starts by itself and shows up in your list." : "Nothing waits. What your rules find waits here for your OK."));
    if (s.found.some(f => f.state === "failed")) found.append(h("div.acts", {}, h("button.plain", { onclick: ev => busy({ do: "clear" }, ev.currentTarget) }, "Clear the ones that failed")));

    feeds.replaceChildren(...s.feeds.map(f => {
      const sw = h("button.switch", { role: "switch", "aria-label": `Read ${f.host}`, "aria-checked": String(f.on), disabled: !s.running, onclick: ev => busy({ do: "feed_on", id: f.id, on: !f.on }, ev.currentTarget) });
      const seen = open.has(f.id), line = f.busy ? "Being read…" : f.said ? f.said : f.ok ? `Read ${feedAgo(f.ok)} · ${count(f.entries.length, "entry", "entries")}` : f.on ? "Not read yet." : "Off.";
      return h("div.feeditem" + (f.said && !f.busy ? ".failed" : ""), {},
        h("div.words", {}, h("b", {}, f.host), h("span" + (f.said && !f.busy ? ".why" : ""), {}, line),
          h("div.acts", {},
            f.entries.length > 0 && h("button.plain", { "aria-expanded": String(seen), onclick: () => { seen ? open.delete(f.id) : open.add(f.id); draw(); } }, seen ? "Hide entries" : "Entries"),
            h("button.plain", { disabled: !s.running || !s.on || !f.on || f.busy, onclick: ev => busy({ do: "read_now", id: f.id }, ev.currentTarget) }, "Read now"),
            h("button.plain", { disabled: !s.running, onclick: ev => busy({ do: "remove_feed", id: f.id }, ev.currentTarget) }, "Remove")),
          seen && h("div.entries", {}, f.entries.map(([title, size, date, kind, page]) => h("div.entry", {}, h("b", {}, title || "No title"), h("span", {}, feedWhat(size, date, kind)), page && h("span.weblink", {}, page))))),
        h("div.put", {}, sw));
    }));
    if (!s.feeds.length) feeds.append(h("p.hint", {}, "No feed yet. Add one by its address below."));

    rules.replaceChildren(...s.rules.map(r => {
      const sw = h("button.switch", { role: "switch", "aria-label": `Rule ${r.name || r.must}`, "aria-checked": String(r.on), disabled: !s.running, onclick: ev => busy({ do: "save_rule", rule: { ...r, on: !r.on } }, ev.currentTarget) });
      return h("div.feeditem", {},
        h("div.words", {}, h("b", {}, r.name || r.must || "Everything"), h("span", {}, ruleSays(r, s)),
          h("div.acts", {}, h("button.plain", { disabled: !s.running, onclick: () => editRule(r) }, "Change"), h("button.plain", { disabled: !s.running, onclick: ev => busy({ do: "remove_rule", id: r.id }, ev.currentTarget) }, "Remove"))),
        h("div.put", {}, sw));
    }));
    if (!s.rules.length) rules.append(h("p.hint", {}, "No rule yet. Without one, nothing is taken."));
  };

  const { close } = box(close => [
    h("h2", {}, "Feeds"),
    status,
    h("div.inside.sets", {},
      set("Read feeds", "Only https addresses" + (light.none ? "" : ", only through your VPN") + ". Only magnet links and https .torrent links are used; other links are shown as text and never opened.", onOff),
      set("Start what rules find at once", "Off: it waits below for your OK. Either way, one with a file that can run something waits until you've chosen its files.", start),
      set("Read every", "At least 15 minutes.", minutes, "minutes"),
      h("h3", {}, "Found by feeds"), found,
      h("h3", {}, "Feeds"), feeds,
      h("div.addfeed", {}, url, h("button.plain", { onclick: add }, "Add")), wrong,
      h("p.hint", {}, "An address can hold a personal key. Honryuu keeps it only in its settings file and shows only the site's name."),
      h("h3", {}, "Rules"), rules,
      h("div.acts", {}, h("button.plain", { disabled: !feedsNow?.running, onclick: () => editRule(null) }, "New rule"))),
    h("footer", {}, h("span.left"), h("button.go", { onclick: close }, "Done")),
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
  out.push(r.must ? `${r.whole ? "Words" : "Letters"}: ${r.must}` : "Every title");
  if (r.not) out.push(`not: ${r.not}`);
  if (r.min || r.max) out.push(r.max ? `${r.min || 0}–${r.max} MB` : `from ${r.min} MB`);
  out.push(r.feeds.length ? r.feeds.map(id => s.feeds.find(f => f.id === id)?.host).filter(Boolean).join(", ") || "no feed" : "all feeds");
  out.push(`at most ${r.day} a day`);
  if (r.doubles) out.push("no doubles");
  if (!r.on) out.push("off");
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
    const i = h("input.field", { type: "number", min, max, value: r[k], "aria-label": k === "day" ? "At most a day" : k === "min" ? "Smallest size in MB" : "Largest size in MB" });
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
    try { list = await feedsDo({ do: "preview", rule: r }); } catch (e) { if (n === asked) wrong.textContent = String(e); return; }
    if (n !== asked) return;
    wrong.textContent = "";
    sum.textContent = list.length ? `From what the feeds have now, it would have taken ${list.length === 1 ? "this one" : `these ${list.length.toLocaleString()}`}${list.length > r.day ? `; at most ${r.day} a day, the first ones first` : ""}:` : "From what the feeds have now, it would take nothing.";
    preview.replaceChildren(...list.slice(0, 200).map(([host, title, size, date, kind]) => h("div.entry", {}, h("b", {}, title || "No title"), h("span", {}, `${feedWhat(size, date, kind)} · ${host}`))));
  };
  const save = async on => {
    try { await feedsDo({ do: "save_rule", rule: { ...r, on } }); await feedsState(); close(); } catch (e) { wrong.textContent = String(e); }
  };
  const { close } = box(() => [
    h("h2", {}, old ? "Change the rule" : "New rule"),
    h("p", {}, "Before you switch it on, you see what it would have taken. Once on, it takes only what's newer than that moment."),
    h("div.inside.sets", {},
      text("name", "Name", "Only for you."),
      text("must", "Must contain", "All of these words, in any order."),
      text("not", "Must not contain", "None of these words."),
      set("Whole words only", "Off: “cat” is also found in “catalog”.", tick("whole", "Whole words only")),
      set("From these feeds", r.feeds.length ? null : "None ticked: all of them."), which,
      set("Size", "0 means no limit. Entries that don't say their size are left out when there is a limit.", num("min", 1 << 30), "to", num("max", 1 << 30), "MB"),
      set("At most a day", "Never more than 50.", num("day", 50, 1)),
      set("No doubles", "Not the same torrent twice, and not one with the same title as one taken before.", tick("doubles", "No doubles")),
      h("h3", {}, "What it would have taken"), sum, preview, wrong),
    h("footer", {}, h("span.left"), h("button.plain", { onclick: () => close() }, "Cancel"), h("button.plain", { onclick: () => save(old ? old.on : false) }, old?.on ? "Save" : "Save, still off"), !old?.on && h("button.go", { onclick: () => save(true) }, "Save and switch on")),
  ], { wide: true });
  look();
}
