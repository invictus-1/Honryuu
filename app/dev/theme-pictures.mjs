// Pictures of every water on its main pages, always the same moment, so two versions can be laid side by side.
// Everything in them is made up. Needs Edge, which runs without a window and with a profile of its own.
// node app/dev/theme-pictures.mjs <folder with ui and dev> <out folder> [waters, or all] [pages, or all] [cost]
// cost: no pictures, but how long the graphics card takes for each scene. SOFT=1 or SOFT=warp: without a graphics card, in the two ways Windows has.
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { extname, join, resolve } from "node:path";

const EDGE = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
const ALL = ["keiryu", "koyo", "hana", "yuki", "nami", "hotaru", "unga", "yogan"];
const [root, out, some = "all", which = "all", cost] = process.argv.slice(2);
const waters = some === "all" ? ALL : some.split(",");
const SIZE = [1240, 800], sleep = ms => new Promise(r => setTimeout(r, ms));
// the page's address, what to click, and another window size
const PAGES = {
  window: ["n=12&light=up&calm"],
  details: ["n=12&light=up&calm", ['.row[aria-selected]']],
  statistics: ["n=12&light=up&calm&before", ['#menu [data-k="go stats"]']],
  waters: ["n=12&light=up&calm", ["#b-water"]],
  settings: ["n=12&light=up&calm", ["#b-set"]],
  first: ["first&calm"],
  still: ["n=12&light=no-vpn&calm"],
  wide: ["n=12&light=up&calm", [], [1900, 1000]],
  small: ["n=12&light=up&calm", [], [820, 600]],
};
const pages = which === "all" ? Object.keys(PAGES) : which.split(",");

const NAMES = ["Harbour sounds at dawn", "Lantern festival, field notes", "Paper boats, the short film", "River survey maps 2026", "Old mill restoration, photos", "水の音 Field Recordings Vol. 3", "Kite workshop, all patterns",
  "Night train (audiobook)", "Garden diary, four seasons", "Mountain hut weather archive", "Posters from the summer fair", "Tea house plans and drawings", "Snow walk, long version", "Bird calls of the valley"];
const SEED = "let __s=7;Math.random=()=>{__s=(__s*16807)%2147483647;return __s/2147483647};";
const TYPES = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html; charset=utf-8", ".woff2": "font/woff2" };
const server = createServer((ask, answer) => {
  const path = new URL(ask.url, "http://x").pathname, file = join(resolve(root), path);
  if (path.includes("..") || !TYPES[extname(path)] || !existsSync(file)) { answer.writeHead(404); return answer.end(); }
  let body = readFileSync(file);
  if (path === "/ui/index.html") body = body.toString().replace('<script src="waters.js">', '<script src="../dev/mock.js"></script><script src="waters.js">');
  if (path === "/dev/mock.js") body = SEED + body.toString().replace(/const names = \[.*\];/, () => `const names = ${JSON.stringify(NAMES)};`).replaceAll("ProtonVPN", "My VPN");
  answer.writeHead(200, { "Content-Type": TYPES[extname(path)], "Cache-Control": "no-store" });
  answer.end(body);
});
await new Promise(ok => server.listen(0, "127.0.0.1", ok));
const at = `http://127.0.0.1:${server.address().port}`;
mkdirSync(out, { recursive: true });

const port = 9500 + Math.floor(Math.random() * 400);
const edge = spawn(EDGE, ["--headless=new", "--inprivate", `--user-data-dir=${resolve(out, "profile")}`, "--no-first-run", `--remote-debugging-port=${port}`, `--window-size=${SIZE}`,
  ...(process.env.SOFT === "warp" ? ["--use-angle=d3d11-warp", "--ignore-gpu-blocklist"] : process.env.SOFT ? ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] : ["--use-angle=d3d11", "--enable-gpu"]), "about:blank"], { stdio: "ignore" });
const end = setTimeout(() => { edge.kill(); console.log("took too long"); process.exit(1); }, 400e3);
let target;
for (let i = 0; i < 60 && !target; i++) {
  await sleep(250);
  try { target = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find(t => t.type === "page"); } catch {}
}
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise(r => ws.addEventListener("open", r));
let id = 0;
const waiting = new Map();
ws.addEventListener("message", e => {
  const m = JSON.parse(e.data);
  if (m.id) { waiting.get(m.id)?.(m); waiting.delete(m.id); }
  if (m.method === "Runtime.exceptionThrown") console.log("PROBLEM", m.params.exceptionDetails.exception?.description);
  if (m.method === "Runtime.consoleAPICalled" && m.params.type === "error") console.log("PROBLEM", m.params.args.map(a => a.value ?? a.description).join(" ").slice(0, 900));
});
const send = (method, params = {}) => new Promise(r => { const n = ++id; waiting.set(n, r); ws.send(JSON.stringify({ id: n, method, params })); });
const run = async expression => { const r = (await send("Runtime.evaluate", { returnByValue: true, awaitPromise: true, expression })).result; return r.exceptionDetails ? "error: " + r.exceptionDetails.exception?.description : r.result.value; };
await send("Runtime.enable");
await send("Page.enable");
await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-reduced-motion", value: "reduce" }] });

for (const water of waters) for (const page of cost ? ["cost"] : pages) {
  const [ask, clicks = [], size = SIZE] = PAGES[page] || PAGES.window;
  await send("Emulation.setDeviceMetricsOverride", { width: size[0], height: size[1], deviceScaleFactor: cost ? 1 : 1.5, mobile: false });
  await send("Page.navigate", { url: `${at}/ui/index.html?water=${water}&${ask}` });
  for (let i = 0; i < 80; i++) { await sleep(100); if (await run(`document.readyState === "complete" && !document.querySelector("#scene .back").hidden && (!document.querySelector("#app").hidden || !document.querySelector("#first").hidden)`)) break; }
  await sleep(500);
  if (cost) {
    // The same picture many times in a small and a big window, and only then asked for one dot: that waits until all are drawn.
    console.log(water.padEnd(8), await run(`(async () => {
      const g = document.createElement("canvas").getContext("webgl", { alpha: false, antialias: false }), p = await Scene.build(g, Scene.source(WATERS.find(w => w.id === "${water}")));
      g.useProgram(p);
      const at = k => g.getUniformLocation(p, k), dot = new Uint8Array(4), said = [];
      for (const [w, h] of [[1240, 262], [2560, 1300]]) {
        g.canvas.width = w; g.canvas.height = h; g.viewport(0, 0, w, h);
        g.uniform2f(at("R"), w, h); g.uniform1f(at("S"), 0); g.uniform1f(at("F"), .5);
        const all = [], n = ${process.env.SOFT ? 2 : 60};
        for (let k = 0; k < 7; k++) {
          const from = performance.now();
          for (let i = 0; i < n; i++) { g.uniform1f(at("T"), 40 + i * .016); g.uniform1f(at("P"), 3 + i * .02); g.drawArrays(g.TRIANGLES, 0, 3); }
          g.readPixels(0, 0, 1, 1, g.RGBA, g.UNSIGNED_BYTE, dot);
          all.push((performance.now() - from) / n);
        }
        said.push(w + "x" + h + " " + all.sort((a, b) => a - b)[3].toFixed(3) + " ms");
      }
      return said.join("   ");
    })()`));
    continue;
  }
  for (const c of clicks) { await run(`document.querySelector(${JSON.stringify(c)}).click()`); await sleep(page === "waters" ? 3500 : 700); }
  await sleep(300);
  const shot = await send("Page.captureScreenshot", { format: "png" });
  writeFileSync(join(out, `${water} ${page}.png`), Buffer.from(shot.result.data, "base64"));
}
await send("Browser.close").catch(() => {});
clearTimeout(end);
server.close();
ws.close();
setTimeout(() => process.exit(0), 1000);
