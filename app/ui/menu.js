// SPDX-License-Identifier: GPL-3.0-or-later
// The side menu, the quick buttons and the table. Uses the helpers in app.js.
"use strict";

// 20 x 20, drawn with lines like the other icons.
const ICONS = {
  all: "M3 6c2.300-2 4.700-2 7 0s4.700 2 7 0M3 10c2.300-2 4.700-2 7 0s4.700 2 7 0M3 14c2.300-2 4.700-2 7 0s4.700 2 7 0",
  down: "M10 3v11M5.500 9.500 10 14l4.500-4.500M4 17h12", share: "M10 17V6M5.500 10.500 10 6l4.500 4.500M4 3h12",
  full: "M10 17a7 7 0 1 0 0-14 7 7 0 0 0 0 14M6.800 10.200l2.200 2.200 4.300-4.600", rest: "M7 5v10M13 5v10", wait: "M6 3h8M6 17h8M7 3c0 4 6 5 6 7s-6 3-6 7M13 3c0 4-6 5-6 7s6 3 6 7",
  choose: "M3.500 6.200 5.300 8 8.500 4.500M3.500 13.200 5.300 15 8.500 11.500M11 6.500h5.500M11 13.500h5.500",
  check: "M9 15A6 6 0 1 0 9 3a6 6 0 0 0 0 12M13.500 13.500 17 17M6.500 9l1.800 1.800 3-3.400", active: "M2.500 10H6l2.200-5.500 3.600 11L14 10h3.500",
  stuck: "M10 17a7 7 0 1 0 0-14 7 7 0 0 0 0 14M10 6v4l2.500 2", bad: "M10 3.500 17.500 16h-15zM10 8.500v3.500M10 14v.1",
  stats: "M4 16v-5M8 16V6M12 16V9M16 16V4", history: "M4 5.500V9h3.500M4.500 9a6 6 0 1 1 .6 4M10 7v3.500l2.300 1.400",
  label: "M3 4v6l7 7 7-7-7-7H4a1 1 0 0 0-1 1M6.500 6.500v.1", tracker: "M10 17a7 7 0 1 0 0-14 7 7 0 0 0 0 14M3 10h14M10 3c2.500 2 2.500 12 0 14M10 3c-2.500 2-2.500 12 0 14",
  fold: "M12 5l-5 5 5 5", more: "M5 8l5 5 5-5", bare: "M4 10h12",
  search: "M8.500 14a5.500 5.500 0 1 0 0-11 5.500 5.500 0 0 0 0 11M12.500 12.500 17 17",
  share: "M10 12.500V3M6.500 6.500 10 3l3.500 3.500M4 11.500v4.500h12v-4.500",
  link: "M8.500 11.500a3 3 0 0 0 4.300 0l2.700-2.700a3 3 0 0 0-4.300-4.300l-1 1M11.500 8.500a3 3 0 0 0-4.300 0l-2.700 2.700a3 3 0 0 0 4.300 4.300l1-1",
  remove: "M4 6h12M8 6V4h4v2M5.500 6l.7 10h7.600l.7-10M8.500 9v4.500M11.500 9v4.500", play: "M6.500 4v12L16 10z", pause: "M7 4.500v11M13 4.500v11", folder: "M3 15.500v-11h5l1.500 2H17v9z",
  top: "M4 3.500h12M10 17V7M5.500 11.500 10 7l4.500 4.500", up: "M10 16V5M5.500 9.500 10 5l4.500 4.500", later: "M10 4v11M5.500 10.500 10 15l4.500-4.500", bottom: "M4 16.500h12M10 3v10M5.500 8.500 10 13l4.500-4.500",
  flow: "M3 4.500h14v4H3zM3 11.500h14v4H3z", table: "M3 4.500h14v11H3zM3 8h14M3 11.700h14M8 8v7.500",
};
const icon = n => shape("0 0 20 20", ICONS[n]);
const isOff = r => ["paused", "done", "error", "choose"].includes(r.state);
const moves = r => r.down > 0 || r.up > 0;

// ---------- what to show ----------

/** id, name, which ones, only there if it has some */
const KINDS = [
  ["all", T("All"), () => true],
  ["down", T("Downloading"), r => r.state === "downloading" || r.state === "asking"],
  ["share", T("Sharing"), r => r.state === "sharing"],
  ["full", T("Finished"), r => r.ppm >= 1e6],
  ["active", T("Active now"), moves],
  ["rest", T("Stopped"), r => r.state === "paused" || r.state === "done"],
  ["wait", T("Waiting"), r => r.state === "queued", true],
  ["choose", T("Waiting for you"), r => r.state === "choose", true],
  ["check", T("Checking"), r => r.state === "checking", true],
  ["stuck", T("Standing still"), r => (r.state === "downloading" || r.state === "asking") && !(r.down > 0), true],
  ["bad", T("Problems"), r => r.state === "error", true],
];
let place = "list", filter = { state: "all", label: null, host: null }, allHosts = false, menuKey = "";
const quiet = r => r.hosts.length > 0 && !r.trackerOk && !isOff(r) && r.state !== "queued";
/** "" = none at all, "\n" = doesn't answer (no name can contain that). */
const hostTest = t => t === "" ? r => !r.hosts.length : t === "\n" ? quiet : r => r.hosts.includes(t);
const labelTest = l => l === "" ? r => !r.labels.length : r => r.labels.includes(l);
const wanted = () => {
  const s = KINDS.find(k => k[0] === filter.state)[2], l = filter.label === null ? null : labelTest(filter.label), t = filter.host === null ? null : hostTest(filter.host);
  return r => s(r) && (!l || l(r)) && (!t || t(r));
};
const DOTS = ["#4fb7cf", "#e0a04a", "#7fca8f", "#d98aa8", "#a99be0", "#d9c96a", "#e08468", "#79a9e8"];
/** Always the same colour for the same label. */
const dot = l => { let n = 7; for (const c of l) n = (n * 31 + c.codePointAt(0)) >>> 0; return DOTS[n % DOTS.length]; };
const chip = l => h("span.chip", {}, h("i", { style: `background:${dot(l)}` }), l);

function go(where) {
  place = where;
  const isList = where === "list", paper = $("paper");
  $("list").hidden = !isList;
  paper.hidden = isList;
  paper.replaceChildren();
  paper.className = where;
  for (const e of ["quick", "views"]) $(e).hidden = !isList;
  $("sort").hidden = !isList || looks === "table";
  $("find").hidden = where === "stats";
  $("q").placeholder = where === "history" ? T("Search your history") : T("Search");
  $("q").value = query = "";
  clearInterval(statsTimer);
  if (where === "stats") { showStats(); statsTimer = setInterval(() => { if (!document.hidden) showStats(true); }, 3000); }
  if (where === "history") showHistory();
  $("side").hidden = !isList || !sideId;
  arrange();
  drawMenu();
}
function choose(part, value) {
  const again = filter[part] === value;
  if (part === "state") filter.state = value;
  else filter[part] = again && place === "list" ? null : value;
  // "All" really means all.
  if (part === "state" && value === "all") filter.label = filter.host = null;
  if (place !== "list") go("list");
  list.scrollTop = 0;
  arrange();
  drawMenu();
}

/** Counts once for everything; only builds again when a name came or went. */
function drawMenu() {
  const labels = new Map(), hosts = new Map(), n = KINDS.map(() => 0);
  let bare = 0, silent = 0, plain = 0;
  for (const r of rows.values()) {
    KINDS.forEach((k, i) => { if (k[2](r)) n[i]++; });
    if (!r.labels.length) plain++;
    for (const l of r.labels) labels.set(l, (labels.get(l) || 0) + 1);
    if (!r.hosts.length) bare++;
    if (quiet(r)) silent++;
    for (const t of r.hosts) hosts.set(t, (hosts.get(t) || 0) + 1);
  }
  if (filter.label && !labels.has(filter.label)) filter.label = null;
  if (filter.host && filter.host !== "\n" && !hosts.has(filter.host)) filter.host = null;
  const some = [];
  KINDS.forEach(([id, name, , rare], i) => { if (!rare || n[i] || filter.state === id) some.push(["state", id, name, id, n[i]]); });
  if (labels.size) {
    some.push(T("Labels"), ...[...labels].sort((a, b) => byName.compare(a[0], b[0])).map(([l, c]) => ["label", l, l, null, c]));
    if (plain) some.push(["label", "", T("Without a label"), "label", plain]);
  }
  if (rows.size) {
    some.push(T("Trackers"));
    if (silent || filter.host === "\n") some.push(["host", "\n", T("Not answering"), "bad", silent]);
    if (bare || filter.host === "") some.push(["host", "", T("No trackers"), "bare", bare]);
    const all = [...hosts].sort((a, b) => b[1] - a[1] || byName.compare(a[0], b[0])), few = 8;
    all.slice(0, allHosts ? 300 : few).forEach(([t, c]) => some.push(["host", t, t, "tracker", c]));
    if (all.length > few) some.push(["more", "", allHosts ? T("Show fewer") : TN(all.length - few, "Show 1 more", "Show {n} more"), "more", null]);
  }
  const pinned = some.length;
  some.push(["go", "stats", T("Statistics"), "stats", null], ["go", "history", T("History"), "history", null]);
  const key = JSON.stringify(some.map(x => typeof x === "string" ? x : x.slice(0, 3))), nav = $("menu");
  if (key !== menuKey) {
    menuKey = key;
    const at = nav.querySelector(".scroll")?.scrollTop || 0, had = nav.contains(document.activeElement) ? document.activeElement.dataset.k : null;
    const all = some.map(x => {
      if (typeof x === "string") return h("h4", {}, h("span", {}, x));
      const [part, v, name, pic] = x;
      return h("button.mi", {
        title: name, "data-k": part + " " + v,
        onclick: () => part === "go" ? go(v) : part === "more" ? (allHosts = !allHosts, drawMenu()) : choose(part, v),
        oncontextmenu: part === "label" && v ? ev => {
          ev.preventDefault();
          menu(ev.clientX, ev.clientY, [{ name: T("Delete the label “{label}”", { label: v }), danger: true, run: () => setLabel([...rows.values()].filter(labelTest(v)).map(r => r.id), v, false) }]);
        } : null,
      }, pic ? icon(pic) : h("i.dot", { style: `background:${dot(v)}` }), h("span.n", {}, name), h("span.c"));
    }), scroll = h("div.scroll", {}, all.slice(0, pinned));
    const fold = () => localStorage.setItem("narrow", document.body.classList.toggle("narrow") ? "1" : "");
    nav.replaceChildren(scroll, h("div.pinned", {}, all.slice(pinned)), h("button.mi.fold", { title: T("Wide or narrow menu"), "aria-label": T("Wide or narrow menu"), onclick: fold }, icon("fold"), h("span.n", {}, T("Make narrow"))));
    scroll.scrollTop = at;
    if (had) [...nav.querySelectorAll(".mi")].find(b => b.dataset.k === had)?.focus();
  }
  const b = nav.querySelectorAll(":is(.scroll, .pinned) .mi");
  some.filter(x => typeof x !== "string").forEach(([part, v, , , c], i) => {
    const on = part === "go" ? place === v : place === "list" && (part === "state" ? filter.state === v : filter[part] === v);
    b[i].setAttribute("aria-current", on);
    b[i].classList.toggle("alarm", (v === "bad" || v === "\n") && c > 0);
    text(b[i].lastChild, c === null ? "" : c.toLocaleString(LOCALE));
  });
}

// ---------- labels ----------

const setLabel = (ids, label, on) => invoke("label", { ids, label, on }).then(news).catch(bad);
function labelMenu(x, y, ids) {
  const all = ids.map(id => rows.get(id)).filter(Boolean), known = [...new Set([...rows.values()].flatMap(r => r.labels))].sort(byName.compare);
  if (!all.length) return;
  menu(x, y, [
    ...known.slice(0, 30).map(l => {
      const on = all.every(r => r.labels.includes(l));
      return { name: l, dot: dot(l), key: on ? "✓" : null, run: () => setLabel(ids, l, !on) };
    }),
    known.length > 0 && "-",
    { name: T("New label…"), run: () => newLabel(ids) },
  ]);
}
/** Labels to give a torrent while adding it: the known ones to pick, and a new one to type. */
function labelPicker() {
  const known = [...new Set([...rows.values()].flatMap(r => r.labels))].sort(byName.compare).slice(0, 12), on = new Set();
  const fresh = h("input.field.tagname", { maxLength: 40, spellcheck: false, placeholder: T("New label"), "aria-label": T("New label") });
  const tags = known.map(l => {
    const b = h("button.tag", { type: "button", "aria-pressed": "false", onclick: () => { const v = !on.has(l); if (v) on.add(l); else on.delete(l); b.setAttribute("aria-pressed", String(v)); } }, h("i", { style: `background:${dot(l)}` }), l);
    return b;
  });
  return { e: h("div.tags", { role: "group", "aria-label": T("Labels") }, h("span.hint", {}, T("Labels")), ...tags, fresh), value: () => [...on, ...(fresh.value.trim() ? [fresh.value.trim()] : [])] };
}

function newLabel(ids) {
  const name = h("input.field.wide", { autofocus: true, maxLength: 40, spellcheck: false, placeholder: T("Films, Linux, for Sunday…"), "aria-label": T("Name of the label") });
  box(close => {
    const put = () => { if (name.value.trim()) { close(); setLabel(ids, name.value.trim(), true); } };
    name.addEventListener("keydown", ev => { if (ev.key === "Enter") put(); });
    return [
      h("h2", {}, T("New label")), h("p", {}, T("A torrent can have several. They show up in the menu on the left.")), h("div.inside", {}, name),
      h("footer", {}, h("span.left"), h("button.plain", { onclick: close }, T("Cancel")), h("button.go", { onclick: put }, T("Add"))),
    ];
  });
}

// ---------- quick buttons ----------

/** icon, what it does, run(ids), which torrents it works on */
const QUICK = [
  ["link", T("Add a magnet link"), () => magnet(), null],
  ["search", T("Search"), () => search(), null],
  ["share", T("Share your own files"), () => share(), null],
  ["remove", T("Remove"), ids => askRemove(ids), () => true],
  "-",
  ["play", T("Start"), ids => start(ids), r => isOff(r)],
  ["pause", T("Pause"), ids => act(ids, "pause"), r => !isOff(r)],
  ["folder", T("Show in folder"), ids => showFiles(ids[0]), () => picked.size === 1],
  ["label", T("Labels"), (ids, b) => { const r = b.getBoundingClientRect(); labelMenu(r.left, r.bottom + 6, ids); }, () => true],
  "q",
  ["top", T("First in the queue"), ids => act(ids, "top"), r => r.place >= 0],
  ["up", T("Earlier in the queue"), ids => act(ids, "up"), r => r.place >= 0],
  ["later", T("Later in the queue"), ids => act(ids, "down"), r => r.place >= 0],
  ["bottom", T("Last in the queue"), ids => act(ids, "bottom"), r => r.place >= 0],
];
function quick() {
  const bar = $("quick");
  if (!bar.children.length) {
    let inQueue = false;
    for (const q of QUICK) {
      if (typeof q === "string") { inQueue = q === "q"; bar.append(h("hr" + (inQueue ? ".queue" : ""))); continue; }
      bar.append(h("button.icon" + (inQueue ? ".queue" : ""), { title: q[1], "aria-label": q[1], onclick: ev => q[2]([...picked], ev.currentTarget) }, icon(q[0])));
    }
    for (const [v, name] of [["flow", T("Flowing list")], ["table", T("Table")]]) {
      $("views").append(h("button.icon", { role: "radio", title: name, "aria-label": name, "data-v": v, onclick: () => look(v) }, icon(v)));
    }
  }
  const all = [...picked].map(id => rows.get(id)).filter(Boolean);
  QUICK.forEach((q, i) => { if (q[3]) bar.children[i].disabled = !all.some(q[3]); });
}

// ---------- the table ----------

const when = t => t ? new Date(t * 1000).toLocaleDateString(LOCALE, { day: "numeric", month: "short", year: "numeric" }) : "–";
const left = r => r.state === "downloading" && r.calm > 1024 ? (r.size - r.done) / r.calm : r.ppm >= 1e6 ? -1 : 1e15;
const ratio = r => r.done > 0 ? r.uploaded / r.done : 0;
const names = f => (a, b) => byName.compare(f(a), f(b));
/** id, name, width, text, sorted by (one number, or two to compare), there from the start */
const COLUMNS = [
  ["name", T("Name"), "minmax(240px, 1fr)", r => r.name, names(r => r.name), true],
  ["place", "#", "48px", r => r.place >= 0 ? String(r.place + 1) : "–", r => last(r), false],
  ["size", T("Size"), "78px", r => r.size > 0 ? bytes(r.size) : "–", r => r.size, true],
  ["progress", T("Progress"), "124px", r => pct(percent(r.ppm)), r => r.ppm, true],
  ["state", T("State"), "156px", r => STATES[r.state] || "", names(r => STATES[r.state] || ""), true],
  ["down", T("Down||download speed or amount, a heading"), "84px", r => r.down > 0 ? speed(r.down) : "–", r => r.down, true],
  ["up", T("Up||upload speed or amount, a heading"), "84px", r => r.up > 0 ? speed(r.up) : "–", r => r.up, true],
  ["left", T("Time left"), "104px", r => r.state === "downloading" && r.calm > 1024 ? duration(left(r)) || T("Very long") : "–", r => left(r), true],
  ["seeds", T("Have it all"), "84px", r => String(r.seeds), r => r.seeds, false],
  ["people", T("People"), "64px", r => String(r.people), r => r.people, true],
  ["uploaded", T("Shared"), "78px", r => bytes(r.uploaded), r => r.uploaded, true],
  ["ratio", T("Ratio"), "72px", r => r.done > 0 ? decimals(ratio(r), 2) : "–", r => ratio(r), true],
  ["added", T("Added"), "98px", r => when(r.added), r => r.added, true],
  ["finished", T("Finished"), "98px", r => when(r.finished), r => r.finished, false],
  ["labels", T("Labels"), "150px", r => r.labels.join(LIST), names(r => r.labels.join()), false],
  ["tracker", T("Tracker"), "170px", r => !r.hosts[0] ? "–" : r.hosts.length > 1 ? T("{name} and {n} more", { name: r.hosts[0], n: r.hosts.length - 1 }) : r.hosts[0], names(r => r.hosts[0] || ""), false],
];
const saved = (k, or) => { try { return JSON.parse(localStorage.getItem(k)) ?? or; } catch { return or; } };
let looks = localStorage.getItem("looks") === "table" ? "table" : "flow";
let tableSort = saved("tableSort", ["added", true]), hiddenCols = new Set(saved("hiddenCols", COLUMNS.filter(c => !c[5]).map(c => c[0])));
if (!COLUMNS.some(c => c[0] === tableSort[0])) tableSort = ["added", true];
const cols = () => COLUMNS.filter(c => !hiddenCols.has(c[0]));
function tableOrder() {
  const by = COLUMNS.find(c => c[0] === tableSort[0])[4], s = tableSort[1] ? -1 : 1;
  return by.length === 2 ? (a, b) => s * by(a, b) || byName.compare(a.name, b.name) : (a, b) => s * (by(a) - by(b)) || byName.compare(a.name, b.name);
}
function look(v) {
  looks = v;
  localStorage.setItem("looks", v);
  dress();
  arrange();
  const i = shown.findIndex(r => r.id === cursor);
  space.style.height = shown.length * STEP + 8 + "px";
  list.scrollTop = i >= 0 ? Math.max(0, i * STEP - list.clientHeight / 2) : 0;
}
/** Sets everything up for the view that was chosen. */
function dress() {
  const t = looks === "table", heads = $("heads");
  STEP = t ? 34 : 72;
  list.classList.toggle("table", t);
  for (const b of $("views").children) b.setAttribute("aria-checked", b.dataset.v === looks);
  $("sort").hidden = t || place !== "list";
  for (const p of live.values()) p.e.remove();
  live.clear();
  heads.hidden = !t;
  if (!t) return;
  list.style.setProperty("--cols", cols().map(c => c[2]).join(" "));
  list.style.setProperty("--wide", cols().reduce((s, c) => s + (c[0] === "name" ? 240 : parseInt(c[2])) + 12, 44) + "px");
  heads.oncontextmenu = ev => {
    ev.preventDefault();
    menu(ev.clientX, ev.clientY, COLUMNS.slice(1).map(c => ({ name: c[1], key: hiddenCols.has(c[0]) ? null : "✓", stay: true, run: () => {
      if (!hiddenCols.delete(c[0])) hiddenCols.add(c[0]);
      localStorage.setItem("hiddenCols", JSON.stringify([...hiddenCols]));
      dress();
      arrange();
    } })));
  };
  const textFirst = ["name", "place", "state", "left", "labels", "tracker"];
  heads.replaceChildren(...cols().map(c => h("button", {
    "data-c": c[0], title: T("Right-click to choose the columns"), "aria-label": T("Sort by {column}", { column: c[1] }), "data-dir": tableSort[0] === c[0] ? (tableSort[1] ? "down" : "up") : null,
    onclick: () => {
      tableSort = [c[0], tableSort[0] === c[0] ? !tableSort[1] : !textFirst.includes(c[0])];
      localStorage.setItem("tableSort", JSON.stringify(tableSort));
      dress();
      arrange();
    },
  }, c[1])));
}
function makeLine(id) {
  const e = h("div.line", { role: "option", id: "t-" + id }), cells = {}, p = { e, cells, cols: cols() };
  for (const [c] of p.cols) {
    const t = cells[c] = h("span.t");
    e.append(h("div.cell", { "data-c": c }, c === "name" ? [h("i.lamp"), t] : c === "progress" ? [h("span.bar", {}, p.fill = h("i")), t] : [t]));
  }
  return alive(id, p);
}
function fillLine(p, r, y) {
  const e = p.e;
  if (p.y !== y) { p.y = y; e.style.top = y + "px"; }
  const c = `line s-${r.state}${moves(r) && !isOff(r) ? " flows" : ""}${r.ppm >= 1e6 ? " full" : ""}${p.came ? " came" : ""}`;
  if (e.className !== c) e.className = c;
  e.setAttribute("aria-selected", picked.has(r.id));
  for (const k of p.cols) text(p.cells[k[0]], k[3](r));
  if (p.cells.name.title !== r.name) p.cells.name.title = r.name;
  if (p.cells.state) p.cells.state.title = r.state === "error" ? S(r.error) : "";
  if (p.fill && p.ppm !== r.ppm) { p.ppm = r.ppm; p.fill.style.width = r.ppm / 10000 + "%"; }
}
