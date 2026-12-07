//! Translations for text made on the Rust side (tray menu, status messages, the browser's
//! "Signed in" page, hotkey names). Uses the same `ui/lang/<code>.json` files as the web pages,
//! so translators only ever edit those. See docs/TRANSLATING.md.
//!
//! English is compiled in as the fallback. The Settings page picks the language (setting or
//! Windows display language) and tells us with the `set_language` command.

use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

static EN: LazyLock<HashMap<String, String>> = LazyLock::new(|| parse(include_str!("../../ui/lang/en.json")));
static CURRENT: LazyLock<RwLock<HashMap<String, String>>> = LazyLock::new(|| RwLock::new(HashMap::new()));

fn parse(text: &str) -> HashMap<String, String> {
    serde_json::from_str::<HashMap<String, serde_json::Value>>(text)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
        .collect()
}

/// Switch to a language from its file's text (an empty map means English).
pub fn set_language_text(text: Option<&str>) {
    *CURRENT.write().unwrap() = text.map(parse).unwrap_or_default();
}

/// Translated text for `key` (current language, else English, else the key itself).
pub fn tr(key: &str) -> String {
    if let Some(s) = CURRENT.read().unwrap().get(key) {
        return s.clone();
    }
    EN.get(key).cloned().unwrap_or_else(|| key.to_string())
}

/// Like `tr`, filling `{name}` placeholders.
pub fn tr_with(key: &str, vars: &[(&str, &str)]) -> String {
    let mut s = tr(key);
    for (k, v) in vars {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn english_fallback_and_placeholders() {
        super::set_language_text(Some(r#"{"tray.quit": "Beenden"}"#));
        assert_eq!(super::tr("tray.quit"), "Beenden");
        assert_eq!(super::tr("tray.mute"), "Toggle mute", "missing lines fall back to English");
        assert_eq!(super::tr_with("mouse.button", &[("n", "4")]), "Mouse 4");
        super::set_language_text(None);
        assert_eq!(super::tr("tray.quit"), "Quit");
    }
}
