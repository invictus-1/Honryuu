// Takes the two stills the window shows until its moving picture is ready: node installer/dev/stills.mjs <test setup.exe> <folder>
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
ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) waits.get(d.id)?.(d.result?.result?.value ?? d.result?.exceptionDetails?.exception?.description); };
const run = (expression) => new Promise((ok) => { waits.set(++n, ok); ws.send(JSON.stringify({ id: n, method: 'Runtime.evaluate', params: { expression, returnByValue: true, awaitPromise: true } })); });
for (let i = 0; !(await run('document.querySelector("#win0").classList.contains("a-on")')); i++) { if (i > 300) throw new Error('no picture'); await sleep(.1); }
for (const s of ['welcome', 'ask']) {
  await run(`go(${JSON.stringify(s)})`);
  await sleep(6);
  // Without what falls through the air: that's drawn live in front of the still.
  const url = await run(`(async () => { const f = document.querySelector('#scene .front'), w = f.width; f.width = 0; IDEA.frame(T, 0); await Promise.resolve(); const u = document.querySelector('#a-water').toDataURL('image/webp', .86); f.width = w; dispatchEvent(new Event('resize')); return u; })()`);
  const data = Buffer.from(url.split(',')[1], 'base64');
  writeFileSync(new URL(`../ui/still-${s}.webp`, import.meta.url), data);
  console.log(s, data.length);
}
ws.close();
p.kill();
