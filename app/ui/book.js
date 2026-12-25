// SPDX-License-Identifier: GPL-3.0-or-later
// Statistics and history. Both come from one encrypted file that only the
// program itself opens. Uses the helpers in app.js.
"use strict";

// ---------- statistics ----------

const HOUR = 3600e3;
let range = localStorage.getItem("range") || "week", statsTimer = 0, statsKey = "";
const day0 = d => new Date(d.getFullYear(), d.getMonth(), d.getDate());
const RANGES = [
  ["hour", T("This hour"), T("The last 24 hours")],
  ["today", T("Today"), T("Today, hour by hour")],
  ["week", T("7 days"), T("The last 7 days")],
  ["month", T("30 days"), T("The last 30 days")],
  ["year", T("12 months"), T("The last 12 months")],
  ["all", T("All time"), T("All time")],
];
if (!RANGES.some(r => r[0] === range)) range = "week";
/** The columns of a range: [from, to, short name, long name]. */
function spans(which, first) {
  const now = new Date(), out = [], d = day0(now);
  const hourName = x => x.toLocaleTimeString(LOCALE, { hour: "numeric" }), dayName = x => x.toLocaleDateString(LOCALE, { weekday: "long", day: "numeric", month: "long" });
  const days = n => { for (let i = n - 1; i >= 0; i--) { const a = new Date(d.getFullYear(), d.getMonth(), d.getDate() - i), b = new Date(a.getFullYear(), a.getMonth(), a.getDate() + 1); out.push([a, b, n > 7 ? String(a.getDate()) : a.toLocaleDateString(LOCALE, { weekday: "short" }), dayName(a)]); } };
  const months = n => { for (let i = n - 1; i >= 0; i--) { const a = new Date(d.getFullYear(), d.getMonth() - i, 1), b = new Date(a.getFullYear(), a.getMonth() + 1, 1); out.push([a, b, a.toLocaleDateString(LOCALE, { month: "short" }), a.toLocaleDateString(LOCALE, { month: "long", year: "numeric" })]); } };
  if (which === "hour") {
    const end = Math.floor(now / HOUR);
    for (let h = end - 23; h <= end; h++) { const a = new Date(h * HOUR); out.push([a, new Date((h + 1) * HOUR), hourName(a), `${a.toLocaleDateString(LOCALE, { weekday: "long" })}${LIST}${hourName(a)}`]); }
  } else if (which === "today") {
    for (let h = 0; h < 24; h++) { const a = new Date(d.getFullYear(), d.getMonth(), d.getDate(), h), b = new Date(d.getFullYear(), d.getMonth(), d.getDate(), h + 1); out.push([a, b, hourName(a), hourName(a)]); }
  } else if (which === "week") days(7);
  else if (which === "month") days(30);
  else if (which === "year") months(12);
  else {
    const f = first || now, n = (now.getFullYear() - f.getFullYear()) * 12 + now.getMonth() - f.getMonth() + 1;
    if (n <= 24) months(Math.max(n, 6));
    else for (let y = f.getFullYear(); y <= now.getFullYear(); y++) out.push([new Date(y, 0, 1), new Date(y + 1, 0, 1), String(y), String(y)]);
  }
  return out;
}
const total = t => [t[0] + t[2] + t[4] + t[6], t[1] + t[3] + t[5] + t[7]];
const zeros = () => new Array(10).fill(0);
const plus = (a, b) => { for (let i = 0; i < 10; i++) a[i] += b[i]; return a; };

/** A clean step, so that there are two or three lines. */
function step(most) {
  let u = 1024;
  while (most / u >= 1000) u *= 1024;
  const raw = most / u / 3, p = 10 ** Math.floor(Math.log10(raw || 1));
  return [1, 2, 5, 10].map(x => x * p * u).find(x => x >= raw * u) || u;
}
const tick = n => bytes(n).replace(/[.,]0+(?= )/, "").replace(/([.,]\d)0(?= )/, "$1");

async function showStats(again) {
  let s, hist;
  try { [s, hist] = await Promise.all([invoke("stats"), invoke("history")]); } catch (e) { bad(e); return; }
  if (place !== "stats") return;
  const now = new Date(), hours = s.traffic.map(([h, v, t]) => [h * HOUR, v, t]);
  const sum = (from, to) => hours.reduce((a, [h, , t]) => h >= from && h < to ? plus(a, t) : a, zeros());
  const since = { hour: Math.floor(now / HOUR) * HOUR, today: +day0(now), week: +spans("week")[0][0], month: +spans("month")[0][0], year: +spans("year")[0][0], all: 0 };
  // Single torrents, for the chosen tile. All time: their whole totals from the history.
  let tops;
  if (range === "all") {
    const best = i => hist.filter(x => x[i] > 0).sort((a, b) => b[i] - a[i]).slice(0, 5).map(x => [x[1], x[i]]);
    tops = { on: true, all: true, down: best(3), up: best(4) };
  } else {
    try { tops = await invoke("stats_top", { from: Math.ceil(since[range] / HOUR), to: Math.floor(now / HOUR) + 1 }); } catch (e) { bad(e); return; }
    if (place !== "stats") return;
  }
  const key = JSON.stringify([range, s, hist.length, now.getHours(), tops]);
  if (again && key === statsKey) return;
  statsKey = key;
  // What the app they came from had counted. No hour is known for it.
  const [d0, u0] = s.before || [0, 0], moved = d0 + u0 > 0;
  const amounts = (d, u) => [h("span.amount.d", {}, h("i.key.d"), bytes(d)), h("span.amount.u", {}, h("i.key.u"), bytes(u))];
  const tiles = h("div.tiles", { role: "radiogroup", "aria-label": T("Time") }, RANGES.map(([id, name]) => h("button.tile", {
    role: "radio", "aria-checked": String(range === id), onclick: () => { range = id; localStorage.setItem("range", id); showStats(); },
  }, h("b", {}, name), amounts(...total(sum(since[id], Infinity)).map((n, i) => n + (id === "all" ? [d0, u0][i] : 0))))));

  const box = $("paper"), at = box.scrollTop;
  const first = hours.length ? new Date(hours[0][0]) : null;
  const cols = spans(range, first), from = +cols[0][0], end = +cols.at(-1)[1];
  const per = cols.map(([a, b]) => total(sum(+a, +b))), all = sum(from, end), [down, up] = total(all).map((n, i) => n + (range === "all" ? [d0, u0][i] : 0));
  const byVpn = s.vpns.map((name, i) => [name, hours.reduce((a, [h, v, t]) => v === i && h >= from && h < end ? plus(a, t) : a, zeros())]).map(([n, t]) => [n, null, ...total(t)]);
  const kinds = [
    ["TCP", T("The classic connection"), all[0], all[1]],
    ["uTP", T("Steps aside when you need the line"), all[2], all[3]],
    ["DHT", T("Finding people without trackers"), all[4], all[5]],
    [T("Trackers"), T("Asking trackers who's there"), all[6], all[7]],
  ];
  const split = (title, list) => {
    const most = Math.max(1, ...list.map(x => x[2] + x[3]));
    return h("section.split", {}, h("h3", {}, title), list.filter(x => x[2] + x[3] > 0).sort((a, b) => b[2] + b[3] - a[2] - a[3]).map(([n, note, d, u]) => h("div.part", { title: T("{down} down, {up} up", { down: bytes(d), up: bytes(u) }) },
      h("div.line1", {}, h("b", {}, n), note && h("small", {}, note), h("span", {}, bytes(d + u))),
      h("div.track", {}, d > 0 && h("i.d", { style: `width:${d / most * 100}%` }), u > 0 && h("i.u", { style: `width:${u / most * 100}%` })))),
      !list.some(x => x[2] + x[3] > 0) && h("p.hint", {}, T("Nothing yet.")));
  };
  const days = new Map();
  for (const [h, , t] of hours) { const k = +day0(new Date(h)); days.set(k, (days.get(k) || 0) + total(t)[0]); }
  const best = [...days].sort((a, b) => b[1] - a[1])[0];
  const earlier = range === "all" && moved && h("p.earlier", {}, h("b", {}, T("From qBittorrent")), ...amounts(d0, u0), h("span", {}, T("Counted before the move, so it isn't in the chart.")));
  const done = hist.filter(x => x[6] * 1000 >= from && x[6] * 1000 < end).length;
  const fact = (v, n) => h("div.fact", {}, h("b", {}, v), h("span", {}, n));
  const facts = h("div.facts", {}, fact(down ? pct(Math.round(up / down * 100)) : "–", T("given back")), fact(done.toLocaleString(LOCALE), TN(done, "torrent finished", "torrents finished")), fact(bytes(all[8]), earlier ? T("were files you got, since the move") : T("of it were files you got")),
    best && best[1] > 0 && fact(bytes(best[1]), T("on the busiest day, {date}", { date: new Date(best[0]).toLocaleDateString(LOCALE, { day: "numeric", month: "short", year: "numeric" }) })));

  // Which torrents, for the chosen tile.
  const MOST = {
    hour: [T("Most downloaded this hour"), T("Most uploaded this hour")], today: [T("Most downloaded today"), T("Most uploaded today")],
    week: [T("Most downloaded in the last 7 days"), T("Most uploaded in the last 7 days")], month: [T("Most downloaded in the last 30 days"), T("Most uploaded in the last 30 days")],
    year: [T("Most downloaded in the last 12 months"), T("Most uploaded in the last 12 months")], all: [T("Most downloaded of all time"), T("Most uploaded of all time")],
  }[range];
  const top = (title, list, kind) => h("section.split.top", {}, h("h3", {}, title),
    list.map(([name, n]) => h("div.part", { title: kind === "d" ? T("{name}: {amount} down", { name: name || T("No name yet"), amount: bytes(n) }) : T("{name}: {amount} up", { name: name || T("No name yet"), amount: bytes(n) }) },
      h("div.line1", {}, h("b", {}, name || T("No name yet")), h("span", {}, bytes(n))),
      h("div.track", {}, h("i." + kind, { style: `width:${n / list[0][1] * 100}%` })))),
    !list.length && h("p.hint", {}, tops.on ? T("Nothing yet.") : T("Single torrents aren't counted while the history is off in Settings.")));
  const tops2 = h("div.splits", {}, top(MOST[0], tops.down, "d"), top(MOST[1], tops.up, "u"));

  box.replaceChildren(h("h2", {}, T("Statistics")), tiles, chart(RANGES.find(r => r[0] === range)[2], cols, per, !again), earlier || "", facts, tops2, h("div.splits", {}, split(T("By connection"), kinds), split(T("By VPN"), byVpn)),
    h("footer.small", {}, h("span", {}, T("Counted on this PC, kept encrypted, sent to nobody.")), h("button.link", { onclick: askForgetStats }, T("Start counting from zero"))));
  box.scrollTop = at;
}

function chart(title, cols, per, grow) {
  const most = [Math.max(...per.map(p => p[0])), Math.max(...per.map(p => p[1]))], any = most[0] + most[1] > 0;
  const st = step(Math.max(...most, 1)), tall = 236;
  // One scale for both, so that the same height is the same amount.
  const share = any ? Math.min(.8, Math.max(.3, most[0] / (most[0] + most[1]))) : .6, line = tall * share;
  const scale = any ? Math.min((line - 16) / (most[0] || 1), (tall - line - 10) / (most[1] || 1)) : 0;
  const plot = h("div.plot", { style: `height:${tall}px` }), tip = h("div.tip", { hidden: true });
  for (let v = st; any && v * scale < line - 4; v += st) plot.append(h("div.grid", { style: `top:${line - v * scale}px` }, h("span", {}, tick(v))));
  for (let v = st; any && v * scale < tall - line - 2; v += st) plot.append(h("div.grid", { style: `top:${line + v * scale}px` }, h("span", {}, tick(v))));
  const every = Math.ceil(cols.length / 12), area = h("div.cols");
  cols.forEach(([, , short, long], i) => {
    const [d, u] = per[i], say = () => {
      tip.replaceChildren(h("b", {}, long), h("span", {}, h("i.key.d"), around("{amount} down", h("strong", {}, bytes(d)))), h("span", {}, h("i.key.u"), around("{amount} up", h("strong", {}, bytes(u)))));
      tip.hidden = false;
      const x = c.offsetLeft + c.offsetWidth / 2 + area.offsetLeft;
      tip.style.left = Math.max(0, Math.min(plot.clientWidth - tip.offsetWidth, x - tip.offsetWidth / 2)) + "px";
    };
    const c = h("div.col", { tabIndex: 0, "aria-label": `${long}: ${T("{down} down, {up} up", { down: bytes(d), up: bytes(u) })}`, onpointerenter: say, onfocus: say, onblur: () => { tip.hidden = true; } },
      d > 0 && h("i.d", { style: `bottom:${tall - line + 1}px;height:${Math.max(2, d * scale)}px` }), u > 0 && h("i.u", { style: `top:${line + 1}px;height:${Math.max(2, u * scale)}px` }),
      (cols.length - 1 - i) % every === 0 && h("span.when", {}, short));
    area.append(c);
  });
  area.addEventListener("pointerleave", () => { tip.hidden = true; });
  plot.append(h("div.water", { style: `top:${line}px` }), area, tip);
  if (!any) plot.append(h("p.none", {}, T("Nothing has flowed here yet.")));
  const rowsOf = h("table.numbers", { hidden: true }, h("thead", {}, h("tr", {}, [T("When"), T("Down||download speed or amount, a heading"), T("Up||upload speed or amount, a heading")].map(t => h("th", {}, t)))), h("tbody", {}, cols.map((c, i) => h("tr", {}, h("td", {}, c[3]), h("td", {}, bytes(per[i][0])), h("td", {}, bytes(per[i][1]))))));
  const flip = h("button.link", { onclick: () => { rowsOf.hidden = !rowsOf.hidden; plot.hidden = !rowsOf.hidden; text(flip, rowsOf.hidden ? T("As numbers") : T("As a picture")); } }, T("As numbers"));
  return h("section.chart" + (grow ? ".grow" : ""), {}, h("header", {}, h("h3", {}, title), h("span.legend", {}, h("i.key.d"), T("Down||download speed or amount, a heading")), h("span.legend", {}, h("i.key.u"), T("Up||upload speed or amount, a heading")), flip), plot, rowsOf);
}
function askForgetStats() {
  box(close => [
    h("h2", {}, T("Start counting from zero?")), h("p", {}, T("All statistics so far are deleted, with the totals from qBittorrent if you brought them. This can't be undone. Your history and torrents stay.")),
    h("footer", {}, h("span.left"), h("button.plain", { onclick: close }, T("Keep them")), h("button.bad", { onclick: () => { close(); invoke("forget_stats").then(() => showStats()).catch(bad); } }, T("Delete"))),
  ]);
}

// ---------- history ----------

/** [id, name, size, down, up, added, finished, removed, private, has a link] */
let past = [], pastSort = [5, true];
async function showHistory() {
  let all, c;
  try { [all, c] = await Promise.all([invoke("history"), invoke("settings")]); } catch (e) { bad(e); return; }
  if (place !== "history") return;
  const paper = $("paper"), ROW = 50, live = new Map(), inner = h("div.pastrows"), scroll = h("div.past", { tabIndex: 0 }, inner), none = h("p.hint"), howMany = h("span");
  const keep = h("button.switch", { role: "switch", "aria-checked": String(c.history), "aria-label": T("Keep a history") });
  keep.addEventListener("click", () => {
    c.history = !c.history;
    keep.setAttribute("aria-checked", c.history);
    invoke("set", { name: "history", value: c.history }).catch(bad);
  });
  const heads = [[T("Name"), 1], [T("Size"), 2], [T("Down||download speed or amount, a heading"), 3], [T("Up||upload speed or amount, a heading"), 4], [T("Added"), 5], [T("Finished"), 6]].map(([n, i]) => h("button", { "data-i": i, onclick: () => { pastSort = [i, pastSort[0] === i ? !pastSort[1] : i !== 1]; arrangePast(); } }, n));
  const draw = () => {
    const from = Math.max(0, Math.floor(scroll.scrollTop / ROW) - 4), to = Math.min(past.length, Math.ceil((scroll.scrollTop + scroll.clientHeight) / ROW) + 4);
    for (const [i, e] of live) if (i < from || i >= to) { e.remove(); live.delete(i); }
    for (let i = from; i < to; i++) {
      if (live.has(i)) continue;
      const p = past[i], here = !p[7];
      const e = h("div.pastrow", { style: `top:${i * ROW}px` },
        h("div.path", { title: p[1] }, h("b", {}, p[1] || p[0]), h("span", {}, here ? T("In your list") : p[8] ? T("Removed {date}, private torrent", { date: when(p[7]) }) : T("Removed {date}", { date: when(p[7]) }))),
        h("span", {}, bytes(p[2])), h("span", {}, bytes(p[3])), h("span", {}, bytes(p[4])), h("span", {}, when(p[5])), h("span", {}, when(p[6])),
        h("div.doit", {}, here ? h("button.plain", { onclick: () => showInList(p[0]) }, T("Show")) : p[9] && h("button.plain", { onclick: async ev => {
          ev.currentTarget.disabled = true;
          try { await invoke("add_again", { id: p[0] }); Scene.drop(); toast("info", T("Added again: {name}", { name: p[1] })); await news(); } catch (x) { bad(x); }
          showHistory();
        } }, T("Add again")), !here && h("button.icon", { title: T("Forget this one"), "aria-label": T("Forget this one"), onclick: () => invoke("forget_history", { ids: [p[0]] }).then(() => showHistory()).catch(bad) }, shape("0 0 16 16", CROSS))));
      live.set(i, e);
      inner.append(e);
    }
  };
  arrangePast = () => {
    const q = query.trim().toLowerCase().split(/\s+/).filter(Boolean), [i, down] = pastSort;
    past = all.filter(p => q.every(w => p[1].toLowerCase().includes(w))).sort((a, b) => (i === 1 ? byName.compare(a[1], b[1]) : a[i] - b[i]) * (down ? -1 : 1) || byName.compare(a[1], b[1]));
    for (const b of heads) b.setAttribute("aria-sort", Number(b.dataset.i) === i ? (down ? "descending" : "ascending") : "none");
    for (const e of live.values()) e.remove();
    live.clear();
    inner.style.height = past.length * ROW + "px";
    text(howMany, q.length ? T("{n} of {all}", { n: past.length.toLocaleString(LOCALE), all: all.length.toLocaleString(LOCALE) }) : torrents(all.length));
    none.hidden = past.length > 0;
    text(none, all.length ? T("No torrent in your history has that in its name.") : T("Every torrent you add from now on is remembered here, also after you remove it."));
    draw();
  };
  scroll.addEventListener("scroll", draw, { passive: true });
  new ResizeObserver(draw).observe(scroll);
  paper.replaceChildren(h("h2", {}, T("History"), howMany), h("div.pasthead", {}, heads, h("span")), scroll, none,
    h("footer.small", {}, h("label.keep", {}, keep, T("Keep a history")), h("span", {}, T("Encrypted with AES-256 and locked to your Windows account.")), h("button.link", { onclick: askForgetHistory, hidden: !all.some(p => p[7]) }, T("Clear"))));
  arrangePast();
}
let arrangePast = () => {};
function askForgetHistory() {
  box(close => [
    h("h2", {}, T("Clear your history?")), h("p", {}, T("Everything that isn't in your list any more is forgotten. This can't be undone.")),
    h("footer", {}, h("span.left"), h("button.plain", { onclick: close }, T("Keep it")), h("button.bad", { onclick: () => { close(); invoke("forget_history", { ids: [] }).then(() => showHistory()).catch(bad); } }, T("Clear"))),
  ]);
}
function showInList(id) {
  go("list");
  filter = { state: "all", label: null, host: null };
  $("q").value = query = "";
  arrange();
  const i = shown.findIndex(r => r.id === id);
  if (i >= 0) { move(i, {}); list.focus(); }
}
