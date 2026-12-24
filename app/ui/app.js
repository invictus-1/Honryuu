// SPDX-License-Identifier: GPL-3.0-or-later
// The window. Names and texts come from strangers: they only ever go in as
// text (h() below never reads HTML).
"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = id => document.getElementById(id);

/** h("div.a.b", {onclick}, "text", node...) */
function h(what, props, ...inside) {
  const [tag, ...classes] = what.split(".");
  const e = document.createElement(tag);
  if (classes.length) e.className = classes.join(" ");
  for (const [k, v] of Object.entries(props || {})) {
    if (v === undefined || v === null) continue;
    if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else if (k in e && !k.startsWith("aria")) e[k] = v;
    else e.setAttribute(k, v);
  }
  e.append(...inside.flat().filter(x => x !== null && x !== undefined && x !== false));
  return e;
}
function shape(box, d) {
  const s = document.createElementNS("http://www.w3.org/2000/svg", "svg"), p = document.createElementNS("http://www.w3.org/2000/svg", "path");
  s.setAttribute("viewBox", box);
  s.setAttribute("aria-hidden", "true");
  p.setAttribute("d", d);
  s.append(p);
  return s;
}
const PLAY = "M4.5 2.600v10.800L13 8z", PAUSE = "M3.500 2.500h3v11h-3zM9.500 2.500h3v11h-3z", CROSS = "m4 4 8 8M12 4l-8 8";

// ---------- numbers ----------

function bytes(n) {
  if (!(n > 0)) return "0 kB";
  const u = ["kB", "MB", "GB", "TB", "PB"];
  let v = n / 1024, i = 0;
  while (v >= 1000 && i < u.length - 1) { v /= 1024; i++; }
  return `${v >= 100 || i === 0 ? Math.round(v) : v >= 10 ? v.toFixed(1) : v.toFixed(2)} ${u[i]}`;
}
const speed = n => bytes(n) + "/s";
/** For times that can be years: "3 years 41 days". */
function longTime(s) {
  const n = (x, one) => `${x.toLocaleString()} ${one}${x === 1 ? "" : "s"}`, d = Math.floor(s / 86400), y = Math.floor(d / 365);
  if (!(s >= 60)) return "–";
  if (y) return n(y, "year") + (d % 365 ? ` ${n(d % 365, "day")}` : "");
  const hours = Math.floor(s / 3600);
  if (d) return n(d, "day") + (hours % 24 ? ` ${n(hours % 24, "hour")}` : "");
  return hours ? n(hours, "hour") : n(Math.floor(s / 60), "minute");
}
function duration(s) {
  if (!Number.isFinite(s) || s > 8640000) return "";
  if (s < 60) return "under a minute";
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min`;
  if (m < 1440) return `${Math.floor(m / 60)} h ${m % 60 ? m % 60 + " min" : ""}`.trim();
  return `${Math.floor(m / 1440)} d ${Math.round(m % 1440 / 60)} h`;
}
const people = n => n === 1 ? "1 person" : `${n} people`;
const count = (n, one, many) => `${n.toLocaleString()} ${n === 1 ? one : many}`;
// Never shows 100% before it's really all there.
const percent = ppm => ppm >= 1e6 ? "100" : (Math.min(999, Math.floor(ppm / 1000)) / 10).toFixed(1);

// ---------- state ----------

const FIELDS = ["id", "name", "state", "error", "ppm", "people", "seeds", "known", "down", "up", "done", "size", "uploaded", "place", "added", "inOrder", "forced", "hasFiles", "labels", "hosts", "trackerOk", "private", "finished", "created", "sharedFor", "folder"];
const rows = new Map();
let shown = [];
let picked = new Set(), anchor = null, cursor = null;
let rev = 0, light = { state: "starting" }, query = "", order = "added", firstNews = true;
const newcomers = new Set();

const byName = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
const last = r => r.place < 0 ? 1e12 : r.place;
const ORDERS = {
  added: (a, b) => b.added - a.added || byName.compare(a.name, b.name),
  queue: (a, b) => last(a) - last(b) || byName.compare(a.name, b.name),
  name: (a, b) => byName.compare(a.name, b.name),
  speed: (a, b) => (b.down + b.up) - (a.down + a.up) || byName.compare(a.name, b.name),
  progress: (a, b) => b.ppm - a.ppm || byName.compare(a.name, b.name),
  size: (a, b) => b.size - a.size || byName.compare(a.name, b.name),
};

function says(r) {
  const part = `${bytes(r.done)} of ${bytes(r.size)}`;
  switch (r.state) {
    case "error": return r.error ? `Problem: ${r.error}` : "There's a problem with its files";
    case "paused": return r.hasFiles ? `Paused, ${part}` : "Paused";
    case "queued": return r.ppm >= 1e6 ? "Finished, waiting its turn to share" : r.place >= 0 ? `Waiting its turn, number ${r.place + 1} in the queue` : "Waiting its turn";
    case "checking": return "Checking its files";
    case "moving": return "Moving its files, then it goes on from there";
    case "asking": return r.people ? `Asking ${people(r.people)} what's in it` : "Looking for people who know what's in it";
    case "choose": return "Its files are known. It waits until you've chosen them";
    case "done": return `Finished, ${bytes(r.size)}`;
    case "sharing": return `Finished. Shared ${bytes(r.uploaded)} so far` + (r.people ? ` with ${people(r.people)} here now` : "");
    default: {
      if (!r.people) return `${part}, looking for people`;
      const left = r.calm > 1024 ? duration((r.size - r.done) / r.calm) : "";
      return `${part}${left ? `, ${left} left` : ""}, from ${people(r.people)}`;
    }
  }
}

// ---------- the list: only what's visible exists ----------

let STEP = 72;
const list = $("list"), space = list.querySelector(".space");
const live = new Map();
let drawing = 0;
const redraw = () => { drawing ||= requestAnimationFrame(() => { drawing = 0; paint(); }); };

function makeRow(id) {
  const e = h("div.row", { role: "option", id: "t-" + id });
  const p = {
    e, fill: h("div.fill", {}, h("b"), h("i")), icon: shape("0 0 16 16", PLAY), name: h("div.name"), what: h("div.what"),
    rate: h("div.rate"), down: h("b"), up: h("span"), num: document.createTextNode(""),
  };
  p.play = h("button.play", { tabIndex: -1, onclick: ev => { ev.stopPropagation(); toggle([id]); }, ondblclick: ev => ev.stopPropagation() }, p.icon);
  p.rate.append(p.down, p.up);
  p.fill.classList.add("jump");
  e.append(p.fill, h("div.in", {}, p.play, h("div", { style: "min-width:0" }, h("div.title", {}, p.name, p.chips = h("span.chips")), p.what), p.rate, h("div.pct", {}, p.num, h("small", {}, "%"))));
  return alive(id, p);
}
/** What both kinds of rows do. */
function alive(id, p) {
  const e = p.e;
  e.addEventListener("click", ev => pick(id, ev));
  e.addEventListener("dblclick", () => showFiles(id));
  e.addEventListener("contextmenu", ev => {
    ev.preventDefault();
    if (!picked.has(id)) pick(id, {});
    rowMenu(ev.clientX, ev.clientY);
  });
  return p;
}
const text = (e, t) => { if (e.textContent !== t) e.textContent = t; };
function fillRow(p, r, y) {
  const e = p.e;
  if (p.y !== y) { p.y = y; e.style.top = y + "px"; }
  const stopped = isOff(r);
  const flows = (r.down > 0 || r.up > 0) && !stopped;
  const c = `row${flows ? " flows" : ""}${stopped || r.state === "queued" ? " rests" : ""}${r.ppm >= 1e6 && r.state !== "error" ? " full" : ""}${r.state === "error" ? " error" : ""}${p.came ? " came" : ""}`;
  if (e.className !== c) e.className = c;
  e.setAttribute("aria-selected", picked.has(r.id));
  if (p.ppm !== r.ppm) { p.ppm = r.ppm; p.fill.style.width = r.ppm / 10000 + "%"; p.fill.classList.toggle("none", r.ppm <= 0); }
  const v = r.down + r.up, t = v > 4e6 ? "4s" : v > 4e5 ? "8s" : "15s";
  if (p.t !== t) { p.t = t; p.fill.style.setProperty("--t", t); }
  text(p.name, r.name);
  const l = r.labels.join("\n");
  if (p.labels !== l) { p.labels = l; p.chips.replaceChildren(...r.labels.slice(0, 3).map(chip)); }
  text(p.what, says(r));
  text(p.down, r.down > 0 ? "↓ " + speed(r.down) : "");
  text(p.up, r.up > 0 ? "↑ " + speed(r.up) : "");
  const n = percent(r.ppm);
  if (p.num.data !== n) p.num.data = n;
  const does = r.state === "moving" ? "Stop moving" : r.state === "choose" ? "Choose its files" : stopped ? "Start" : "Pause";
  if (p.does !== does) {
    p.does = does;
    p.icon.firstChild.setAttribute("d", stopped ? PLAY : PAUSE);
    p.play.setAttribute("aria-label", does);
    p.play.title = does;
  }
  if (p.fresh !== false) { p.fresh = false; requestAnimationFrame(() => p.fill.classList.remove("jump")); }
}
function paint() {
  if (place !== "list") return;
  const table = looks === "table", tall = shown.length * STEP + 8;
  if (space.tall !== tall) { space.tall = tall; space.style.height = tall + "px"; }
  const from = Math.max(0, Math.floor(list.scrollTop / STEP) - 3), to = Math.min(shown.length, Math.ceil((list.scrollTop + list.clientHeight) / STEP) + 3);
  const want = new Set();
  for (let i = from; i < to; i++) want.add(shown[i].id);
  for (const [id, p] of live) if (!want.has(id)) { p.e.remove(); live.delete(id); }
  for (let i = from; i < to; i++) {
    const r = shown[i];
    let p = live.get(r.id);
    if (!p) {
      p = table ? makeLine(r.id) : makeRow(r.id);
      p.came = newcomers.delete(r.id);
      live.set(r.id, p);
      space.append(p.e);
    }
    (table ? fillLine : fillRow)(p, r, i * STEP);
  }
  list.setAttribute("aria-activedescendant", cursor && live.has(cursor) ? "t-" + cursor : "");
}
list.addEventListener("scroll", redraw, { passive: true });
new ResizeObserver(redraw).observe(list);

function arrange() {
  if (place !== "list") {
    $("empty").hidden = true;
    if (place === "history") arrangePast();
    return;
  }
  const test = wanted(), q = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  shown = [...rows.values()].filter(r => test(r) && q.every(w => r.name.toLowerCase().includes(w))).sort(looks === "table" ? tableOrder() : ORDERS[order]);
  const none = !shown.length && !firstNews;
  $("empty").hidden = !none;
  if (none) {
    text($("e-title"), !rows.size ? "The river is clear" : q.length ? "Nothing found" : "Nothing here right now");
    $("e-move").hidden = rows.size > 0;
    text($("e-text"), !rows.size ? "Drop a torrent file anywhere on this window, or paste a magnet link with Ctrl+V." : q.length ? "No torrent has that in its name." : "");
  }
  // What isn't shown any more can't stay chosen.
  if (picked.size) {
    const here = new Set(shown.map(r => r.id)), some = [...picked].filter(id => here.has(id));
    if (some.length < picked.size) { picked = new Set(some); side(); }
  }
  redraw();
}

// ---------- choosing ----------

function pick(id, ev) {
  if (ev.shiftKey && anchor) {
    const a = shown.findIndex(r => r.id === anchor), b = shown.findIndex(r => r.id === id);
    if (a >= 0) picked = new Set(shown.slice(Math.min(a, b), Math.max(a, b) + 1).map(r => r.id));
  } else if (ev.ctrlKey) {
    if (!picked.delete(id)) picked.add(id);
    anchor = id;
  } else if (ev.detail === 1 && picked.size === 1 && picked.has(id)) {
    picked.clear(); // a second click lets go of it, a double click doesn't
    anchor = id;
  } else {
    picked = new Set([id]);
    anchor = id;
  }
  cursor = id;
  redraw();
  side();
}
function move(to, ev) {
  if (!shown.length) return;
  to = Math.max(0, Math.min(shown.length - 1, to));
  pick(shown[to].id, { shiftKey: ev.shiftKey });
  const y = to * STEP;
  if (y < list.scrollTop) list.scrollTop = y;
  else if (y + STEP + $("heads").offsetHeight > list.scrollTop + list.clientHeight) list.scrollTop = y + STEP + $("heads").offsetHeight - list.clientHeight + 8;
}
function unpick() {
  if (!picked.size) return;
  picked.clear();
  redraw();
  side();
}
// A click next to the torrents lets go of them. Not on buttons, and not on what's shown about them.
$("app").addEventListener("click", ev => { if (!ev.target.closest(".row, .line, #heads, #side, #paper, button, input, select, label")) unpick(); });
list.addEventListener("keydown", ev => {
  const at = shown.findIndex(r => r.id === cursor), page = Math.max(1, Math.floor(list.clientHeight / STEP) - 1);
  const to = { ArrowDown: at + 1, ArrowUp: at < 0 ? 0 : at - 1, PageDown: at + page, PageUp: at - page, Home: 0, End: shown.length - 1 }[ev.key];
  if (to !== undefined) move(to, ev);
  else if (ev.key === "a" && ev.ctrlKey) { picked = new Set(shown.map(r => r.id)); redraw(); side(); }
  else if (ev.key === " ") toggle([...picked]);
  else if (ev.key === "Enter" && picked.size === 1) showFiles([...picked][0]);
  else if (ev.key === "F2" && picked.size === 1) askName([...picked][0]);
  else if (ev.key === "Delete" && picked.size) askRemove([...picked]);
  else if (ev.key === "ContextMenu" || (ev.key === "F10" && ev.shiftKey)) {
    const p = live.get(cursor);
    if (p && picked.size) { const b = p.e.getBoundingClientRect(); rowMenu(b.left + 60, b.top + 40); }
  } else return;
  ev.preventDefault();
});

const act = (ids, what) => ids.length && invoke("act", { ids, what }).then(news).catch(bad);
function toggle(ids) {
  let r = ids.map(id => rows.get(id)).filter(Boolean);
  if (r.length === 1 && r[0].state === "moving") { invoke("stop_moving").catch(bad); return; }
  r = r.filter(x => x.state !== "moving");
  r.filter(x => x.state === "choose").forEach(x => offerChoice(x.id));
  r = r.filter(x => x.state !== "choose");
  const off = r.filter(x => ["paused", "done", "error"].includes(x.state));
  if (off.length) act(off.map(x => x.id), "resume");
  else act(r.map(x => x.id), "pause");
}
/** Only the ones that are off: the others would lose their place past the queue. */
function start(ids) {
  ids.filter(id => rows.get(id)?.state === "choose").forEach(id => offerChoice(id));
  act(ids.filter(id => rows.has(id) && isOff(rows.get(id)) && rows.get(id).state !== "choose"), "resume");
}
function recheck(ids) {
  act(ids, "recheck");
  if (ids.some(id => ["paused", "done"].includes(rows.get(id)?.state))) toast("info", "Paused torrents are checked once you start them. Until then they may show 0%, but nothing is lost.", 9000);
}
const showFiles = id => invoke("show_files", { id }).catch(bad);

// ---------- small windows ----------

function menu(x, y, items) {
  closeFloat();
  const m = h("div.menu", { role: "menu" }, items.filter(Boolean).map(i => i === "-" ? h("hr") :
    h("button" + (i.danger ? ".danger" : ""), { role: "menuitem", onclick: ev => {
      const tick = ev.currentTarget.lastChild;
      if (!i.stay) closeFloat();
      else tick.textContent = tick.textContent ? "" : "✓";
      i.run();
    } }, i.dot && h("i.dot", { style: `background:${i.dot}` }), h("span", {}, i.name), (i.key || i.stay) && h("small", {}, i.key || ""))));
  m.addEventListener("keydown", ev => {
    const b = [...m.querySelectorAll("button")], at = b.indexOf(document.activeElement);
    if (ev.key === "ArrowDown") b[(at + 1) % b.length].focus();
    else if (ev.key === "ArrowUp") b[(at - 1 + b.length) % b.length].focus();
    else return;
    ev.preventDefault();
  });
  float(m, x, y);
  m.querySelector("button").focus({ preventScroll: true });
}
let floating = null, floatBack = null;
function float(e, x, y) {
  floatBack = document.activeElement;
  document.body.append(e);
  floating = e;
  e.style.left = Math.max(8, Math.min(x, innerWidth - e.offsetWidth - 8)) + "px";
  e.style.top = Math.max(8, Math.min(y, innerHeight - e.offsetHeight - 8)) + "px";
}
function closeFloat() {
  if (!floating) return;
  floating.remove();
  floating = null;
  floatBack?.focus?.({ preventScroll: true });
}
addEventListener("pointerdown", ev => { if (floating && !floating.contains(ev.target)) closeFloat(); }, true);
addEventListener("blur", closeFloat);

function rowMenu(x, y) {
  const ids = [...picked], all = ids.map(id => rows.get(id)).filter(Boolean);
  if (!all.length) return;
  const some = f => all.some(f), off = r => ["paused", "done", "error", "choose"].includes(r.state), one = all.length === 1;
  const queue = some(r => r.place >= 0);
  if (all.every(r => r.state === "moving")) {
    menu(x, y, [{ name: "Stop moving", run: () => invoke("stop_moving").catch(bad) }, one && { name: "Show in folder", run: () => showFiles(ids[0]), key: "Enter" }]);
    return;
  }
  menu(x, y, [
    one && all[0].state === "choose" && { name: "Choose its files…", run: () => offerChoice(ids[0]) },
    some(r => off(r) && r.state !== "choose") && { name: "Start", run: () => start(ids), key: "Space" },
    some(r => !off(r)) && { name: "Pause", run: () => act(ids, "pause"), key: some(off) ? null : "Space" },
    some(r => !r.forced || off(r)) && { name: "Start now, past the queue", run: () => act(ids, "force") },
    one && { name: "Show in folder", run: () => showFiles(ids[0]), key: "Enter" },
    "-",
    queue && { name: "First in the queue", run: () => act(ids, "top") },
    queue && { name: "Earlier", run: () => act(ids, "up") },
    queue && { name: "Later", run: () => act(ids, "down") },
    queue && { name: "Last in the queue", run: () => act(ids, "bottom") },
    queue && "-",
    some(r => r.hasFiles) && { name: "Check its files again", run: () => recheck(ids) },
    { name: "Labels…", run: () => labelMenu(x, y, ids) },
    one && { name: "Rename…", run: () => askName(ids[0]), key: "F2" },
    some(r => r.hasFiles) && { name: "Move to another folder…", run: () => moveTo(ids) },
    { name: "Look for more people", run: () => act(ids, "ask") },
    "-",
    { name: one ? "Remove…" : `Remove ${all.length}…`, run: () => askRemove(ids), key: "Del", danger: true },
  ]);
}

const boxes = [];
/** A window inside the window. `make(close)` returns its content.
 *  `outside`: it came by itself, so an Enter meant for another program must do nothing in here. */
function box(make, { wide = false, outside = false, onclose } = {}) {
  closeFloat();
  const back = document.activeElement;
  const shade = h("div.shade");
  const close = () => {
    const i = boxes.indexOf(entry);
    if (i < 0) return;
    boxes.splice(i, 1);
    shade.remove();
    inert();
    onclose?.();
    back?.focus?.({ preventScroll: true });
  };
  const b = h("div.box" + (wide ? ".wide" : ""), { role: "dialog", "aria-modal": "true", tabIndex: -1 }, make(close));
  shade.append(b);
  shade.addEventListener("pointerdown", ev => { if (ev.target === shade) close(); });
  const entry = { close, shade };
  boxes.push(entry);
  $("layer").append(shade);
  inert();
  (outside ? b : b.querySelector("[autofocus]") || b.querySelector("footer .go, footer .bad") || b).focus({ preventScroll: true });
  return { close, box: b };
}
function inert() {
  $("app").inert = boxes.length > 0;
  boxes.forEach((b, i) => { b.shade.inert = i < boxes.length - 1; });
}
addEventListener("keydown", ev => {
  if (ev.key !== "Escape") return;
  if (floating) closeFloat();
  else if (boxes.length) boxes[boxes.length - 1].close();
  else return;
  ev.preventDefault();
  ev.stopPropagation();
}, true);

function toast(kind, t, ms = kind === "bad" ? 9000 : 5000) {
  // A name of its own: "bad" alone is the red button's, which is one line high.
  const e = h("div.toast.t-" + kind, {}, h("span", {}, t));
  $("toasts").append(e);
  while ($("toasts").children.length > 4) $("toasts").firstChild.remove();
  setTimeout(() => { e.classList.add("gone"); setTimeout(() => e.remove(), 400); }, ms);
}
const bad = e => { pageError(e); toast("bad", e instanceof Error ? "Something in the window didn't work. Try again." : String(e)); };

const moveTo = ids => invoke("move_to", { ids }).then(news).catch(bad);
function askName(id) {
  const r = rows.get(id);
  if (!r || r.state === "moving") return;
  const name = h("input.field.wide", { autofocus: true, maxLength: 200, spellcheck: false, value: r.name, "aria-label": "New name" });
  const disk = h("input", { type: "checkbox", checked: r.hasFiles }), wrong = h("p.wrong", { role: "alert" });
  box(close => {
    const put = () => invoke("rename", { id, name: name.value, disk: disk.checked }).then(() => { close(); news(); }).catch(e => text(wrong, String(e)));
    name.addEventListener("keydown", ev => { if (ev.key === "Enter") put(); });
    return [
      h("h2", {}, "New name"), h("p", {}, "It goes on sharing under it. Leave it empty to get its own name back."),
      h("div.inside", {}, name, r.hasFiles && h("label.check", { style: "margin-top:10px" }, disk, h("span", {}, "Also on the disk", h("small", {}, "Its file or folder gets this name too. What kind of file it is stays.")))),
      wrong,
      h("footer", {}, h("span.left"), h("button.plain", { onclick: close }, "Cancel"), h("button.go", { onclick: put }, "Rename")),
    ];
  });
  name.select();
}
function askRemove(ids) {
  const all = ids.map(id => rows.get(id)).filter(Boolean);
  if (!all.length) return;
  const files = all.some(r => r.hasFiles && r.done > 0);
  const too = h("input", { type: "checkbox" });
  box(close => [
    h("h2", {}, all.length === 1 ? "Remove this torrent?" : `Remove ${all.length} torrents?`),
    h("p", {}, all.length === 1 ? all[0].name : "They leave the list and stop sharing."),
    h("div.inside", {}, files && h("label.check", {}, too, "Also move the downloaded files to the Recycle Bin"), !files && h("span.hint", {}, "Nothing has been downloaded yet.")),
    h("footer", {}, h("span.left"), h("button.plain", { onclick: close }, "Keep"), h("button.bad", {
      onclick: () => { close(); invoke("remove", { ids: all.map(r => r.id), files: too.checked }).then(news).catch(bad); },
    }, "Remove")),
  ]);
}

// ---------- files with checkboxes (adding, and details) ----------

/** rows: [index, size, done, prio, path, danger] */
function fileList(files, withDone, changed) {
  const H = 44, e = h("div.files"), inner = h("div", { style: "position:relative" }), on = new Map();
  inner.style.height = files.length * H + "px";
  e.append(inner);
  const draw = () => {
    const from = Math.max(0, Math.floor(e.scrollTop / H) - 4), to = Math.min(files.length, Math.ceil((e.scrollTop + e.clientHeight) / H) + 4);
    for (const [i, p] of on) if (i < from || i >= to) { p.e.remove(); on.delete(i); }
    for (let i = from; i < to; i++) {
      const f = files[i];
      let p = on.get(i);
      if (!p) {
        const cut = f[4].lastIndexOf("\\"), c = h("input", { type: "checkbox", onchange: () => { f[3] = c.checked ? 4 : 0; draw(); changed(); } });
        const under = f[5] ? h("span.warn", {}, f[5][0].toUpperCase() + f[5].slice(1)) : h("span", {}, cut >= 0 ? f[4].slice(0, cut) : "");
        p = { c, n: h("span.amount"), e: h("label.file", { title: f[5] ? `${f[4]}\nCareful: ${f[5]}` : f[4] }, c, h("div.path", {}, h("b", {}, f[4].slice(cut + 1)), (f[5] || cut >= 0) && under)) };
        p.e.append(p.n);
        p.e.style.top = i * H + "px";
        on.set(i, p);
        inner.append(p.e);
      }
      p.c.checked = f[3] > 0;
      p.e.classList.toggle("off", !f[3]);
      text(p.n, withDone && f[3] && f[1] > 0 && f[2] < f[1] ? `${Math.floor(f[2] * 100 / f[1])}% of ${bytes(f[1])}` : bytes(f[1]));
    }
  };
  e.addEventListener("scroll", draw, { passive: true });
  new ResizeObserver(draw).observe(e);
  return { e, draw };
}
/** One number per file of the torrent; ones we can't see stay normal. */
function prios(files) {
  const p = new Array(files.reduce((m, f) => Math.max(m, f[0] + 1), 0)).fill(4);
  for (const f of files) p[f[0]] = f[3];
  return p;
}

// ---------- adding ----------

/** Does something with all of them, a few at a time. */
async function several(all, what) {
  const left = [...all];
  await Promise.all(Array.from({ length: 16 }, async () => { while (left.length) await what(left.shift()); }));
}

async function pickTorrents() {
  try { looked(await invoke("pick_torrents")); } catch (e) { bad(e); }
}
const waiting = [];
let looking = false;
function looked(all, outside = false) {
  for (const a of all) {
    if (a.problem) toast("bad", `${a.file}: ${a.problem}`);
    else if (a.there) { toast("info", `Already in your list: ${a.name}`); invoke("forget", { tokens: [a.token] }); }
    else if (waiting.some(w => w.id === a.id)) { if (!a.choose) invoke("forget", { tokens: [a.token] }); }
    else waiting.push(Object.assign(a, { outside: outside || !!a.choose }));
  }
  if (waiting.length && !looking && !document.body.classList.contains("first")) lookAt(waiting.splice(0));
}
/** Ones in the list that wait until their files are seen: a magnet link whose files are known
 *  now, a torrent from the watched folder. Each is shown once by itself; Start shows it again. */
const offered = new Set(), choosing = new Set();
async function offerChoice(...ids) {
  ids = ids.filter(id => !choosing.has(id));
  ids.forEach(id => { choosing.add(id); offered.add(id); });
  // All that came together in one window.
  const all = await Promise.all(ids.map(id => invoke("files_to_choose", { id }).catch(e => { choosing.delete(id); toast("bad", `${rows.get(id)?.name || "A torrent"}: ${e}`); })));
  looked(all.filter(Boolean));
}
/** Not chosen: out of the list again. Nothing of it was downloaded. */
const unchosen = all => { const ids = all.filter(f => f.choose).map(f => f.choose); if (ids.length) invoke("remove", { ids, files: false }).then(news).catch(bad); };
function lookAt(found) {
  looking = true;
  let taken = false;
  const done = () => {
    looking = false;
    found.forEach(f => choosing.delete(f.choose));
    const tokens = found.filter(f => !f.choose).map(f => f.token);
    if (!taken && tokens.length) invoke("forget", { tokens }).catch(() => {});
    if (waiting.length) lookAt(waiting.splice(0));
  };
  const how = { wide: true, outside: found.some(f => f.outside), onclose: done };
  const later = h("input", { type: "checkbox", checked: found.every(f => f.later) }), inOrder = h("input", { type: "checkbox" });
  const add = async (close, which) => {
    taken = true;
    close();
    const rest = found.filter(f => !which.includes(f));
    const tokens = rest.filter(f => !f.choose).map(f => f.token);
    if (tokens.length) invoke("forget", { tokens }).catch(() => {});
    unchosen(rest);
    await several(which, async f => {
      const prio = f.files.every(x => x[3] > 0) ? [] : prios(f.files);
      try {
        if (f.choose) await invoke("chosen", { id: f.choose, paused: later.checked, inOrder: inOrder.checked, prio });
        else await invoke("add", { what: { token: f.token, paused: later.checked, in_order: inOrder.checked, prio, labels: tags ? tags.value() : [] } });
        Scene.drop();
      } catch (e) { toast("bad", `${f.name}: ${e}`); }
    });
    news();
  };
  // Cancel takes the waiting ones out; Escape only closes, and they keep waiting.
  const cancel = close => { unchosen(found); close(); };
  const known = found.some(f => f.choose) && h("p", {}, found.length === 1 ? "Its list of files has arrived. Nothing has been downloaded yet: choose what you want." : "Their lists of files have arrived. Nothing has been downloaded yet: choose what you want.");
  // Ones that waited for a choice keep their folder: labels for them come from the menu afterwards.
  const tags = !found.some(f => f.choose) && labelPicker();
  const extras = h("div.inside", {}, h("label.check", {}, later, "Add it paused"), h("label.check", {}, inOrder, "Download in order, from start to end"), tags && tags.e);
  // The window only gets the first 20,000 files of each, also when several come together.
  const limited = found.some(f => f.files.length >= 20000);
  const limit = limited && h("div.alert", {}, "Only the first 20,000 files are shown and checked. The others download too, without a warning.");
  const warn = n => n > 0 && h("div.alert", {}, n === 1 ? "One file in here can harm your PC if you open it. It's marked below." : `${n} files in here can harm your PC if you open them. They're marked below.`);
  if (found.length === 1) {
    const f = found[0];
    const sum = h("span.left"), go = h("button.go", {}, "Add"), every = h("input", { type: "checkbox" });
    const files = fileList(f.files, false, () => refresh());
    const refresh = () => {
      const on = f.files.filter(x => x[3] > 0);
      text(sum, `${bytes(on.reduce((s, x) => s + x[1], 0))} in ${count(on.length, "file", "files")}${limited ? " shown" : ""}`);
      every.checked = on.length === f.files.length;
      every.indeterminate = on.length > 0 && !every.checked;
      go.disabled = !on.length;
    };
    every.addEventListener("change", () => { const v = every.checked ? 4 : 0; f.files.forEach(x => { x[3] = v; }); files.draw(); refresh(); });
    files.e.style.height = Math.max(88, Math.min(300, f.files.length * 44)) + "px";
    box(close => {
      go.addEventListener("click", () => add(close, [f]));
      return [
        h("h2", {}, f.name), known, warn(f.files.filter(x => x[5]).length),
        limit,
        f.files.length > 1 && h("label.allfiles", {}, every, limited ? "All files shown" : "All files"), files.e, extras,
        h("footer", {}, sum, h("button.plain", { onclick: () => cancel(close) }, "Cancel"), go),
      ];
    }, how);
    refresh();
    return;
  }
  // Several at once: which ones, with everything in them.
  const asFiles = found.map((f, i) => {
    const n = f.files.filter(x => x[5]).length;
    return [i, f.size, 0, 4, f.name, n ? `${count(n, "file", "files")} in it can harm your PC if opened` : null];
  });
  const sum = h("span.left"), go = h("button.go", {}, "Add");
  const refresh = () => {
    const on = asFiles.filter(x => x[3] > 0);
    text(sum, `${bytes(on.reduce((s, x) => s + x[1], 0))} in ${count(on.length, "torrent", "torrents")}`);
    go.disabled = !on.length;
  };
  const files = fileList(asFiles, false, refresh);
  files.e.style.height = Math.min(300, asFiles.length * 44) + "px";
  extras.firstChild.lastChild.data = "Add them paused";
  box(close => {
    go.addEventListener("click", () => add(close, found.filter((_, i) => asFiles[i][3] > 0)));
    return [h("h2", {}, `Add ${found.length} torrents`), known, limit, files.e, extras, h("footer", {}, sum, h("button.plain", { onclick: () => cancel(close) }, "Cancel"), go)];
  }, how);
  refresh();
}

let linkBox = null;
const words = t => t.split(/\s+/).filter(Boolean);
/** `outside`: see `box`. */
function magnet(given = "", outside = false) {
  // One window for all of them, however many a website sends.
  if (linkBox) {
    linkBox.value = [...new Set([...words(linkBox.value), ...words(given)])].join("\n");
    if (outside) linkBox.closest(".box").focus({ preventScroll: true });
    return;
  }
  const link = h("textarea", { autofocus: !outside, spellcheck: false, placeholder: "magnet:?xt=urn:btih:…", value: given, "aria-label": "Magnet links" });
  const wrong = h("p.wrong", { role: "alert" }), later = h("input", { type: "checkbox" }), go = h("button.go", {}, "Add"), tags = labelPicker();
  box(close => {
    go.addEventListener("click", async () => {
      const links = words(link.value), now = new Set(links.slice(0, 100)), left = [];
      if (!links.length) return;
      go.disabled = true;
      let why = "";
      for (const l of now) {
        try { await invoke("add_magnet", { link: l, paused: later.checked, labels: tags.value() }); Scene.drop(); } catch (e) { left.push(l); why = String(e); }
      }
      go.disabled = false;
      news();
      // Also what came in meanwhile. The broken ones go last, so they never block the others.
      const rest = words(link.value).filter(l => !now.has(l));
      if (!left.length && !rest.length) { close(); return; }
      link.value = [...rest, ...left].join("\n");
      text(wrong, [left.length === 1 ? why : left.length && `${left.length} links didn't work. ${why}`, rest.length && `${count(rest.length, "link is", "links are")} still in here. Press Add again for ${rest.length === 1 ? "it" : "them"}.`].filter(Boolean).join(" "));
    });
    link.addEventListener("keydown", ev => { if (ev.key === "Enter" && !ev.shiftKey) { ev.preventDefault(); go.click(); } });
    return [
      h("h2", {}, "Add a magnet link"), h("p", {}, "One link per line. Once its list of files arrives, you choose what to download. Nothing is downloaded before that."),
      h("div.inside", {}, link, wrong, h("label.check", {}, later, "Add it paused"), tags.e),
      h("footer", {}, h("span.left"), h("button.plain", { onclick: close }, "Cancel"), go),
    ];
  }, { outside, onclose: () => { linkBox = null; } });
  linkBox = link;
}

/** Makes a torrent of a file or folder from the download folder, saves it, and shares it. */
function share() {
  let what = null, making = false;
  const wrong = h("p.wrong", { role: "alert" }), status = h("p.hint", { role: "status" });
  const picked = h("p.picked", {}, "Nothing chosen yet. Only what's inside your download folder can be shared.");
  const trackers = h("textarea", { spellcheck: false, placeholder: "udp://tracker.example.org:6969/announce", "aria-label": "Trackers, one per line" });
  const seeds = h("textarea.small", { spellcheck: false, placeholder: "https://example.org/files/", "aria-label": "Web seeds, one per line" });
  const priv = h("input", { type: "checkbox" }), now = h("input", { type: "checkbox", checked: true });
  const go = h("button.go", { disabled: true }, "Make");
  const pick = async folder => {
    if (making) return;
    text(wrong, "");
    try {
      const p = await invoke("make_pick", { folder });
      if (!p) return;
      what = p;
      text(picked, `${p.name}: ${count(p.files, "file", "files")}, ${bytes(p.bytes)}`);
      go.disabled = false;
    } catch (e) { text(wrong, String(e)); }
  };
  box(close => {
    go.addEventListener("click", async () => {
      if (making) { invoke("make_stop").catch(bad); return; }
      if (!what) return;
      making = true;
      text(wrong, "");
      go.textContent = "Stop";
      status.textContent = "Reading its files…";
      const off = listen("make-progress", ev => {
        const { done, all } = ev.payload;
        if (all) status.textContent = `Reading its files… ${Math.floor(done * 100 / all)}%`;
      });
      try {
        const r = await invoke("make_torrent", { path: what.path, trackers: trackers.value, webSeeds: seeds.value, private: priv.checked, share: now.checked });
        close();
        toast("good", r.saved && r.shared ? "Saved, and it's shared now." : r.saved ? "The torrent file is saved." : r.shared ? "It's shared now. The torrent file wasn't saved." : "Made, but not saved: you closed the window that asked where.");
        if (r.shared) news();
      } catch (e) { text(wrong, String(e)); status.textContent = ""; }
      finally { making = false; go.textContent = "Make"; (await off)(); }
    });
    return [
      h("h2", {}, "Share your own files"),
      h("p", {}, "Honryuu makes a torrent file you can give to others. It's read by the boxed download part, so it has to be in your download folder."),
      h("div.inside", {},
        h("div.picks", {}, h("button.plain", { onclick: () => pick(false) }, "A file…"), h("button.plain", { onclick: () => pick(true) }, "A folder…")),
        picked,
        h("label.field-name", {}, "Trackers, one per line"), trackers,
        h("label.field-name", {}, "Web seeds, if it's on a website too"), seeds,
        h("label.check", {}, priv, "Private: only through its trackers, no DHT or peer exchange"),
        h("label.check", {}, now, "Share it now"),
        h("p.hint", {}, "Without a tracker, others find it through the DHT. Everyone who gets the torrent sees its trackers and web seeds, and the names of its files."),
        status, wrong),
      h("footer", {}, h("span.left"), h("button.plain", { onclick: () => { if (making) invoke("make_stop").catch(bad); close(); } }, "Cancel"), go),
    ];
  });
}

/** What Windows opened with Honryuu: a torrent file, or a magnet link on a website. */
let fetching = false, moreOpened = false;
async function opened() {
  if ($("app").hidden) return; // the first start asks its questions first
  if (fetching) { moreOpened = true; return; }
  fetching = true;
  do {
    moreOpened = false;
    // Several files come one by one. This way they end up in one window.
    await new Promise(ok => setTimeout(ok, 300));
    try {
      const o = await invoke("opened");
      looked(o.torrents, true);
      if (o.links.length) magnet(o.links.join("\n"), true);
      if (o.more) toast("bad", `That was too much at once. ${count(o.more, "file or link was", "files or links were")} left out: open ${o.more === 1 ? "it" : "them"} again.`);
    } catch (e) { bad(e); }
  } while (moreOpened);
  fetching = false;
}

// ---------- details ----------

let sideId = null, page = "about", sideTimer = 0, sideParts = null, asked = 0;
function side() {
  quick();
  const id = picked.size === 1 ? [...picked][0] : null;
  if (id === sideId && id) { sideNow(); return; }
  sideId = id && rows.has(id) ? id : null;
  const s = $("side");
  clearInterval(sideTimer);
  sideParts = null;
  if (!sideId) { s.hidden = true; s.replaceChildren(); redraw(); return; }
  s.hidden = place !== "list";
  const name = h("h3"), body = h("div.page");
  const pages = [["about", "Overview"], ["files", "Files"], ["trackers", "Trackers"], ["people", "People"]];
  const bar = h("div.pages", { role: "tablist" }, pages.map(([k, n]) => h("button", { role: "tab", "data-k": k, onclick: () => { page = k; openPage(); } }, n)));
  s.replaceChildren(h("header", {}, name, h("button.icon", { "aria-label": "Close", title: "Close", onclick: unpick }, shape("0 0 16 16", CROSS))), bar, body);
  sideParts = { name, body, bar };
  openPage();
  redraw();
}
function openPage() {
  const { body, bar } = sideParts;
  clearInterval(sideTimer);
  for (const b of bar.children) b.setAttribute("aria-selected", b.dataset.k === page);
  body.className = "page" + (page === "about" ? "" : " list");
  body.replaceChildren();
  sideParts.about = sideParts.files = null;
  if (page === "about") buildAbout();
  else {
    body.append(h("p.hint", { style: "padding:14px 18px;margin:0" }, "One moment…"));
    sidePoll();
    sideTimer = setInterval(sidePoll, page === "files" ? 3000 : 2000);
  }
  sideNow();
}
function buildAbout() {
  const id = sideId, dl = h("dl"), v = {};
  for (const [k, n] of [["state", "State"], ["done", "Downloaded"], ["left", "Time left"], ["shared", "Shared"], ["time", "Shared for"], ["people", "Connected"], ["known", "Seen so far"], ["place", "In the queue"], ["kind", "Kind"], ["folder", "Folder"], ["added", "Added"], ["finished", "Finished"], ["made", "Torrent made"]]) {
    v[k] = h("dd");
    dl.append(h("dt", {}, n), v[k]);
  }
  const go = h("button.plain", { onclick: () => toggle([id]) }), inOrder = h("button.switch", { role: "switch", "aria-label": "Download in order" });
  inOrder.addEventListener("click", () => act([id], rows.get(id)?.inOrder ? "any_order" : "in_order"));
  sideParts.body.append(
    h("div.acts", {}, go, h("button.plain", { onclick: () => showFiles(id) }, "Show in folder"), h("button.plain", { onclick: ev => { const b = ev.currentTarget.getBoundingClientRect(); rowMenu(b.left, b.bottom + 6); } }, "More")),
    dl, h("div.set", { style: "margin-top:14px" }, h("span", {}, "Download in order", h("small", {}, "From start to end. Handy for watching early, a bit slower.")), inOrder));
  sideParts.about = { v, go, inOrder };
}
const STATES = { error: "Problem", paused: "Paused", choose: "Waits for your choice", queued: "Waiting its turn", checking: "Checking files", moving: "Moving its files", asking: "Asking what's in it", downloading: "Downloading", sharing: "Sharing", done: "Finished" };
function sideNow() {
  const r = rows.get(sideId);
  if (!r || !sideParts) return;
  text(sideParts.name, r.name);
  const a = sideParts.about;
  if (!a) return;
  const off = isOff(r);
  text(a.go, r.state === "moving" ? "Stop moving" : r.state === "choose" ? "Choose its files" : off ? "Start" : "Pause");
  a.inOrder.setAttribute("aria-checked", r.inOrder);
  text(a.v.state, r.state === "error" && r.error ? r.error : STATES[r.state] || "");
  text(a.v.done, r.hasFiles ? `${bytes(r.done)} of ${bytes(r.size)}` : "Not known yet");
  text(a.v.left, r.state === "downloading" && r.calm > 1024 ? duration((r.size - r.done) / r.calm) || "Very long" : "–");
  text(a.v.shared, bytes(r.uploaded) + (r.done > 0 ? ` (${r.uploaded >= 10 * r.done ? `${(r.uploaded / r.done).toLocaleString([], { maximumFractionDigits: 2 })} times` : `${(r.uploaded / r.done * 100).toFixed(0)}%`})` : ""));
  text(a.v.people, r.people ? `${people(r.people)}, ${r.seeds} with everything` : "Nobody");
  text(a.v.known, people(r.known));
  text(a.v.place, r.place >= 0 ? `Number ${r.place + 1}` + (r.forced ? ", started past it" : "") : "–");
  text(a.v.kind, !r.hasFiles ? "Not known yet" : r.private ? "Private" : "Open to everyone");
  text(a.v.folder, r.folder);
  a.v.shared.title = `${r.uploaded.toLocaleString()} bytes`;
  const day = (e, t) => {
    text(e, t ? new Date(t * 1000).toLocaleString([], { dateStyle: "medium", timeStyle: "short" }) : "–");
    e.hidden = e.previousElementSibling.hidden = !t;
  };
  text(a.v.time, longTime(r.sharedFor < 0 ? Date.now() / 1000 + r.sharedFor : r.sharedFor));
  day(a.v.added, r.added);
  day(a.v.finished, r.finished);
  day(a.v.made, r.created);
}
async function sidePoll() {
  const id = sideId, what = page, mine = ++asked;
  if (document.hidden && sideParts?.files) return;
  let d;
  try { d = await invoke("details", { id, what }); } catch { d = null; }
  if (id !== sideId || what !== page || mine !== asked || !sideParts) return;
  const body = sideParts.body;
  if (!d) {
    if (!sideParts.files) body.replaceChildren(h("p.hint", { style: "padding:14px 18px;margin:0" }, "No answer yet. It tries again by itself."));
    return;
  }
  if (what === "files") {
    const f = sideParts.files;
    if (f && f.files.length === d.length) {
      // A change of ours may not have arrived yet.
      const own = performance.now() - f.touched < 2500;
      d.forEach((x, i) => { f.files[i][2] = x[2]; if (!own) f.files[i][3] = x[3]; });
      f.list.draw();
      return;
    }
    if (!d.length) { body.replaceChildren(h("p.hint", { style: "padding:14px 18px;margin:0" }, "The files aren't known yet.")); return; }
    const mineFiles = { files: d, touched: -1e9 };
    mineFiles.list = fileList(d, true, () => { mineFiles.touched = performance.now(); invoke("priorities", { id, prio: prios(d) }).catch(bad); });
    mineFiles.list.e.style.height = "100%";
    sideParts.files = mineFiles;
    body.replaceChildren(mineFiles.list.e);
    return;
  }
  const at = body.scrollTop;
  if (what === "trackers") {
    const st = { works: "Works", fails: "No answer", asking: "Asking…", waiting: "Waiting" };
    body.replaceChildren(...d.map(([s, n, host, msg]) => h("div.server." + (s in st ? s : "waiting"), {}, h("b", {}, host), h("span", {}, (st[s] || "Waiting") + (s === "works" && n > 0 ? `, knows ${people(n)}` : "") + (msg ? `: ${msg}` : "")))));
    if (!d.length) body.append(h("p.hint", { style: "padding:14px 18px;margin:0" }, "This torrent has no trackers. People are found through each other."));
  } else {
    body.replaceChildren(...d.map(([ppm, down, up, came, enc, app]) => h("div.person", {}, h("b", {}, app || "Unknown program"),
      h("span", {}, [`has ${percent(ppm)}%`, down > 0 && "↓ " + speed(down), up > 0 && "↑ " + speed(up), came ? "came to you" : "", enc ? "encrypted" : ""].filter(Boolean).join(", ")))));
    if (!d.length) body.append(h("p.hint", { style: "padding:14px 18px;margin:0" }, "Nobody is connected right now."));
  }
  body.scrollTop = at;
}

// ---------- the light ----------

function lightSays() {
  const l = light, vpn = l.vpn || "your VPN";
  if (l.unguarded) switch (l.state) {
    case "silent": return [l.none ? "Waiting for an answer" : "No VPN, waiting for an answer", "Others see your own internet address"];
    case "up": return [l.none ? "Connected, no VPN" : "No VPN", "Others see your own internet address"];
    case "connecting": return ["Connecting…", "Without a VPN"];
    case "no-vpn": return ["No internet connection", "It flows again as soon as there is one"];
  }
  switch (l.state) {
    case "up": return ["Protected", l.port ? `Through ${vpn}${l.incoming ? ", others can reach you" : ""}` : `Through ${vpn}, without an open port`];
    case "silent": return ["Protected", `Through ${vpn}, waiting for the first answer`];
    case "connecting": return ["Connecting…", `Getting ready on ${vpn}`];
    case "no-vpn": return ["No VPN, everything stands still", `It flows again as soon as ${vpn} is on`];
    case "vpn-replaced": return ["Your VPN was replaced", "Choose it again in Settings"];
    case "failed": return ["Can't get through", "Trying again in a moment"];
    case "broken": return ["Can't start", !l.problem ? "Something is missing" : l.problem.length > 70 ? "Click here to see why" : l.problem];
    default: return ["Starting…", "One moment"];
  }
}
function lightCard() {
  const b = $("light").getBoundingClientRect(), [t, s] = lightSays(), l = light;
  const row = (n, v) => [h("dt", {}, n), h("dd", {}, v)];
  const ok = l.state === "up" || l.state === "silent";
  if (l.state === "vpn-replaced" && !l.unguarded) {
    const card = h("div.card", { role: "dialog", tabIndex: -1 }, h("h3", {}, t),
      h("p", {}, `${l.vpn || "Your VPN"} was reinstalled or replaced, so Windows sees a new adapter. Honryuu doesn't use one by itself: everything stands still until you choose it again.`),
      h("button.go", { onclick: () => { closeFloat(); setup(false); } }, "Choose it again"));
    closeFloat();
    float(card, b.right - 340, b.bottom + 8);
    card.focus({ preventScroll: true });
    return;
  }
  const card = h("div.card", { role: "dialog", tabIndex: -1 }, h("h3", {}, t), h("p", {}, l.state === "broken" ? l.problem : l.unguarded ? (l.none ? "You chose to use Honryuu without a VPN." : "“Only download through a VPN” is off in the settings.") + " Everything goes through your PC's own internet connection, and everyone you connect to sees your address." : ok ? "Everything goes through your VPN. If it drops, the downloads stop at once and go on when it's back." : s + "."),
    h("dl", {}, row("VPN", l.unguarded ? "Not used" : l.vpn || "–"), row("Open port", l.port ? String(l.port) : "None"), row("Connections that came to you", (l.incoming || 0).toLocaleString()), row("Found without trackers through", l.nodes > 0 ? `${l.nodes.toLocaleString()} PCs` : "–"),
      !l.unguarded && row("Attempts past the VPN", l.outside ? `${l.outside.toLocaleString()}, all stopped` : "None")));
  closeFloat();
  float(card, b.right - 340, b.bottom + 8);
  card.focus({ preventScroll: true });
}

// ---------- news ----------

let nowDown = 0, asking = false, again = false;
async function news() {
  if (asking) { again = true; return; }
  asking = true;
  try {
    const n = await invoke("news", { since: rev });
    if (n.fresh) { rows.clear(); }
    rev = n.rev;
    for (const a of n.rows) {
      const r = {};
      FIELDS.forEach((k, i) => { r[k] = a[i]; });
      const old = rows.get(r.id);
      // Evened out, so the time left doesn't jump about.
      r.calm = r.state !== "downloading" ? 0 : old?.calm ? old.calm * .85 + r.down * .15 : r.down;
      if (!old && !n.fresh) newcomers.add(r.id);
      rows.set(r.id, r);
    }
    for (const id of n.gone) { rows.delete(id); picked.delete(id); newcomers.delete(id); if (cursor === id) cursor = null; }
    if (n.fresh) for (const id of picked) if (!rows.has(id)) picked.delete(id);
    const many = n.notices.filter(x => x[0] === "good");
    many.slice(0, 8).forEach(() => Scene.lantern());
    if (many.length > 3) toast("good", `${many.length} downloads finished`);
    else many.forEach(x => toast("good", `Finished: ${x[1]}`));
    n.notices.filter(x => x[0] !== "good").forEach(x => toast(x[0] === "bad" ? "bad" : "info", x[1]));
    light = n.light;
    const listChanged = n.fresh || n.rows.length || n.gone.length;
    firstNews = false;
    if (listChanged) { drawMenu(); if (place === "list") arrange(); side(); }
    const toChoose = [...rows.values()].filter(r => r.state === "choose" && !offered.has(r.id)).slice(0, 50);
    if (toChoose.length) offerChoice(...toChoose.map(r => r.id));
    top_();
  } catch (e) { pageError(e); }
  asking = false;
  if (again) { again = false; news(); }
}
function top_() {
  let down = 0, up = 0, busy = 0, share = 0;
  for (const r of rows.values()) { down += r.down; up += r.up; if (r.down > 0) busy++; if (r.up > 0) share++; }
  nowDown += (down - nowDown) * (down ? .6 : 1);
  const [n, u] = bytes(nowDown).split(" ");
  text($("s-down"), n);
  text($("s-down-u"), u + "/s");
  text($("s-up"), speed(up));
  text($("s-sum"), rows.size ? [busy && `${busy} downloading`, share && `${share} sharing`].filter(Boolean).join(", ") : "");
  const l = $("light"), [t, s] = lightSays(), shown = light.unguarded && ["up", "silent"].includes(light.state) ? "unguarded" : light.state;
  if (l.dataset.state !== shown) l.dataset.state = shown;
  text($("l-title"), t);
  text($("l-text"), s);
  const runs = light.state === "up" || light.state === "silent";
  document.body.classList.toggle("waits", !runs);
  Scene.still(!runs);
  // 20 MB/s is a torrent of water; a few kB/s already move it.
  Scene.flow(Math.min(1, Math.log1p((down + up * .5) / 20000) / Math.log1p(1000)));
  const slow = $("b-slow");
  slow.setAttribute("aria-pressed", !!light.slow);
  slow.title = light.slow ? "Slower speed is on" : "Slower speed";
}

// ---------- settings ----------

let chosen = null;
function field(c, k, { min = 0, max = 2000000, times = 1 } = {}) {
  const i = h("input.field", { type: "number", min, max, value: Math.round(c[k] / times * 10) / 10 });
  i.addEventListener("change", () => {
    const v = Math.max(min, Math.min(max, Number(i.value) || 0));
    i.value = v;
    c[k] = Math.round(v * times);
    invoke("set", { name: k, value: c[k] }).catch(bad);
  });
  return i;
}
function flip(c, k, after) {
  const b = h("button.switch", { role: "switch", "aria-checked": String(c[k]) });
  b.addEventListener("click", () => {
    c[k] = !c[k];
    b.setAttribute("aria-checked", c[k]);
    invoke("set", { name: k, value: c[k] }).then(() => { after?.(); news(); }).catch(bad);
  });
  return b;
}
/** Finished torrents that share no more leave the list after some days. What it would take now is shown. */
function forgetting(c) {
  const f = field(c, "forget_days", { max: 3650 }), now = h("small");
  const look = () => {
    const days = Number(f.value) || 0, gone = [...rows.values()].filter(r => r.state === "done" && r.finished > 0 && Date.now() / 1000 - r.finished >= days * 86400).length;
    now.textContent = !days ? "0 never forgets." : gone ? `Right now that would be ${gone === 1 ? "1 torrent" : gone + " torrents"}.` : "Right now that would be none.";
  };
  f.addEventListener("input", look);
  look();
  return h("div.set", {}, h("span", {}, "Forget finished torrents after", h("small", {}, "Only ones that no longer share leave the list. Their files stay, and History keeps them to add again."), now), h("div.put", {}, f, "days"));
}

// ---------- the password for the window ----------

let guarded = false, used = Date.now();
let version = "";
/** The lock in front of everything: the page has nothing else until the password is right. */
function gate() {
  guarded = true;
  return new Promise(done => {
    const pw = h("input.field.wide", { type: "password", autocomplete: "current-password", "aria-label": "Password" });
    const wrong = h("p.wrong", { role: "alert" }), help = h("p.hint", { hidden: true }, "Close Honryuu with its icon next to the clock (right-click it). Then delete the file “window password” in %LOCALAPPDATA%\\Honryuu, and start Honryuu again. Your torrents stay as they are.");
    const go = h("button.go", { type: "submit" }, "Open");
    const shade = h("div.shade", {}, h("form.box", {
      role: "dialog", "aria-modal": "true", "aria-label": "Honryuu is locked",
      onsubmit: async ev => {
        ev.preventDefault();
        go.disabled = true;
        try {
          await invoke("gate_enter", { password: pw.value });
          shade.remove();
          done();
        } catch (e) { wrong.textContent = String(e); pw.select(); } finally { go.disabled = false; }
      },
    }, h("h2", {}, "Honryuu is locked"), h("p", {}, "Downloads go on meanwhile."), h("div.inside", {}, pw, wrong, help),
      h("footer", {}, h("span.left", {}, h("button.plain", { type: "button", onclick: () => { help.hidden = !help.hidden; } }, "Forgot it?")), go)));
    $("layer").append(shade);
    pw.focus();
  });
}
/** Set, change or take off the password. */
function password(c, button) {
  const field = (label, auto) => h("input.field.wide", { type: "password", autocomplete: auto, "aria-label": label, placeholder: label, autofocus: label !== "Once more" && (auto === "current-password" || !c.gate) });
  const old = c.gate && field("Your password now", "current-password"), now = field(c.gate ? "The new one" : "Password", "new-password"), again = field("Once more", "new-password");
  const wrong = h("p.wrong", { role: "alert" });
  const put = async (close, off) => {
    if (!off && now.value !== again.value) { wrong.textContent = "The two don't match."; return; }
    try {
      await invoke("gate_set", { old: old ? old.value : "", new: off ? "" : now.value });
      c.gate = !off;
      guarded ||= c.gate;
      close();
      button.textContent = c.gate ? "Change" : "Set";
      toast("good", off ? "The window has no password any more." : "Done. The window locks when it goes away to the clock, and after 10 minutes without use.");
    } catch (e) { wrong.textContent = String(e); }
  };
  box(close => [
    h("h2", {}, c.gate ? "Change the password" : "A password for the window"),
    h("p", {}, "Honryuu asks for it when it starts, when the window comes back from the clock, and after 10 minutes without use. Downloads go on while it's locked. It doesn't encrypt anything: whoever can use your Windows account can still find the files."),
    h("div.inside.stack", {}, old, now, again, wrong),
    h("footer", {}, h("span.left", {}, c.gate && h("button.plain", { onclick: () => put(close, true) }, "Take it off")), h("button.plain", { onclick: close }, "Cancel"), h("button.go", { onclick: () => put(close, false) }, c.gate ? "Change" : "Set")),
  ]);
}
// Ten minutes without a key or the mouse: locked.
for (const e of ["pointerdown", "pointermove", "keydown", "wheel"]) addEventListener(e, () => { used = Date.now(); }, { passive: true, capture: true });
setInterval(() => { if (guarded && Date.now() - used > 600000) invoke("gate_close").catch(() => {}); }, 30000);

/** Labels that have a folder of their own inside the download folder. */
function labelFolders(c) {
  const known = [...new Set([...rows.values()].flatMap(r => r.labels), ...c.label_folders)].sort(byName.compare).slice(0, 30);
  if (!known.length) return set("A folder for each label", "Once you have labels, each one can get a folder of its own here. Torrents added with it go there.");
  const sep = c.folder.endsWith("\\") ? "" : "\\";
  return h("div", {}, set("A folder for each label", "Torrents added with such a label go into its folder, inside your download folder. Ones already in your list stay where they are."), known.map(l => {
    const on = c.label_folders.includes(l), b = h("button.switch", { role: "switch", "aria-label": `A folder for “${l}”`, "aria-checked": String(on) });
    b.addEventListener("click", () => {
      const now = b.getAttribute("aria-checked") !== "true";
      invoke("set", { name: "label_folder", value: [l, now] }).then(() => {
        b.setAttribute("aria-checked", String(now));
        c.label_folders = now ? [...c.label_folders, l] : c.label_folders.filter(x => x !== l);
      }).catch(e => toast("bad", String(e)));
    });
    return set(h("span", {}, chip(l)), `${c.folder}${sep}${l}`, b);
  }));
}

/** A block list from a file: addresses nobody in a torrent may come from or be reached at. */
function blockRow(c) {
  const note = b => b ? `${b.name}: ${count(b.ranges, "range", "ranges")} of addresses are refused.` : "Off. From a file: a .p2p, eMule's .dat, or one address or range per line. Most lists are old and catch little: they don't replace the VPN.";
  const buttons = h("span.buttons");
  const row = set("Block list", note(c.block_list), buttons);
  const draw = b => {
    text(row.querySelector("small"), note(b));
    buttons.replaceChildren(
      h("button.plain", { onclick: async ev => {
        const btn = ev.currentTarget;
        btn.disabled = true;
        try {
          const r = await invoke("block_pick");
          if (r) { draw(r); toast("good", r.skipped ? `Taken. ${count(r.skipped, "line was", "lines were")} unreadable and left out.` : "Taken. It counts at once."); }
        } catch (e) { toast("bad", String(e)); }
        finally { btn.disabled = false; }
      } }, b ? "Another…" : "Choose…"),
      b ? h("button.plain", { onclick: () => invoke("block_remove").then(() => draw(null)).catch(bad) }, "Remove") : "");
  };
  draw(c.block_list);
  return row;
}

/** Which address the outside sees, beside the one the VPN says is its own. */
async function leakCheck(button) {
  const was = button.textContent, row = button.closest(".set"), note = row.querySelector("small");
  button.disabled = true;
  button.textContent = "Asking…";
  try {
    const r = await invoke("leak_check");
    note.textContent = r.own ? `Others see ${r.seen}. No VPN is used, so that's the address of your own connection.`
      : r.same === true ? `Others see ${r.seen}, the VPN's own address. Nothing leaks.`
      : r.same === false ? `Others see ${r.seen}, but the VPN says its address is ${r.vpn}. Some VPNs use several; if it stays like this, check your VPN.`
      : `Others see ${r.seen}. Your VPN doesn't say its own address, so compare it with what the VPN's app shows.`;
    row.dataset.leak = r.same === false ? "odd" : "ok";
  } catch (e) { toast("bad", String(e)); }
  finally { button.disabled = false; button.textContent = was; }
}

/** Asks GitHub (through the VPN, if one is used) whether there's a newer Honryuu, and offers it. */
async function updates(button) {
  const was = button.textContent;
  button.disabled = true;
  button.textContent = "Checking…";
  let u;
  try { u = await invoke("update_check"); }
  catch (e) { toast("bad", String(e)); return; }
  finally { button.disabled = false; button.textContent = was; }
  if (!u.newer) { toast("good", `Honryuu ${u.current} is the newest.`); return; }
  const status = h("p.hint", { role: "status" });
  let going = false;
  box(close => {
    const go = h("button.go", { onclick: async () => {
      if (going) return;
      going = true;
      go.disabled = true;
      const says = light.unguarded ? "Downloading…" : "Downloading through the VPN…";
      status.textContent = says;
      const off = listen("update-progress", ev => {
        const { done, total } = ev.payload;
        status.textContent = total ? `${says} ${Math.floor(done * 100 / total)}%` : says;
      });
      try {
        await invoke("update_install");
        status.textContent = "Checked and started. Honryuu closes in a moment and opens again by itself, updated.";
      } catch (e) { status.textContent = String(e); go.disabled = false; going = false; }
      finally { (await off)(); }
    } }, "Update now");
    return [
      h("h2", {}, `Honryuu ${u.latest} is out`),
      h("p", {}, `You have ${u.current}. The update keeps your torrents, settings and history. Honryuu closes for a moment while it's installed and opens again by itself.`),
      u.notes && h("div.inside", {}, h("pre.notes", {}, u.notes)),
      status,
      h("footer", {}, h("span.left"), h("button.plain", { onclick: close }, "Later"), go),
    ];
  });
}

/** The extra firewall lock from the setup, as Windows has it now. Honryuu only looks. */
function firewallRow(c) {
  const row = (note, ...put) => set("Extra firewall lock", note, ...put);
  switch (c.firewall) {
    case "on": return row(!c.require_vpn ? "On. It blocks downloads over your cable and Wi-Fi while no VPN is used. To take it out, run the setup again." : "Wired and Wi-Fi rules are on. They don't cover mobile broadband and can block a TAP VPN.");
    case "changed": return row("Check Windows Firewall and the four rules. Some protection is missing or has changed.");
    case "unreadable": return row("Windows doesn't say right now whether it's there.");
    case "missing": {
      const b = h("button.plain", { onclick: () => invoke("firewall_forget").then(() => { b.closest(".set").remove(); }).catch(bad) }, "I removed it");
      return row("Gone. It was there before. If you didn't remove it, run the setup again to put it back.", b);
    }
    default: return null;
  }
}

/** "Only download through a VPN": on at once, off only after two warnings. Without any VPN chosen, on means choosing one. */
function vpnRule(c, choose) {
  const b = h("button.switch", { role: "switch", "aria-checked": String(c.require_vpn) });
  const put = on => {
    c.require_vpn = on;
    b.setAttribute("aria-checked", on);
    invoke("set", { name: "require_vpn", value: on }).then(news).catch(e => { c.require_vpn = !on; b.setAttribute("aria-checked", !on); bad(e); });
  };
  const keep = close => h("button.plain", { onclick: close, autofocus: true }, "Keep the VPN");
  const sure = () => box(close => [
    h("h2", {}, "Are you sure?"),
    h("p", {}, "Honryuu then uses your PC's own internet connection, also for torrents in the queue and ones from your watched folder. The light says “No VPN” as long as it's off, and you can switch it back on here at any time."),
    h("div.inside", {}, h("span.hint", {}, "The optional firewall rules cover wired and Wi-Fi connections. They don't cover mobile broadband or guarantee that your traffic uses a VPN.")),
    h("footer", {}, h("span.left"), keep(close), h("button.bad", { onclick: () => { close(); put(false); } }, "Download without a VPN")),
  ]);
  b.addEventListener("click", () => !c.vpn ? choose() : c.require_vpn ? box(close => [
    h("h2", {}, "Download without a VPN?"),
    h("p", {}, WITHOUT),
    h("footer", {}, h("span.left"), keep(close), h("button.bad", { onclick: () => { close(); sure(); } }, "Go on")),
  ]) : put(true));
  return b;
}
const WITHOUT = "Everyone you download from or share with then sees your own internet address, and so does whoever watches torrents. In many countries that can lead to letters or fines.";
const set = (name, note, ...put) => {
  for (const b of put) if (b instanceof Element && b.matches(".switch:not([aria-label])")) b.setAttribute("aria-label", name);
  return h("div.set", {}, h("span", {}, name, note && h("small", {}, note)), h("div.put", {}, put));
};
function clock(c, k) {
  const two = n => String(n).padStart(2, "0"), i = h("input.field", { type: "time", value: `${two(Math.floor(c[k] / 60))}:${two(c[k] % 60)}` });
  i.addEventListener("change", () => {
    const [a, b] = i.value.split(":").map(Number);
    if (!Number.isFinite(a) || !Number.isFinite(b)) return;
    c[k] = a * 60 + b;
    invoke("set", { name: k, value: c[k] }).then(news).catch(bad);
  });
  return i;
}
/** The switch for Windows, and what's still missing after it. */
function opening(o) {
  const b = h("button.switch", { role: "switch", "aria-label": "Open torrent files and magnet links" });
  const left = h("small"), choose = h("button.plain", { onclick: () => invoke("opens_choose").catch(bad) }, "Choose in Windows");
  const all = h("div", {}, set("Open torrent files and magnet links", "A double click on a torrent file, or a magnet link on a website, comes to Honryuu. It still asks before it adds anything.", b), h("div.set", {}, h("span", {}, left), h("div.put", {}, choose)));
  const draw = () => {
    b.setAttribute("aria-checked", o.on);
    all.lastChild.hidden = !o.on;
    choose.hidden = o.torrents && o.magnets;
    text(left, o.torrents && o.magnets ? "Windows opens both with Honryuu." : o.torrents ? "Torrent files open with Honryuu. Magnet links still go to another program: choose Honryuu for them too." : o.magnets ? "Magnet links open with Honryuu. Torrent files still go to another program: choose Honryuu for them too." : "One more step, and only you can do it: choose Honryuu for both on Windows' own page.");
  };
  const look = async () => { try { o = await invoke("opens_state"); draw(); } catch (e) { bad(e); } };
  b.addEventListener("click", async () => {
    b.disabled = true;
    try {
      await invoke("opens_set", { on: !o.on });
      if (!o.on) await invoke("opens_choose");
    } catch (e) { bad(e); }
    b.disabled = false;
    await look();
  });
  // Back from Windows' page: what did they choose?
  const back = () => { if (all.isConnected) look(); else removeEventListener("focus", back); };
  addEventListener("focus", back);
  draw();
  return all;
}
/** Started by Windows, and what to do if Windows was told not to. */
function starting(s) {
  const b = h("button.switch", { role: "switch", "aria-label": "Start with Windows" });
  const all = h("div", {}, set("Start with Windows", "The window opens as you left it, even if it was minimized.", b),
    set("", "Honryuu is switched off in Windows' own list, so it doesn't start. Only you can switch it on there.", h("button.plain", { onclick: () => invoke("startup_choose").catch(bad) }, "Open the list")));
  const draw = () => { b.setAttribute("aria-checked", s.on); all.lastChild.hidden = !s.blocked; };
  const look = async () => { try { s = await invoke("startup_state"); draw(); } catch (e) { bad(e); } };
  b.addEventListener("click", async () => {
    b.disabled = true;
    try { await invoke("startup_set", { on: !s.on }); } catch (e) { bad(e); }
    b.disabled = false;
    await look();
  });
  const back = () => { if (all.isConnected) look(); else removeEventListener("focus", back); };
  addEventListener("focus", back);
  draw();
  return all;
}
/** The folder whose new torrent files are added by themselves. */
function watching(c) {
  const b = h("button.switch", { role: "switch", "aria-label": "Add new torrents from a folder" });
  const where = h("div"), all = h("div", {}, set("Add new torrents from a folder", "Every new torrent file you put in it is added by itself. What's in there already stays out.", b), where, set("Start them right away", "Off: they're added paused and wait for you.", flip(c, "watch_start")));
  const change = async (on, other) => {
    b.disabled = true;
    try { c.watch = await invoke("watch_set", { on, other }); draw(); } catch (e) { bad(e); }
    b.disabled = false;
  };
  const draw = () => {
    b.setAttribute("aria-checked", c.watch.on);
    where.hidden = all.lastChild.hidden = !c.watch.on;
    where.replaceChildren(set("The folder", c.watch.folder, h("button.plain", { onclick: () => change(true, true) }, "Change")), set("", "Best is a folder only for this. In your Downloads folder, a website could put a torrent there too."));
  };
  b.addEventListener("click", () => change(!c.watch.on, false));
  draw();
  return all;
}
async function settings() {
  let c, o, s;
  try { [c, o, s] = await Promise.all([invoke("settings"), invoke("opens_state"), invoke("startup_state")]); } catch (e) { bad(e); return; }
  const plan = h("div", {}, set("From", null, clock(c, "slow_from"), "to", clock(c, "slow_to")), set("On these days", null, h("div.days", {}, [1, 2, 3, 4, 5, 6, 0].map(d => {
    const name = new Date(2024, 8, 1 + d).toLocaleDateString([], { weekday: "long" }), b = h("button", { "aria-label": name, title: name, "aria-pressed": String(!!(c.slow_days >> d & 1)) }, name.slice(0, 2));
    b.addEventListener("click", () => {
      c.slow_days ^= 1 << d;
      b.setAttribute("aria-pressed", !!(c.slow_days >> d & 1));
      invoke("set", { name: "slow_days", value: c.slow_days }).then(news).catch(bad);
    });
    return b;
  }))));
  const port = h("div", {}, set("Port", "The one your VPN gave you. 0 means none.", field(c, "manual_port", { max: 65535 })));
  const see = () => { plan.hidden = !c.slow_plan; port.hidden = c.natpmp; };
  see();
  const stays = h("button.switch", { role: "switch", "aria-label": "Keep running when the window is closed", "aria-checked": String(c.on_close === 1), onclick: () => {
    c.on_close = c.on_close === 1 ? 2 : 1;
    stays.setAttribute("aria-checked", c.on_close === 1);
    invoke("set", { name: "on_close", value: c.on_close }).catch(bad);
  } });
  box(close => [
    h("h2", {}, "Settings"),
    h("div.inside.sets", {},
      h("h3", {}, "VPN and folder"),
      set(c.vpn_name || "No VPN", !c.vpn ? "Everything uses your normal internet connection." : c.require_vpn ? "Everything goes through this VPN, or nowhere." : "Not used while “Only download through a VPN” is off.", h("button.plain", { onclick: () => { close(); setup(false); } }, "Change")),
      set("Only download through a VPN", "Without it, everyone you connect to sees your own internet address.", vpnRule(c, () => { close(); setup(false); })),
      firewallRow(c),
      blockRow(c),
      set("What others see", `Asks icanhazip.com which address you have, ${c.require_vpn ? "through the VPN and " : ""}only now.`, h("button.plain", { onclick: ev => leakCheck(ev.currentTarget) }, "Check")),
      set("Downloads go to", c.folder, h("button.plain", { onclick: () => { close(); setup(false); } }, "Change")),
      h("h3", {}, "Speed"),
      set("Fastest download", "0 means no limit.", field(c, "down_limit"), "kB/s"),
      set("Fastest upload", "0 means no limit.", field(c, "up_limit"), "kB/s"),
      h("h3", {}, "Slower speed"),
      set("Download", null, field(c, "slow_down"), "kB/s"),
      set("Upload", null, field(c, "slow_up"), "kB/s"),
      set("Switch to it by the clock", "The turtle in the window switches it by hand.", flip(c, "slow_plan", see)), plan,
      h("h3", {}, "Queue and sharing"),
      set("Downloads at the same time", "The others wait their turn. All together, never more than 50 run at once.", field(c, "active_downloads", { min: 1, max: 50 })),
      set("Sharing at the same time", null, field(c, "active_seeds", { max: 50 })),
      set("Stop sharing after", "Of the torrent's own size. 100% gives back as much as you took, 0 never stops.", field(c, "stop_percent", { max: 1000000 }), "%"),
      set("Or after", "0 never stops.", field(c, "stop_minutes", { max: 100000, times: 60 }), "hours"),
      forgetting(c),
      h("h3", {}, "Labels"),
      labelFolders(c),
      h("h3", {}, "Watched folder"),
      watching(c),
      h("h3", {}, "Feeds"),
      feedsRow(),
      h("h3", {}, "Search"),
      searchSources(c),
      h("h3", {}, "Closing and starting"),
      set("Keep running when the window is closed", "It stays as a small icon next to the clock. Click it to open the window, right-click it to close Honryuu completely.", stays),
      s.can && starting(s),
      o.can && h("h3", {}, "Opening"),
      o.can && opening(o),
      h("h3", {}, "From another app"),
      set("Move in from qBittorrent", "With folders, progress and labels. You choose which.", h("button.plain", { onclick: () => { close(); moveIn(); } }, "Look")),
      h("h3", {}, "Privacy"),
      set("Password for the window", "It keeps others out of this window. Downloads go on while it's locked, and nothing is encrypted.", h("button.plain", { onclick: ev => password(c, ev.currentTarget) }, c.gate ? "Change" : "Set")),
      h("h3", {}, "Records"),
      set("Keep a history", "Every torrent you add is remembered, encrypted, until you clear it.", flip(c, "history")),
      h("h3", {}, "Finding people"),
      set("Without trackers too", "People find each other directly (DHT). Private torrents never use it.", flip(c, "dht")),
      set("Ask the people you're connected to", "They tell you about others who share the same torrent (peer exchange). Private torrents never use it.", flip(c, "pex")),
      set("Encrypted connections only", "Fewer people to connect to.", flip(c, "require_encryption")),
      set("Get a port from the VPN by itself", "Works with Proton. With it, others can reach you.", flip(c, "natpmp", see)), port,
      h("h3", {}, "Updates"),
      set(`Honryuu ${version}`, c.require_vpn ? "Only when you click, and only through the VPN." : "Only when you click.", h("button.plain", { onclick: ev => updates(ev.currentTarget) }, "Check for updates")),
      h("h3", {}, "When something goes wrong"),
      set("Problems", "What went wrong and when, without anything private.", h("button.plain", { onclick: showProblems }, "Show"))),
    h("footer", {}, h("span.left"), h("button.go", { onclick: close }, "Done")),
  ], { wide: true });
}

// ---------- closing ----------

/** The first time the window is closed. Afterwards it does what was chosen here. */
let leaving = false;
function closing() {
  invoke("heard").catch(() => {});
  if (leaving) return;
  leaving = true;
  const how = (close, keep) => () => { close(); invoke("close_how", { keep }).catch(bad); };
  box(close => [
    h("h2", {}, "Keep Honryuu running?"),
    h("p", {}, "Your torrents only go on while Honryuu runs. It can stay out of the way, as a small icon next to the clock."),
    h("div.inside", {}, h("span.hint", {}, "Windows may hide the icon behind the little arrow there. You can change your mind in the settings.")),
    h("footer", {}, h("span.left"), h("button.plain", { onclick: how(close, false) }, "Close completely"), h("button.go", { onclick: how(close, true) }, "Keep running")),
  ], { onclose: () => { leaving = false; } });
}

// ---------- which water ----------

function wear(w) {
  localStorage.setItem("water", w.id);
  document.documentElement.dataset.theme = w.id;
  Scene.wear(w);
  backdrop();
}
/** What shows at the window's edge while it's being resized. */
function backdrop() {
  const c = getComputedStyle(document.documentElement).getPropertyValue("--deep").trim();
  invoke("backdrop", { colour: [1, 3, 5].map(i => parseInt(c.slice(i, i + 2), 16)) }).catch(() => {});
}
function waters() {
  let open = true;
  const cards = WATERS.map(w => {
    const c = h("canvas"), b = h("button.water-card", { role: "radio", onclick: () => { wear(w); mark(); } }, c, h("span", {}, h("b", {}, w.name), h("i", { lang: "ja" }, w.ja), h("small", {}, w.says)));
    return [w, c, b];
  });
  const mark = () => { for (const [w, , b] of cards) { const on = w === waterNow(); b.setAttribute("aria-checked", on); b.tabIndex = on ? 0 : -1; } };
  mark();
  const grid = h("div.waters", { role: "radiogroup", "aria-label": "Water" }, cards.map(c => c[2]));
  grid.addEventListener("keydown", ev => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[ev.key];
    if (!step) return;
    ev.preventDefault();
    const [w, , b] = cards[(cards.findIndex(c => c[0] === waterNow()) + step + cards.length) % cards.length];
    wear(w);
    mark();
    b.focus();
  });
  const w = box(close => [h("h2", {}, "Choose your water"), h("div.inside", {}, grid), h("footer", {}, h("span.left"), h("button.go", { onclick: close }, "Done"))], { onclose: () => { open = false; } });
  w.box.classList.add("widest");
  Scene.pictures(cards.map(c => [c[0], c[1]]), () => open);
}
async function turtle() {
  try {
    const c = await invoke("settings");
    if (light.slow && !c.slow_on) { toast("info", "The clock switched it on. You can change the times in the settings."); return; }
    await invoke("set", { name: "slow_on", value: !c.slow_on });
    news();
  } catch (e) { bad(e); }
}

// ---------- VPN and folder (first start, and from the settings) ----------

/** The list of problems has something in it. Without settings there is no other way to it. */
let troubled = false;
async function setup(first, unread) {
  let vpn = null, folder, timer, now = { vpn: null };
  if (first) folder = await invoke("first_folder");
  else { now = await invoke("settings"); vpn = now.vpn; folder = now.folder; }
  const vpns = h("div", { role: "radiogroup", "aria-label": "VPN" }), where = h("span", {}, folder), wrong = h("p.wrong", { role: "alert" });
  const go = h("button.go", { disabled: true }, first ? "Start" : "Use these");
  let before = "";
  const look = async () => {
    const all = await invoke("vpns").catch(() => []);
    // Only one VPN is on: that's most likely the one.
    const on = all.filter(v => v.up);
    if (vpn === null && on.length === 1) vpn = on[0].id;
    const key = JSON.stringify([all, vpn]);
    if (key === before) return;
    before = key;
    const focused = vpns.contains(document.activeElement) ? document.activeElement.dataset.id : null;
    vpns.replaceChildren(...all.map(v => h("button.vpn" + (v.up ? ".up" : ""), {
      role: "radio", "aria-checked": String(v.id === vpn), "data-id": v.id, onclick: () => { vpn = v.id; look(); },
    }, h("span.lamp"), h("span", {}, h("b", {}, v.name), h("small", {}, (v.up ? "Connected" : "Not connected") + (v.kind && v.kind !== v.name ? `, ${v.kind}` : ""))))));
    if (!all.length) vpns.append(h(vpn === "" ? "p.hint" : "div.alert.red", { style: "margin:8px 0" }, "No VPN found on this PC. If you use one, connect it and it shows up here by itself."));
    // With a VPN chosen, the switch in the settings turns the guard off, not this.
    if (first || !now.vpn) vpns.append(h("button.vpn", {
      role: "radio", "aria-checked": String(vpn === ""), "data-id": "", onclick: () => { vpn = ""; look(); },
    }, h("span.lamp"), h("span", {}, h("b", {}, "I don't use a VPN"), h("small", {}, "Downloads use your normal internet connection"))));
    if (all.length && !first && vpn && !all.some(v => v.id === vpn)) {
      vpns.append(h("div.alert", { style: "margin:8px 0 0" }, "Your saved VPN isn't here. If you reinstalled it, choose it again."));
    }
    if (focused) [...vpns.children].find(b => b.dataset.id === focused)?.focus();
    go.disabled = vpn !== "" && !all.some(v => v.id === vpn);
  };
  /** Once, before anything starts without a VPN. */
  const sure = () => new Promise(done => {
    let yes = false;
    if (first) $("first").inert = true;
    box(close => [
      h("h2", {}, "Download without a VPN?"),
      h("p", {}, WITHOUT),
      h("div.inside", {}, h("span.hint", {}, "If you get a VPN later, choose it in the settings. From then on Honryuu only downloads through it.")),
      h("footer", {}, h("span.left"), h("button.plain", { onclick: close, autofocus: true }, "Go back"), h("button.bad", { onclick: () => { yes = true; close(); } }, "Use it without a VPN")),
    ], { onclose: () => { if (first) $("first").inert = false; done(yes); } });
  });
  const change = h("button.plain", { onclick: async () => {
    try { const p = await invoke("pick_folder"); if (p) { folder = p; text(where, p); } text(wrong, ""); } catch (e) { text(wrong, String(e)); }
  } }, "Change");
  const inside = close => {
    go.addEventListener("click", async () => {
      if (vpn === "" && now.vpn !== "" && !await sure()) return;
      go.disabled = true;
      try {
        await invoke("choose", { vpn, folder });
        clearInterval(timer);
        close();
      } catch (e) { text(wrong, String(e)); go.disabled = false; }
    });
    return [
      h("h2", {}, unread ? "Choose your VPN again" : first ? "Welcome to Honryuu" : "VPN and folder"),
      h("p", {}, unread ? "Honryuu's settings can't be read, so nothing is downloaded until you choose again. Your torrents are still here." : first ? "A torrent app with VPN protection on by default. Two things first." : "Changing these starts the connections again."),
      h("div.inside", {}, h("h3", {}, "Which VPN?"), vpns, h("h3", { style: "margin-top:18px" }, "Where should downloads go?"), h("div.where", {}, where, change),
        !first && h("p.hint", { style: "margin:8px 0 0" }, "Torrents already in the list stay in their old folder."), wrong),
      h("footer", {}, h("span.left"), first ? troubled && h("button.plain", { onclick: showProblems }, "Problems") : h("button.plain", { onclick: close }, "Cancel"), go),
    ];
  };
  if (first) {
    document.body.classList.add("first");
    const f = $("first");
    f.hidden = false;
    Scene.still(false);
    Scene.flow(.25);
    f.replaceChildren(h("div.box", {}, inside(() => {
      f.hidden = true;
      f.replaceChildren();
      document.body.classList.remove("first");
      open();
    })));
  } else box(inside, { onclose: () => clearInterval(timer) });
  await look();
  timer = setInterval(async () => {
    look();
    // Another program only held them: then everything is as it was.
    if (unread && !go.matches(":focus-within") && !document.querySelector(".shade") && (await invoke("boot").catch(() => ({}))).ready) location.reload();
  }, 1500);
}

// ---------- start ----------

let ticking = 0;
function open() {
  $("app").hidden = false;
  document.body.classList.toggle("narrow", !!localStorage.getItem("narrow"));
  quick();
  dress();
  drawMenu();
  news();
  clearInterval(ticking);
  let n = 0;
  ticking = setInterval(() => { if (!document.hidden || ++n % 4 === 0) news(); }, 500);
  list.focus();
  looked([]);
  opened();
}

$("b-add").addEventListener("click", pickTorrents);
$("e-move").addEventListener("click", moveIn);
$("b-set").addEventListener("click", settings);
$("b-slow").addEventListener("click", turtle);
$("b-water").addEventListener("click", waters);
$("light").addEventListener("click", lightCard);
$("q").addEventListener("input", () => { query = $("q").value; list.scrollTop = 0; arrange(); });
$("q").addEventListener("keydown", ev => { if (ev.key === "Escape") { $("q").value = query = ""; arrange(); list.focus(); } else if (ev.key === "ArrowDown" && place === "list") { ev.preventDefault(); list.focus(); move(0, {}); } });
$("sort").addEventListener("change", () => { order = $("sort").value; localStorage.setItem("order", order); list.scrollTop = 0; arrange(); });
if (ORDERS[localStorage.getItem("order")]) order = $("sort").value = localStorage.getItem("order");

const win = window.__TAURI__.window.getCurrentWindow();
$("w-min").addEventListener("click", () => win.minimize());
$("w-max").addEventListener("click", () => win.toggleMaximize());
$("w-close").addEventListener("click", () => win.close());

const typing = e => e.target.closest?.("input, textarea, select");
addEventListener("contextmenu", ev => { if (!typing(ev)) ev.preventDefault(); });
addEventListener("keydown", ev => {
  if ((ev.ctrlKey && "rpufgj".includes(ev.key.toLowerCase())) || ev.key === "F5" || ev.key === "F3" || ev.key === "F7") {
    ev.preventDefault();
    if (ev.key.toLowerCase() === "f" && !$("app").hidden && !boxes.length) { if (place === "stats") go("list"); $("q").select(); }
  }
  // A menu or a small window takes Escape for itself.
  if (ev.key === "Escape" && !ev.defaultPrevented && !floating && !boxes.length && !typing(ev)) unpick();
  if (ev.ctrlKey && ev.key === "o" && !$("app").hidden && !boxes.length) { ev.preventDefault(); pickTorrents(); }
});
addEventListener("paste", ev => {
  if (typing(ev) || $("app").hidden || boxes.length) return;
  const t = (ev.clipboardData?.getData("text") || "").trim();
  if (/^magnet:\?/i.test(t)) magnet(t);
});
listen("hover", ev => {
  const n = ev.payload, first = document.body.classList.contains("first");
  $("over").hidden = n < 0 || first;
  text($("o-text"), n > 0 ? `Let go to add ${count(n, "torrent", "torrents")}` : "That isn't a torrent file");
});
listen("opened", opened);
listen("closing", closing);
// From the icon next to the clock. Not over the lock or another dialog.
listen("choose-vpn", () => { if (!guarded && !document.querySelector(".shade")) setup(false); });
listen("looked", ev => { $("over").hidden = true; looked(ev.payload); });

(async () => {
  Scene.start($("scene"));
  backdrop();
  if (await invoke("gate_shut").catch(() => false)) {
    requestAnimationFrame(() => invoke("show"));
    await gate();
  }
  try {
    const b = await invoke("boot");
    version = b.version;
    const first = !localStorage.getItem("water") && WATERS.find(w => w.id === b.water);
    if (first) wear(first);
    if (b.problem) toast("bad", b.problem);
    if (b.crashed) toast("info", "Last time Honryuu ended without closing. Your torrents are still here. If it keeps happening, look under Problems" + (b.ready ? " in the settings." : "."), 15000);
    if (!b.ready) troubled = await invoke("problem_log").then(l => l.list.length > 0, () => false);
    if (b.ready) open(); else await setup(true, b.unread);
  } catch (e) { bad(e); }
  await document.fonts.ready;
  requestAnimationFrame(() => invoke("show"));
})();
