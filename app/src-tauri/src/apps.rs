//! Registered Applications: which program owns the foreground window, and which programs with
//! windows are running (for the "Choose a running app" picker).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RegisteredApp {
    /// Full path to the .exe
    pub path: String,
    /// Display name (window title when picked from running apps, else the file name)
    pub name: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunningApp {
    pub path: String,
    pub name: String,
    pub title: String,
}

pub fn exe_file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}

/// Install folder of a registered exe, if it is specific enough to stand for "this app"
/// (at least three levels deep, e.g. `C:\Games\Foo\`, and not a generic folder like `C:\Program Files\`).
fn install_dir(path: &str) -> Option<String> {
    let p = path.replace('/', "\\").to_lowercase();
    let dir = &p[..p.rfind('\\')? + 1];
    let depth = dir.trim_end_matches('\\').split('\\').count(); // "c:" counts as 1
    const TOO_GENERIC: [&str; 4] = ["program files", "program files (x86)", "windows", "users"];
    let last = dir.trim_end_matches('\\').rsplit('\\').next().unwrap_or("");
    if depth < 3 || (depth == 2 && TOO_GENERIC.contains(&last)) {
        return None;
    }
    Some(dir.to_string())
}

/// Does `exe` (full path of the foreground program) match an enabled registered app?
/// * same path, or
/// * same file name (a game that moved drives), or
/// * inside the registered program's install folder: launchers such as Unreal Engine's
///   `Game.exe` run the real game from `Game\Binaries\Win64\Game-Win64-Shipping.exe`.
pub fn matches(apps: &[RegisteredApp], exe: &str) -> bool {
    let exe_l = exe.replace('/', "\\").to_lowercase();
    let name = exe_file_name(exe);
    apps.iter().filter(|a| a.enabled).any(|a| {
        a.path.to_lowercase() == exe_l
            || exe_file_name(&a.path) == name
            || install_dir(&a.path).is_some_and(|d| exe_l.starts_with(&d))
    })
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{CloseHandle, HWND};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    pub fn exe_of_pid(pid: u32) -> Option<String> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(h);
            (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    pub fn pid_of(hwnd: HWND) -> u32 {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        pid
    }

    /// (pid, exe path) of the program owning the foreground window.
    pub fn foreground() -> Option<(u32, String)> {
        let h = unsafe { GetForegroundWindow() };
        if h.is_null() {
            return None;
        }
        let pid = pid_of(h);
        exe_of_pid(pid).map(|e| (pid, e))
    }

    fn title(h: HWND) -> String {
        let mut buf = [0u16; 512];
        let n = unsafe { GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    struct Collect {
        own_pid: u32,
        out: Vec<super::RunningApp>,
    }

    unsafe extern "system" fn enum_cb(h: HWND, lparam: isize) -> i32 {
        let c = &mut *(lparam as *mut Collect);
        if IsWindowVisible(h) == 0 || !GetWindow(h, GW_OWNER).is_null() {
            return 1;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        let t = title(h);
        if t.trim().is_empty() {
            return 1;
        }
        let pid = pid_of(h);
        if pid == c.own_pid {
            return 1;
        }
        if let Some(path) = exe_of_pid(pid) {
            let lower = path.to_lowercase();
            // shell / system windows nobody wants to register
            if lower.contains(":\\windows\\") || lower.contains("\\windowsapps\\microsoft.windows") {
                return 1;
            }
            if !c.out.iter().any(|a| a.path.eq_ignore_ascii_case(&path)) {
                let name = super::friendly_name(&path);
                c.out.push(super::RunningApp { path, name, title: t });
            }
        }
        1
    }

    pub fn running() -> Vec<super::RunningApp> {
        let mut c = Collect { own_pid: std::process::id(), out: Vec::new() };
        unsafe { EnumWindows(Some(enum_cb), &mut c as *mut Collect as isize) };
        c.out.sort_by_key(|a| a.name.to_lowercase());
        c.out
    }
}

/// "C:\Games\Hades II\Hades2.exe" -> "Hades2"
pub fn friendly_name(path: &str) -> String {
    let f = path.rsplit(['\\', '/']).next().unwrap_or(path);
    f.strip_suffix(".exe").or_else(|| f.strip_suffix(".EXE")).unwrap_or(f).to_string()
}

#[cfg(windows)]
pub fn foreground() -> Option<(u32, String)> {
    win::foreground()
}
#[cfg(not(windows))]
pub fn foreground() -> Option<(u32, String)> {
    None
}

#[cfg(windows)]
pub fn running() -> Vec<RunningApp> {
    win::running()
}
#[cfg(not(windows))]
pub fn running() -> Vec<RunningApp> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matching() {
        let apps = vec![
            RegisteredApp { path: r"D:\Games\Foo\Foo.exe".into(), name: "Foo".into(), enabled: true },
            RegisteredApp { path: r"C:\Bar\bar.exe".into(), name: "Bar".into(), enabled: false },
        ];
        assert!(matches(&apps, r"d:\games\foo\FOO.exe"));
        assert!(matches(&apps, r"E:\Moved\Foo.exe"), "file name fallback");
        assert!(!matches(&apps, r"C:\Bar\bar.exe"), "disabled");
        assert!(!matches(&apps, r"C:\Other\other.exe"));

        // Unreal Engine launcher pattern (Mandragora)
        let mandragora = vec![RegisteredApp {
            path: r"C:\Program Files (x86)\Steam\steamapps\common\Mandragora\man.exe".into(),
            name: "man".into(),
            enabled: true,
        }];
        assert!(matches(
            &mandragora,
            r"C:\Program Files (x86)\Steam\steamapps\common\Mandragora\Man\Binaries\Win64\man-Win64-Shipping.exe"
        ));
        assert!(!matches(&mandragora, r"C:\Program Files (x86)\Steam\steamapps\common\OtherGame\other.exe"));

        // too-generic / too-shallow folders never claim everything inside them
        let generic = vec![RegisteredApp { path: r"C:\Program Files\tool.exe".into(), name: "t".into(), enabled: true }];
        assert!(!matches(&generic, r"C:\Program Files\Mozilla Firefox\firefox.exe"));
        let shallow = vec![RegisteredApp { path: r"D:\game.exe".into(), name: "g".into(), enabled: true }];
        assert!(!matches(&shallow, r"D:\Other\x.exe"));
    }
}

#[cfg(test)]
mod live {
    /// Manual check on a real desktop: `cargo test live_listing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_listing() {
        println!("foreground: {:?}", super::foreground());
        for a in super::running() {
            println!("{:<24} {}", a.name, a.path);
        }
    }
}

#[cfg(windows)]
pub fn exe_of_pid(pid: u32) -> Option<String> {
    win::exe_of_pid(pid)
}
#[cfg(not(windows))]
pub fn exe_of_pid(_pid: u32) -> Option<String> {
    None
}

/// Programs that are never games, so we never ask IGDB about them (its executable data has
/// false matches such as explorer.exe -> "Kingdom of Explorers", javaw.exe -> a Java game).
const NOT_GAMES: &[&str] = &[
    "explorer.exe", "javaw.exe", "java.exe", "python.exe", "pythonw.exe", "cmd.exe", "powershell.exe", "pwsh.exe",
    "windowsterminal.exe", "conhost.exe", "code.exe", "devenv.exe", "notepad.exe", "notepad++.exe",
    "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe",
    "discord.exe", "element.exe", "slack.exe", "teams.exe", "ms-teams.exe", "telegram.exe", "signal.exe", "zoom.exe",
    "steam.exe", "steamwebhelper.exe", "epicgameslauncher.exe", "galaxyclient.exe", "battle.net.exe", "eadesktop.exe",
    "upc.exe", "ubisoftconnect.exe", "xboxpcapp.exe", "gamebar.exe", "obs64.exe", "spotify.exe", "vlc.exe",
    "claude.exe", "electron.exe", "qbittorrent.exe", "plexamp.exe", "winword.exe", "excel.exe", "powerpnt.exe",
    "outlook.exe", "onenote.exe", "acrobat.exe", "acrord32.exe", "mspaint.exe", "snippingtool.exe", "taskmgr.exe",
    "matrix-overlay.exe",
];

/// The file name to ask IGDB about for this program, or None if it shouldn't be asked about.
/// Unreal Engine games run from `Name-Win64-Shipping.exe`, but IGDB knows the launcher `Name.exe`.
pub fn igdb_query_name(path: &str) -> Option<String> {
    let lower = path.replace('/', "\\").to_lowercase();
    if lower.contains(r":\windows\") || lower.contains(r"\windowsapps\microsoft.") {
        return None;
    }
    let name = exe_file_name(&lower);
    if NOT_GAMES.contains(&name.as_str()) {
        return None;
    }
    for suffix in ["-win64-shipping.exe", "-wingdk-shipping.exe", "-win32-shipping.exe"] {
        if let Some(base) = name.strip_suffix(suffix) {
            return Some(format!("{base}.exe"));
        }
    }
    Some(name)
}

#[cfg(test)]
mod igdb_names {
    #[test]
    fn query_names() {
        use super::igdb_query_name as q;
        assert_eq!(q(r"C:\Windows\explorer.exe"), None);
        assert_eq!(q(r"C:\Program Files\Element\Element.exe"), None);
        assert_eq!(q(r"D:\x\Man\Binaries\Win64\man-Win64-Shipping.exe").as_deref(), Some("man.exe"));
        assert_eq!(q(r"D:\Games\Hades II\Hades2.exe").as_deref(), Some("hades2.exe"));
    }
}
