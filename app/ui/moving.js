// SPDX-License-Identifier: GPL-3.0-or-later
// Moving in from qBittorrent: look first, choose, then bring them over.
// Nothing happens to its own files (src/moving.rs).
"use strict";

const BOAT = "M2 9.500h12l-2.500 3.500h-7zM8 9V2.500L12.500 8";

async function moveIn() {
  let state = "intro", list = [], totals = null, timer = 0, gone = false;
  const inner = h("div.moving"), foot = h("footer"), title = h("h2", { tabIndex: -1 });
  const stop = () => { clearInterval(timer); timer = 0; };
  let close = () => {};
  const show = (name, parts, ...buttons) => {
    title.textContent = name;
    inner.replaceChildren(...parts.filter(Boolean));
    foot.replaceChildren(...buttons);
    (foot.querySelector(".go") || title).focus({ preventScroll: true });
  };
  const left = () => h("span.left", { role: "status" }), away = (t = T("Cancel")) => h("button.plain", { onclick: () => close() }, t);
  /** A little boat that goes as far as the work is. */
  const river = () => {
    const boat = h("i.boat", {}, shape("0 0 16 16", BOAT)), water = h("div.trip", { role: "progressbar", "aria-valuemin": 0, "aria-valuemax": 100 }, h("i.wake"), boat), said = h("p.hint");
    const go = (at, all, t) => {
      const p = all ? at / all : 0;
      water.style.setProperty("--p", p);
      water.setAttribute("aria-valuenow", Math.round(p * 100));
      text(said, t);
    };
    go(0, 1, "");
    return { e: h("div.inside", {}, water, said), go };
  };
  const follow = (r, words) => {
    stop();
    timer = setInterval(async () => {
      try { const [at, all] = await invoke("move_step"); if (timer && all) r.go(at, all, words(at, all)); } catch { /* next time */ }
    }, 200);
  };

  function intro(wrong) {
    state = "intro";
    show(T("Move in from qBittorrent"), [
      h("p", {}, T("Your torrents come over with their folders, progress, labels, dates and amounts. What's already there isn't downloaded again.")),
      wrong && h("div.alert", { role: "alert" }, wrong),
      h("ol.inside.steps", {},
        h("li", {}, h("b", {}, T("Close qBittorrent")), h("span", {}, T("Also down by the clock. Both apps would write into the same files."))),
        h("li", {}, h("b", {}, T("Choose what comes over")), h("span", {}, T("Honryuu shows you everything first. Looking changes nothing."))),
        h("li", {}, h("b", {}, T("You can still go back")), h("span", {}, T("qBittorrent keeps its own list, and Honryuu never changes it.")))),
    ], left(), away(), h("button.go", { onclick: look }, T("Look")));
  }
  const empty = (t, ...p) => show(t, [h("div.inside", {}, p.map(x => h("p.say", {}, x)))], left(), away(T("Close")), h("button.go", { onclick: look }, T("Look again")));

  async function look() {
    state = "looking";
    const r = river();
    show(T("Looking through qBittorrent"), [r.e], left(), away());
    follow(r, (at, all) => pct(Math.floor(at / all * 100)));
    let a;
    try { a = await invoke("move_look"); } catch (e) { stop(); if (!gone) intro(S(e)); return; }
    stop();
    if (gone) { invoke("move_end").catch(() => {}); return; }
    if (a.state === "open") intro(S(a.say));
    else if (a.state === "nothing") empty(T("Nothing to move"), T("There's no list of qBittorrent on this PC, or nothing is in it."));
    else if (a.state === "database") empty(T("One step in qBittorrent first"), T("Your qBittorrent keeps its list in a database that Honryuu can't read yet. It can switch back by itself:"), T("Open qBittorrent, then Tools, Options, Advanced. Set \"Resume data storage type\" to \"Fastresume files\". Close qBittorrent, open it once more, close it again, and look again here."));
    else { list = a.list; totals = a.totals; choose(); }
  }

  function choose(wrong) {
    state = "choose";
    const ours = r => !r.no && !r.there;
    const groups = [
      [T("Ready to come over"), null, r => ours(r) && !r.private && !r.missing, true],
      [T("Private torrents"), T("Many private sites only allow certain apps and may lock your account over another one. Look at the site's rules before you tick them."), r => ours(r) && r.private, false],
      [T("Their files aren't there"), T("These would start again from the beginning."), r => ours(r) && !r.private && r.missing, false],
      [T("Already in Honryuu"), null, r => !r.no && r.there, null],
      [T("Can't come over"), T("They stay in qBittorrent."), r => r.no, null],
    ];
    const sum = left(), go = h("button.go", {}, T("Bring them over")), later = h("input", { type: "checkbox" }), sums = h("input", { type: "checkbox", checked: true }), folders = h("p.hint.folders");
    const ticks = [];
    const refresh = () => {
      folders.title = [...new Set(list.filter(r => r.on).map(r => r.folder))].join("\n");
      for (const g of ticks) {
        const on = g.rows.filter(r => r.on).length;
        g.every.checked = on === g.rows.length;
        g.every.indeterminate = on > 0 && on < g.rows.length;
        text(g.count, on === g.rows.length || !on ? g.rows.length.toLocaleString(LOCALE) : T("{n} of {all}", { n: on.toLocaleString(LOCALE), all: g.rows.length.toLocaleString(LOCALE) }));
      }
      const on = list.filter(r => r.on), where = [...new Set(on.filter(r => !r.narrow).map(r => r.folder))], narrow = on.some(r => r.narrow);
      text(sum, on.length ? TN(on.length, "1 torrent, {size}", "{n} torrents, {size}", { size: bytes(on.reduce((s, r) => s + (r.size || 0), 0)) }) : totals && sums.checked ? T("Only the totals") : T("Nothing chosen"));
      go.disabled = !on.length && !(totals && sums.checked);
      folders.hidden = !on.length;
      const some = where.slice(0, 4).join(LIST), all = where.length > 4 ? T("{name} and {n} more", { name: some, n: where.length - 4 }) : some;
      text(folders, sentences(T("The files stay where they are."),
        where.length === 1 ? T("Honryuu's download part gets into this folder: {folders}.", { folders: all }) : where.length > 1 && T("Honryuu's download part gets into these folders: {folders}.", { folders: all }),
        narrow && (where.length ? T("In the other folders, which hold other things too, it only gets at the torrents' own files.") : T("In their folders, which hold other things too, it only gets at the torrents' own files."))));
    };
    const parts = groups.map(([name, note, is, on], group) => {
      const mine = list.filter(is);
      if (!mine.length) return null;
      const can = on !== null, every = h("input", { type: "checkbox", "aria-label": T("All: {group}", { group: name }) }), n = h("span.n", {}, mine.length.toLocaleString(LOCALE));
      const boxes = mine.map(r => {
        if (r.on === undefined) r.on = !!on;
        const tick = can && h("input", { type: "checkbox", checked: r.on });
        tick && tick.addEventListener("change", () => { r.on = tick.checked; refresh(); });
        const about = [r.magnet ? T("its files aren't known yet") : r.missing ? "" : r.ppm >= 1e6 ? T("complete") : pct(percent(r.ppm || 0)), r.paused && T("paused"), r.private && group !== 1 && T("private"), r.missing && group !== 2 && T("its files aren't there"), ...(r.labels || [])].filter(Boolean).join(LIST);
        return [h("label.file" + (can ? "" : ".still"), {}, tick || h("span"),
          h("span.path", {}, h("b", { title: r.name }, r.name), h("span" + (r.no ? ".warn" : ""), { title: r.folder || "" }, r.no ? S(r.no) : about)), h("span.amount", {}, r.size ? bytes(r.size) : "")), tick];
      });
      if (can) {
        every.addEventListener("change", () => { const v = every.checked; mine.forEach((r, i) => { r.on = v; boxes[i][1].checked = v; }); refresh(); });
        ticks.push({ every, rows: mine, count: n });
      }
      return h("section", {}, h("label.group", {}, can ? every : h("span"), h("h3", {}, name), n), note && h("p.hint", {}, note), boxes.map(b => b[0]));
    });
    go.addEventListener("click", () => bring(later.checked, !!totals && sums.checked));
    sums.addEventListener("change", refresh);
    show(T("What should come over?"), [
      wrong && h("div.alert", { role: "alert" }, wrong),
      h("div.choices", {}, parts.filter(Boolean)),
      h("div.inside", {}, folders, h("label.check", {}, later, T("Bring them over paused")),
        totals && h("label.check", {}, sums, h("span", {}, T("Bring qBittorrent's all-time totals"), h("small", {}, T("{down} down, {up} up, also from torrents you removed long ago", { down: bytes(totals[0]), up: bytes(totals[1]) }))))),
    ], sum, away(), go);
    refresh();
  }

  async function bring(stopped, sums) {
    state = "moving";
    const on = list.filter(r => r.on), r = river();
    show(on.length ? TN(on.length, "Bringing 1 torrent over", "Bringing {n} torrents over") : T("Bringing the totals over"), [r.e], left(), away(T("Keep going in the background")));
    let at0 = 0;
    follow(r, (at, all) => {
      for (; at0 < at; at0++) if (at0 % Math.ceil(all / 12) === 0) Scene.drop();
      return on[at] ? on[at].name : "";
    });
    let a;
    try { a = await invoke("move_bring", { picked: on.map(x => x.n), stopped, totals: sums }); } catch (e) {
      stop();
      if (gone) bad(e); else intro(S(e));
      return;
    }
    stop();
    invoke("move_end").catch(() => {});
    news();
    const no = new Map(a.filter(x => x[1]).map(x => [x[0], x[1]])), good = a.length - no.size;
    for (let i = 0; i < Math.min(good, 8); i++) Scene.lantern();
    const said = good ? TN(good, "1 torrent came over from qBittorrent.", "{n} torrents came over from qBittorrent.") : sums && !no.size ? T("The totals came over from qBittorrent.") : T("Nothing came over.");
    if (gone) { toast(no.size ? "info" : "good", no.size ? sentences(said, TN(no.size, "1 didn't.||torrents that didn't come over", "{n} didn't.||torrents that didn't come over")) : said); return; }
    state = "done";
    show(no.size || !good ? said.replace(/[.。]$/, "") : T("Welcome to the river"), [
      (good > 0 || no.size > 0) && h("p", {}, no.size ? T("The others are still in qBittorrent:") : said),
      sums && h("p", {}, T("Its all-time totals are in the statistics, under \"All time\".")),
      no.size > 0 && h("div.choices", {}, on.filter(x => no.has(x.n)).map(x => h("div.file.still", {}, h("span"), h("span.path", {}, h("b", { title: x.name }, x.name), h("span.warn", {}, S(no.get(x.n)))), h("span")))),
      good > 0 && h("div.alert", {}, T("Best leave qBittorrent closed from now on. It still has these torrents and starts them again when you open it, and two apps shouldn't write into the same files. If you open it, take them out there, but without deleting their files.")),
    ], left(), h("button.go", { onclick: () => close() }, T("Done")));
  }

  ({ close } = box(() => [title, inner, foot], { wide: true, onclose: () => {
    gone = true;
    stop();
    // While it works, it still needs what it found.
    if (state !== "moving" && state !== "looking") invoke("move_end").catch(() => {});
  } }));
  intro();
}
