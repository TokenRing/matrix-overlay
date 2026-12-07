// Overlay window: draws the voice widget from "overlay-state" events. Text comes from lang/*.json via t().
let view = { calls: [] };
let settings = {};
let edit = false;      // moving the overlay
let preview = false;   // a Settings slider (Size, Opacity) is being moved
let toast = null, toastTimer = null;
const lastSpoke = new Map();   // participant key -> ms timestamp last seen speaking
let holdTimer = null;
let lastSize = "";

// sample people for the preview when not in a call (names are translated when drawn)
const SAMPLE = [
  { key: "s1", nameKey: "widget.sample_you", is_self: true, speaking: false, mic: "muted", camera: "off" },
  { key: "s2", nameKey: "widget.sample_1", speaking: true, mic: "on", camera: "on" },
  { key: "s3", nameKey: "widget.sample_2", speaking: false, mic: "on", camera: "off", screenshare: true },
];

function participants() {
  const out = [];
  for (const c of view.calls || []) out.push(...(c.participants || []));
  return out;
}

function render() {
  const root = document.getElementById("root");
  root.replaceChildren();
  root.className = edit ? "edit" : "";
  const now = Date.now();
  const hold = settings.speaking_hold_ms ?? 400;
  // Size scales everything in the widget together (avatars, text, icons, spacing); 100% = 36 px
  // avatars at the Windows display scaling
  const scale = Math.min(200, Math.max(70, settings.size || 100)) / 100;
  const demo = edit || preview;
  let ps = participants();
  const inCall = ps.length > 0;
  if (demo && !inCall) ps = SAMPLE.map(p => ({ ...p, name: t(p.nameKey), sample: true }));

  let nextExpiry = Infinity;
  const held = p => {
    if (p.speaking) return true;
    const t = lastSpoke.get(p.key);
    if (t && now - t < hold) { nextExpiry = Math.min(nextExpiry, t + hold); return true; }
    return false;
  };

  let shown = ps.map(p => ({ ...p, lit: held(p) }));
  if (settings.show_users === "speaking" && !demo) shown = shown.filter(p => p.lit);
  const max = Math.max(1, settings.max_users || 10);
  const extra = shown.length - max;
  shown = shown.slice(0, max);

  // opacity and size apply to the voice widget only; the moving caption stays readable
  const list = h("div", { class: "list", style: `opacity:${Math.min(1, Math.max(0.2, settings.opacity ?? 1))};zoom:${scale}` });
  for (const p of shown) {
    const av = h("div", { class: "av", style: `background:${p.avatar ? "#000" : colorFor(p.user_id || p.name)}` },
      p.avatar ? h("img", { src: p.avatar, alt: "" }) : initials(p.name));
    const showName = settings.show_names === "always" || (settings.show_names === "speaking" && p.lit) || (demo && settings.show_names !== "never");
    const icons = h("span", { class: "icons" },
      p.mic === "muted" ? svg(ICONS.micOff) : null,
      p.mic === "none" ? svg(ICONS.noMic) : null,
      p.camera === "on" ? svg(ICONS.cam) : null,
      p.screenshare ? svg(ICONS.screen) : null);
    list.append(h("div", { class: `p${p.lit ? " speaking" : ""}${p.mic !== "on" ? " dim" : ""}` },
      av, showName ? h("span", { class: "name" }, p.name) : null, icons.childNodes.length ? icons : null));
  }
  if (extra > 0) list.append(h("div", { class: "more" }, t("widget.more", { n: extra })));
  if (demo && !inCall) list.append(h("div", { class: "hint" }, t("widget.preview")));
  if (edit) list.append(h("div", { class: "dragcover", "data-tauri-drag-region": true }));
  root.append(list);
  // below the widget, so the widget itself doesn't jump when moving ends
  if (edit) root.append(h("div", { class: "caption", "data-tauri-drag-region": true }, t("widget.edit_hint")));
  if (toast) root.append(h("div", { class: "toast" }, toast));

  clearTimeout(holdTimer);
  if (nextExpiry !== Infinity) holdTimer = setTimeout(render, Math.max(16, nextExpiry - now + 5));

  requestAnimationFrame(() => {
    const r = root.getBoundingClientRect();
    const key = `${Math.ceil(r.width)}x${Math.ceil(r.height)}`;
    if (key !== lastSize) {
      lastSize = key;
      invoke("overlay_resize", { width: Math.ceil(r.width) + 1, height: Math.ceil(r.height) + 1 });
    }
  });
}

// ---- click sound (synthesised; no audio files) ----
let actx = null;
function click(muted, test) {
  if (!settings.click_sound && !test) return;
  try {
    actx = actx || new AudioContext();
    if (actx.state === "suspended") actx.resume();
    const t = actx.currentTime + 0.01;
    const vol = Math.max(0.0002, (settings.click_volume ?? 0.5) * 0.6);
    const o = actx.createOscillator(), g = actx.createGain();
    o.type = "sine";
    const [f1, f2] = muted ? [880, 440] : [440, 880];   // down = muted, up = unmuted
    o.frequency.setValueAtTime(f1, t);
    o.frequency.exponentialRampToValueAtTime(f2, t + 0.07);
    g.gain.setValueAtTime(0.0001, t);
    g.gain.exponentialRampToValueAtTime(vol, t + 0.006);
    g.gain.exponentialRampToValueAtTime(0.0001, t + 0.1);
    o.connect(g).connect(actx.destination);
    o.start(t);
    o.stop(t + 0.12);
  } catch (e) { console.warn("click sound failed", e); }
}

function showToast(msg) {
  toast = msg;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { toast = null; render(); }, 3500);
  render();
}

const speakingNow = new Set();
function ingest(v) {
  view = v || { calls: [] };
  const now = Date.now();
  const still = new Set(participants().filter(p => p.speaking).map(p => p.key));
  // hold starts when someone *stops* speaking
  for (const k of speakingNow) if (!still.has(k)) lastSpoke.set(k, now);
  speakingNow.clear();
  for (const k of still) speakingNow.add(k);
  render();
}

listen("overlay-state", e => ingest(e.payload));
listen("settings", e => { settings = e.payload; render(); });
// Size/Opacity while a Settings slider moves (not saved yet)
listen("preview-settings", e => { settings = e.payload; render(); });
listen("edit-mode", e => { edit = e.payload; render(); });
listen("preview-mode", e => { preview = e.payload; render(); });
listen("click-sound", e => click(e.payload.muted, e.payload.test));
listen("mute-result", e => {
  if (!e.payload.ok && participants().length) showToast(t("widget.mute_failed", { error: e.payload.error || t("widget.no_mic") }));
});

invoke("get_overlay_state").then(async s => {
  settings = s.settings; edit = s.edit_mode; preview = !!s.preview;
  await loadLanguage(settings.language);
  ingest(s.view);
});
