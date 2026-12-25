// What the window tells a screen reader, and where the keyboard is. With made-up torrents, in an Edge without a window
// and with a profile of its own in the temporary folder.   node --test app/dev/reader.test.mjs
import test, { after, before } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";

const EDGE = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe", sleep = ms => new Promise(r => setTimeout(r, ms));
const TYPES = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html; charset=utf-8", ".woff2": "font/woff2" };
const read = path => readFileSync(new URL(`..${path}`, import.meta.url));
const server = createServer((ask, answer) => {
  const path = ask.url.split("?")[0];
  try {
    if (!/^\/(ui|dev)\/[\w/.-]+$/.test(path) || path.includes("..")) throw 0;
    let body = read(path);
    if (path === "/ui/index.html") body = String(body).replace('<script src="waters.js">', '<script src="../dev/mock.js"></script><script src="waters.js">');
    answer.writeHead(200, { "Content-Type": TYPES[extname(path)] || "application/octet-stream" }).end(body);
  } catch { answer.writeHead(404).end(); }
});
let edge, ws, folder, send, late;

before(async () => {
  await new Promise(r => server.listen(0, "127.0.0.1", r));
  folder = mkdtempSync(join(tmpdir(), "honryuu-reader-"));
  edge = spawn(EDGE, ["--headless=new", "--inprivate", "--mute-audio", "--no-first-run", `--user-data-dir=${folder}`, "--remote-debugging-port=0", "--window-size=1240,800", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  late = setTimeout(() => edge.kill(), 90e3);
  const port = await new Promise((ok, no) => { let said = ""; edge.stderr.on("data", d => { const m = /127\.0\.0\.1:(\d+)\//.exec(said += d); if (m) ok(m[1]); }); edge.on("exit", () => no(new Error("Edge ended"))); });
  let page;
  for (let i = 0; i < 60 && !page; i++) { page = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find(t => t.type === "page"); if (!page) await sleep(100); }
  ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise(r => ws.addEventListener("open", r));
  const waiting = new Map();
  let n = 0;
  ws.addEventListener("message", e => { const m = JSON.parse(e.data); waiting.get(m.id)?.(m); waiting.delete(m.id); });
  send = (method, params = {}) => new Promise(r => { waiting.set(++n, r); ws.send(JSON.stringify({ id: n, method, params })); });
  await send("Page.enable");
});
after(async () => {
  clearTimeout(late);
  await Promise.race([send?.("Browser.close"), sleep(3000)]);
  ws?.close();
  edge?.kill();
  server.close();
  server.closeAllConnections();
  await sleep(500);
  try { rmSync(folder, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); } catch { /* Windows clears its temporary folder */ }
});

const js = async expression => {
  const { result: r } = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
  return r.result.value;
};
const key = async (k, code = k) => { for (const type of ["rawKeyDown", "keyUp"]) await send("Input.dispatchKeyEvent", { type, key: k, code, windowsVirtualKeyCode: { Tab: 9, ArrowDown: 40, Escape: 27 }[k] }); };
const click = async (x, y) => { for (const type of ["mousePressed", "mouseReleased"]) await send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 }); };
const open = async (ask = "n=12&light=up&calm") => {
  await send("Page.navigate", { url: `http://127.0.0.1:${server.address().port}/ui/index.html?${ask}` });
  for (let i = 0; i < 100 && !(await js(`document.readyState === "complete" && typeof list === "object" && !document.getElementById("app").hidden && document.querySelectorAll(".row, .line").length > 0`).catch(() => false)); i++) await sleep(50);
};
const outline = () => js(`getComputedStyle(list).outlineStyle`);
/** The question in front: what it is called, and what has the keyboard. */
const front = () => js(`(() => { const b = [...document.querySelectorAll('[role="dialog"]')].pop(), by = b.getAttribute("aria-labelledby"); return [by ? document.getElementById(by).textContent : b.getAttribute("aria-label"), document.activeElement.textContent, b.contains(document.activeElement)]; })()`);

test("questions and settings are called by their heading", async () => {
  await open();
  for (const [show, name] of [["askRemove([...rows.keys()].slice(0, 1))", "Remove this torrent?"], ["settings()", "Settings"], ["closing()", "Keep Honryuu running?"], ["lightCard()", null]]) {
    await js(`void ${show}`);
    await sleep(300);
    const [called, , inside] = await front();
    assert.ok(called && (!name || called === name), `${show}: ${called}`);
    assert.ok(inside, `${show}: the keyboard is not in it`);
    await key("Escape");
  }
  // One question over another: each has a name of its own.
  await js(`settings()`);
  await js(`askRemove([...rows.keys()].slice(0, 1))`);
  assert.deepEqual(await js(`[...document.querySelectorAll('.box')].map(b => document.getElementById(b.getAttribute("aria-labelledby")).textContent)`), ["Settings", "Remove this torrent?"]);
});

test("a question that removes something opens on the button that doesn't", async () => {
  await open();
  for (const [show, keeps] of [["askRemove([...rows.keys()].slice(0, 2))", "Keep"], ["askForgetStats()", "Keep them"], ["askForgetHistory()", "Keep it"]]) {
    await js(show);
    assert.equal((await front())[1], keeps);
    await key("Escape");
  }
  assert.equal(await js(`rows.size`), 12);
  // Where nothing is lost, the main button has it as before.
  await js(`closing()`);
  assert.equal((await front())[1], "Keep running");
});

test("the list shows that it has the keyboard, but only to who uses it", async () => {
  await open();
  assert.equal(await js(`document.activeElement.id`), "list");
  assert.equal(await outline(), "none", "at the start");
  await key("ArrowDown");
  assert.equal(await outline(), "solid", "after an arrow key");
  await click(600, 400);
  assert.equal(await outline(), "none", "after a click");
});

test("each torrent says which one of how many it is", async () => {
  await open("n=400&light=up&calm");
  assert.equal(await js(`list.querySelectorAll('[role="option"]').length < 60`), true);
  await js(`list.scrollTop = 200 * STEP`);
  await sleep(300);
  assert.deepEqual(await js(`(() => { const e = live.get(shown[200].id).e; return [e.getAttribute("aria-posinset"), e.getAttribute("aria-setsize")]; })()`), ["201", "400"]);
});

test("a torrent begins with its name", async () => {
  await open();
  const { result: { nodes } } = await send("Accessibility.getFullAXTree");
  const said = nodes.filter((n) => n.role?.value === "option" && !n.ignored).map((n) => n.name.value.trim()), names = await js(`[...live.keys()].map((id) => rows.get(id).name)`);
  assert.ok(names.length > 3);
  for (const n of names) assert.ok(said.some((s) => s.startsWith(n)), `${n}: ${said.join(" | ")}`);
});

test("the window's own buttons are reached with Tab", async () => {
  await open();
  const stops = () => js(`["w-min", "w-max", "w-close"].map(i => $(i).tabIndex)`);
  assert.deepEqual(await stops(), [0, 0, 0]);
  // Tab goes round inside an open question.
  await js(`askRemove([...rows.keys()].slice(0, 1))`);
  assert.deepEqual(await stops(), [-1, -1, -1]);
  assert.equal(await js(`document.querySelectorAll('#win [aria-hidden="true"]').length`), 3);
  for (let i = 0; i < 6; i++) { await key("Tab"); assert.ok(await js(`document.activeElement === document.body || !!document.activeElement.closest(".box")`)); }
  await key("Escape");
  assert.deepEqual(await stops(), [0, 0, 0]);
  assert.equal(await js(`document.querySelectorAll('#win [aria-hidden]').length`), 0);
});
