// How long the window needs until something is in it: node installer/dev/begin.mjs <test setup.exe> <folder>
import { spawn } from 'node:child_process';
import { readFileSync } from 'node:fs';
const [setup, root] = process.argv.slice(2);
if (!readFileSync(setup).includes('HONRYUU_TEST_INSTALL')) throw new Error('not a test setup');
const t0 = performance.now(), p = spawn(setup, [], { env: { ...process.env, HONRYUU_TEST_INSTALL: root }, stdio: 'ignore' });
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));
let t;
while (!t) { t = (await fetch('http://127.0.0.1:9378/json').then((r) => r.json()).catch(() => [])).find((x) => x.type === 'page'); await sleep(50); }
const ws = new WebSocket(t.webSocketDebuggerUrl);
await new Promise((ok) => { ws.onopen = ok; });
let n = 0; const waits = new Map();
ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) waits.get(d.id)?.(d.result?.result?.value); else if (/loadingFailed|consoleAPI|entryAdded/.test(d.method)) console.log(Math.round(performance.now() - t0), d.method, JSON.stringify(d.params).slice(0, 400)); };
const run = (expression) => new Promise((ok) => { waits.set(++n, ok); ws.send(JSON.stringify({ id: n, method: 'Runtime.evaluate', params: { expression, returnByValue: true, awaitPromise: true } })); });
for (const d of ['Network', 'Log', 'Runtime']) ws.send(JSON.stringify({ id: ++n, method: `${d}.enable` }));
while (!(await run('typeof now === "string" && now'))) await sleep(50);
console.log(`something to see after ${Math.round(performance.now() - t0)} ms, for the page ${await run('Math.round(performance.now())')} ms`);
await sleep(2500);
console.log(await run('performance.getEntriesByType("resource").map(e => `${Math.round(e.startTime)}+${Math.round(e.duration)} ${e.name.slice(0, 60)}`).join("\\n")'));
ws.close(); p.kill();
