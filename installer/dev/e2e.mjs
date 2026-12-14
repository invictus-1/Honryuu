// The real test setup, from the window to the files: node installer/dev/e2e.mjs <test setup.exe> <empty folder>
// Everything happens in that folder. A normal setup is refused: it would touch the real Honryuu.
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const [setup, root] = process.argv.slice(2);
if (!readFileSync(setup).includes('HONRYUU_TEST_INSTALL')) throw new Error('not a test setup');
mkdirSync(root, { recursive: true });
if (readdirSync(root).length) throw new Error('the folder must be empty');
const env = { ...process.env, HONRYUU_TEST_INSTALL: root };
const program = join(root, 'Programs', 'Honryuu'), home = join(root, 'data');
const sleep = (s) => new Promise((ok) => setTimeout(ok, s * 1000));
let good = 0, bad = 0;
const check = (what, ok, more = '') => { ok ? good++ : bad++; console.log(`${ok ? 'ok ' : 'BAD'} ${what}${ok ? '' : ` ${more}`}`); };
const until = async (f, s = 20) => { for (const end = Date.now() + s * 1000; Date.now() < end; await sleep(.2)) { const r = await f(); if (r) return r; } return false; };
const ended = (p) => new Promise((ok) => (p.exitCode !== null ? ok(p.exitCode) : p.on('exit', ok)));

async function page(port) {
  const t = await until(async () => (await fetch(`http://127.0.0.1:${port}/json`).then((r) => r.json()).catch(() => [])).find((t) => t.type === 'page'), 30);
  if (!t) throw new Error(`no window on ${port}`);
  const ws = new WebSocket(t.webSocketDebuggerUrl), waits = new Map(), errors = [];
  await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no; });
  let n = 0;
  ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) { waits.get(d.id)?.(d.result); waits.delete(d.id); } else if (d.method === 'Runtime.exceptionThrown') errors.push(d.params.exceptionDetails.text + ' ' + (d.params.exceptionDetails.exception?.description ?? '')); else if (d.method === 'Log.entryAdded' && d.params.entry.level === 'error') errors.push(d.params.entry.text); };
  const send = (method, params = {}) => new Promise((ok) => { waits.set(++n, ok); ws.send(JSON.stringify({ id: n, method, params })); });
  await send('Runtime.enable');
  await send('Log.enable');
  const run = async (expression) => { const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true }); if (r?.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text); return r?.result?.value; };
  const picture = async (f) => writeFileSync(f, Buffer.from((await send('Page.captureScreenshot', { format: 'png' })).data, 'base64'));
  return { run, picture, errors, close: () => ws.close() };
}
const shows = (w, s, secs = 40) => until(() => w.run(`now === ${JSON.stringify(s)}`), secs);
const start = (exe, ...args) => spawn(exe, args, { env, stdio: 'ignore' });

// 1. installing from the window
let p = start(setup), w = await page(9378);
check('the setup opens with Install', (await shows(w, 'welcome')) && (await w.run(`document.querySelector('#b-install').textContent`)) === 'Install');
check('the fonts are there', await w.run(`document.fonts.ready.then(() => [...document.fonts].filter(f => f.status === 'loaded').length >= 3)`));
await w.run(`[...document.querySelectorAll('#waters0 button')].find(b => b.dataset.id === 'koyo').click()`);
await w.picture(join(root, '1-welcome.png'));
await w.run(`document.querySelector('#b-install').click(), document.querySelector('#b-install').click()`);
check('closing waits while it works', (await w.run(`document.querySelector('#w-close').disabled`)) && p.exitCode === null);
check('installed', await shows(w, 'done'));
await w.picture(join(root, '2-done.png'));
for (const f of ['Honryuu.exe', 'honryuu-engine.exe', 'Uninstall Honryuu.exe', 'licenses/Honryuu.txt', 'licenses/Others.txt']) check(`${f} is there`, existsSync(join(program, f)));
check('the shortcuts are there', existsSync(join(root, 'start menu', 'Honryuu.lnk')) && existsSync(join(root, 'desktop', 'Honryuu.lnk')));
check('no errors in the page', !w.errors.length, w.errors.join(' | '));

// 2. the first start, with the water from the setup
await w.run(`document.querySelector('#b-open').click()`);
check('the setup closes after Open', (await ended(p)) === 0);
let a = await page(9377);
check('Honryuu opens with the chosen water', await until(() => a.run(`document.documentElement.dataset.theme === 'koyo'`)), await a.run(`document.documentElement.dataset.theme`));
check('the note about the water is used up', !existsSync(join(home, 'water.txt')));
a.close();

// 3. an update while it's open, without a window: it closes, and comes back out of sight
p = start(setup, '--silent');
check('the silent update works while Honryuu is open', (await ended(p)) === 0);
check('Honryuu is open again', !!(await page(9377).then((x) => (x.close(), true), () => false)));
check('nothing half done is left', !readdirSync(program).some((f) => f.endsWith('.new')));

// 4. removing from the window, with Honryuu open, and everything deleted
p = start(join(program, 'Uninstall Honryuu.exe'), '--uninstall');
w = await page(9378);
check('the uninstaller asks first', await shows(w, 'ask'));
await w.picture(join(root, '3-ask.png'));
await w.run(`document.querySelector('#everything').checked = true, document.querySelector('#b-remove').click()`);
check('removed', await shows(w, 'gone', 60), await w.run(`document.querySelector('.panel[data-s=ask] .say').textContent`));
await w.picture(join(root, '4-gone.png'));
check('no errors in the page', !w.errors.length, w.errors.join(' | '));
await w.run(`document.querySelector('.panel[data-s=gone] .shut').click()`);
check('the uninstaller closes', (await ended(p)) === 0);
check('the program is gone, the uninstaller too', await until(() => !existsSync(program)), existsSync(program) ? readdirSync(program).join() : '');
check('the data is gone', !existsSync(home), existsSync(home) ? readdirSync(home).join() : '');
check('the shortcuts are gone', !existsSync(join(root, 'start menu', 'Honryuu.lnk')) && !existsSync(join(root, 'desktop', 'Honryuu.lnk')));

// 5. without any window, the list stays
check('installed silently', (await ended(start(setup, '/S'))) === 0 && existsSync(join(program, 'Honryuu.exe')));
mkdirSync(join(home, 'torrents'), { recursive: true });
writeFileSync(join(home, 'records.bin'), 'x');
check('removed silently', (await ended(start(join(program, 'Uninstall Honryuu.exe'), '--silent'))) === 0 && (await until(() => !existsSync(program))));
check('the list is still there', existsSync(join(home, 'records.bin')));
const key = `HKCU\\Software\\Honryuu-test-setup-${root.split(/[\\/]/).pop()}`;
let left = '';
try { left = execFileSync('reg', ['query', key, '/s'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }); } catch { /* gone */ }
check('no values are left in the registry', !/REG_/.test(left), left);
try { execFileSync('reg', ['delete', key, '/f'], { stdio: 'ignore' }); } catch { /* gone */ }
console.log(`${good} ok, ${bad} bad`);
process.exit(bad ? 1 : 0);
