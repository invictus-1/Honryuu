"use strict";
// Search through the sources you added yourself (Settings, Search). Honryuu brings none:
// which sites are asked is your choice. The window only sees results as text and a
// number each, and each source only by its site's name.

/** The search window. */
function search() {
  const words = h("input.field.wide", { autofocus: true, maxLength: 200, spellcheck: false, placeholder: T("What are you looking for?"), "aria-label": T("Search words") });
  const go = h("button.go", {}, T("Search")), status = h("p.hint", { role: "status" }), list = h("div.found");
  let busy = false;
  const ago = d => { if (!d) return ""; const days = Math.floor((Date.now() / 1000 - d) / 86400); return days < 1 ? T("today") : days < 2 ? T("yesterday") : days < 60 ? TN(days, "1 day ago", "{n} days ago") : new Date(d * 1000).toLocaleDateString(LOCALE); };
  const add = async (r, b) => {
    b.disabled = true;
    try {
      const a = await invoke("search_add", { n: r.n, title: r.title });
      if (a.added) { b.textContent = T("Added||on a button, once it was added"); toast("good", T("Added. Once its list of files arrives, you choose what to download.")); news(); }
      else { b.disabled = false; looked([a.look]); }
    } catch (e) { b.disabled = false; toast("bad", S(e)); }
  };
  const run = async () => {
    if (busy || !words.value.trim()) return;
    busy = true;
    go.disabled = true;
    status.textContent = T("Asking your sources…");
    list.replaceChildren();
    try {
      const all = await invoke("search", { words: words.value });
      const rows = [], said = [];
      for (const s of all) {
        if (s.problem) said.push(`${s.source}: ${S(s.problem)}`);
        else for (const r of s.results) rows.push(Object.assign(r, { source: s.source }));
      }
      // Most shared first; unknown ones after.
      rows.sort((a, b) => (b.seeders ?? -1) - (a.seeders ?? -1));
      status.textContent = rows.length > 300 ? TN(rows.length, "1 result, the first 300 shown.", "{n} results, the first 300 shown.") : rows.length ? TN(rows.length, "1 result.", "{n} results.") : T("Nothing found.");
      if (said.length) list.append(h("ul.said", {}, said.map(t => h("li", {}, t))));
      list.append(...rows.slice(0, 300).map(r => {
        const b = h("button.plain", { disabled: r.n === null, title: r.n === null ? T("It has no link Honryuu can use.") : "" }, T("Add"));
        b.addEventListener("click", () => add(r, b));
        const facts = [r.size ? bytes(r.size) : "", r.seeders != null ? TN(r.seeders, "1 sharing", "{n} sharing") : "", ago(r.date), r.source].filter(Boolean).join(" · ");
        return h("div.result", {}, h("span", {}, h("b", {}, r.title || T("No title")), h("small", {}, facts)), b);
      }));
    } catch (e) { status.textContent = S(e); }
    finally { busy = false; go.disabled = false; }
  };
  go.addEventListener("click", run);
  words.addEventListener("keydown", ev => { if (ev.key === "Enter") run(); });
  box(close => [
    h("h2", {}, T("Search")),
    h("p", {}, T("Asks the sources you added in Settings. Results are only text: nothing opens or downloads by itself, and you see the files before anything is added.")),
    h("div.inside", {}, h("div.picks", {}, words, go), status, list),
    h("footer", {}, h("span.left"), h("button.plain", { onclick: close }, T("Close"))),
  ], { wide: true });
}

/** Settings: the sources, one per line, each on or off. */
function searchSources(c) {
  const rows = h("div");
  const url = h("input.field.wide", { maxLength: 2048, spellcheck: false, placeholder: T("http://localhost:9117/…&q=  or  https://…?q={q}"), "aria-label": T("Address of a search source") });
  const draw = all => {
    rows.replaceChildren(...all.map(s => {
      const b = h("button.switch", { role: "switch", "aria-label": T("Search {name}", { name: s.name }), "aria-checked": String(s.on) });
      b.addEventListener("click", () => invoke("search_source_set", { id: s.id, on: !s.on }).then(draw).catch(bad));
      return set(s.name, s.here ? (c.vpn ? T("On this PC (Jackett or Prowlarr). It searches the sites itself, outside Honryuu: put it behind your VPN too.") : T("On this PC (Jackett or Prowlarr). It searches the sites itself, outside Honryuu.")) : c.vpn ? T("Asked through the VPN only.") : T("Asked over your normal internet connection."), b,
        h("button.plain", { onclick: () => invoke("search_source_remove", { id: s.id }).then(draw).catch(bad) }, T("Remove")));
    }));
  };
  draw(c.search_sources || []);
  const addIt = () => { if (url.value.trim()) invoke("search_source_add", { url: url.value }).then(all => { url.value = ""; draw(all); }).catch(bad); };
  url.addEventListener("keydown", ev => { if (ev.key === "Enter") addIt(); });
  return h("div", {},
    set(T("Search sources"), T("Honryuu brings none: which sites you search is up to you. A source is a search address that answers in RSS or Torznab, like those Jackett and Prowlarr give. Put {q} where the words go, or end it with q=. Only its site's name is ever shown."), null),
    rows,
    h("div.picks", {}, url, h("button.plain", { onclick: addIt }, T("Add"))));
}
