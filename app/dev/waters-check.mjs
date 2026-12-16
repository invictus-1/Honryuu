// Guest step 14: every water with motion on and off, without a graphics card, and in high contrast.
// Needs dev/serve.py on 4183. Edge runs headless with a profile of its own (never the Windows account).
// node app/dev/waters-check.mjs <out folder>
import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";

const EDGE = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
const WATERS = ["keiryu", "koyo", "hana", "yuki", "nami", "hotaru", "unga", "yogan"];
const out = resolve(process.argv[2] || "waters-check");
mkdirSync(out, { recursive: true });

const MODES = {
  motion: [],
  calm: ["--force-prefers-reduced-motion"],
  nogpu: ["--disable-gpu", "--disable-software-rasterizer", "--disable-webgl"],
  contrast: ["--force-high-contrast", "--force-prefers-reduced-motion"],
  "contrast-motion": ["--force-high-contrast"],
};
const sleep = ms => new Promise(r => setTimeout(r, ms));

async function run(mode, flags, port) {
  const profile = join(out, `profile-${mode}`);
  const edge = spawn(EDGE, ["--headless=new", "--inprivate", `--user-data-dir=${profile}`, "--no-first-run", `--remote-debugging-port=${port}`,
    "--window-size=1240,800", "--force-device-scale-factor=1", ...flags, "about:blank"], { stdio: "ignore" });
  let target;
  for (let i = 0; i < 60 && !target; i++) {
    await sleep(250);
    try { target = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find(t => t.type === "page"); } catch {}
  }
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise(r => ws.addEventListener("open", r));
  let id = 0; const waiting = new Map(); const problems = [];
  ws.addEventListener("message", e => {
    const m = JSON.parse(e.data);
    if (m.id && waiting.has(m.id)) { waiting.get(m.id)(m); waiting.delete(m.id); }
    if (m.method === "Runtime.exceptionThrown") problems.push(m.params.exceptionDetails.exception?.description || m.params.exceptionDetails.text);
    if (m.method === "Runtime.consoleAPICalled" && ["error", "warning"].includes(m.params.type)) problems.push(m.params.args.map(a => a.value ?? a.description).join(" "));
  });
  const send = (method, params = {}) => new Promise(r => { const n = ++id; waiting.set(n, r); ws.send(JSON.stringify({ id: n, method, params })); });
  await send("Runtime.enable"); await send("Page.enable");
  const rows = [];
  for (const water of WATERS) {
    problems.length = 0;
    await send("Page.navigate", { url: `http://localhost:4183/ui/index.html?light=up&water=${water}&n=12` });
    await sleep(6000);
    if (process.env.CLICK) { await send("Runtime.evaluate", { expression: `document.querySelector(${JSON.stringify(process.env.CLICK)})?.click()` }); await sleep(2500); }
    const look = (await send("Runtime.evaluate", { returnByValue: true, expression: `(() => {
      const back = document.querySelector(".back"), front = document.querySelector(".front");
      const q = s => document.querySelector(s);
      const fc = matchMedia("(forced-colors: active)").matches, calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
      const gl = !!document.createElement("canvas").getContext("webgl");
      const t0 = performance.now(); let frames = 0;
      return new Promise(done => { const f = () => { frames++; if (performance.now() - t0 < 2000) requestAnimationFrame(f); else done({ fc, calm, gl,
        backShown: back ? !back.hidden : null, bodyBg: getComputedStyle(document.body).backgroundColor,
        text: getComputedStyle(q("h1, .brand, header") || document.body).color, frames }); }; requestAnimationFrame(f); });
    })()`, awaitPromise: true })).result.result.value;
    const probe = process.env.PROBE ? (await send("Runtime.evaluate", { returnByValue: true, expression: process.env.PROBE })).result.result.value : undefined;
    const shot = await send("Page.captureScreenshot", { format: "png" });
    writeFileSync(join(out, `${mode}${process.env.CLICK ? "-clicked" : ""}-${water}.png`), Buffer.from(shot.result.data, "base64"));
    rows.push({ mode, water, ...look, probe, problems: [...problems] });
  }
  await send("Browser.close").catch(() => {});
  ws.close();
  await sleep(1000);
  try { rmSync(profile, { recursive: true, force: true }); } catch {}
  return rows;
}

const all = [];
let port = 9461 + Math.floor(Math.random() * 400);
for (const [mode, flags] of Object.entries(MODES).filter(([m]) => !process.env.ONLY || process.env.ONLY.split(",").includes(m))) all.push(...await run(mode, flags, port++));
writeFileSync(join(out, "result.json"), JSON.stringify(all, null, 1));
for (const r of all) console.log(`${r.mode.padEnd(16)} ${r.water.padEnd(7)} webgl ${r.gl} scene ${r.backShown} forced ${r.fc} calm ${r.calm} frames/2s ${r.frames} ${r.probe !== undefined ? 'probe ' + JSON.stringify(r.probe) + ' ' : ''}problems ${r.problems.length ? r.problems.join(" | ").slice(0, 200) : 0}`);
