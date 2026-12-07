//! User settings, stored as JSON in %LOCALAPPDATA%\com.heiseheise.matrix-overlay\settings.json.
//! (Before 2026-12 they were in Roaming %APPDATA%; `migrate_from` moves them once.)
//! Secrets (tokens) are NOT stored here; see `matrix::SessionStore`.

use crate::apps::RegisteredApp;
use crate::hotkeys::Binding;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// What the user typed as their server (server name or URL)
    pub homeserver: String,
    /// Overlay service base URL; empty = `<homeserver base url>/overlay`
    pub service_url: String,

    pub hotkey_toggle_mute: Option<Binding>,
    pub hotkey_toggle_edit: Option<Binding>,

    pub click_sound: bool,
    pub click_volume: f32,

    pub avatar_size: u32,
    /// "always" | "speaking" | "never"
    pub show_names: String,
    /// "always" | "speaking"
    pub show_users: String,
    pub max_users: u32,
    /// Keep the speaking ring lit this long after LiveKit says someone stopped talking
    pub speaking_hold_ms: u32,
    /// Overlay opacity, 0.2 - 1.0
    pub opacity: f32,

    /// Registered Applications: the overlay shows over these (when in a call)
    pub apps: Vec<RegisteredApp>,
    /// Show the overlay over everything during calls, not just registered apps
    pub always_show: bool,
    /// Recognise games: store install folders on this PC, then the overlay service (IGDB) if offered
    pub detect_games: bool,
    /// .exe names (lowercase) the user said not to treat as games
    pub ignored_exes: Vec<String>,

    /// Language code of a file in ui/lang/ (e.g. "de"); empty = follow Windows' display language
    pub language: String,

    /// Overlay position in physical pixels (None = default corner)
    pub overlay_x: Option<i32>,
    pub overlay_y: Option<i32>,

    /// OAuth client ids we registered, keyed by auth issuer (avoids re-registering on every login)
    pub oauth_clients: HashMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            homeserver: String::new(),
            service_url: String::new(),
            hotkey_toggle_mute: None,
            hotkey_toggle_edit: Some(Binding::default_edit()),
            click_sound: true,
            click_volume: 0.5,
            avatar_size: 36,
            show_names: "always".into(),
            show_users: "always".into(),
            max_users: 10,
            speaking_hold_ms: 400,
            opacity: 1.0,
            apps: Vec::new(),
            always_show: false,
            detect_games: true,
            ignored_exes: Vec::new(),
            language: String::new(),
            overlay_x: None,
            overlay_y: None,
            oauth_clients: HashMap::new(),
        }
    }
}

pub fn path(dir: &std::path::Path) -> PathBuf {
    dir.join("settings.json")
}

/// One-time move of settings.json from the old (Roaming) folder. Removes the old file, and the
/// old folder if that leaves it empty. Does nothing if the new file already exists.
pub fn migrate_from(old_dir: &std::path::Path, new_dir: &std::path::Path) {
    let (old, new) = (path(old_dir), path(new_dir));
    if old_dir == new_dir || !old.exists() || new.exists() {
        return;
    }
    let moved = std::fs::create_dir_all(new_dir).and_then(|_| std::fs::copy(&old, &new));
    match moved {
        Ok(_) => {
            let _ = std::fs::remove_file(&old);
            let _ = std::fs::remove_dir(old_dir); // only succeeds when empty
        }
        Err(e) => eprintln!("could not move settings to {}: {e}", new_dir.display()),
    }
}

pub fn load(dir: &std::path::Path) -> Settings {
    match std::fs::read_to_string(path(dir)) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
            eprintln!("settings.json unreadable ({e}); using defaults");
            Settings::default()
        }),
        Err(_) => Settings::default(),
    }
}

pub fn save(dir: &std::path::Path, s: &Settings) {
    if let Err(e) = std::fs::create_dir_all(dir)
        .and_then(|_| std::fs::write(path(dir), serde_json::to_string_pretty(s).unwrap()))
    {
        eprintln!("could not save settings: {e}");
    }
}
