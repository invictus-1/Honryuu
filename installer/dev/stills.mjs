// Takes the still the window shows until river and cliff can be drawn: node installer/dev/stills.mjs <test setup.exe> <folder>
import { spawn } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
const [setup, root] = process.argv.slice(2);
if (!readFileSync(setup).includes('HONRYUU_TEST_INSTALL')) throw new Error('not a test setup');
const p = spawn(setup, [], { env: { ...process.env, HONRYUU_TEST_INSTALL: root }, stdio: 'ignore' });
const sleep = (s) => new Promise((ok) => setTimeout(ok, s * 1000));
let t;
while (!t) { t = (await fetch('http://127.0.0.1:9378/json').then((r) => r.json()).catch(() => [])).find((x) => x.type === 'page'); await sleep(.1); }
const ws = new WebSocket(t.webSocketDebuggerUrl), waits = new Map();
await new Promise((ok) => { ws.onopen = ok; });
let n = 0;
ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) waits.get(d.id)?.(d.result); };
const send = (method, params) => new Promise((ok) => { waits.set(++n, ok); ws.send(JSON.stringify({ id: n, method, params })); });
const run = async (expression) => (await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }))?.result?.value;
for (let i = 0; !(await run('document.querySelector("#win0").classList.contains("there")')); i++) { if (i > 300) throw new Error('no picture'); await sleep(.1); }
await sleep(6);
// Only river and cliff: everything else is there from the start.
await run('document.head.append(Object.assign(document.createElement("style"), { textContent: "#win0>:not(#scene,#cliff),#scene .front{visibility:hidden!important}" }))');
await sleep(.3);
const data = Buffer.from((await send('Page.captureScreenshot', { format: 'webp', quality: 86 })).data, 'base64');
writeFileSync(new URL('../ui/still.webp', import.meta.url), data);
console.log(data.length);
ws.close();
p.kill();
