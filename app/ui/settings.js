// Settings window. All visible text comes from lang/*.json through t("key"); see docs/TRANSLATING.md.
let S = {};             // settings
let st = {};            // status
let recording = null;   // action being recorded
let loginError = "";
let editMode = false;
let picker = null;       // running-app list while the picker is open
let noticeDismissed = false;
let appInfo = { version: "", release_url: null };
let credits = null;      // { crates, texts } while the Credits & Licenses window is open
let hsDraft = null;      // homeserver text being typed (survives re-renders)

const HOTKEYS = [
  { action: "toggle_mute", field: "hotkey_toggle_mute", label: "hotkeys.toggle_mute", tip: "tip.toggle_mute" },
  { action: "toggle_edit", field: "hotkey_toggle_edit", label: "hotkeys.toggle_edit", tip: "tip.toggle_edit" },
];

const patch = p => invoke("update_settings", { patch: p }).then(s => { S = s; render(); }).catch(e => alert(e));

// ---- help tooltips: hovering a setting's own name shows its explanation ----
function withTip(el, tipKey) {
  const text = tipKey ? t(tipKey) : "";
  if (!text || text === tipKey) return el;
  el.classList.add("has-tip");
  el.setAttribute("aria-description", text);
  el.append(h("span", { class: "tipbox", role: "tooltip" }, text));
  return el;
}
/// a setting's name label (text key) with its tooltip (tip key)
const lbl = (key, tipKey) => withTip(h("label", {}, t(key)), tipKey);

const ADMIN_GUIDE_URL = "https://github.com/TokenRing/matrix-overlay#for-server-admins";

function serviceLine() {
  // a known connection problem gets a plain explanation (and, if it's the admin's to fix, the guide)
  const problem = st.service === "error" ? st.service_problem : "";
  if (["not_installed", "unavailable", "unreachable"].includes(problem)) {
    return h("div", { class: "problem" },
      h("div", { class: "row" }, h("span", {}, h("span", { class: "dot bad" }), h("b", {}, t(`status.${problem}_title`)))),
      h("p", { class: "note" }, t(`status.${problem}`)),
      problem === "not_installed"
        ? h("div", { class: "row" }, h("button", { class: "primary", onclick: () => invoke("open_url", { url: ADMIN_GUIDE_URL }) }, t("status.admin_guide")))
        : null,
      st.detail ? h("div", { class: "tech" }, t("status.technical", { detail: st.detail })) : null);
  }
  const map = {
    connected: ["ok", st.in_call ? t("status.connected_in_call") : t("status.connected_no_call")],
    connecting: ["wait", t("status.connecting")],
    error: ["bad", t("status.error")],
    signed_out: ["", t("status.signed_out")],
  };
  const [cls, text] = map[st.service] || ["", st.service || "…"];
  return h("div", {},
    h("div", { class: "row" }, h("span", {}, h("span", { class: `dot ${cls}` }), text)),
    st.detail && st.service !== "connected" ? h("div", { class: st.service === "error" ? "err" : "note" }, st.detail) : null);
}

function accountSection() {
  const sec = h("section", {}, h("h2", {}, t("account.title")));
  if (st.signed_in) {
    sec.append(h("div", { class: "row" }, lbl("account.signed_in_as", "tip.signed_in_as"), h("b", { class: "grow" }, st.user_id),
      h("button", { onclick: () => { if (confirm(t("account.sign_out_confirm"))) invoke("logout"); } }, t("account.sign_out"))));
  } else if (st.login_pending) {
    sec.append(h("div", { class: "row" }, h("span", { class: "grow" }, t("account.finish_in_browser")),
      h("button", { onclick: () => invoke("cancel_login") }, t("account.cancel"))));
  } else {
    const input = h("input", { type: "text", class: "grow", placeholder: t("account.homeserver_placeholder"), value: hsDraft ?? S.homeserver ?? "", oninput: e => { hsDraft = e.target.value; } });
    const go = () => {
      loginError = "";
      invoke("login", { homeserver: input.value }).catch(e => { if (e !== "cancelled") loginError = String(e); render(); });
    };
    input.addEventListener("keydown", e => { if (e.key === "Enter") go(); });
    sec.append(h("div", { class: "row" }, lbl("account.homeserver", "tip.homeserver"), input, h("button", { class: "primary", onclick: go }, t("account.sign_in"))),
      h("p", { class: "note" }, t("account.sign_in_note")));
    if (loginError) sec.append(h("div", { class: "err" }, loginError));
  }
  sec.append(serviceLine());
  return sec;
}

function hotkeySection() {
  const sec = h("section", {}, h("h2", {}, t("hotkeys.title")));
  for (const hk of HOTKEYS) {
    const b = S[hk.field];
    const isRec = recording === hk.action;
    const box = h("span", { class: `kbd${isRec ? " recording" : b ? "" : " unset"}` },
      isRec ? t("hotkeys.press") : b ? b.label : t("hotkeys.not_set"));
    const other = HOTKEYS.find(o => o !== hk && S[o.field] && b && S[o.field].label === b.label);
    sec.append(h("div", { class: "row" }, lbl(hk.label, hk.tip), box,
      isRec ? h("button", { onclick: () => invoke("cancel_record_hotkey") }, t("hotkeys.cancel"))
            : h("button", { onclick: () => { recording = hk.action; invoke("record_hotkey", { action: hk.action }); render(); } }, b ? t("hotkeys.change") : t("hotkeys.set")),
      !isRec && b ? h("button", { class: "link", onclick: () => invoke("clear_hotkey", { action: hk.action }) }, t("hotkeys.clear")) : null,
      other ? h("span", { class: "warn" }, t("hotkeys.same_as", { other: t(other.label) })) : null));
  }
  sec.append(h("p", { class: "note" }, t("hotkeys.note")));
  return sec;
}

function soundSection() {
  const sec = h("section", {}, h("h2", {}, t("sound.title")));
  const cb = h("input", { type: "checkbox", id: "click", checked: !!S.click_sound, onchange: e => patch({ click_sound: e.target.checked }) });
  sec.append(h("div", { class: "row" }, cb, withTip(h("label", { for: "click" }, t("sound.play_tone")), "tip.mute_tone")));
  const vol = h("input", { type: "range", min: 0.05, max: 1, step: 0.05, value: S.click_volume ?? 0.5, disabled: !S.click_sound,
    onchange: e => patch({ click_volume: parseFloat(e.target.value) }) });
  // one button that alternates: plays the mute tone, then offers the unmute tone, and so on
  const toneLabel = () => nextTestTone === "mute" ? t("sound.test_mute") : t("sound.test_unmute");
  const play = h("button", { onclick: () => {
    invoke("test_click", { mute: nextTestTone === "mute" });
    nextTestTone = nextTestTone === "mute" ? "unmute" : "mute";
    play.textContent = toneLabel();
  } }, toneLabel());
  sec.append(h("div", { class: "row" }, lbl("sound.volume", "tip.tone_volume"), vol, play));
  return sec;
}
let nextTestTone = "mute";

function select(field, options) {
  const el = h("select", { onchange: e => patch({ [field]: isNaN(+e.target.value) ? e.target.value : +e.target.value }) });
  for (const [v, label] of options) el.append(h("option", { value: v, selected: String(S[field]) === String(v) }, label));
  return el;
}

/* A slider that previews on the overlay while it moves and saves only when let go.
   `toValue` turns the slider's number into the setting's value; `toPct` gives the % shown. */
function previewSlider(field, min, max, step, value, toPct) {
  const pct = h("span", { class: "pct" }, `${toPct(value)}%`);
  let holding = false;
  const send = (el, hold) => invoke("preview_settings", { patch: { [field]: parseFloat(el.value) }, hold }).catch(() => {});
  // let go anywhere (or the window loses the mouse): from now on the preview ends 3 s after the last change
  const letGo = () => {
    if (!holding) return;
    holding = false;
    sliderHeld = false;
    for (const [ev, f] of ends) window.removeEventListener(ev, f, true);
    send(input, false);
    if (renderWaiting) render();
  };
  const ends = [["pointerup", letGo], ["pointercancel", letGo], ["blur", letGo]];
  const input = h("input", { type: "range", min, max, step, value, "data-field": field,
    onpointerdown: () => {
      holding = true;
      sliderHeld = true;
      for (const [ev, f] of ends) window.addEventListener(ev, f, true);
      send(input, true);
    },
    oninput: e => { pct.textContent = `${toPct(e.target.value)}%`; send(e.target, holding); },
    // a finished change (mouse released or arrow key): save it
    onchange: e => { letGo(); send(e.target, false); patch({ [field]: parseFloat(e.target.value) }); } });
  return [input, pct];
}

function overlaySection() {
  const sec = h("section", {}, h("h2", {}, t("overlay.title")));
  sec.append(h("div", { class: "callout" }, h("b", {}, t("overlay.callout_bold")), " ", t("overlay.callout_rest")));
  const opacity = previewSlider("opacity", 0.2, 1, 0.01, S.opacity ?? 1, v => Math.round(v * 100));
  const size = previewSlider("size", 70, 200, 1, S.size || 100, v => Math.round(v));
  sec.append(
    h("div", { class: "row" }, lbl("overlay.opacity", "tip.opacity"), ...opacity),
    h("div", { class: "row" }, lbl("overlay.size", "tip.size"), ...size),
    h("div", { class: "row" }, lbl("overlay.show_names", "tip.show_names"),
      select("show_names", [["always", t("overlay.always")], ["speaking", t("overlay.while_speaking")], ["never", t("overlay.never")]])),
    h("div", { class: "row" }, lbl("overlay.show_users", "tip.show_users"),
      select("show_users", [["always", t("overlay.always")], ["speaking", t("overlay.while_speaking")]])),
    h("div", { class: "row" }, lbl("overlay.max_users", "tip.max_users"),
      select("max_users", [3, 5, 8, 10, 15, 25].map(n => [n, String(n)]))),
    h("div", { class: "row" }, lbl("overlay.ring_hold", "tip.ring_hold"),
      select("speaking_hold_ms", [[0, t("overlay.off")], [250, t("overlay.ms", { n: 250 })], [400, t("overlay.ms", { n: 400 })],
        [600, t("overlay.ms", { n: 600 })], [1000, t("overlay.seconds", { n: 1 })]])),
    h("div", { class: "row" }, lbl("overlay.position", "tip.position"),
      h("button", { class: editMode ? "primary" : "", onclick: () => invoke("set_edit_mode", { on: !editMode }) }, editMode ? t("overlay.done_moving") : t("overlay.move")),
      h("span", { class: "note" }, S.hotkey_toggle_edit ? t("overlay.or_press", { key: S.hotkey_toggle_edit.label }) : "")),
    h("p", { class: "note" }, t("overlay.note")));
  return sec;
}

// ---- Registered Applications ----
const sameApp = (a, b) => a.toLowerCase() === b.toLowerCase();
const nameFromPath = p => (p.split(/[\\/]/).pop() || p).replace(/\.exe$/i, "");

function addApp(path, name) {
  const apps = S.apps || [];
  if (apps.some(a => sameApp(a.path, path))) return;
  patch({ apps: [...apps, { path, name: name || nameFromPath(path), enabled: true }] });
}
const removeApp = path => patch({ apps: (S.apps || []).filter(a => !sameApp(a.path, path)) });
const toggleApp = (path, on) => patch({ apps: (S.apps || []).map(a => sameApp(a.path, path) ? { ...a, enabled: on } : a) });

async function openPicker() {
  picker = [];
  render();
  picker = await invoke("list_running_apps");
  render();
}
async function browseApp() {
  const path = await invoke("browse_for_app", { title: t("apps.browse_dialog_title") });
  if (path) addApp(path);
}

function appsSection() {
  const sec = h("section", {}, withTip(h("h2", {}, t("apps.title")), "tip.apps"));
  const always = !!S.always_show;
  const cb = h("input", { type: "checkbox", id: "always", checked: always, onchange: e => patch({ always_show: e.target.checked }) });
  sec.append(h("div", { class: "row" }, cb, withTip(h("label", { for: "always" }, h("b", {}, t("apps.always_show")), t("apps.always_show_rest")), "tip.always_show")));
  // the list below only matters when "Always show" is off: grey it out (but keep it) otherwise
  const body = h("div", { class: always ? "disabled-block" : "", "aria-disabled": always ? "true" : null });
  body.append(h("p", { class: "note", style: "margin:4px 0 8px" }, always ? t("apps.note_always") : t("apps.note")));
  // automatic game detection: store folders on this PC, plus IGDB if the connected server offers it
  const avail = !!st.game_detection_available;
  const det = h("input", { type: "checkbox", id: "detect", checked: !!S.detect_games, disabled: always,
    onchange: e => patch({ detect_games: e.target.checked }) });
  body.append(h("div", { class: "row" }, det,
    withTip(h("label", { for: "detect" }, h("b", {}, t("apps.detect"))), "tip.detect")));
  body.append(h("p", { class: "note", style: "margin-top:-4px;margin-bottom:8px;margin-inline-start:26px" }, avail
    ? t("apps.detect_note_igdb")
    : st.service === "connected" ? t("apps.detect_note_no_igdb") : t("apps.detect_note_offline")));
  body.append(currentAppBox(always));

  const apps = S.apps || [];
  if (!apps.length) body.append(h("p", { class: "note" }, h("i", {}, t("apps.none"))));
  for (const a of apps) {
    body.append(h("div", { class: "row app" },
      h("input", { type: "checkbox", checked: a.enabled, disabled: always, title: a.enabled ? t("apps.enabled") : t("apps.disabled"), onchange: e => toggleApp(a.path, e.target.checked) }),
      h("div", { class: "grow" }, h("div", { class: a.enabled ? "" : "off" }, a.name), h("div", { class: "path" }, a.path)),
      h("button", { class: "link", disabled: always, onclick: () => removeApp(a.path) }, t("apps.remove"))));
  }
  body.append(h("div", { class: "row" },
    h("button", { class: "primary", disabled: always, onclick: openPicker }, t("apps.choose_running")),
    h("button", { disabled: always, onclick: browseApp }, t("apps.browse"))));
  sec.append(body);
  return sec;
}

function currentAppBox(always) {
  const c = st.current_app;
  if (!c) return null;
  const ignoredList = S.ignored_exes || [];
  const detectOn = !!S.detect_games;
  const vars = { game: c.game, source: c.source };
  let state, action = null;
  if (c.registered) {
    state = t("current.registered");
  } else if (c.game && !c.ignored && detectOn) {
    state = t(c.source ? "current.recognised_from" : "current.recognised", vars);
    action = h("button", { disabled: always, onclick: () => patch({ ignored_exes: [...ignoredList, c.exe] }) }, t("current.dont_show"));
  } else if (c.game && c.ignored) {
    state = t(c.source ? "current.recognised_from_off" : "current.recognised_off", vars);
    action = h("button", { disabled: always, onclick: () => patch({ ignored_exes: ignoredList.filter(x => x !== c.exe) }) }, t("current.show_again"));
  } else if (c.checking && detectOn) {
    state = t("current.checking");
  } else {
    state = t("current.not_registered");
    action = h("button", { disabled: always, onclick: () => addApp(c.path, c.game || undefined) }, t("current.add"));
  }
  return h("div", { class: "current" },
    withTip(h("div", { class: "current-title" }, t("current.title")), "tip.current"),
    h("div", { class: "row", style: "margin:4px 0 0" },
      h("div", { class: "grow" }, h("div", {}, h("b", {}, c.game || nameFromPath(c.path))), h("div", { class: "path" }, c.path), h("div", { class: "note" }, state)),
      action));
}

function pickerModal() {
  const list = h("div", { class: "picklist" });
  if (!picker.length) list.append(h("p", { class: "note" }, t("picker.looking")));
  for (const r of picker) {
    const added = (S.apps || []).some(a => sameApp(a.path, r.path));
    list.append(h("div", { class: "pick" },
      h("div", { class: "grow" }, h("div", {}, r.name), h("div", { class: "path" }, r.title), h("div", { class: "path" }, r.path)),
      added ? h("span", { class: "note" }, t("picker.added"))
            : h("button", { class: "primary", onclick: () => { addApp(r.path, r.name); picker = null; render(); } }, t("picker.add"))));
  }
  return h("div", { class: "modal-bg" }, h("div", { class: "modal" },
    h("h2", {}, t("picker.title")),
    h("p", { class: "note" }, t("picker.note")),
    list,
    h("div", { class: "row", style: "justify-content:flex-end" },
      h("button", { onclick: openPicker }, t("picker.refresh")),
      h("button", { onclick: () => { picker = null; browseApp(); render(); } }, t("apps.browse")),
      h("button", { onclick: () => { picker = null; render(); } }, t("picker.close")))));
}

function noticeModal() {
  return h("div", { class: "modal-bg" }, h("div", { class: "modal" },
    h("h2", {}, t("notice.title")),
    h("p", {}, t("notice.text")),
    h("div", { class: "row", style: "justify-content:flex-end" },
      h("button", { class: "primary", onclick: openPicker }, t("apps.choose_running")),
      h("button", { onclick: browseApp }, t("apps.browse")),
      h("button", { onclick: () => { noticeDismissed = true; render(); } }, t("notice.later")))));
}

// ---- About ----
function aboutSection() {
  const server = st.user_id ? st.user_id.split(":").slice(1).join(":") : null;
  let sv = t("about.not_connected");
  if (st.service_version) {
    const v = `${st.service_version}${server ? ` (${server})` : ""}`;
    sv = st.service === "connected" ? v : t("about.service_last_seen", { version: v });
  }
  return h("section", {}, h("h2", {}, t("about.title")),
    h("div", { class: "row" }, lbl("about.app", "tip.app_version"), h("b", {}, appInfo.version || "…")),
    h("div", { class: "row" }, lbl("about.service", "tip.service_version"), h("span", {}, sv)),
    appInfo.release_url ? h("div", { class: "row" }, lbl("about.releases"), link(appInfo.release_url, appInfo.release_url)) : null,
    h("p", { class: "note" }, t("about.note")),
    h("div", { class: "row" }, h("button", { onclick: openCredits }, t("about.credits_button"))));
}

async function openCredits() {
  credits = { crates: [], texts: null, filter: "" };
  render();
  try { credits.crates = await (await fetch("third-party-crates.json")).json(); } catch { credits.crates = []; }
  if (credits) render();
}

function crateVer(name) {
  const list = credits?.crates || [];
  const c = list.find(c => c.name === name && c.direct) || list.find(c => c.name === name);
  return c ? c.version : "";
}

function link(text, url) {
  return h("a", { href: "#", onclick: e => { e.preventDefault(); invoke("open_url", { url }); } }, text);
}

function creditsModal() {
  const v = (name) => { const x = crateVer(name); return x ? ` ${x}` : ""; };
  const item = (name, url, what) => h("li", {}, url ? link(name, url) : h("b", {}, name), what ? ` — ${what}` : "");
  const and = ` ${t("credits.and")} `;
  // product names stay in English; only the descriptions are translated
  const translators = LANG_INFO.translators
    ? [h("h3", {}, t("credits.translators")), h("ul", {}, h("li", {}, `${LANG_INFO.name}: ${LANG_INFO.translators}`))] : [];
  const body = h("div", { class: "credits" },
    h("h3", {}, t("credits.built_with")),
    h("ul", {},
      item(`Tauri${v("tauri")}`, "https://tauri.app", t("credits.d_tauri")),
      item(`Rust ${appInfo.rustc || ""}`.trim(), "https://www.rust-lang.org", t("credits.d_rust")),
      item(`Microsoft Edge WebView2${appInfo.webview2 ? " " + appInfo.webview2 : ""}`, "https://developer.microsoft.com/microsoft-edge/webview2/", t("credits.d_webview2")),
      item(t("credits.html_css_js"), null, t("credits.d_web")),
      item(`Microsoft C++ Build Tools${appInfo.msvc ? " (MSVC " + appInfo.msvc + ")" : ""}${appInfo.winsdk ? and + "Windows SDK " + appInfo.winsdk : ""}`, "https://visualstudio.microsoft.com/visual-cpp-build-tools/", t("credits.d_msvc")),
      item("NSIS", "https://nsis.sourceforge.io", t("credits.d_nsis")),
      item("Python", "https://www.python.org", t("credits.d_python"))),
    h("h3", {}, t("credits.key_libraries")),
    h("ul", {},
      item(`tokio${v("tokio")}`, "https://tokio.rs", t("credits.d_tokio")),
      item(`reqwest${v("reqwest")}`, "https://github.com/seanmonstar/reqwest", t("credits.d_reqwest")),
      item(`tokio-tungstenite${v("tokio-tungstenite")}`, "https://github.com/snapview/tokio-tungstenite", t("credits.d_tungstenite")),
      item(`rustls${v("rustls")}${and}ring${v("ring")}`, "https://github.com/rustls/rustls", t("credits.d_rustls")),
      item(`serde${v("serde")}`, "https://serde.rs", t("credits.d_serde")),
      item(`keyring${v("keyring")}`, "https://github.com/hwchen/keyring-rs", t("credits.d_keyring")),
      item(`windows-sys${v("windows-sys")}`, "https://github.com/microsoft/windows-rs", t("credits.d_windows")),
      item(`sha2, base64, rand, url`, null, t("credits.d_small"))),
    h("h3", {}, t("credits.works_with")),
    h("ul", {},
      item("Matrix", "https://matrix.org", t("credits.d_matrix")),
      item("Synapse", "https://github.com/element-hq/synapse", t("credits.d_synapse")),
      item("Matrix Authentication Service", "https://github.com/element-hq/matrix-authentication-service", t("credits.d_mas")),
      item("Element Call", "https://github.com/element-hq/element-call", t("credits.d_element_call")),
      item("LiveKit", "https://livekit.io", t("credits.d_livekit")),
      item(t("credits.overlay_service"), null, t("credits.d_overlay_service")),
      item("IGDB.com", "https://www.igdb.com", t("credits.d_igdb"))),
    ...translators,
    h("h3", {}, t("credits.licenses")),
    h("p", { class: "note" }, t("credits.licenses_note", { count: credits.crates.length || "…" })),
    h("div", { class: "row" },
      h("input", { type: "text", class: "grow", placeholder: t("credits.filter"), value: credits.filter,
        oninput: e => { credits.filter = e.target.value.toLowerCase(); const l = document.getElementById("cratelist"); if (l) l.replaceWith(crateList()); } }),
      h("button", { onclick: showLicenseTexts }, credits.texts ? t("credits.hide_texts") : t("credits.show_texts"))),
    crateList(),
    credits.texts ? h("pre", { class: "licenses", dir: "ltr" }, credits.texts) : null,
    h("div", { class: "signature" },
      h("div", {}, "It's Zach."),
      h("div", { class: "note" }, t("credits.coded_with")),
      h("div", { class: "note quote" }, t("credits.giants"))));
  return h("div", { class: "modal-bg", onclick: e => { if (e.target === e.currentTarget) { credits = null; render(); } } },
    h("div", { class: "modal wide" },
      h("div", { class: "row", style: "margin:0 0 6px" }, h("h2", { class: "grow", style: "margin:0" }, t("credits.title")),
        h("button", { class: "primary", onclick: () => { credits = null; render(); } }, t("credits.close"))),
      body));
}

function crateList() {
  const f = credits.filter;
  const rows = credits.crates.filter(c => !f || c.name.toLowerCase().includes(f) || (c.license || "").toLowerCase().includes(f));
  return h("div", { id: "cratelist", class: "cratelist", dir: "ltr" },
    ...rows.map(c => h("div", { class: "crate" },
      c.repository ? link(c.name, c.repository) : h("span", {}, c.name),
      h("span", { class: "path" }, c.version), h("span", { class: "lic" }, c.license))));
}

async function showLicenseTexts() {
  if (credits.texts) { credits.texts = null; render(); return; }
  try { credits.texts = await (await fetch("third-party-licenses.txt")).text(); }
  catch { credits.texts = t("credits.load_failed"); }
  if (credits) render();
}

function advancedSection() {
  const sec = h("section", {}, h("h2", {}, t("advanced.title")));
  const input = h("input", { type: "text", class: "grow", placeholder: t("advanced.service_url_placeholder"), value: S.service_url || "" });
  sec.append(h("div", { class: "row" }, lbl("advanced.service_url", "tip.service_url"), input,
    h("button", { onclick: () => patch({ service_url: input.value.trim() }) }, t("advanced.save"))),
    h("p", { class: "note" }, t("advanced.note")));
  return sec;
}

// While a slider is held, redrawing the page would pull it out from under the mouse, so redraws
// wait until it's let go.
let sliderHeld = false, renderWaiting = false;

function render() {
  if (sliderHeld) { renderWaiting = true; return; }
  renderWaiting = false;
  const app = document.getElementById("app");
  const y = window.scrollY;
  const focused = document.activeElement?.dataset?.field;   // keep keyboard focus on a slider
  const detecting = !!S.detect_games;
  const showNotice = st.signed_in && !S.always_show && !detecting && !(S.apps || []).length && !noticeDismissed;
  app.replaceChildren(h("h1", {}, t("app.name")), accountSection(), overlaySection(), appsSection(),
    soundSection(), hotkeySection(), advancedSection(), aboutSection(),
    ...(credits ? [creditsModal()] : picker ? [pickerModal()] : showNotice ? [noticeModal()] : []));
  window.scrollTo(0, y);
  if (focused) app.querySelector(`[data-field="${focused}"]`)?.focus();
}

// ---- in-page hotkey capture ----
// Windows doesn't feed our global input hooks while this window is in front, so while recording
// we capture here too. (If the user clicks into another window, the global hook catches it instead.)
// modifier keys -> left/right virtual-key codes (by key name + location, so it works even
// when a keyboard/driver sends no physical key code)
const MOD_VK = { Control: [0xA2, 0xA3], Shift: [0xA0, 0xA1], Alt: [0xA4, 0xA5], Meta: [0x5B, 0x5C], OS: [0x5B, 0x5C] };
const modVk = e => MOD_VK[e.key] ? MOD_VK[e.key][e.location === 2 ? 1 : 0] : null;
let pendingModifier = null;   // vk of a modifier pressed on its own so far

function finishCapture(input, code, e) {
  const action = recording;
  recording = null;
  pendingModifier = null;
  invoke("set_hotkey", { action, input, code, ctrl: e.ctrlKey, alt: e.altKey, shift: e.shiftKey, win: e.metaKey })
    .catch(err => alert(err));
  render();
}

window.addEventListener("keydown", e => {
  if (!recording) return;
  e.preventDefault();
  e.stopPropagation();
  if (e.repeat) return;
  if (modVk(e)) { pendingModifier = modVk(e); return; }
  pendingModifier = null;
  if (e.key === "Escape" && !e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey) {
    invoke("cancel_record_hotkey");
    recording = null;
    render();
    return;
  }
  if (e.keyCode) finishCapture("key", e.keyCode, e);   // keyCode == Windows virtual-key code
}, true);

window.addEventListener("keyup", e => {
  if (!recording) return;
  e.preventDefault();
  // a modifier pressed and released on its own (e.g. Right Ctrl) -> bind to that modifier
  if (pendingModifier && modVk(e) === pendingModifier) finishCapture("key", pendingModifier, e);
}, true);

window.addEventListener("mousedown", e => {
  if (!recording) return;
  // DOM buttons: 0 left, 1 middle, 2 right, 3 back (X1), 4 forward (X2) -> ours: 1 L, 2 R, 3 M, 4 X1, 5 X2
  const map = { 0: 1, 1: 3, 2: 2, 3: 4, 4: 5 };
  const b = map[e.button];
  const mods = e.ctrlKey || e.altKey || e.shiftKey || e.metaKey;
  if (!b || ((b === 1 || b === 2) && !mods)) return;   // plain clicks still work (e.g. Cancel)
  e.preventDefault();
  finishCapture("mouse", b, e);
}, true);
// stop the browser's back/forward and context menu while recording
window.addEventListener("mouseup", e => { if (recording && e.button >= 3) e.preventDefault(); }, true);
window.addEventListener("contextmenu", e => { if (recording) e.preventDefault(); }, true);

listen("status", e => { st = e.payload; render(); });
listen("settings-opened", () => { noticeDismissed = false; render(); });
listen("settings", e => { S = e.payload; render(); });
listen("edit-mode", e => { editMode = e.payload; render(); });
listen("hotkey-recorded", () => { recording = null; render(); });
listen("hotkey-record-cancelled", () => { recording = null; render(); });

Promise.all([invoke("get_settings"), invoke("get_status"), invoke("get_overlay_state"), invoke("get_app_info")]).then(async ([s, t2, o, i]) => {
  S = s; st = t2; editMode = o.edit_mode; appInfo = i;
  const code = await loadLanguage(S.language);
  // the tray menu, status messages and hotkey names are made in Rust: tell it which language to use
  invoke("set_language", { code }).catch(() => {});
  render();
});
