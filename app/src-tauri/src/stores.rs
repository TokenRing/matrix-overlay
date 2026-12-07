//! Installed-game detection from game store data on this PC (no network, read-only).
//!
//! Each store keeps its own list of installed games; we collect (install folder, game name, store)
//! so that a program running from inside one of those folders is recognised as that game.
//!
//! Windows: Steam (all library folders), Epic, GOG, Ubisoft Connect, Xbox / Game Pass,
//! EA app + Battle.net (via their uninstall entries).
//! Linux (later): Steam's libraryfolders.vdf / appmanifests under ~/.local/share/Steam, Heroic, Lutris.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StoreGame {
    /// install folder, lowercase, with trailing backslash
    pub dir: String,
    pub name: String,
    pub store: &'static str,
}

fn norm_dir(p: &str) -> String {
    let mut d = p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
    d.push('\\');
    d
}

/// The game whose install folder contains `exe` (deepest folder wins).
pub fn find<'a>(games: &'a [StoreGame], exe: &str) -> Option<&'a StoreGame> {
    let e = exe.replace('/', "\\").to_lowercase();
    games.iter().filter(|g| e.starts_with(&g.dir)).max_by_key(|g| g.dir.len())
}

/// Values of every `"key" "value"` pair with this key in Valve's KeyValues text (VDF/ACF).
fn vdf_values(text: &str, key: &str) -> Vec<String> {
    let want = format!("\"{key}\"");
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix(&want)?.trim();
            let v = rest.strip_prefix('"')?.strip_suffix('"')?;
            Some(v.replace("\\\\", "\\"))
        })
        .collect()
}

/// Steam: every library in libraryfolders.vdf, every game from its appmanifest.
pub fn steam_games(steam_root: &str) -> Vec<StoreGame> {
    let root = steam_root.replace('/', "\\");
    let mut libs = vec![root.clone()];
    if let Ok(t) = std::fs::read_to_string(format!("{root}\\steamapps\\libraryfolders.vdf")) {
        for p in vdf_values(&t, "path") {
            if !libs.iter().any(|l| l.eq_ignore_ascii_case(&p)) {
                libs.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for lib in libs {
        let Ok(rd) = std::fs::read_dir(format!("{lib}\\steamapps")) else { continue };
        for ent in rd.flatten() {
            let fname = ent.file_name().to_string_lossy().to_string();
            if !(fname.starts_with("appmanifest_") && fname.ends_with(".acf")) {
                continue;
            }
            let Ok(t) = std::fs::read_to_string(ent.path()) else { continue };
            let appid = vdf_values(&t, "appid").into_iter().next().unwrap_or_default();
            // Steamworks Common Redistributables / Steam runtimes aren't games
            if matches!(appid.as_str(), "228980" | "1070560" | "1391110" | "1628350") {
                continue;
            }
            let (Some(name), Some(dir)) = (vdf_values(&t, "name").into_iter().next(), vdf_values(&t, "installdir").into_iter().next())
            else {
                continue;
            };
            out.push(StoreGame { dir: norm_dir(&format!("{lib}\\steamapps\\common\\{dir}")), name, store: "Steam" });
        }
    }
    out
}

#[cfg(windows)]
mod win {
    use super::{norm_dir, StoreGame};
    use windows_sys::Win32::System::Registry::*;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn reg_str(root: HKEY, sub: &str, value: &str) -> Option<String> {
        let (sub_w, val_w) = (wide(sub), wide(value));
        let mut buf = vec![0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        let rc = unsafe {
            RegGetValueW(root, sub_w.as_ptr(), val_w.as_ptr(), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size)
        };
        if rc != 0 {
            return None;
        }
        let n = (size as usize / 2).saturating_sub(1);
        Some(String::from_utf16_lossy(&buf[..n.min(buf.len())])).filter(|s| !s.is_empty())
    }

    pub fn subkeys(root: HKEY, sub: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut hk: HKEY = std::ptr::null_mut();
        let sub_w = wide(sub);
        if unsafe { RegOpenKeyExW(root, sub_w.as_ptr(), 0, KEY_READ, &mut hk) } != 0 {
            return out;
        }
        let mut i = 0u32;
        loop {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(hk, i, name.as_mut_ptr(), &mut len, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())
            };
            if rc != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..len as usize]));
            i += 1;
        }
        unsafe { RegCloseKey(hk) };
        out
    }

    fn folder_name(p: &str) -> String {
        p.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(p).to_string()
    }

    pub fn steam() -> Vec<StoreGame> {
        let root = reg_str(HKEY_CURRENT_USER, "Software\\Valve\\Steam", "SteamPath")
            .or_else(|| reg_str(HKEY_LOCAL_MACHINE, "SOFTWARE\\WOW6432Node\\Valve\\Steam", "InstallPath"));
        root.map(|r| super::steam_games(&r)).unwrap_or_default()
    }

    pub fn epic() -> Vec<StoreGame> {
        let pd = std::env::var("PROGRAMDATA").unwrap_or_else(|_| "C:\\ProgramData".into());
        let Ok(rd) = std::fs::read_dir(format!("{pd}\\Epic\\EpicGamesLauncher\\Data\\Manifests")) else { return vec![] };
        rd.flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "item"))
            .filter_map(|e| {
                let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?;
                let dir = v["InstallLocation"].as_str()?;
                let name = v["DisplayName"].as_str().unwrap_or(&folder_name(dir)).to_string();
                Some(StoreGame { dir: norm_dir(dir), name, store: "Epic" })
            })
            .collect()
    }

    pub fn gog() -> Vec<StoreGame> {
        let base = "SOFTWARE\\WOW6432Node\\GOG.com\\Games";
        subkeys(HKEY_LOCAL_MACHINE, base)
            .into_iter()
            .filter_map(|id| {
                let k = format!("{base}\\{id}");
                let dir = reg_str(HKEY_LOCAL_MACHINE, &k, "path")?;
                let name = reg_str(HKEY_LOCAL_MACHINE, &k, "gameName").unwrap_or_else(|| folder_name(&dir));
                Some(StoreGame { dir: norm_dir(&dir), name, store: "GOG" })
            })
            .collect()
    }

    pub fn ubisoft() -> Vec<StoreGame> {
        let base = "SOFTWARE\\WOW6432Node\\Ubisoft\\Launcher\\Installs";
        subkeys(HKEY_LOCAL_MACHINE, base)
            .into_iter()
            .filter_map(|id| {
                let dir = reg_str(HKEY_LOCAL_MACHINE, &format!("{base}\\{id}"), "InstallDir")?;
                Some(StoreGame { name: folder_name(&dir), dir: norm_dir(&dir), store: "Ubisoft" })
            })
            .collect()
    }

    /// Xbox app / Game Pass: `X:\.GamingRoot` names the games folder on that drive
    /// (format: "RGBX", u32 count, then NUL-terminated UTF-16 relative paths).
    pub fn xbox() -> Vec<StoreGame> {
        let mut out = Vec::new();
        for letter in b'C'..=b'Z' {
            let drive = format!("{}:\\", letter as char);
            let Ok(bytes) = std::fs::read(format!("{drive}.GamingRoot")) else { continue };
            if bytes.len() < 10 || &bytes[..4] != b"RGBX" {
                continue;
            }
            let u16s: Vec<u16> = bytes[8..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            for rel in u16s.split(|&c| c == 0).filter(|s| !s.is_empty()) {
                let root = format!("{drive}{}", String::from_utf16_lossy(rel));
                let Ok(rd) = std::fs::read_dir(&root) else { continue };
                for e in rd.flatten().filter(|e| e.path().is_dir()) {
                    let name = e.file_name().to_string_lossy().to_string();
                    out.push(StoreGame { dir: norm_dir(&e.path().to_string_lossy()), name, store: "Xbox" });
                }
            }
        }
        out
    }

    /// EA app and Battle.net games register normal uninstall entries with their publisher.
    pub fn uninstall_entries() -> Vec<StoreGame> {
        let mut out = Vec::new();
        for (root, base) in [
            (HKEY_LOCAL_MACHINE, "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
            (HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        ] {
            for id in subkeys(root, base) {
                let k = format!("{base}\\{id}");
                let Some(publisher) = reg_str(root, &k, "Publisher") else { continue };
                let store = if publisher.contains("Electronic Arts") {
                    "EA"
                } else if publisher.contains("Blizzard") {
                    "Battle.net"
                } else {
                    continue;
                };
                let (Some(dir), Some(name)) = (reg_str(root, &k, "InstallLocation"), reg_str(root, &k, "DisplayName")) else { continue };
                // the launchers themselves aren't games
                if ["ea app", "origin", "battle.net"].iter().any(|l| name.to_lowercase() == *l) {
                    continue;
                }
                out.push(StoreGame { dir: norm_dir(&dir), name, store });
            }
        }
        out
    }
}

/// Every installed game we can find on this PC.
#[cfg(windows)]
pub fn scan() -> Vec<StoreGame> {
    let mut all = Vec::new();
    all.extend(win::steam());
    all.extend(win::epic());
    all.extend(win::gog());
    all.extend(win::ubisoft());
    all.extend(win::xbox());
    all.extend(win::uninstall_entries());
    // a folder that is too generic would claim everything inside it
    all.retain(|g| g.dir.trim_end_matches('\\').split('\\').count() >= 3);
    all.sort_by(|a, b| a.dir.cmp(&b.dir));
    all.dedup_by(|a, b| a.dir == b.dir);
    all
}
#[cfg(not(windows))]
pub fn scan() -> Vec<StoreGame> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vdf_parsing() {
        let t = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Games\"\n\t}\n}";
        assert_eq!(vdf_values(t, "path"), vec![r"C:\Program Files (x86)\Steam", r"D:\Games"]);
    }

    #[test]
    fn deepest_folder_wins() {
        let g = vec![
            StoreGame { dir: norm_dir(r"D:\Games\steamapps\common\Mandragora"), name: "Mandragora".into(), store: "Steam" },
            StoreGame { dir: norm_dir(r"D:\Games\steamapps\common"), name: "x".into(), store: "Steam" },
        ];
        let hit = find(&g, r"D:\Games\steamapps\common\Mandragora\Man\Binaries\Win64\man-Win64-Shipping.exe").unwrap();
        assert_eq!(hit.name, "Mandragora");
        assert!(find(&g, r"C:\Windows\explorer.exe").is_none());
    }

    /// Manual check on a real PC: `cargo test live_stores -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_stores() {
        for g in scan() {
            println!("{:<10} {:<45} {}", g.store, g.name, g.dir);
        }
    }
}
