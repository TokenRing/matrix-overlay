// Small helpers shared by both windows.
const T = window.__TAURI__;
const invoke = T.core.invoke;
const listen = T.event.listen;

function h(tag, attrs, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === false || v == null) continue;
    if (k === "class") el.className = v;
    else if (k === "style") el.style.cssText = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const c of children.flat()) {
    if (c == null || c === false) continue;
    el.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return el;
}

function svg(markup) {
  const t = document.createElement("template");
  t.innerHTML = markup.trim();
  return t.content.firstChild;
}

const ICONS = {
  micOff: `<svg viewBox="0 0 24 24"><path fill="#ed4245" d="M12 2a3 3 0 0 0-3 3v4.6l6 6V5a3 3 0 0 0-3-3Zm7 9h-2a5 5 0 0 1-.4 2l1.5 1.5A7 7 0 0 0 19 11ZM3.3 2.3 2 3.6l6 6V11a4 4 0 0 0 5.6 3.7l1.6 1.6A6 6 0 0 1 7 11H5a7 7 0 0 0 6 6.9V21h2v-3.1a7 7 0 0 0 3.1-1.2l4.3 4.3 1.3-1.3Z"/></svg>`,
  noMic: `<svg viewBox="0 0 24 24"><path fill="#8b909c" d="M12 2a3 3 0 0 0-3 3v4.6l6 6V5a3 3 0 0 0-3-3ZM3.3 2.3 2 3.6l6 6V11a4 4 0 0 0 5.6 3.7l6.8 6.9 1.3-1.3Z"/></svg>`,
  cam: `<svg viewBox="0 0 24 24"><path fill="#e6e8ee" d="M4 6h11a2 2 0 0 1 2 2v1.5l4-2.5v10l-4-2.5V16a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2Z"/></svg>`,
  screen: `<svg viewBox="0 0 24 24"><path fill="#e6e8ee" d="M3 4h18a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1h-7v2h3v2H7v-2h3v-2H3a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1Zm1 2v9h16V6Z"/></svg>`,
};

function colorFor(s) {
  let x = 0;
  for (const ch of s || "") x = (x * 31 + ch.charCodeAt(0)) >>> 0;
  return `hsl(${x % 360} 45% 42%)`;
}

function initials(name) {
  const parts = (name || "?").replace(/^@/, "").split(/[\s._-]+/).filter(Boolean);
  return ((parts[0] || "?")[0] + (parts.length > 1 ? parts[1][0] : "")).toUpperCase();
}

// ---- translations ----
// All text lives in lang/<code>.json (see docs/TRANSLATING.md). English is always loaded as the
// fallback, so a language file that is missing some lines still works.
let LANG_EN = {}, LANG = {}, LANG_CODE = "en", LANG_INFO = {};

/// Pick the language: the "language" setting if set, else Windows' display language, else English.
async function loadLanguage(preferred) {
  const getJson = async f => { try { const r = await fetch(f); return r.ok ? await r.json() : null; } catch { return null; } };
  LANG_EN = (await getJson("lang/en.json")) || {};
  const available = (await getJson("lang/languages.json")) || { en: {} };
  const keys = Object.keys(available).filter(k => !k.startsWith("_"));
  const wanted = [preferred, ...(navigator.languages || [navigator.language])].filter(Boolean);
  LANG_CODE = "en";
  for (const w of wanted) {
    const full = w.toLowerCase(), base = full.split("-")[0];
    const hit = keys.find(k => k.toLowerCase() === full) || keys.find(k => k.toLowerCase() === base);
    if (hit) { LANG_CODE = hit; break; }
  }
  LANG = LANG_CODE === "en" ? LANG_EN : ((await getJson(`lang/${LANG_CODE}.json`)) || {});
  LANG_INFO = available[LANG_CODE] || {};
  document.documentElement.lang = LANG_CODE;
  document.documentElement.dir = LANG_INFO.rtl ? "rtl" : "ltr";
  return LANG_CODE;
}

/// Translated text for `key`, with {placeholders} filled from `vars`.
function t(key, vars) {
  let s = LANG[key] ?? LANG_EN[key] ?? key;
  if (vars) for (const [k, v] of Object.entries(vars)) s = s.split(`{${k}}`).join(String(v));
  return s;
}
