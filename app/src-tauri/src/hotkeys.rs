//! Global hotkeys via Windows low-level keyboard + mouse hooks (WH_KEYBOARD_LL / WH_MOUSE_LL).
//!
//! * Bindings are whatever the user records: any key with optional Ctrl/Alt/Shift/Win, a lone
//!   modifier (e.g. Right Ctrl), or any mouse button (Mouse 3/4/5; Left/Right only with a modifier).
//! * Hotkeys never swallow input: the game still sees the key press.
//! * While recording, input is swallowed so the key doesn't also act on the focused app.
//!
//! The hook callbacks must return quickly (Windows silently drops hooks that take ~1 s), so they
//! only update a small state struct and push events into a channel.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tokio::sync::mpsc::UnboundedSender;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    ToggleMute,
    ToggleEdit,
}

impl Action {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "toggle_mute" => Some(Self::ToggleMute),
            "toggle_edit" => Some(Self::ToggleEdit),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputKind {
    Key,
    Mouse,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub input: InputKind,
    /// Virtual-key code (keyboard) or button number 1-5 (mouse: L, R, M, X1, X2)
    pub code: u32,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Human-readable, e.g. "Ctrl + Shift + M", "Mouse 5"
    pub label: String,
}

impl Binding {
    /// Shift + ` (backtick / tilde key)
    pub fn default_edit() -> Self {
        Binding { input: InputKind::Key, code: 0xC0, ctrl: false, alt: false, shift: true, win: false, label: "Shift + `".into() }
    }
}

#[derive(Debug, Clone)]
pub enum HotkeyEvent {
    Triggered(Action),
    Recorded(Action, Binding),
    RecordCancelled(Action),
    /// A mouse button went down over a window of another program (only while `watch_outside_clicks`).
    ClickedOutside,
}

/// While true, any mouse click on another program's window sends `HotkeyEvent::ClickedOutside`
/// (used to finish moving the overlay). The click itself still goes through.
static WATCH_OUTSIDE: AtomicBool = AtomicBool::new(false);

pub fn watch_outside_clicks(on: bool) {
    WATCH_OUTSIDE.store(on, Ordering::SeqCst);
}

#[cfg(windows)]
fn clicked_outside() {
    let s = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    send(&s, HotkeyEvent::ClickedOutside);
}

#[derive(Default, Clone, Copy)]
struct Mods {
    lctrl: bool,
    rctrl: bool,
    lalt: bool,
    ralt: bool,
    lshift: bool,
    rshift: bool,
    lwin: bool,
    rwin: bool,
}
impl Mods {
    fn ctrl(&self) -> bool { self.lctrl || self.rctrl }
    fn alt(&self) -> bool { self.lalt || self.ralt }
    fn shift(&self) -> bool { self.lshift || self.rshift }
    fn win(&self) -> bool { self.lwin || self.rwin }
    fn any(&self) -> bool { self.ctrl() || self.alt() || self.shift() || self.win() }
}

struct Shared {
    bindings: Vec<(Action, Binding)>,
    recording: Option<Action>,
    tx: Option<UnboundedSender<HotkeyEvent>>,
    mods: Mods,
    down: Vec<u32>,
    /// modifier pressed during recording with nothing else yet (vk, scan, flags)
    pending_mod: Option<(u32, u32, u32)>,
    /// mouse button whose release we must also swallow (pressed while recording)
    swallow_up: Option<u32>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    bindings: Vec::new(),
    recording: None,
    tx: None,
    mods: Mods { lctrl: false, rctrl: false, lalt: false, ralt: false, lshift: false, rshift: false, lwin: false, rwin: false },
    down: Vec::new(),
    pending_mod: None,
    swallow_up: None,
});

pub fn set_bindings(b: Vec<(Action, Binding)>) {
    SHARED.lock().unwrap().bindings = b;
}

pub fn start_recording(a: Action) {
    let mut s = SHARED.lock().unwrap();
    s.recording = Some(a);
    s.pending_mod = None;
}

pub fn cancel_recording() {
    let mut s = SHARED.lock().unwrap();
    if let Some(a) = s.recording.take() {
        if let Some(tx) = &s.tx {
            let _ = tx.send(HotkeyEvent::RecordCancelled(a));
        }
    }
}

/// A binding captured by the Settings window itself. Windows does not deliver input to our
/// low-level hooks while one of our own windows is in the foreground, so when the user records a
/// hotkey with Settings focused, the page captures the key/button and hands it over here.
/// Ends hook-side recording (if still active) and returns the finished binding.
pub fn finish_recording_from_ui(input: InputKind, code: u32, ctrl: bool, alt: bool, shift: bool, win: bool) -> Binding {
    {
        let mut s = SHARED.lock().unwrap();
        s.recording = None;
        s.pending_mod = None;
    }
    let name = match input {
        InputKind::Key => key_name_from_vk(code),
        InputKind::Mouse => mouse_name(code),
    };
    Binding { input, code, ctrl, alt, shift, win, label: format!("{}{}", mod_prefix(ctrl, alt, shift, win), name) }
}

#[cfg(windows)]
fn key_name_from_vk(vk: u32) -> String {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MapVirtualKeyW, MAPVK_VK_TO_VSC_EX};
    let sc = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX) };
    let ext = matches!(sc & 0xFF00, 0xE000 | 0xE100);
    key_name(vk, sc & 0xFF, if ext { 1 } else { 0 })
}
#[cfg(not(windows))]
fn key_name_from_vk(vk: u32) -> String {
    crate::i18n::tr_with("key.unknown", &[("code", &format!("{vk:#04X}"))])
}

// ---- virtual-key constants (avoid depending on exact windows-sys type aliases) ----
const VK_SHIFT: u32 = 0x10;
const VK_CONTROL: u32 = 0x11;
const VK_MENU: u32 = 0x12;
const VK_ESCAPE: u32 = 0x1B;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;
const VK_LSHIFT: u32 = 0xA0;
const VK_RSHIFT: u32 = 0xA1;
const VK_LCONTROL: u32 = 0xA2;
const VK_RCONTROL: u32 = 0xA3;
const VK_LMENU: u32 = 0xA4;
const VK_RMENU: u32 = 0xA5;

fn is_modifier(vk: u32) -> bool {
    matches!(vk, VK_SHIFT | VK_CONTROL | VK_MENU | VK_LWIN | VK_RWIN | VK_LSHIFT | VK_RSHIFT | VK_LCONTROL | VK_RCONTROL | VK_LMENU | VK_RMENU)
}

fn set_mod(m: &mut Mods, vk: u32, down: bool) {
    match vk {
        VK_LCONTROL | VK_CONTROL => m.lctrl = down,
        VK_RCONTROL => m.rctrl = down,
        VK_LMENU | VK_MENU => m.lalt = down,
        VK_RMENU => m.ralt = down,
        VK_LSHIFT | VK_SHIFT => m.lshift = down,
        VK_RSHIFT => m.rshift = down,
        VK_LWIN => m.lwin = down,
        VK_RWIN => m.rwin = down,
        _ => {}
    }
}

/// Required modifiers must be held; extra modifiers are tolerated (so e.g. holding Shift to sprint
/// doesn't stop the mute key from working).
fn mods_ok(b: &Binding, m: &Mods) -> bool {
    (!b.ctrl || m.ctrl()) && (!b.alt || m.alt()) && (!b.shift || m.shift()) && (!b.win || m.win())
}

fn mod_prefix(ctrl: bool, alt: bool, shift: bool, win: bool) -> String {
    let mut p = String::new();
    for (on, key) in [(ctrl, "key.ctrl"), (alt, "key.alt"), (shift, "key.shift"), (win, "key.win")] {
        if on {
            p += &crate::i18n::tr(key);
            p += " + ";
        }
    }
    p
}

#[cfg(windows)]
fn key_name(vk: u32, scan: u32, flags: u32) -> String {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyNameTextW;
    let ext = (flags & 1) != 0; // LLKHF_EXTENDED
    let lparam = ((scan as i32) << 16) | if ext { 1 << 24 } else { 0 };
    let mut buf = [0u16; 64];
    let n = unsafe { GetKeyNameTextW(lparam, buf.as_mut_ptr(), buf.len() as i32) };
    let name = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
    let name = match vk {
        VK_LCONTROL => crate::i18n::tr("key.left_ctrl"),
        VK_RCONTROL => crate::i18n::tr("key.right_ctrl"),
        VK_LMENU => crate::i18n::tr("key.left_alt"),
        VK_RMENU => crate::i18n::tr("key.right_alt"),
        VK_LSHIFT => crate::i18n::tr("key.left_shift"),
        VK_RSHIFT => crate::i18n::tr("key.right_shift"),
        VK_LWIN => crate::i18n::tr("key.left_win"),
        VK_RWIN => crate::i18n::tr("key.right_win"),
        // other key names come from Windows itself, already in the user's keyboard language
        _ => name,
    };
    if name.is_empty() { crate::i18n::tr_with("key.unknown", &[("code", &format!("{vk:#04X}"))]) } else { name }
}

fn mouse_name(b: u32) -> String {
    match b {
        1 => crate::i18n::tr("mouse.left"),
        2 => crate::i18n::tr("mouse.right"),
        3 => crate::i18n::tr("mouse.middle"),
        n => crate::i18n::tr_with("mouse.button", &[("n", &n.to_string())]),
    }
}

fn send(s: &Shared, ev: HotkeyEvent) {
    if let Some(tx) = &s.tx {
        let _ = tx.send(ev);
    }
}

/// returns true to swallow the event
#[cfg(windows)]
fn on_key(vk: u32, scan: u32, flags: u32, down: bool) -> bool {
    let mut s = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let s = &mut *s;
    if down {
        let repeat = s.down.contains(&vk);
        if !repeat {
            s.down.push(vk);
        }
        if let Some(action) = s.recording {
            if is_modifier(vk) {
                if !repeat {
                    s.pending_mod = Some((vk, scan, flags));
                }
                set_mod(&mut s.mods, vk, true);
            } else if vk == VK_ESCAPE && !s.mods.any() {
                s.recording = None;
                s.pending_mod = None;
                send(s, HotkeyEvent::RecordCancelled(action));
            } else {
                let m = s.mods;
                let b = Binding {
                    input: InputKind::Key,
                    code: vk,
                    ctrl: m.ctrl(),
                    alt: m.alt(),
                    shift: m.shift(),
                    win: m.win(),
                    label: format!("{}{}", mod_prefix(m.ctrl(), m.alt(), m.shift(), m.win()), key_name(vk, scan, flags)),
                };
                s.recording = None;
                s.pending_mod = None;
                send(s, HotkeyEvent::Recorded(action, b));
            }
            return true;
        }
        if !repeat {
            // check before adding this key to the modifier state, so a lone-modifier binding
            // (e.g. Right Ctrl) doesn't require itself
            let hits: Vec<Action> = s
                .bindings
                .iter()
                .filter(|(_, b)| b.input == InputKind::Key && b.code == vk && mods_ok(b, &s.mods))
                .map(|(a, _)| *a)
                .collect();
            for a in hits {
                send(s, HotkeyEvent::Triggered(a));
            }
        }
        if is_modifier(vk) {
            set_mod(&mut s.mods, vk, true);
        }
        false
    } else {
        s.down.retain(|&k| k != vk);
        if is_modifier(vk) {
            set_mod(&mut s.mods, vk, false);
        }
        if let Some(action) = s.recording {
            if let Some((pvk, pscan, pflags)) = s.pending_mod {
                if pvk == vk {
                    // a modifier pressed and released on its own: bind to that modifier alone
                    let m = s.mods; // other modifiers still held
                    let b = Binding {
                        input: InputKind::Key,
                        code: vk,
                        ctrl: m.ctrl(),
                        alt: m.alt(),
                        shift: m.shift(),
                        win: m.win(),
                        label: format!("{}{}", mod_prefix(m.ctrl(), m.alt(), m.shift(), m.win()), key_name(vk, pscan, pflags)),
                    };
                    s.recording = None;
                    s.pending_mod = None;
                    send(s, HotkeyEvent::Recorded(action, b));
                }
            }
            return true;
        }
        false
    }
}

#[cfg(windows)]
fn on_mouse(button: u32, down: bool) -> bool {
    let mut s = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let s = &mut *s;
    if !down {
        if s.swallow_up == Some(button) {
            s.swallow_up = None;
            return true;
        }
        return false;
    }
    if let Some(action) = s.recording {
        let m = s.mods;
        // plain left/right clicks stay usable (e.g. to press Cancel)
        if (button == 1 || button == 2) && !m.any() {
            return false;
        }
        let b = Binding {
            input: InputKind::Mouse,
            code: button,
            ctrl: m.ctrl(),
            alt: m.alt(),
            shift: m.shift(),
            win: m.win(),
            label: format!("{}{}", mod_prefix(m.ctrl(), m.alt(), m.shift(), m.win()), mouse_name(button)),
        };
        s.recording = None;
        s.pending_mod = None;
        s.swallow_up = Some(button);
        send(s, HotkeyEvent::Recorded(action, b));
        return true;
    }
    let hits: Vec<Action> = s
        .bindings
        .iter()
        .filter(|(_, b)| b.input == InputKind::Mouse && b.code == button && mods_ok(b, &s.mods))
        .map(|(a, _)| *a)
        .collect();
    for a in hits {
        send(s, HotkeyEvent::Triggered(a));
    }
    false
}

#[cfg(windows)]
mod hook {
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    pub unsafe extern "system" fn kb_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            let k = &*(lparam as *const KBDLLHOOKSTRUCT);
            let msg = wparam as u32;
            let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
            let up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
            if (down || up) && super::on_key(k.vkCode, k.scanCode, k.flags, down) {
                return 1;
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    pub unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            let msg = wparam as u32;
            // fast path: never touch shared state for movement / wheel
            if msg != WM_MOUSEMOVE && msg != WM_MOUSEWHEEL && msg != WM_MOUSEHWHEEL {
                let m = &*(lparam as *const MSLLHOOKSTRUCT);
                let ev = match msg {
                    WM_LBUTTONDOWN => Some((1, true)),
                    WM_LBUTTONUP => Some((1, false)),
                    WM_RBUTTONDOWN => Some((2, true)),
                    WM_RBUTTONUP => Some((2, false)),
                    WM_MBUTTONDOWN => Some((3, true)),
                    WM_MBUTTONUP => Some((3, false)),
                    WM_XBUTTONDOWN | WM_XBUTTONUP => {
                        let x = (m.mouseData >> 16) & 0xFFFF;
                        Some((if x == 1 { 4 } else { 5 }, msg == WM_XBUTTONDOWN))
                    }
                    _ => None,
                };
                if let Some((b, down)) = ev {
                    if down && super::WATCH_OUTSIDE.load(std::sync::atomic::Ordering::SeqCst) && !own_window_at(m.pt) {
                        super::clicked_outside();
                    }
                    if super::on_mouse(b, down) {
                        return 1;
                    }
                }
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    /// Is the window under this screen point one of ours (overlay, Settings)?
    unsafe fn own_window_at(pt: windows_sys::Win32::Foundation::POINT) -> bool {
        // the page inside our windows is drawn by WebView2's own process, so look at the
        // top-level window the point is in, not the innermost one
        let hwnd = GetAncestor(WindowFromPoint(pt), GA_ROOT);
        if hwnd.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        pid == std::process::id()
    }

    pub fn run() {
        unsafe {
            let hmod = GetModuleHandleW(std::ptr::null());
            let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_proc), hmod, 0);
            let ms = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hmod, 0);
            if kb.is_null() || ms.is_null() {
                eprintln!("failed to install input hooks (kb={kb:?} mouse={ms:?})");
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

/// Start the hook thread. Events arrive on `tx`.
pub fn start(tx: UnboundedSender<HotkeyEvent>) {
    SHARED.lock().unwrap().tx = Some(tx);
    #[cfg(windows)]
    std::thread::Builder::new()
        .name("input-hooks".into())
        .spawn(hook::run)
        .expect("spawn hook thread");
}
