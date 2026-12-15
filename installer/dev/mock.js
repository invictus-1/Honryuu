// Stands in for the setup program while the page is designed in a browser. Nothing is installed.
"use strict";
(() => {
  const q = new URLSearchParams(location.search), wait = s => new Promise(ok => setTimeout(ok, s * 1000));
  const heard = {};
  window.calls = [];
  // ?water=hana: dressed in another water, also where the setup offers no choice (an update)
  if (q.has("water")) { const dress = () => { const b = document.querySelector(`#waters0 button[data-id="${q.get("water")}"]`); if (b) setTimeout(() => b.click(), 1500); else setTimeout(dress, 100); }; dress(); }
  const work = async () => {
    for (const p of [.05, .4, .8]) { await wait(q.has("slow") ? 7 : .2); heard.progress?.({ payload: p }); }
    if (q.has("fail")) throw "Honryuu is still open. Close it completely with the icon next to the clock, then try again.";
  };
  const answers = {
    info: () => ({ removing: q.has("remove"), version: "1.0.0", installed: q.has("old") ? "0.9.0" : null, newer: q.has("newer"), fresh: !q.has("old"), desktop: true, open: q.has("old") }),
    locked: async () => { await wait(1); return false; },
    install: work,
    uninstall: async () => { await work(); return { missed: q.has("missed") ? 2 : 0, lock: q.has("lock") }; },
    lock: async () => { await wait(1); return !q.has("fail"); },
  };
  window.__TAURI__ = {
    core: { invoke: async (what, args) => { window.calls.push([what, args]); return answers[what]?.(args); } },
    event: { listen: async (what, f) => { heard[what] = f; } },
    window: { getCurrentWindow: () => ({ minimize() {} }) },
  };
})();
