"use strict";
// What went wrong, without anything private: src/problems.rs keeps the list.
// Errors in the page give it only where they happened (which of our files,
// line and column), never their text, which can hold a torrent's name.

const PARTS = { "app.js": 0, "menu.js": 1, "book.js": 2, "scene.js": 3, "moving.js": 4, "waters.js": 5, "words.js": 6, "feeds.js": 7, "search.js": 8 };

/** File, line and column where an error started, from its stack. The text in
 *  front is cut off first, and only places in our own files count. */
function placeOf(e) {
  if (!(e instanceof Error) || typeof e.stack !== "string" || !e.message) return [0, 0, 0];
  const at = e.stack.indexOf(e.message);
  if (at < 0) return [0, 0, 0]; // can't tell the text from the places
  for (const call of e.stack.slice(at + e.message.length).split("\n").slice(1)) {
    const m = /^\s+at (?:.* \()?(https?:\/\/[^\s()]+?):(\d+):(\d+)\)?$/.exec(call);
    const part = m && m[1].startsWith(location.origin + "/") ? PARTS[m[1].slice(m[1].lastIndexOf("/") + 1)] : undefined;
    if (part !== undefined) return [part, Number(m[2]), Number(m[3])];
  }
  return [0, 0, 0];
}
let errorsLeft = 40;
/** Only for mistakes of the page itself. Anything else thrown is an answer
 *  from the app's other half, which notes its own problems. */
function pageError(e) {
  if (!(e instanceof Error) || errorsLeft-- <= 0) return;
  const [part, line, column] = placeOf(e);
  window.__TAURI__.core.invoke("page_problem", { part, line, column }).catch(() => {});
}
addEventListener("error", ev => pageError(ev.error));
addEventListener("unhandledrejection", ev => pageError(ev.reason));

// ---------- the list, from the settings ----------

async function showProblems() {
  const inner = h("div.inside.problems");
  let log = null;
  const told = t => { const d = new Date(t.replace(" ", "T")); return isNaN(d) ? t : d.toLocaleString(LOCALE, { dateStyle: "medium", timeStyle: "short" }); };
  const read = async said => {
    try { log = await invoke("problem_log"); } catch (e) { bad(e); return; }
    const some = log.list.length > 0, note = h("span.hint", { role: "status" }, said);
    const change = async (what, args) => read((await invoke(what, args).catch(() => false)) ? null : T("That didn't work, so nothing has changed. Another program may be using the file with the list. Wait a moment and try again."));
    const onOff = h("button.switch", { role: "switch", "aria-checked": String(log.on), "aria-label": T("Keep a list of problems"), onclick: () => change("record_problems", { on: !log.on }) });
    inner.replaceChildren(...[
      h("p", {}, T("When something goes wrong, Honryuu writes down what, where and when. Never in it: names of torrents, files or folders, trackers, your VPN, or anything you typed. The list stays on this PC, for 30 days.")),
      some ? h("ul", {}, log.list.map(p => h("li", {},
        h("div", {}, h("b", {}, S(p.place)), h("span", {}, p.times > 1 ? TN(p.times, "{when}, once", "{when}, {n} times", { when: told(p.when) }) : told(p.when))),
        h("p", {}, S(p.what)), h("p.hint", {}, S(p.fix)),
        h("code", {}, `code ${p.code}${p.detail ? `, ${p.detail}` : ""}, ${p.spot}, Honryuu ${p.version}`)))) : h("p.nothing", {}, log.on ? T("The list is empty.") : T("Recording is off.")),
      some && h("h3", {}, T("Report")), some && h("p.hint", {}, T("This is all that gets copied. Honryuu never sends it. Paste it wherever you ask for help.")),
      some && h("pre", { tabIndex: 0, "aria-label": T("The report") }, log.report),
      some && h("div.do", {},
        // What is on the screen, not what may have been added since.
        h("button.plain", { onclick: () => navigator.clipboard.writeText(log.report).then(() => text(note, T("Copied.")), () => text(note, T("Couldn't copy it. Select the text above instead."))) }, T("Copy report")),
        h("button.plain", { onclick: () => change("clear_problems") }, T("Delete all"))),
      note,
      set(T("Keep a list of problems"), T("Turning it off also deletes the list."), onOff),
    ].filter(Boolean));
  };
  await read();
  if (log) box(close => [h("h2", {}, T("Problems")), inner, h("footer", {}, h("span.left"), h("button.go", { onclick: close }, T("Done")))], { wide: true });
}
