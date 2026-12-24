// SPDX-License-Identifier: GPL-3.0-or-later
// The window's words. The English text is the key: T("Pause") gives it in the chosen language, and English for one that
// isn't there. {name} is a place that gets filled, "||" starts a hint for whoever translates and is never shown.
// The app puts the words of the chosen language into words-now.js (app/src/words.rs).
"use strict";

const LANG = window.WORDS?.lang || "en", CHOSEN = window.WORDS?.choice || "";
const TABLE = window.WORDS?.words || {}, SAID = window.WORDS?.said || {};
/** How this PC writes dates and numbers, if it's in the same language. */
const LOCALE = navigator.languages.find(l => l.toLowerCase().split("-")[0] === LANG) || { en: "en-GB", zh: "zh-CN" }[LANG] || LANG;
const LIST = { ja: "、", zh: "，" }[LANG] || ", ";
const plurals = new Intl.PluralRules(LANG), FORMS = { ru: ["one", "few", "many"], ja: ["other"], zh: ["other"], ko: ["other"] }[LANG] || ["one", "other"];

const bare = key => { const at = key.indexOf("||"); return at < 0 ? key : key.slice(0, at); };
const filled = (text, values) => values ? text.replace(/\{(\w+)\}/g, (all, k) => k in values ? String(values[k]) : all) : text;
const T = (key, values) => filled(typeof TABLE[key] === "string" ? TABLE[key] : bare(key), values);
const form = (forms, n) => forms[FORMS.indexOf(plurals.select(n))] ?? forms.at(-1);
/** A text with a number in it: TN(3, "1 file", "{n} files"). */
function TN(n, one, many, values) {
  const text = Array.isArray(TABLE[many]) ? form(TABLE[many], n) : bare(n === 1 ? one : many);
  return filled(text, { n: n.toLocaleString(LOCALE), ...values });
}

let saidWith = null;
/** What the app's other half says comes in English, also when it's an error. Here it gets its translation. */
function S(message, deep = 0) {
  const m = String(message);
  if (LANG === "en" || !m) return m;
  if (typeof SAID[m] === "string") return SAID[m];
  // With something filled in: found by its fixed parts, the longest first.
  saidWith ||= Object.keys(SAID).filter(k => k.includes("{")).sort((a, b) => b.replace(/\{\w+\}/g, "").length - a.replace(/\{\w+\}/g, "").length).map(k => {
    const names = [...k.matchAll(/\{(\w+)\}/g)].map(x => x[1]);
    return [k, names, new RegExp("^" + bare(k).split(/\{\w+\}/).map(x => x.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("([^]*?)") + "$")];
  });
  for (const [k, names, test] of saidWith) {
    const found = test.exec(m);
    // Only a reason has words of ours in it again. Names stay as they are.
    if (!found) continue;
    const values = Object.fromEntries(names.map((n, i) => [n, n === "why" && deep < 3 ? S(found[i + 1], deep + 1) : found[i + 1]]));
    return filled(typeof SAID[k] === "string" ? SAID[k] : form(SAID[k], Number(values.n)), values);
  }
  return m;
}
/** Whole sentences, one after the other. */
const sentences = (...all) => all.filter(Boolean).join(LANG === "ja" || LANG === "zh" ? "" : " ");
/** A text with an element at its place. */
const around = (key, e) => { const [a, b] = T(key).split(/\{\w+\}/); return [a, e, b]; };
const decimals = (n, digits) => n.toLocaleString(LOCALE, { minimumFractionDigits: digits, maximumFractionDigits: digits });
const UNITS = [T("kB"), T("MB"), T("GB"), T("TB"), T("PB")];

// What stands in the page itself.
document.documentElement.lang = { zh: "zh-Hans" }[LANG] || LANG;
if (LANG !== "en") {
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const n = walk.currentNode, t = n.data.trim();
    if (typeof TABLE[t] === "string") n.data = n.data.replace(t, () => TABLE[t]);
  }
  for (const e of document.querySelectorAll("[title], [aria-label], [placeholder]")) for (const a of ["title", "aria-label", "placeholder"]) {
    const t = e.getAttribute(a);
    if (t && typeof TABLE[t] === "string") e.setAttribute(a, TABLE[t]);
  }
}

/** The languages by their own names, and the choice in the settings. */
const LANGUAGES = [["en", "English"], ["de", "Deutsch"], ["es", "Español"], ["ru", "Русский"], ["zh", "简体中文"], ["ja", "日本語"], ["ko", "한국어"]];
function languageRow() {
  const pick = h("select.field.lang", { "aria-label": T("Language") }, h("option", { value: "" }, T("Same as Windows")), LANGUAGES.map(([id, name]) => h("option", { value: id, lang: id }, name)));
  pick.value = CHOSEN;
  pick.addEventListener("change", async () => {
    pick.disabled = true;
    try {
      await invoke("language_set", { choice: pick.value });
      sessionStorage.setItem("settings", "1"); // the page comes back where it was
      location.reload();
    } catch (e) { bad(e); pick.value = CHOSEN; pick.disabled = false; }
  });
  return set(T("Language"), null, pick);
}
