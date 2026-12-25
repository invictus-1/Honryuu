// SPDX-License-Identifier: GPL-3.0-or-later
// The setup's window: what's written, which step comes next, and the picture's clock. The picture
// itself is in idea.js and hears only `state`, `progress` and `frame`.
"use strict";

function pageError(e) { console.error(e); }
const { invoke } = window.__TAURI__.core, { listen } = window.__TAURI__.event;
const $ = (q, r = document) => r.querySelector(q), $$ = (q, r = document) => [...r.querySelectorAll(q)];
const W = 860, H = 560;
const canvas = $("#over0"), ctx = canvas.getContext("2d"), dpr = Math.min(devicePixelRatio || 1, 2);
canvas.width = W * dpr;
canvas.height = H * dpr;
ctx.scale(dpr, dpr);
const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;

let now = "", time = 0, last = 0, began = 0, water = WATERS[0];
/** What's really done, and what the picture shows. It never runs ahead of the real work. */
let real = 0, shown = 0, after = null, open = false;

/** The picture is only a picture: if it fails, the setup goes on without it. */
function draw(what, ...args) {
  try { what(...args); } catch (e) { console.error(e); }
}

const FIRST = { welcome: "#b-install", done: "#b-open", ask: ".shut", gone: ".shut" };
const working = () => now === "work" || now === "removing";
const panel = s => $(`.panel[data-s=${s}]`);

function go(s) {
  now = s;
  began = time;
  shown = 0;
  $$(".panel").forEach(p => { p.inert = p.dataset.s !== s; });
  $("#waters0").inert = s !== "welcome";
  $("#w-close").disabled = working();
  if (working()) write(0);
  if (FIRST[s]) $(FIRST[s], panel(s)).focus({ focusVisible: false });
  draw(() => IDEA.state(s));
}

function write(p) {
  const list = IDEA.lines[now], box = panel(now);
  $(".n", box).textContent = Math.floor(p * 100);
  // The two places where it can really stand still.
  const still = p > real - .01, [a, b] = now === "work" ? [.75, .8] : [0, .1];
  const line = open && still && real >= a && real < b ? T("Waiting for Honryuu to save and close…")
    : still && now === "removing" && real >= .1 && real < .5 ? T("Large folders can take a few minutes…")
    : list[Math.min(list.length - 1, p * list.length | 0)];
  if ($(".line", box).textContent !== line) $(".line", box).textContent = line;
}

function tick(ms) {
  requestAnimationFrame(tick);
  if (ms - last < 14) return;
  // On a slow PC the picture takes larger steps, but nobody waits longer.
  const gone = Math.min(1, (ms - last) / 1000), dt = Math.min(.05, gone);
  last = ms;
  time += gone;
  if (working()) {
    const secs = calm ? 1.5 : IDEA.secs[now], x = Math.min(1, (time - began) / secs);
    // After the real work has waited somewhere, the picture catches up instead of jumping.
    const p = Math.max(shown, Math.min(real, shown + gone * 1.8 / secs, x < 1 ? x * x * (3 - 2 * x) * .35 + x * .65 : 1));
    if (p !== shown) { shown = p; write(p); draw(() => IDEA.progress(p)); }
    if (p >= 1 && after) { const f = after; after = null; f(); }
  }
  ctx.clearRect(0, 0, W, H);
  draw(() => IDEA.frame(time, dt));
}

function wear(w) {
  water = w;
  $$("#waters0 button").forEach(b => b.setAttribute("aria-checked", b.dataset.id === w.id));
  draw(() => IDEA.water(w, () => { document.documentElement.dataset.theme = w.id; }));
}

/** One more sentence behind what's there. */
const more = (q, text) => { $(q).textContent = sentences($(q).textContent, text); };
function say(s, text) {
  const p = $(".say", panel(s));
  p.textContent = text;
  p.hidden = !text;
}

/** Runs the real work and shows the picture to it. Back to `from` if it goes wrong. */
async function work(from, during, then, what, args) {
  if (now !== from) return;
  say(from, "");
  real = 0;
  after = null;
  go(during);
  try {
    const r = await invoke(what, args);
    real = 1;
    after = () => then(r);
  } catch (e) {
    go(from);
    say(from, S(e));
  }
}

async function lock(on, button, text, yes, no) {
  const all = $$("button", panel(now)).concat($("#w-close"));
  all.forEach(b => { b.disabled = true; });
  const ok = await invoke("lock", { on }).catch(() => false);
  all.forEach(b => { b.disabled = false; });
  text.textContent = ok ? yes : no;
  if (ok) text.previousSibling.data = T("Extra lock in Windows' firewall");
  button.hidden = ok;
  $(FIRST[now], panel(now)).focus({ focusVisible: false });
}

const COLOURS = { keiryu: "#1c7d94", koyo: "#d9632f", hana: "#f0a9c0", yuki: "#6aa5ee", nami: "#2e4a7d", hotaru: "#8fbf3a", unga: "#b14fe0", yogan: "#ff5a1f" };
$("#waters0").append(...WATERS.map(w => {
  const b = document.createElement("button");
  b.title = `${T(w.name)}: ${T(w.says)}`;
  b.ariaLabel = T(w.name);
  b.dataset.id = w.id;
  b.setAttribute("role", "radio");
  b.style.background = COLOURS[w.id];
  b.onclick = () => wear(w);
  return b;
}));
$$(".shut, #w-close").forEach(b => { b.onclick = () => invoke("quit"); });
$("#w-min").onclick = () => window.__TAURI__.window.getCurrentWindow().minimize();
$("#b-install").onclick = () => work("welcome", "work", linked => { open = false; if (linked === false) more("#done", T("Windows didn't allow the shortcut. You find Honryuu in the folder AppData\\Local\\Programs.")); go("done"); }, "install", { desktop: $("#desktop").checked, water: water.id });
$("#b-remove").onclick = () => work("ask", "removing", r => {
  if (r.missed) more("#gone", TN(r.missed, "One folder couldn't be reached, so a Windows permission for Honryuu is left on it. It does nothing unless you install Honryuu again.", "{n} folders couldn't be reached, so a Windows permission for Honryuu is left on them. It does nothing unless you install Honryuu again."));
  if (r.files) more("#gone", T("Some of its own files are in use and stayed. Restart the PC, then delete the folder “Honryuu” in AppData\\Local."));
  $("#unlock").hidden = !r.lock;
  go("gone");
}, "uninstall", { everything: $("#everything").checked });
$("#b-open").onclick = async () => {
  try { await invoke("launch"); invoke("quit"); } catch (e) { say("done", S(e)); }
};
$("#b-lock").onclick = () => lock(true, $("#b-lock"), $("#lock-text"), T("Added."), T("It wasn't added. Honryuu still keeps to your VPN."));
$("#b-unlock").onclick = () => lock(false, $("#b-unlock"), $("#unlock-text"), T("Removed."), T("It's still there. It does no harm."));
// Nothing here is meant to be dragged, searched or reloaded.
addEventListener("contextmenu", e => e.preventDefault());
addEventListener("dragover", e => e.preventDefault());
addEventListener("drop", e => e.preventDefault());
addEventListener("keydown", e => { if (e.key === "F5" || (e.ctrlKey && "rRpPfF".includes(e.key))) e.preventDefault(); });

(async () => {
  listen("progress", e => { real = Math.max(real, Math.min(.99, e.payload)); });
  const i = await invoke("info");
  $("#cap").textContent = i.removing ? T("Remove Honryuu") : T("Honryuu Setup");
  if (i.installed !== null) {
    const same = i.installed === i.version;
    $("#hello").textContent = same ? T("Version {version} is already installed. Your torrents and settings stay.", { version: i.version })
      : i.installed ? T("Updates Honryuu from version {old} to {version}. Your torrents and settings stay.", { old: i.installed, version: i.version }) : T("Updates Honryuu to {version}. Your torrents and settings stay.", { version: i.version });
    $("#b-install").textContent = same ? T("Install again") : T("Update");
    $("#desktop").checked = i.desktop;
    $("#done").textContent = T("Honryuu is up to date.");
  }
  open = i.open;
  if (open && i.removing) more("#ask", T("Honryuu is open and will be closed first."));
  else if (open && i.installed === null) $("#hello").textContent = T("Honryuu is open. Close it completely with the icon next to the clock, then install.");
  else if (open) more("#hello", T("Honryuu closes for a moment."));
  if (i.newer) {
    $("#hello").textContent = T("Version {new} is already installed, and this setup has the older {version}. There's nothing to do.", { new: i.installed, version: i.version });
    $(".opts", panel("welcome")).hidden = true;
    $("#b-install").textContent = T("Close");
    $("#b-install").onclick = () => invoke("quit");
  }
  $("#waters0").hidden = i.removing || !i.fresh; // afterwards it's chosen in Honryuu
  draw(() => Scene.start($("#scene")));
  draw(() => IDEA.start({ win: $("#win0"), canvas, ctx, w: W, h: H, dpr, Scene, WATERS, calm }));
  wear(WATERS[0]);
  go(i.removing ? "ask" : "welcome");
  requestAnimationFrame(ms => { last = ms; tick(ms); requestAnimationFrame(() => invoke("show")); });
  // It's on already: here is the way to take it out, for somebody who stops using a VPN.
  if (!i.removing && await invoke("locked").catch(() => false)) {
    $("#lock-text").textContent = T("It's on. It blocks downloads over your cable and Wi-Fi, so only a VPN is left. Take it out if you don't use one.");
    $("#b-lock").textContent = T("Take it out");
    $("#b-lock").onclick = () => lock(false, $("#b-lock"), $("#lock-text"), T("Taken out."), T("It's still there."));
  }
})().catch(e => {
  pageError(e);
  $("#hello").textContent = T("Something went wrong. Restart the PC and try again.");
  $$(".panel").forEach(p => { p.inert = p.dataset.s !== "welcome"; });
  $("#b-install").textContent = T("Close");
  $("#b-install").onclick = () => invoke("quit");
  invoke("show");
});
