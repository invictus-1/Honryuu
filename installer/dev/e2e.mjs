// The real test setup, from the window to the files: node installer/dev/e2e.mjs <test setup.exe> <empty folder>
// Everything happens in that folder. A normal setup is refused: it would touch the real Honryuu.
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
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
const shows = (w, s, secs = 40) => until(() => w.run(`now === ${JSON.stringify(s)}`).catch(() => false), secs);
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
check('Honryuu opens with the chosen water', await until(() => a.run(`document.documentElement?.dataset.theme === 'koyo'`)), await a.run(`document.documentElement.dataset.theme`));
check('the note about the water is used up', !existsSync(join(home, 'water.txt')));
a.close();

// 3. an update while it's open, without a window: it closes, and comes back out of sight
p = start(setup, '--silent');
check('the silent update works while Honryuu is open', (await ended(p)) === 0);
check('Honryuu is open again', !!(await page(9377).then((x) => (x.close(), true), () => false)));
const half = () => readdirSync(program).some((f) => /\.(new|old)$/.test(f));
check('nothing half done is left', !half());

// 3b. an update in the window, with Honryuu open, then only Close: it still comes back
p = start(setup);
w = await page(9378);
await shows(w, 'welcome');
check('it says that Honryuu closes', /closes for a moment/.test(await w.run(`document.querySelector('#hello').textContent`)));
check('no water to choose for an update', await w.run(`document.querySelector('#waters0').hidden`));
const second = start(setup, '--silent');
check('a second setup is refused', (await ended(second)) === 7);
await w.run(`document.querySelector('#b-install').click()`);
check('updated', await shows(w, 'done', 60), await w.run(`document.querySelector('.panel[data-s=welcome] .say').textContent`));
check('the picture and the focus are right', (await w.run(`document.activeElement.id`)) === 'b-open');
check('Honryuu is closed meanwhile', !(await fetch('http://127.0.0.1:9377/json').then(() => true, () => false)));
await w.run(`document.querySelector('.panel[data-s=done] .shut').click()`);
check('the setup closes', (await ended(p)) === 0);
check('and Honryuu is open again', !!(await page(9377).then((x) => (x.close(), true), () => false)));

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
// with a real download part this time, but a VPN that doesn't exist, so nothing ever goes out
const loads = join(root, 'Torrents');
mkdirSync(join(home, 'torrents'), { recursive: true });
mkdirSync(join(loads, 'Film'), { recursive: true });
writeFileSync(join(loads, 'Film', 'film.mkv'), 'mine');
const may = (f) => /S-1-15-2-|Honryuu download part|honryuu\.engine/i.test(execFileSync('icacls', [f], { encoding: 'latin1' }));
check('no rights before', !may(loads));
writeFileSync(join(home, 'order.txt'), '');
writeFileSync(join(home, 'engine.conf'), `vpn_guid={00000000-0000-0000-0000-000000000000}\nvpn_name=No such VPN\nvpn_description=None\nvpn_type=53\nrequire_vpn=true\nnatpmp=false\ndht=false\ndownload_dir=${loads}\n`);
spawn(join(program, 'Honryuu.exe'), ['--home', home, '--quiet'], { env, stdio: 'ignore' });
check('the download part gets its rights', await until(() => existsSync(join(home, 'box-granted.txt')) && may(join(loads, 'Film', 'film.mkv')), 30));
await sleep(3);
check('removed silently', (await ended(start(join(program, 'Uninstall Honryuu.exe'), '--silent'))) === 0 && (await until(() => !existsSync(program))));
check('the list is still there', existsSync(join(home, 'records.key')) && existsSync(join(home, 'engine.conf')));
check('the rights are gone, the download is not', !may(join(loads, 'Film', 'film.mkv')) && !may(loads) && readFileSync(join(loads, 'Film', 'film.mkv'), 'utf8') === 'mine');
// and installed once more: everything as before
check('installed again', (await ended(start(setup, '/S'))) === 0);
spawn(join(program, 'Honryuu.exe'), ['--home', home, '--quiet'], { env, stdio: 'ignore' });
check('the rights are back', await until(() => existsSync(join(home, 'box-granted.txt')) && may(join(loads, 'Film', 'film.mkv')), 30));
check('removed for good, silently asked to close', (await ended(start(join(program, 'Uninstall Honryuu.exe'), '--silent'))) === 0 && (await until(() => !existsSync(program))));
const temp = readdirSync(tmpdir()).filter((f) => /^honryuu-(setup|removed)-\d+/.test(f));
console.log('left in Temp:', temp.join() || 'nothing');
const key = `HKCU\\Software\\Honryuu-test-setup-${root.split(/[\\/]/).pop()}`;
let left = '';
try { left = execFileSync('reg', ['query', key, '/s'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }); } catch { /* gone */ }
check('no values are left in the registry', !/REG_/.test(left), left);
try { execFileSync('reg', ['delete', key, '/f'], { stdio: 'ignore' }); } catch { /* gone */ }
console.log(`${good} ok, ${bad} bad`);
process.exit(bad ? 1 : 0);
