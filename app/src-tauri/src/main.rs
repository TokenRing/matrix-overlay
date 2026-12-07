// Matrix Overlay — in-game voice overlay for Matrix calls.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod apps;
mod i18n;
mod stores;
mod hotkeys;
mod matrix;
mod overlay_win;
mod service;
mod settings;

use hotkeys::{Action, HotkeyEvent};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalSize, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tokio::sync::{mpsc, oneshot};

/// Debug-build-only diagnostics (program names and overlay decisions; never key presses).
macro_rules! dlog {
    ($($t:tt)*) => {
        #[cfg(debug_assertions)]
        {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
            eprintln!("[{}.{:03}] {}", t.as_secs() % 100000, t.subsec_millis(), format!($($t)*));
        }
    };
}

pub enum Cmd {
    ToggleMute,
    /// ask the overlay service whether this .exe name is a known game
    GameLookup(String),
    Reconnect,
    Rerender,
}

#[derive(Serialize, Clone, Default, PartialEq)]
pub struct Status {
    signed_in: bool,
    user_id: Option<String>,
    /// signed_out | connecting | connected | error
    service: String,
    detail: String,
    /// when service == "error": not_installed | unavailable | unreachable | other (see service::ServiceProblem)
    service_problem: String,
    in_call: bool,
    login_pending: bool,
    /// version reported by the overlay service on the last successful connection
    service_version: Option<String>,
    /// a Registered Application (or "always show") currently allows the overlay
    app_active: bool,
    /// the connected overlay service can identify games (IGDB)
    game_detection_available: bool,
    /// the last program in front (other than this app)
    current_app: Option<CurrentApp>,
}

#[derive(Serialize, Clone, PartialEq)]
pub struct CurrentApp {
    path: String,
    exe: String,
    /// in the Registered Applications list
    registered: bool,
    /// game name, from a store folder or the service (IGDB)
    game: Option<String>,
    /// where the name came from: "Steam", "Epic", "GOG", "Ubisoft", "Xbox", "EA", "Battle.net" or "IGDB"
    source: Option<String>,
    /// user said "not a game" for this exe
    ignored: bool,
    /// still waiting for the lookup answer
    checking: bool,
}

pub struct Core {
    pub app: AppHandle,
    pub mx: matrix::Client,
    pub config_dir: PathBuf,
    pub settings: Mutex<settings::Settings>,
    pub status: Mutex<Status>,
    pub cmd_tx: mpsc::UnboundedSender<Cmd>,
    pub edit_mode: AtomicBool,
    /// foreground window belongs to an enabled Registered Application
    pub fg_match: AtomicBool,
    /// the overlay is supposed to be on screen (the single source of truth for showing it)
    pub overlay_wanted: AtomicBool,
    /// exe name -> game name (None = not a game), as answered by the overlay service
    pub game_cache: Mutex<std::collections::HashMap<String, Option<String>>>,
    /// exe names asked about and when (retried after 30 s without an answer)
    pub lookups_pending: Mutex<std::collections::HashMap<String, std::time::Instant>>,
    /// games installed through store launchers (scanned locally, refreshed every few minutes)
    pub store_games: Mutex<Vec<stores::StoreGame>>,
    pub last_view: Mutex<Value>,
    /// Settings' Size/Opacity slider is being moved: the overlay shows a live preview
    pub previewing: AtomicBool,
    /// bumped on every preview update; a preview ends 3 s after the last one
    preview_gen: AtomicU64,
    /// bumped on every overlay move; the position is saved shortly after the last one
    move_gen: AtomicU64,
    /// when edit mode started, and which window was in front then (see foreground_watcher)
    edit_started: Mutex<Option<(std::time::Instant, Option<String>)>>,
    login_task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

impl Core {
    fn update_status(&self, f: impl FnOnce(&mut Status)) {
        let (changed, s) = {
            let mut st = self.status.lock().unwrap();
            let before = st.clone();
            f(&mut st);
            (*st != before, st.clone())
        };
        if changed {
            let _ = self.app.emit("status", s);
        }
    }

    pub fn set_service_state(&self, state: &str, detail: &str) {
        self.update_status(|s| {
            s.service = state.into();
            s.detail = detail.into();
            s.service_problem.clear();
        });
    }

    /// Couldn't connect; `problem` says why in a way Settings can explain.
    pub fn set_service_error(&self, problem: &str, detail: &str) {
        self.update_status(|s| {
            s.service = "error".into();
            s.detail = detail.into();
            s.service_problem = problem.into();
        });
    }

    /// The auth server rejected our refresh token (e.g. session ended from the account page).
    pub fn signed_out_externally(&self) {
        self.update_status(|s| {
            s.signed_in = false;
            s.user_id = None;
            s.service = "signed_out".into();
            s.detail = i18n::tr("status.session_ended");
        });
        show_settings(&self.app);
    }

    pub fn set_game_detection_available(&self, on: bool) {
        self.update_status(|s| s.game_detection_available = on);
    }

    pub fn game_lookup_result(&self, exe: &str, game: Option<String>, error: bool) {
        let exe = exe.to_lowercase();
        self.lookups_pending.lock().unwrap().remove(&exe);
        if !error {
            dlog!("game lookup {exe}: {game:?}");
            self.game_cache.lock().unwrap().insert(exe, game);
        }
    }

    pub fn set_service_version(&self, v: &str) {
        self.update_status(|s| s.service_version = Some(v.to_string()));
    }

    pub fn emit_mute_result(&self, v: Value) {
        let _ = self.app.emit("mute-result", v);
    }

    pub fn publish_view(&self, v: Value) {
        let in_call = v["calls"].as_array().map(|a| !a.is_empty()).unwrap_or(false);
        *self.last_view.lock().unwrap() = v.clone();
        self.update_status(|s| s.in_call = in_call);
        let _ = self.app.emit("overlay-state", v);
        self.update_overlay_visibility();
    }

    pub async fn service_ws_url(&self) -> anyhow::Result<String> {
        let custom = self.settings.lock().unwrap().service_url.trim().trim_end_matches('/').to_string();
        let base = if custom.is_empty() {
            format!("{}/overlay", self.mx.session().await.ok_or(matrix::NotLoggedIn)?.base_url)
        } else {
            custom
        };
        let ws = if let Some(r) = base.strip_prefix("https://") {
            format!("wss://{r}")
        } else if let Some(r) = base.strip_prefix("http://") {
            format!("ws://{r}")
        } else {
            base
        };
        Ok(format!("{ws}/v1/ws"))
    }

    fn overlay(&self) -> Option<WebviewWindow> {
        self.app.get_webview_window("overlay")
    }

    pub fn update_overlay_visibility(&self) {
        let Some(w) = self.overlay() else { return };
        let allowed = self.settings.lock().unwrap().always_show || self.fg_match.load(Ordering::SeqCst);
        self.update_status(|s| s.app_active = allowed);
        let in_call = self.status.lock().unwrap().in_call;
        let edit = self.edit_mode.load(Ordering::SeqCst);
        let preview = self.previewing.load(Ordering::SeqCst);
        let show = edit || preview || (allowed && in_call);
        self.overlay_wanted.store(show, Ordering::SeqCst);
        if show != overlay_win::is_visible(&w) {
            dlog!("overlay {} (edit={edit} in_call={in_call} app_allowed={allowed})", if show { "SHOW" } else { "HIDE" });
        }
        if show {
            overlay_win::show(&w);
        } else {
            overlay_win::hide(&w);
        }
    }

    fn set_edit_mode(&self, on: bool) {
        let was = self.edit_mode.swap(on, Ordering::SeqCst);
        // finish moving when the user clicks another program, or switches to one
        hotkeys::watch_outside_clicks(on);
        *self.edit_started.lock().unwrap() = on.then(|| (std::time::Instant::now(), apps::foreground().map(|(p, e)| format!("{p}:{e}"))));
        if let Some(w) = self.overlay() {
            overlay_win::set_click_through(&w, !on);
            if was && !on {
                if let Ok(p) = w.outer_position() {
                    let mut s = self.settings.lock().unwrap();
                    s.overlay_x = Some(p.x);
                    s.overlay_y = Some(p.y);
                }
                self.save_settings();
            }
        }
        let _ = self.app.emit("edit-mode", on);
        self.update_overlay_visibility();
    }

    /// The overlay window moved (the user is dragging it): remember the spot, and write it to
    /// disk once it has stopped moving for a moment.
    fn overlay_moved(self: &Arc<Self>, x: i32, y: i32) {
        if !self.edit_mode.load(Ordering::SeqCst) {
            return;
        }
        {
            let mut s = self.settings.lock().unwrap();
            if s.overlay_x == Some(x) && s.overlay_y == Some(y) {
                return;
            }
            s.overlay_x = Some(x);
            s.overlay_y = Some(y);
        }
        let gen = self.move_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let core = self.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if core.move_gen.load(Ordering::SeqCst) == gen {
                core.save_settings();
            }
        });
    }

    fn save_settings(&self) {
        settings::save(&self.config_dir, &self.settings.lock().unwrap());
    }

    fn apply_hotkeys(&self) {
        let s = self.settings.lock().unwrap();
        let mut v = Vec::new();
        if let Some(b) = &s.hotkey_toggle_mute {
            v.push((Action::ToggleMute, b.clone()));
        }
        if let Some(b) = &s.hotkey_toggle_edit {
            v.push((Action::ToggleEdit, b.clone()));
        }
        hotkeys::set_bindings(v);
    }

    fn emit_settings(&self) {
        let s = self.settings.lock().unwrap().clone();
        let _ = self.app.emit("settings", s);
    }

    /// Our own mic state in the current call: Some(true) = currently on (so a toggle will mute).
    fn self_mic_on(&self) -> Option<bool> {
        let v = self.last_view.lock().unwrap();
        for call in v["calls"].as_array().into_iter().flatten() {
            for p in call["participants"].as_array().into_iter().flatten() {
                if p["is_self"] == true {
                    return match p["mic"].as_str() {
                        Some("on") => Some(true),
                        Some("muted") => Some(false),
                        _ => None,
                    };
                }
            }
        }
        None
    }
}

fn show_settings(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        // Windows won't let a background app take focus, so set_focus alone can leave Settings
        // behind other windows. Lift it above them (without stealing the keyboard), on the UI
        // thread after the show above has happened.
        let w2 = w.clone();
        let _ = app.run_on_main_thread(move || overlay_win::bring_to_front(&w2));
        let _ = w.emit("settings-opened", ());
    }
}

// ------------------------------------------------------------------ commands

type CoreState<'a> = State<'a, Arc<Core>>;

#[tauri::command]
fn get_settings(core: CoreState) -> settings::Settings {
    core.settings.lock().unwrap().clone()
}

#[tauri::command]
fn update_settings(core: CoreState, patch: Value) -> Result<settings::Settings, String> {
    let (new, service_changed) = {
        let mut s = core.settings.lock().unwrap();
        let mut cur = serde_json::to_value(&*s).unwrap();
        if let (Some(c), Some(p)) = (cur.as_object_mut(), patch.as_object()) {
            for (k, v) in p {
                if k != "oauth_clients" {
                    c.insert(k.clone(), v.clone());
                }
            }
        }
        let mut new: settings::Settings = serde_json::from_value(cur).map_err(|e| e.to_string())?;
        new.normalize();
        let changed = new.service_url != s.service_url;
        *s = new.clone();
        (new, changed)
    };
    core.save_settings();
    core.apply_hotkeys();
    core.emit_settings();
    core.update_overlay_visibility();
    if service_changed {
        let _ = core.cmd_tx.send(Cmd::Reconnect);
    }
    Ok(new)
}

/// Live preview while a Settings slider (Size, Opacity) is moved: the overlay shows `patch` on top
/// of the saved settings. Nothing is saved; `update_settings` does that when the slider is let go.
/// While `hold` is true (mouse button still down) the preview stays; otherwise it ends 3 s after
/// the last call. (A held preview also ends after 60 s without news, in case the release was missed.)
#[tauri::command]
fn preview_settings(core: CoreState, patch: Value, hold: bool) -> Result<(), String> {
    let core = core.inner().clone();
    let mut cur = serde_json::to_value(&*core.settings.lock().unwrap()).unwrap();
    if let (Some(c), Some(p)) = (cur.as_object_mut(), patch.as_object()) {
        for (k, v) in p {
            if k == "size" || k == "opacity" {
                c.insert(k.clone(), v.clone());
            }
        }
    }
    let mut preview: settings::Settings = serde_json::from_value(cur).map_err(|e| e.to_string())?;
    preview.normalize();
    let gen = core.preview_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = core.app.emit_to("overlay", "preview-settings", preview);
    if !core.previewing.swap(true, Ordering::SeqCst) {
        let _ = core.app.emit_to("overlay", "preview-mode", true);
        core.update_overlay_visibility();
    }
    {
        // while held, the page says when it's let go; the long wait is only a safety net
        let wait = Duration::from_secs(if hold { 60 } else { 3 });
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(wait).await;
            if core.preview_gen.load(Ordering::SeqCst) == gen && core.previewing.swap(false, Ordering::SeqCst) {
                let saved = core.settings.lock().unwrap().clone();
                let _ = core.app.emit_to("overlay", "preview-settings", saved);
                let _ = core.app.emit_to("overlay", "preview-mode", false);
                core.update_overlay_visibility();
            }
        });
    }
    Ok(())
}

#[tauri::command]
fn get_status(core: CoreState) -> Status {
    core.status.lock().unwrap().clone()
}

#[tauri::command]
fn get_overlay_state(core: CoreState) -> Value {
    json!({
        "view": core.last_view.lock().unwrap().clone(),
        "edit_mode": core.edit_mode.load(Ordering::SeqCst),
        "preview": core.previewing.load(Ordering::SeqCst),
        "settings": core.settings.lock().unwrap().clone(),
    })
}

#[tauri::command]
async fn login(core: State<'_, Arc<Core>>, homeserver: String) -> Result<String, String> {
    let core = core.inner().clone();
    // a new attempt replaces one that is still waiting for the browser
    if let Some(old) = core.login_task.lock().unwrap().take() {
        old.abort();
    }
    core.update_status(|s| s.login_pending = true);
    let (tx, rx) = oneshot::channel();
    let c2 = core.clone();
    let hs = homeserver.clone();
    let task = tauri::async_runtime::spawn(async move {
        let known = c2.settings.lock().unwrap().oauth_clients.clone();
        let r = matrix::login(&c2.mx.http, &hs, |iss| known.get(iss).cloned()).await;
        let _ = tx.send(r);
    });
    *core.login_task.lock().unwrap() = Some(task);
    let res = rx.await;
    core.update_status(|s| s.login_pending = false);
    match res {
        Ok(Ok(r)) => {
            {
                let mut s = core.settings.lock().unwrap();
                s.homeserver = homeserver.trim().to_string();
                if let Some((iss, cid)) = r.new_client {
                    s.oauth_clients.insert(iss, cid);
                }
            }
            core.save_settings();
            core.emit_settings();
            let uid = r.session.user_id.clone();
            core.mx.set_session(Some(r.session)).await;
            core.update_status(|s| {
                s.signed_in = true;
                s.user_id = Some(uid.clone());
                s.detail.clear();
            });
            let _ = core.cmd_tx.send(Cmd::Reconnect);
            Ok(uid)
        }
        Ok(Err(e)) => Err(format!("{e:#}")),
        Err(_) => Err("cancelled".into()),
    }
}

#[tauri::command]
fn cancel_login(core: CoreState) {
    if let Some(t) = core.login_task.lock().unwrap().take() {
        t.abort();
    }
}

#[tauri::command]
async fn logout(core: State<'_, Arc<Core>>) -> Result<(), String> {
    core.mx.logout().await;
    core.update_status(|s| {
        s.signed_in = false;
        s.user_id = None;
    });
    let _ = core.cmd_tx.send(Cmd::Reconnect);
    Ok(())
}

#[tauri::command]
fn record_hotkey(action: String) -> Result<(), String> {
    let a = Action::parse(&action).ok_or("unknown action")?;
    hotkeys::start_recording(a);
    Ok(())
}

#[tauri::command]
fn cancel_record_hotkey() {
    hotkeys::cancel_recording();
}

/// Hotkey captured by the Settings page itself (our hooks get no input while it has focus).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn set_hotkey(core: CoreState, action: String, input: String, code: u32, ctrl: bool, alt: bool, shift: bool, win: bool) -> Result<(), String> {
    let a = Action::parse(&action).ok_or("unknown action")?;
    let kind = match input.as_str() {
        "key" => hotkeys::InputKind::Key,
        "mouse" => hotkeys::InputKind::Mouse,
        _ => return Err("unknown input kind".into()),
    };
    let b = hotkeys::finish_recording_from_ui(kind, code, ctrl, alt, shift, win);
    store_hotkey(&core, a, b);
    Ok(())
}

fn store_hotkey(core: &Core, a: Action, b: hotkeys::Binding) {
    {
        let mut s = core.settings.lock().unwrap();
        match a {
            Action::ToggleMute => s.hotkey_toggle_mute = Some(b.clone()),
            Action::ToggleEdit => s.hotkey_toggle_edit = Some(b.clone()),
        }
    }
    core.save_settings();
    core.apply_hotkeys();
    core.emit_settings();
    let _ = core.app.emit("hotkey-recorded", json!({ "action": a, "binding": b }));
}

#[tauri::command]
fn clear_hotkey(core: CoreState, action: String) -> Result<(), String> {
    {
        let mut s = core.settings.lock().unwrap();
        match Action::parse(&action).ok_or("unknown action")? {
            Action::ToggleMute => s.hotkey_toggle_mute = None,
            Action::ToggleEdit => s.hotkey_toggle_edit = None,
        }
    }
    core.save_settings();
    core.apply_hotkeys();
    core.emit_settings();
    Ok(())
}

#[tauri::command]
fn set_edit_mode(core: CoreState, on: bool) {
    core.set_edit_mode(on);
}

#[tauri::command]
fn overlay_resize(core: CoreState, width: f64, height: f64) {
    if let Some(w) = core.overlay() {
        let _ = w.set_size(LogicalSize::new(width.clamp(40.0, 2000.0), height.clamp(20.0, 2000.0)));
    }
}

#[tauri::command]
fn test_click(core: CoreState, mute: bool) {
    let _ = core.app.emit("click-sound", json!({ "muted": mute, "test": true }));
}

#[tauri::command]
fn toggle_mute(core: CoreState) {
    do_toggle_mute(&core);
}

#[tauri::command]
fn list_running_apps() -> Vec<apps::RunningApp> {
    apps::running()
}

/// Native "open file" dialog filtered to programs; returns the chosen path.
#[tauri::command]
async fn browse_for_app(app: AppHandle, title: Option<String>) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = oneshot::channel();
    app.dialog()
        .file()
        .set_title(title.unwrap_or_else(|| i18n::tr("apps.browse_dialog_title")))
        .add_filter("Programs", &["exe"])
        .pick_file(move |f| {
            let _ = tx.send(f.and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()));
        });
    rx.await.ok().flatten()
}

/// Tray menu entries, kept so their text can follow the chosen language.
struct TrayItems(Vec<(&'static str, MenuItem<tauri::Wry>)>);

/// The Settings page picked a language (its setting, or Windows' display language): use the same
/// one for text made here. `code` must name a file in ui/lang/.
#[tauri::command]
fn set_language(app: AppHandle, code: String) {
    if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return;
    }
    let text = if code == "en" {
        None
    } else {
        app.asset_resolver().get(format!("lang/{code}.json")).and_then(|a| String::from_utf8(a.bytes).ok())
    };
    i18n::set_language_text(text.as_deref());
    if let Some(items) = app.try_state::<TrayItems>() {
        for (key, item) in &items.0 {
            let _ = item.set_text(i18n::tr(key));
        }
    }
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(i18n::tr("app.name")));
    }
}

/// Open an https link in the default browser (About section).
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("only https links".into());
    }
    open::that_detached(&url).map_err(|e| e.to_string())
}

#[tauri::command]
fn get_app_info(app: AppHandle) -> Value {
    json!({
        "version": app.package_info().version.to_string(),
        "release_url": "https://github.com/TokenRing/matrix-overlay/releases",
        "rustc": env!("BUILD_RUSTC_VERSION"),
        "msvc": env!("BUILD_MSVC_VERSION"),
        "winsdk": env!("BUILD_WINSDK_VERSION"),
        "webview2": tauri::webview_version().unwrap_or_default(),
    })
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    show_settings(&app);
}

fn do_toggle_mute(core: &Core) {
    if let Some(on) = core.self_mic_on() {
        // instant feedback; the server's answer (mute-result / next state) confirms it
        let _ = core.app.emit("click-sound", json!({ "muted": on }));
    }
    let _ = core.cmd_tx.send(Cmd::ToggleMute);
}

// ------------------------------------------------------------------ background loops

async fn hotkey_loop(core: Arc<Core>, mut rx: mpsc::UnboundedReceiver<HotkeyEvent>) {
    while let Some(ev) = rx.recv().await {
        match ev {
            HotkeyEvent::Triggered(Action::ToggleMute) => do_toggle_mute(&core),
            HotkeyEvent::Triggered(Action::ToggleEdit) => {
                let on = !core.edit_mode.load(Ordering::SeqCst);
                core.set_edit_mode(on);
            }
            HotkeyEvent::Recorded(a, b) => store_hotkey(&core, a, b),
            HotkeyEvent::RecordCancelled(a) => {
                let _ = core.app.emit("hotkey-record-cancelled", json!({ "action": a }));
            }
            HotkeyEvent::ClickedOutside => {
                if core.edit_mode.load(Ordering::SeqCst) {
                    dlog!("edit mode: clicked another program, done moving");
                    core.set_edit_mode(false);
                }
            }
        }
    }
}

/// Games (and other topmost windows) can push us down; re-assert topmost every few seconds.
async fn topmost_keeper(core: Arc<Core>) {
    let mut t = tokio::time::interval(Duration::from_millis(300));
    let mut last_cover: Option<String> = None;
    loop {
        t.tick().await;
        if let Some(w) = core.overlay() {
            // only re-assert while the overlay is *supposed* to be up: is_visible() can still say
            // true just after a hide, and re-showing then left the overlay stuck on screen
            if core.overlay_wanted.load(Ordering::SeqCst) {
                // what (if anything) is drawn above us right now? (diagnostics)
                let cover = overlay_win::covered_by(&w);
                if cover != last_cover {
                    dlog!("overlay covered by: {:?}", cover);
                    last_cover = cover;
                }
                overlay_win::keep_on_top(&w);
            }
        }
    }
}

/// Registered Applications: is the window in front one of them? Checked ~3x a second (cheap:
/// one window lookup + one process-name query).
async fn foreground_watcher(core: Arc<Core>) {
    let own = std::process::id();
    let mut last: Option<String> = None;
    let mut t = tokio::time::interval(Duration::from_millis(350));
    loop {
        t.tick().await;
        let fg = apps::foreground();
        let key = fg.as_ref().map(|(p, e)| format!("{p}:{e}"));
        if key != last {
            dlog!("foreground: {}", fg.as_ref().map(|(p, e)| format!("pid {p} {}", apps::exe_file_name(e))).unwrap_or("<unknown: could not read process>".into()));
            last = key.clone();
        }
        let Some((pid, exe)) = fg else { continue };
        // moving the overlay: switching to another program (Alt+Tab, taskbar...) finishes it
        if pid != own && core.edit_mode.load(Ordering::SeqCst) {
            let finish = {
                let mut started = core.edit_started.lock().unwrap();
                match started.as_mut() {
                    // just started: whatever is in front now is the starting point
                    Some((t, k)) if t.elapsed() < Duration::from_secs(1) => {
                        *k = key.clone();
                        false
                    }
                    Some((_, k)) => *k != key,
                    None => false,
                }
            };
            if finish {
                dlog!("edit mode: another program came to the front, done moving");
                core.set_edit_mode(false);
            }
        }
        // clicking our own windows (Settings, overlay in edit mode) keeps the previous decision
        if pid == own {
            continue;
        }
        let (registered, detect, ignored) = {
            let s = core.settings.lock().unwrap();
            let name = apps::exe_file_name(&exe);
            (apps::matches(&s.apps, &exe), s.detect_games, s.ignored_exes.iter().any(|i| *i == name))
        };
        let name = apps::exe_file_name(&exe);
        // 1) store folders: local, no server needed
        let from_store = stores::find(&core.store_games.lock().unwrap(), &exe).map(|g| (g.name.clone(), g.store.to_string()));
        // 2) IGDB through the overlay service, only for plausible game programs
        let query = apps::igdb_query_name(&exe);
        let available = {
            let st = core.status.lock().unwrap();
            st.game_detection_available && st.service == "connected"
        };
        let mut checking = false;
        let mut from_igdb = None;
        if detect && available && !registered && from_store.is_none() {
            if let Some(q) = &query {
                let cached = core.game_cache.lock().unwrap().get(q).cloned();
                match cached {
                    Some(g) => from_igdb = g,
                    None => {
                        let mut pend = core.lookups_pending.lock().unwrap();
                        let due = pend.get(q).map(|t| t.elapsed() > Duration::from_secs(30)).unwrap_or(true);
                        if due {
                            pend.insert(q.clone(), std::time::Instant::now());
                            let _ = core.cmd_tx.send(Cmd::GameLookup(q.clone()));
                        }
                        checking = true;
                    }
                }
            }
        }
        let (game, source) = match (from_store, from_igdb) {
            (Some((n, st)), _) => (Some(n), Some(st)),
            (None, Some(n)) => (Some(n), Some("IGDB".to_string())),
            _ => (None, None),
        };
        let detected = detect && !ignored && game.is_some();
        core.update_status(|s| {
            s.current_app = Some(CurrentApp { path: exe.clone(), exe: name.clone(), registered, game: game.clone(), source: source.clone(), ignored, checking })
        });
        let m = registered || detected;
        if core.fg_match.swap(m, Ordering::SeqCst) != m {
            dlog!("overlay allowed in front: {m} (registered={registered} detected={detected})");
            core.update_overlay_visibility();
        }
    }
}

/// Scan store launchers for installed games at startup and every 5 minutes (new installs).
async fn store_scanner(core: Arc<Core>) {
    loop {
        let games = tauri::async_runtime::spawn_blocking(stores::scan).await.unwrap_or_default();
        dlog!("store scan: {} games", games.len());
        *core.store_games.lock().unwrap() = games;
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let settings_i = MenuItem::with_id(app, "settings", i18n::tr("tray.settings"), true, None::<&str>)?;
    let edit_i = MenuItem::with_id(app, "edit", i18n::tr("tray.edit"), true, None::<&str>)?;
    let mute_i = MenuItem::with_id(app, "mute", i18n::tr("tray.mute"), true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_i = MenuItem::with_id(app, "quit", i18n::tr("tray.quit"), true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&settings_i, &edit_i, &mute_i, &sep, &quit_i])?;
    app.manage(TrayItems(vec![
        ("tray.settings", settings_i.clone()),
        ("tray.edit", edit_i.clone()),
        ("tray.mute", mute_i.clone()),
        ("tray.quit", quit_i.clone()),
    ]));
    TrayIconBuilder::with_id("main")
        .icon(app.default_window_icon().cloned().expect("app icon"))
        .tooltip(i18n::tr("app.name"))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| {
            let core = app.state::<Arc<Core>>();
            match e.id.as_ref() {
                "settings" => show_settings(app),
                "edit" => {
                    let on = !core.edit_mode.load(Ordering::SeqCst);
                    core.set_edit_mode(on);
                }
                "mute" => do_toggle_mute(&core),
                "quit" => app.exit(0),
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                show_settings(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

fn main() {
    // pick one TLS crypto provider for rustls (reqwest + websocket share it)
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (hk_tx, hk_rx) = mpsc::unbounded_channel();

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            get_settings,
            update_settings,
            get_status,
            get_overlay_state,
            login,
            cancel_login,
            logout,
            record_hotkey,
            cancel_record_hotkey,
            set_hotkey,
            clear_hotkey,
            set_edit_mode,
            preview_settings,
            overlay_resize,
            test_click,
            toggle_mute,
            open_settings,
            list_running_apps,
            browse_for_app,
            get_app_info,
            open_url,
            set_language,
        ])
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            // Local, not Roaming: positions and program paths only make sense on this PC
            let config_dir = app.path().app_local_data_dir()?;
            if let Ok(old) = app.path().app_config_dir() {
                settings::migrate_from(&old, &config_dir);
            }
            let s = settings::load(&config_dir);
            let session = matrix::load_session();
            let core = Arc::new(Core {
                app: app.handle().clone(),
                mx: matrix::Client::with_session(session.clone()),
                config_dir,
                settings: Mutex::new(s.clone()),
                status: Mutex::new(Status {
                    signed_in: session.is_some(),
                    user_id: session.as_ref().map(|s| s.user_id.clone()),
                    service: if session.is_some() { "connecting" } else { "signed_out" }.into(),
                    ..Default::default()
                }),
                cmd_tx,
                edit_mode: AtomicBool::new(false),
                fg_match: AtomicBool::new(false),
                overlay_wanted: AtomicBool::new(false),
                game_cache: Mutex::new(Default::default()),
                lookups_pending: Mutex::new(Default::default()),
                store_games: Mutex::new(Vec::new()),
                last_view: Mutex::new(json!({ "calls": [] })),
                previewing: AtomicBool::new(false),
                preview_gen: AtomicU64::new(0),
                move_gen: AtomicU64::new(0),
                edit_started: Mutex::new(None),
                login_task: Mutex::new(None),
            });
            app.manage(core.clone());
            core.apply_hotkeys();

            let ow = overlay_win::create(app.handle(), &s)?;
            let core2 = core.clone();
            ow.on_window_event(move |e| {
                if let WindowEvent::Moved(p) = e {
                    core2.overlay_moved(p.x, p.y);
                }
            });

            let sw = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("settings.html".into()))
                .title("Matrix Overlay — Settings")
                .inner_size(560.0, 780.0)
                .min_inner_size(460.0, 480.0)
                .visible(session.is_none())
                .additional_browser_args(overlay_win::BROWSER_ARGS)
                .build()?;
            let sw2 = sw.clone();
            sw.on_window_event(move |e| {
                if let WindowEvent::CloseRequested { api, .. } = e {
                    api.prevent_close();
                    // Win32 hide: works even if Tauri's own visibility record is out of date
                    overlay_win::hide(&sw2);
                    hotkeys::cancel_recording();
                }
            });

            build_tray(app)?;
            hotkeys::start(hk_tx);
            tauri::async_runtime::spawn(service::run(core.clone(), cmd_rx));
            tauri::async_runtime::spawn(hotkey_loop(core.clone(), hk_rx));
            tauri::async_runtime::spawn(topmost_keeper(core.clone()));
            tauri::async_runtime::spawn(foreground_watcher(core.clone()));
            tauri::async_runtime::spawn(store_scanner(core.clone()));
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, ev| {
            // closing windows only hides them; keep running in the tray until "Quit"
            if let tauri::RunEvent::ExitRequested { api, code, .. } = ev {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
        });
}
