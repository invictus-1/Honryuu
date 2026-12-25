// Every page of the window and the setup in other languages: pictures, and a list of what is cut off, jumps to a second
// line or stands on something else. Needs app/dev/serve.py and installer/dev/serve.py running, and Edge, which runs
// without a window and with a profile of its own.
// node app/dev/languages.mjs <out folder> [de,ru,ja,long,... or all] [pages, or all] [water]    PICTURES=0: only the list. NICE=1: every name made up, for pictures to show
import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const EDGE = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
const [out, some = "all", which = "all", water = "keiryu"] = process.argv.slice(2), sleep = ms => new Promise(r => setTimeout(r, ms));
const langs = some === "all" ? ["en", "de", "es", "ru", "zh", "ja", "ko", "long"] : some.split(",");
const list = "n=12&light=up&calm", go = k => `document.querySelector('#menu [data-k="go ${k}"]').click()`;
// the page's address, what to do there, the window's size
const PAGES = {
  window: [list], small: [list, [], [820, 600]],
  table: [list, ["localStorage.setItem('looks', 'table'); location.reload()", 1500, "0"]],
  row: [list, ["document.querySelectorAll('.row')[2].click()"]], rowmenu: [list, ["document.querySelectorAll('.row')[2].click()", "rowMenu(400, 200)"]],
  "no vpn": ["n=12&light=no-vpn&calm", ["document.querySelector('#light').click()"]], light: [list, ["document.querySelector('#light').click()"]],
  unguarded: ["n=12&light=unguarded&calm", ["document.querySelector('#light').click()"]],
  empty: ["n=0&light=up&calm"], first: ["first&calm"], unread: ["first&unread&calm"],
  add: [list, ["pickTorrents()"]], several: [list + "&many", ["pickTorrents()"]], magnet: [list, ["magnet()"]], share: [list, ["share()"]],
  remove: [list, ["askRemove([...rows.keys()].slice(0, 3))"]], rename: [list, ["askName([...rows.keys()][0])"]],
  ...Object.fromEntries([0, 1, 2, 3, 4, 5].map(i => [`settings ${i + 1}`, [list + "&chosen&blocked&firewall=on", ["settings()", 500, `document.querySelector('.sets').scrollTop = ${i} * (document.querySelector('.sets').clientHeight - 40)`]]])),
  "vpn off": [list, ["settings()", 500, "[...document.querySelectorAll('.set .switch')][0].click()"]],
  password: [list, ["settings()", 500, "invoke('settings').then(c => password(c, document.querySelector('.sets button')))"]], locked: ["n=5&locked&calm"],
  feeds: [list, ["showFeeds()"]], "feeds 2": [list, ["showFeeds()", 500, "document.querySelector('.inside').scrollTop = 1e6"]], rule: [list, ["showFeeds()", 400, "feedsState && editRule()"]],
  search: [list, ["search()"]], problems: ["n=5&light=up", ["showProblems()"]],
  statistics: [list + "&before", [go("stats")]], "statistics 2": [list + "&before", [go("stats"), 700, "document.querySelector('#paper').scrollTop = 1e6; document.querySelectorAll('#paper *').forEach(e => { if (e.scrollHeight > e.clientHeight + 40 && getComputedStyle(e).overflowY === 'auto') e.scrollTop = 1e6; })"]],
  "forget statistics": [list + "&before", [go("stats"), 500, "askForgetStats()"]], history: [list, [go("history")]], "forget history": [list, [go("history"), 500, "askForgetHistory()"]],
  moving: [list, ["moveIn()", 300, "document.querySelector('.box .go').click()", 3500]], "moving open": [list + "&old=open", ["moveIn()", 300, "document.querySelector('.box .go').click()", 900]], "moving database": [list + "&old=database", ["moveIn()", 300, "document.querySelector('.box .go').click()", 900]],
  closing: [list, ["closing()"]], waters: [list, ["waters()", 2500]], toasts: [list + "&show=toasts", [1500]],
  setup: ["setup"], "setup old": ["setup&old"], "setup newer": ["setup&old&newer"], "setup work": ["setup&slow", ["document.querySelector('#b-install').click()", 3500]], "setup done": ["setup", ["document.querySelector('#b-install').click()", 9000]],
  "setup fail": ["setup&fail", ["document.querySelector('#b-install').click()", 9000]], "setup remove": ["setup&remove"], "setup gone": ["setup&remove&missed&lock", ["document.querySelector('#b-remove').click()", 9000]],
};
const pages = which === "all" ? Object.keys(PAGES) : which.split(",");
mkdirSync(out, { recursive: true });
const port = 9500 + process.pid % 4000;
const edge = spawn(EDGE, ["--headless=new", "--inprivate", "--mute-audio", `--user-data-dir=${resolve(out, `profile ${process.pid}`)}`, "--no-first-run", `--remote-debugging-port=${port}`, "--window-size=1240,800", "--use-angle=d3d11", "--enable-gpu", "about:blank"], { stdio: "ignore" });
const end = setTimeout(() => { edge.kill(); console.log("took too long"); process.exit(1); }, 900e3);
let target;
for (let i = 0; i < 60 && !target; i++) {
  await sleep(250);
  try { target = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find(t => t.type === "page"); } catch {}
}
const ws = new WebSocket(target.webSocketDebuggerUrl), waiting = new Map();
await new Promise(r => ws.addEventListener("open", r));
let id = 0, at = "", wrong = 0;
const say = (...a) => { wrong++; console.log(at + ":", ...a); };
ws.addEventListener("message", e => {
  const m = JSON.parse(e.data);
  if (m.id) { waiting.get(m.id)?.(m); waiting.delete(m.id); }
  if (m.method === "Runtime.exceptionThrown") say("PROBLEM", m.params.exceptionDetails.exception?.description);
});
const send = (method, params = {}) => new Promise(r => { const n = ++id; waiting.set(n, r); ws.send(JSON.stringify({ id: n, method, params })); });
const run = async expression => { const r = (await send("Runtime.evaluate", { returnByValue: true, awaitPromise: true, expression })).result; if (r.exceptionDetails) say("PROBLEM", expression.slice(0, 60), r.exceptionDetails.exception?.description); return r.result.value; };
await send("Runtime.enable");
await send("Page.enable");
await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });

/** Runs in the page. Names of torrents, folders and sites may be cut, our own words may not. */
const LOOK = `(() => {
  const own = new Set(), bad = [], seen = e => { const r = e.getBoundingClientRect(), s = getComputedStyle(e); return r.width && r.height && s.visibility !== "hidden" && +s.opacity > .1 && !e.closest("[inert]"); };
  const put = t => typeof t === "string" ? own.add(t) : t?.forEach(x => own.add(x));
  Object.values(TABLE).forEach(put); Object.values(SAID).forEach(put);
  const ours = t => own.has(t) || LANG === "en";
  for (const e of document.querySelectorAll("body *")) {
    if (e.closest("svg, script, #scene") || !seen(e)) continue;
    const t = [...e.childNodes].filter(n => n.nodeType === 3).map(n => n.data).join("").trim(), s = getComputedStyle(e);
    if (t && /hidden|clip/.test(s.overflowX) && e.scrollWidth > e.clientWidth + 1 && ours(t)) bad.push("cut off: " + t + " (" + e.clientWidth + " of " + e.scrollWidth + ")");
    if (t && ours(t) && s.overflowX === "visible") for (let p = e.parentElement; p && p !== document.body; p = p.parentElement) if (/hidden|clip/.test(getComputedStyle(p).overflowX)) { const a = e.getBoundingClientRect(), b = p.getBoundingClientRect(); if (a.right > b.right + 1 || a.left < b.left - 1) bad.push("runs out of its box: " + t); break; }
    if (e.matches("button, #heads button, th, .chip") && t && s.whiteSpace !== "nowrap") { const r = document.createRange(); r.selectNodeContents(e); const lines = new Set([...r.getClientRects()].filter(x => x.width > 1).map(x => Math.round(x.bottom / 6))); if (lines.size > 1 && !e.querySelector("small, b")) bad.push("a button in " + lines.size + " lines: " + t); }
    if (e.matches("select")) { const c = document.createElement("canvas").getContext("2d"); c.font = s.fontWeight + " " + s.fontSize + " " + s.fontFamily; const w = c.measureText(e.selectedOptions[0]?.text || "").width; if (w > e.clientWidth - 8) bad.push("cut off in a list: " + e.selectedOptions[0].text); }
    if (e.placeholder && e.value === "") { const c = document.createElement("canvas").getContext("2d"); c.font = s.fontWeight + " " + s.fontSize + " " + s.fontFamily; const w = c.measureText(e.placeholder).width; if (w > e.clientWidth - parseFloat(s.paddingLeft) - parseFloat(s.paddingRight) + 1 && e.tagName === "INPUT") bad.push("hint cut off: " + e.placeholder); }
  }
  for (const b of document.querySelectorAll("#bar button, #bar select, header button")) if (seen(b) && b.getBoundingClientRect().right > innerWidth) bad.push("out of the window: " + (b.title || b.textContent));
  for (const e of document.querySelectorAll("dd")) if (seen(e) && e.getBoundingClientRect().height > 60) bad.push("squeezed: " + e.textContent);
  const w = innerWidth, over = [...document.querySelectorAll(".box, .card, .menu, .toast, .panel:not([inert]), #bar, #hero")].filter(seen);
  for (const b of over) { const r = b.getBoundingClientRect(); if (r.right > w + 1 || r.bottom > innerHeight + 1 || r.left < -1 || r.top < -1) bad.push("outside the window: " + (b.id || b.className)); }
  // Two neighbours in a row may not touch.
  for (const row of document.querySelectorAll("#bar, #hero, #speed .lesser, footer, .set, .row0, #heads, header, .legend")) { const all = [...row.children].filter(seen).map(x => [x, x.getBoundingClientRect()]); all.forEach(([x, a], i) => { const n = all[i + 1]; if (n && a.right > n[1].left + 1 && a.bottom > n[1].top + 1 && n[1].bottom > a.top + 1) bad.push("on top of each other: " + x.textContent.trim().slice(0, 40) + " / " + n[0].textContent.trim().slice(0, 40)); }); }
  // Words nobody translated.
  if (!["en", "de", "es"].includes(LANG) && !location.search.includes("nice")) { const k = document.createTreeWalker(document.body, 4); while (k.nextNode()) { const t = k.currentNode.data.trim(); if (seen(k.currentNode.parentElement) && !k.currentNode.parentElement.closest("script, option, textarea, pre") && /(^|[ (])[a-z]{3,}([ ,.)]|$)/.test(t) && !k.currentNode.parentElement.closest(".name, .url, [title^='<'], pre, code") && !/[^\\x00-\\x7f]|[<_]|\\.(com|org|net|iso)|Sintel|Buck/.test(t)) bad.push("English: " + t.slice(0, 80)); } }
  return [...new Set(bad)];
})()`;
for (const lang of langs) for (const page of pages) {
  const [ask, steps = [], size = [1240, 800]] = PAGES[page], setup = /^setup/.test(ask);
  at = `${lang} ${page}`;
  await send("Emulation.setDeviceMetricsOverride", { width: setup ? 860 : size[0], height: setup ? 560 : size[1], deviceScaleFactor: 1.25, mobile: false });
  await send("Page.navigate", { url: (setup ? `http://localhost:4184/?${ask.slice(6)}` : `http://localhost:4183/ui/index.html?${ask}&water=${water}${process.env.NICE ? "&nice" : ""}`) + `&lang=${lang}` });
  await sleep(200);
  const there = setup ? `document.readyState === "complete" && document.querySelector(".panel:not([inert])")` : `document.readyState === "complete" && (!document.querySelector("#app").hidden || !document.querySelector("#first").hidden || document.querySelector(".gate, .box"))`;
  for (let i = 0; i < 200 && !(await run(`!!(${there})`)); i++) await sleep(100);
  await sleep(setup ? 1800 : 700);
  for (const s of steps) if (typeof s === "number") await sleep(s); else { await run(`void (() => { ${s} })()`); await sleep(350); }
  await sleep(250);
  for (const b of await run(LOOK) || []) say(b);
  if (process.env.PICTURES !== "0") writeFileSync(join(out, `honryuu ${lang} ${page}.png`), Buffer.from((await send("Page.captureScreenshot", { format: "png" })).result.data, "base64"));
  if (page === "table") await run("localStorage.clear()");
}
console.log(wrong, "to look at");
await send("Browser.close").catch(() => {});
clearTimeout(end);
ws.close();
setTimeout(() => process.exit(0), 1000);
