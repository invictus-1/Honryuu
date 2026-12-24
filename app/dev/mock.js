// Only for looking at the page in a browser (dev/serve.py). Never in the app.
// ?n=5000 how many torrents, ?first first start, ?light=no-vpn the state.
"use strict";
(() => {
  const ask = new URLSearchParams(location.search), n = Number(ask.get("n") ?? 14);
  if (ask.has("water")) localStorage.setItem("water", ask.get("water")); // ?water=koyo
  const names = ["Big Buck Bunny 2008 1080p", "debian-13.2.0-amd64-netinst.iso", "Sintel (Blender Foundation)", "Tears of Steel 4K", "ubuntu-26.04-desktop-amd64.iso", "水の音 Field Recordings Vol. 3", "Public Domain Jazz 1923", "<img src=x onerror=document.title='broken'><b>bold?</b>", "LibriVox: Moby Dick", "archlinux-2026.12.01-x86_64.iso", "Internet Archive Posters", "A_very_long_name.that.goes.on.and.on.without.any.spaces.so.that.it.has.to.be.cut.somewhere.in.the.middle.of.nowhere.2026.mkv", "Elephants Dream", "Cosmos Laundromat"];
  const states = ["downloading", "sharing", "downloading", "asking", "downloading", "paused", "queued", "error", "done", "checking", "sharing", "queued", "downloading", "paused"];
  const row = i => {
    const size = [276e6, 790e6, 5.2e9, 12.4e9, 6.1e9, 1.3e9][i % 6], state = states[i % states.length], full = state === "sharing" || state === "done";
    const part = full ? 1 : state === "asking" ? 0 : ((i * 37) % 89 + 5) / 100, runs = state === "downloading";
    return [String(i).padStart(40, "0"), names[i % names.length] + (i >= names.length ? ` ${i}` : ""), state, state === "error" ? "The disk is full" : "", full ? 1e6 : Math.round(part * 1e6), state === "paused" || state === "queued" ? 0 : i % 23 + 1, i % 7, i % 23 + 60,
      runs ? (i % 5 + .3) * 1.7e6 : 0, runs ? 9e4 : state === "sharing" ? 4e5 : 0, size * part, size, full ? size * .6 : 3e6, full ? -1 : i, 1765500000 - i * 9000, i % 5 === 0, false, state !== "asking", [["Films"], ["Linux"], ["Films", "For Sunday"], [], ["Linux"], ["音楽"]][i % 6], i % 7 === 3 ? [] : ["tracker.example.org", `t${i % 12}.example.net`].slice(i % 2), i % 4 > 0, i % 9 === 0, full ? 1765500000 - i * 8000 : 0, i % 2 ? 1533700000 + i * 5e6 : 0, full ? (i % 3 ? i * 9e6 + 4000 : i * 4e5 - Date.now() / 1000) : 0, "C:\\Users\\me\\Downloads\\Honryuu"];
  };
  let all = Array.from({ length: n }, (_, i) => row(i)), rev = 0, first = ask.has("first"), gone = [], notices = [];
  if (["no-vpn", "vpn-replaced"].includes(ask.get("light"))) for (const r of all) r[5] = r[8] = r[9] = 0; // nobody there, nothing flows
  // ?choose: a magnet link whose files arrived, ?choose=2 two of them: they wait for a choice.
  if (ask.has("choose")) all.slice(0, Number(ask.get("choose") || 1)).forEach(r => { r[2] = "choose"; r[4] = r[5] = r[8] = r[9] = r[10] = 0; r[17] = true; });
  const conf = { vpn: "a", vpn_name: "ProtonVPN", folder: "C:\\Users\\me\\Downloads\\Honryuu", dht: true, pex: true, require_encryption: false, slow_on: false, slow_plan: true, natpmp: true, manual_port: 0, down_limit: 0, up_limit: 0, slow_down: 500, slow_up: 200, slow_from: 480, slow_to: 1020, slow_days: 62, active_downloads: 5, active_seeds: 10, stop_percent: 0, stop_minutes: 0, forget_days: 0, history: true, gate: ask.has("locked"), firewall: ask.get("firewall"), require_vpn: ask.get("light") !== "unguarded", on_close: 0, watch: { on: false, folder: "" }, watch_start: true, label_folders: ["Films"], search_sources: [{ id: 1, on: true, name: "localhost:9117", here: true }] };
  const files = k => Array.from({ length: k }, (_, i) => [i, (i % 9 + 1) * 3.1e7, (i % 9 + 1) * 1.1e7, i % 6 === 4 ? 0 : 4, i === 1 ? "Extras\\Trailer.mp4.exe" : `Season 1\\Episode ${i + 1}.mkv`, i === 1 ? "a program dressed up as something else" : null]);
  const hourNow = Math.floor(Date.now() / 3600e3), traffic = [];
  if (!ask.has("new")) for (let hour = hourNow - 24 * 420; hour <= hourNow; hour++) {
    const at = new Date(hour * 3600e3).getHours(), wild = Math.abs(Math.sin(hour * 12.9898) * 43758.5453) % 1, old = hour < hourNow - 2400;
    if ((old && hour % 24 !== 12) || wild < .35) continue;
    const d = wild ** 3 * 9e9 * (at > 16 || at < 2 ? 1 : .25) * (old ? 9 : 1), u = (.2 + wild * .4) * 2e9;
    traffic.push([hour, hour % 40 === 0 ? 1 : 0, [d * .3, u * .2, d * .7, u * .8, 4e6, 5e6, 3e5, 2e5, d * .97, u * .97]]);
  }
  const now = Math.floor(Date.now() / 1000);
  let past = Array.from({ length: Number(ask.get("past") ?? 60) }, (_, i) => ["p" + i, names[i % names.length] + (i > 13 ? ` (${i})` : ""), (i % 9 + 1) * 7e8, (i % 9 + 1) * 7e8, (i % 5) * 3e8, now - i * 86400 * 5, i % 8 === 7 ? 0 : now + 3000 - i * 86400 * 5, i < 8 ? 0 : now + 1e5 - i * 86400 * 5, i % 11 === 10, i % 11 !== 10]);
  const on = {};
  // ?show=limit, limits (beside a second one), toasts: one window or message to look at.
  const sample = (id, k) => ({ id, name: id, size: k * 100, token: 0, files: Array.from({ length: k }, (_, i) => [i, 100, 0, 4, `Field notes ${i + 1}.txt`, null]) });
  if (ask.has("show")) addEventListener("load", () => setTimeout(() => {
    const what = ask.get("show"), k = Number(ask.get("files") ?? 20000);
    if (what === "limit") looked([sample("River survey", k)]);
    if (what === "limits") looked([sample("River survey", k), sample("Notes", 2)]);
    if (what === "toasts") {
      toast("bad", "Your watched folder can't be read right now. Honryuu keeps looking for it. If it was on a USB stick or a network drive, connect it again, or choose another folder in the settings.", 1e9);
      toast("bad", "A_very_long_name.that.goes.on.and.on.without.any.spaces.so.that.it.has.to.be.cut.somewhere.in.the.middle.of.nowhere.2026.mkv, in your watched folder: That isn't a torrent.", 1e9);
      toast("info", "“Some Series, Season 1” waits until you've seen its files and chosen which ones to download.", 1e9);
      toast("good", "Finished: Big Buck Bunny 2008 1080p", 1e9);
    }
  }, 1500));
  const log = { on: true, list: ask.has("calm") ? [] : [
    { when: "2026-12-12 16:40", version: "0.1.0", place: "While downloading or sharing", what: "The download part stopped by itself.", fix: "Honryuu starts it again. If it keeps happening, copy the report and send it to whoever helps you with Honryuu.", code: 13, detail: "Windows error -1073740791", spot: "supervisor.rs 1520", times: 1 },
    { when: "2026-12-11 09:05", version: "0.1.0", place: "Saving a download", what: "A file couldn't be read or written.", fix: "Check that the disk isn't full and that no other program is using the file.", code: 41, detail: "", spot: "supervisor.rs 1210", times: 3 },
  ], report: "Honryuu 0.1.0, Windows 10.0.26300\n\n2026-12-12 16:40  Honryuu 0.1.0\nWhile downloading or sharing: The download part stopped by itself.\ncode 13, Windows error -1073740791, supervisor.rs 1520\n\n2026-12-11 09:05  Honryuu 0.1.0\nSaving a download: A file couldn't be read or written.\ncode 41, supervisor.rs 1210, 3 times\n" };
  // Feeds: ?feeds=off switched off, ?feedvpn=no-vpn or unguarded. Titles as the download part lets them through.
  const ugly = ["<script>alert('x')</script> Field Recordings", "Sintel ?gpj.exe? (a hidden sign, as it arrives)", "A_very_long_title.that.goes.on.and.on.without.any.spaces.so.that.it.has.to.be.cut.somewhere.2026.1080p.WEB", "水の音 Field Recordings Vol. 4", "Big Buck Bunny 2008 1080p <b>bold</b> &amp; more"];
  const entry = i => [ugly[i % ugly.length] + (i >= ugly.length ? ` ${i}` : ""), i % 4 === 3 ? 0 : (i % 7 + 1) * 7.3e8, i % 5 === 4 ? 0 : now - i * 3600, ["m", "t", "t", ""][i % 4], i % 3 === 0 ? "https://example.org/details/" + i : ""];
  const feeds = {
    rev: 1, running: true, on: ask.get("feeds") !== "off", start: false, minutes: 30, vpn: ask.get("feedvpn") || "up",
    feeds: [
      { id: 1, on: true, host: "feeds.example.org", busy: false, ok: now - 420, said: "", entries: Array.from({ length: 24 }, (_, i) => entry(i)) },
      { id: 2, on: true, host: "tracker.example.net", busy: false, ok: 0, said: "Its site answered too slowly.", entries: [] },
      { id: 3, on: false, host: "another-site-with-a-rather-long-name.example.com", busy: false, ok: now - 90000, said: "", entries: Array.from({ length: 3 }, (_, i) => entry(i + 30)) },
    ],
    rules: [{ id: 1, on: true, name: "Field recordings", must: "field recordings", not: "sample", whole: true, feeds: [1], min: 0, max: 4000, day: 5, doubles: true }, { id: 2, on: false, name: "", must: "1080p", not: "", whole: false, feeds: [], min: 500, max: 0, day: 2, doubles: true }],
    found: Array.from({ length: ask.has("calm") ? 0 : 3 }, (_, i) => ({ n: i + 1, host: "feeds.example.org", rule: "Field recordings", at: now - i * 600, title: entry(i)[0], size: entry(i)[1], date: entry(i)[2], kind: ["m", "t", "t"][i], state: i === 2 ? "failed" : "waiting", said: i === 2 ? "Its .torrent couldn't be read." : "" })),
  };
  let nextFeed = 4, nextRule = 3;
  const feedsDo = a => {
    const f = feeds, bump = () => { f.rev++; return null; };
    switch (a.do) {
      case "switch": f.on = a.on; return bump();
      case "start": f.start = a.on; return bump();
      case "minutes": f.minutes = Math.max(15, a.n); return bump();
      case "add_feed": { const m = /^https:\/\/([^/:?#@]+)/i.exec(a.url.trim()); if (!m) throw "That feed can't be used: only https addresses."; f.feeds.push({ id: nextFeed++, on: true, host: m[1].toLowerCase(), busy: true, ok: 0, said: "", entries: [] }); return bump(); }
      case "remove_feed": f.feeds = f.feeds.filter(x => x.id !== a.id); return bump();
      case "feed_on": f.feeds.find(x => x.id === a.id).on = a.on; return bump();
      case "read_now": f.feeds.find(x => x.id === a.id).ok = now; return bump();
      case "save_rule": { const r = { ...a.rule }; if (r.max && r.min > r.max) throw "The smallest size is bigger than the largest."; if (!r.id) { r.id = nextRule++; f.rules.push(r); } else f.rules[f.rules.findIndex(x => x.id === r.id)] = r; return bump(); }
      case "remove_rule": f.rules = f.rules.filter(x => x.id !== a.id); return bump();
      case "preview": { const words = a.rule.must.toLowerCase().split(/\s+/).filter(Boolean); return f.feeds.flatMap(x => x.entries.map(e => [x.host, ...e.slice(0, 4)])).filter(e => words.every(w => e[1].toLowerCase().includes(w)) && e[4]); }
      case "take": { const x = f.found.find(x => x.n === a.n); x.state = "adding"; setTimeout(() => { f.found = f.found.filter(y => y !== x); bump(); }, 1500); return bump(); }
      case "skip": f.found = f.found.filter(x => x.n !== a.n); return bump();
      case "clear": f.found = f.found.filter(x => x.state !== "failed"); return bump();
    }
    throw "Unknown.";
  };
  let gateShut = ask.has("locked");
  let steps = { at: 0, all: 1 }, opens = ask.has("chosen"), starts = ask.has("blocked");
  const answers = {
    problem_log: () => log, clear_problems: () => { if (ask.has("stuck")) return false; log.list = []; return true; }, record_problems: ({ on }) => { if (ask.has("stuck")) return false; log.on = on; log.list = []; return true; },
    page_problem: a => { (window.noted ||= []).push(a); },
    boot: () => ({ ready: !first, unread: first && ask.has("unread"), version: "1.0.0", crashed: ask.has("crashed") }),
    news: ({ since }) => {
      for (const r of all) if (r[2] === "downloading") { r[10] = Math.min(r[11], r[10] + r[8] / 2); r[4] = Math.floor(r[10] / r[11] * 1e6); r[8] *= .95 + Math.random() * .1; if (r[4] >= 1e6) { r[2] = "sharing"; r[8] = 0; r[13] = -1; notices.push(["good", r[1]]); } }
      const g = gone, k = notices;
      gone = []; notices = [];
      return { rev: ++rev, fresh: !since, rows: all, gone: since ? g : [], notices: k, light: { state: (ask.get("light") || "up").replace("unguarded", "up"), unguarded: !conf.require_vpn, vpn: "ProtonVPN", port: 51820, nodes: 412, incoming: 37, outside: 0, slow: conf.slow_on, problem: ask.get("light") === "broken" ? "honryuu-engine.exe is missing next to the program." : "" } };
    },
    vpns: () => [{ id: "a", name: "ProtonVPN", up: true }, { id: "b", name: "Work VPN", up: false }], first_folder: () => conf.folder, pick_folder: () => null, choose: () => { first = false; },
    pick_torrents: () => ask.has("many") ? [0, 1, 2].map(i => ({ token: i, id: "n" + i, name: names[i], size: 5e8, files: files(i + 1), there: false })) : [{ token: 1, id: "new", name: "Some Series, Season 1", size: 2e9, files: files(24), there: false }],
    add: () => { all.unshift(Object.assign(row(0), { 0: String(Math.random()), 1: "Some Series, Season 1", 4: 0, 10: 0, 14: 1765600000 })); }, add_magnet: ({ link }) => { if (link.length < 30) throw "That magnet link doesn't work."; },
    label: ({ ids, label, on }) => { for (const r of all) if (ids.includes(r[0])) { r[18] = r[18].filter(l => l !== label); if (on) r[18] = [...r[18], label].sort(); } rev = 0; },
    stats: () => ({ vpns: ["ProtonVPN", "Work VPN"], traffic, before: ask.has("before") ? [38.4e12, 171.25e12, 1] : [0, 0, 0] }), history: () => past, stats_top: ({ from, to }) => {
      // Made up, but steady: each torrent of the history gets a share of every hour.
      const live = traffic.length ? past : [], hours = Math.max(1, Math.min(to - from, 24 * 400));
      const pick = (i, k) => live.map((p, j) => [p[1], Math.round(((j * 7919 + k) % 97 + 3) * 4.1e7 * Math.sqrt(hours))]).filter((_, j) => (j + k + i) % 3).sort((a, b) => b[1] - a[1]).slice(0, 5);
      return { on: !ask.has("nohistory"), down: ask.has("nohistory") ? [] : pick(0, 11), up: ask.has("nohistory") ? [] : pick(1, 53) };
    }, add_again: ({ id }) => { past.find(p => p[0] === id)[7] = 0; },
    forget_history: ({ ids }) => { past = past.filter(p => ids.length ? !ids.includes(p[0]) : p[7] === 0); }, forget_stats: () => { traffic.length = 0; },
    files_to_choose: ({ id }) => { const r = all.find(r => r[0] === id); return { choose: id, id, name: r[1], size: r[11], private: false, later: false, files: files(id.endsWith("0") ? 24 : 3) }; },
    chosen: ({ id, paused }) => { const r = all.find(r => r[0] === id); r[2] = paused ? "paused" : "downloading"; rev = 0; },
    forget() {}, show() {}, backdrop() {}, show_files() {}, priorities() {},
    act: ({ ids, what }) => { for (const r of all) if (ids.includes(r[0])) { if (what === "pause") { r[2] = "paused"; r[8] = r[9] = 0; } if (what === "resume") { r[2] = "downloading"; r[8] = 2e6; r[5] = 9; } } },
    // Moving takes a few seconds here.
    move_to: ({ ids }) => {
      for (const r of all) if (ids.includes(r[0])) {
        const was = [r[2], r[4]];
        [r[2], r[4], r[8], r[9]] = ["moving", 0, 0, 0];
        const t = setInterval(() => { r[4] += 4e4; if (r[4] < 1e6 && r[2] === "moving") return; clearInterval(t); [r[2], r[4]] = was; r[25] = "D:\\Films"; notices.push(["info", `“${r[1]}” is in its new folder now.`]); rev = 0; }, 250);
      }
      return true;
    },
    stop_moving: () => { for (const r of all) if (r[2] === "moving") r[2] = ""; },
    rename: ({ id, name, disk }) => { if (disk && /[\\/:*?"<>|]/.test(name)) throw "Windows doesn't take that name for a file. Leave out \\ / : * ? \" < > | and a dot or space at the end."; const r = all.find(r => r[0] === id); r[1] = name || "Its own name"; },
    remove: ({ ids }) => { gone.push(...ids); all = all.filter(r => !ids.includes(r[0])); },
    details: ({ what }) => what === "files" ? files(40) : what === "trackers" ? [["works", 88, "tracker.example.org", ""], ["fails", 0, "old.example.net", "timed out"], ["waiting", 0, "third.example.com", ""]] : Array.from({ length: 12 }, (_, i) => [i * 9e4, i * 8e4, i % 3 * 2e4, i % 2 === 0, i % 3 > 0, ["qBittorrent 5.1", "Transmission 4", ""][i % 3]]),
    // ?old=open, nothing, database: what qBittorrent looks like. ?evil: some that can't come.
    move_step: () => { steps.at = Math.min(steps.all, steps.at + steps.all / 12); return [Math.floor(steps.at), steps.all]; }, move_end() {},
    move_look: async () => {
      const state = ask.get("old") || "list", k = Number(ask.get("k") ?? 34);
      steps = { at: 0, all: k * 2 };
      await new Promise(ok => setTimeout(ok, state === "list" ? 2500 : 200));
      if (state !== "list") return { state, say: "qBittorrent is still running. Close it first, also down by the clock." };
      return { state, totals: [38.4e12, 171.25e12], list: Array.from({ length: k }, (_, i) => ({ n: i, name: names[i % names.length] + (i > 13 ? ` ${i}` : ""), folder: ["D:\\Torrents", "D:\\Torrents\\Films", "E:\\Linux"][i % 3], labels: [["Films"], ["Linux", "Keep"], []][i % 3], paused: i % 8 === 2, ppm: i % 5 === 1 ? i * 23456 + 4000 : 1e6, size: (i % 9 + 1) * 7e8, private: i === 5 || i === 21, there: i === 8, missing: i === 11, magnet: i === 16 && !(i % 2), no: i === 30 ? "Its folder isn't there. Is the drive connected?" : i === 33 ? "Its files in qBittorrent can't be read." : undefined })) };
    },
    move_bring: async ({ picked }) => { steps = { at: 0, all: picked.length }; await new Promise(ok => setTimeout(ok, 3000)); return picked.map(n => [n, ask.has("evil") && n % 10 === 3 ? "Windows didn't allow Honryuu to use its folder." : null]); },
    // ?outside: opened by Windows with three files and a link. ?chosen: already chosen in Windows.
    opened: () => { const on = ask.has("outside"); ask.delete("outside"); return { torrents: on ? answers.pick_torrents() : [], links: on ? ["magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Something"] : [] }; },
    opens_state: () => ({ can: !ask.has("home"), on: opens, torrents: opens && ask.has("chosen"), magnets: opens && ask.get("chosen") === "both" }), opens_set: ({ on }) => { opens = on; }, opens_choose() {},
    // ?blocked: switched off in Windows' own list.
    startup_state: () => ({ can: !ask.has("home"), on: starts, blocked: starts && ask.has("blocked") }), startup_set: ({ on }) => { starts = on; }, startup_choose() {}, heard() {}, close_how() {},
    watch_set: ({ on, other }) => (conf.watch = { on, folder: other ? "D:\\Another folder" : conf.watch.folder || "C:\\Users\\me\\Desktop\\New torrents" }),
    settings: () => ({ ...conf }), set: ({ name, value }) => { conf[name] = value; },
    feeds_state: ({ since }) => since === feeds.rev ? { same: true } : JSON.parse(JSON.stringify(feeds)), feeds_do: ({ ask: a }) => feedsDo(a),
    // ?locked: the window has a password, "open sesame"
    firewall_forget: () => { conf.firewall = "none"; },
    make_pick: async ({ folder }) => folder ? { path: "C:\\Users\\me\\Downloads\\Honryuu\\Holiday photos", name: "Holiday photos", files: 214, bytes: 1_832_000_000 } : { path: "C:\\Users\\me\\Downloads\\Honryuu\\talk.mp4", name: "talk.mp4", files: 1, bytes: 412_000_000 },
    make_torrent: async ({ private: p, trackers }) => {
      if (p && !trackers.trim()) throw "A private torrent is only found through its trackers: add at least one.";
      for (let i = 1; i <= 10; i++) { await new Promise(r => setTimeout(r, 300)); on["make-progress"]?.({ payload: { done: i * 70, all: 700 } }); }
      return { saved: "C:\\Users\\me\\Desktop\\Holiday photos.torrent", shared: true };
    },
    make_stop: async () => {},
    search: async ({ words }) => { await new Promise(r => setTimeout(r, 700)); return [
      { source: "localhost:9117", results: [
        { title: `${words} (2008) 1080p`, size: 734003200, date: Date.now() / 1000 - 86400 * 3, seeders: 412, n: 0, magnet: false },
        { title: `${words}, the soundtrack`, size: 98000000, date: Date.now() / 1000 - 86400 * 400, seeders: 17, n: 1, magnet: true },
        { title: "Only a page, no link", size: 0, date: 0, seeders: null, n: null, magnet: false },
      ] },
      { source: "search.example.org", problem: "Its site refused (403). Is the key in the address still right?" },
    ]; },
    search_add: async ({ n }) => n === 1 ? { added: true } : { look: { token: 99, id: "f".repeat(40), name: "Big Buck Bunny (2008) 1080p", size: 734003200, private: false, there: false, files: [] } },
    search_source_add: async ({ url }) => [{ id: 1, on: true, name: "localhost:9117", here: true }, { id: 2, on: true, name: url.replace(/^https?:\/\//, "").split(/[/?:]/)[0], here: false }],
    search_source_set: async ({ id, on }) => [{ id: 1, on: id === 1 ? on : true, name: "localhost:9117", here: true }],
    search_source_remove: async () => [],
    block_pick: async () => ({ name: "level1.p2p", ranges: 218_432, skipped: 3 }),
    block_remove: async () => {},
    leak_check: async () => { await new Promise(r => setTimeout(r, 600)); return { seen: "203.0.113.7", vpn: ask.get("leak") === "odd" ? "203.0.113.9" : "203.0.113.7", same: ask.get("leak") !== "odd" }; },
    update_check: async () => {
      await new Promise(r => setTimeout(r, 700));
      if (ask.get("update") === "none") throw "Honryuu only checks for updates through your VPN, and it isn't connected right now. Connect it, then try again.";
      return ask.has("update") ? { current: "0.1.0", latest: "1.0.1", newer: true, notes: "- Faster start\n- Fixed: the watched folder on USB sticks\n\nThanks for the reports." } : { current: "0.1.0", newer: false };
    },
    update_install: async () => {
      for (let done = 0; done <= 40; done += 5) { on["update-progress"]?.({ payload: { done: done << 20, total: 40 << 20 } }); await new Promise(r => setTimeout(r, 250)); }
    },
    gate_shut: () => gateShut, gate_close: () => { if (conf.gate) location.reload(); },
    gate_enter: ({ password }) => { if (password !== "open sesame") throw "That's not it."; gateShut = false; },
    gate_set: ({ old, new: now }) => { if (conf.gate && old !== "open sesame") throw "That's not it."; if (now && now.length < 6) throw "Use at least 6 characters."; conf.gate = !!now; },
  };
  window.__TAURI__ = {
    core: { invoke: async (c, a) => answers[c](a || {}) },
    event: { listen: async (k, f) => { on[k] = f; return () => { delete on[k]; }; } },
    window: { getCurrentWindow: () => ({ minimize() {}, toggleMaximize() {}, close() { on.closing({}); } }) },
  };
  window.mock = { say: (k, payload) => on[k]({ payload }), finish: t => notices.push(["good", t]), files };
})();
