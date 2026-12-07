//! The overlay window: transparent, borderless, always on top, click-through, never takes focus.

use crate::settings::Settings;
use tauri::{AppHandle, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// Every webview in the app shares one WebView2 environment, so all windows must use identical args.
/// (Tauri's defaults + allow the click sound to play without a prior user gesture.)
pub const BROWSER_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required";

pub fn create(app: &AppHandle, s: &Settings) -> tauri::Result<WebviewWindow> {
    let w = WebviewWindowBuilder::new(app, "overlay", WebviewUrl::App("overlay.html".into()))
        .title("Matrix Overlay")
        .transparent(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .focused(false)
        .visible(false)
        .inner_size(260.0, 120.0)
        .additional_browser_args(BROWSER_ARGS)
        .build()?;
    let pos = match (s.overlay_x, s.overlay_y) {
        (Some(x), Some(y)) => PhysicalPosition::new(x, y),
        _ => PhysicalPosition::new(24, 24),
    };
    w.set_position(pos)?;
    set_click_through(&w, true);
    Ok(w)
}

pub fn set_click_through(w: &WebviewWindow, on: bool) {
    let _ = w.set_ignore_cursor_events(on);
    // tao rewrites the extended style when it changes click-through, so re-apply ours afterwards
    no_activate(w);
}

#[cfg(windows)]
fn no_activate(w: &WebviewWindow) {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    if let Ok(h) = w.hwnd() {
        let h = h.0 as windows_sys::Win32::Foundation::HWND;
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize);
        }
    }
}
#[cfg(not(windows))]
fn no_activate(_w: &WebviewWindow) {}

/// Show without stealing focus from the game, and (re)assert topmost.
pub fn show(w: &WebviewWindow) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        if let Ok(h) = w.hwnd() {
            let h = h.0 as windows_sys::Win32::Foundation::HWND;
            unsafe {
                if IsWindowVisible(h) == 0 {
                    ShowWindow(h, SW_SHOWNOACTIVATE);
                }
                SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            return;
        }
    }
    let _ = w.show();
}

/// Put an (already visible) window above all normal windows without activating it: briefly
/// topmost, then normal again. Used when Settings needs the user's attention.
pub fn bring_to_front(w: &WebviewWindow) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        if let Ok(h) = w.hwnd() {
            let h = h.0 as windows_sys::Win32::Foundation::HWND;
            let f = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            unsafe {
                if IsWindowVisible(h) != 0 {
                    SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, f);
                    SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, f);
                }
            }
        }
    }
    #[cfg(not(windows))]
    let _ = w;
}

/// Re-assert topmost without ever showing the window (safe to call while it is hidden).
pub fn keep_on_top(w: &WebviewWindow) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        if let Ok(h) = w.hwnd() {
            let h = h.0 as windows_sys::Win32::Foundation::HWND;
            unsafe {
                if IsWindowVisible(h) != 0 {
                    SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    }
    #[cfg(not(windows))]
    let _ = w;
}

/// Diagnostics: the program owning the first visible window that is above us in z-order and
/// overlaps our rectangle (None = nothing covers the overlay).
#[cfg(windows)]
pub fn covered_by(w: &WebviewWindow) -> Option<String> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let h = w.hwnd().ok()?.0 as windows_sys::Win32::Foundation::HWND;
    unsafe {
        let mut ours: RECT = std::mem::zeroed();
        GetWindowRect(h, &mut ours);
        let mut cur = GetWindow(h, GW_HWNDPREV);
        while !cur.is_null() {
            if IsWindowVisible(cur) != 0 {
                let mut r: RECT = std::mem::zeroed();
                GetWindowRect(cur, &mut r);
                let overlap = r.left < ours.right && r.right > ours.left && r.top < ours.bottom && r.bottom > ours.top;
                if overlap {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(cur, &mut pid);
                    if pid != std::process::id() {
                        let topmost = GetWindowLongPtrW(cur, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
                        let name = crate::apps::exe_of_pid(pid).map(|e| crate::apps::exe_file_name(&e)).unwrap_or(format!("pid {pid}"));
                        return Some(format!("{name}{}", if topmost { " (always-on-top)" } else { "" }));
                    }
                }
            }
            cur = GetWindow(cur, GW_HWNDPREV);
        }
    }
    None
}
#[cfg(not(windows))]
pub fn covered_by(_w: &WebviewWindow) -> Option<String> {
    None
}

pub fn is_visible(w: &WebviewWindow) -> bool {
    #[cfg(windows)]
    if let Ok(h) = w.hwnd() {
        return unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(h.0 as _) } != 0;
    }
    w.is_visible().unwrap_or(false)
}

/// Hide any of our windows with Win32 (overlay and Settings). Same call family we show with. Tauri's hide() keeps its own idea of
/// visibility, which never saw our ShowWindow, so it could skip the hide and leave us on screen.
pub fn hide(w: &WebviewWindow) {
    #[cfg(windows)]
    if let Ok(h) = w.hwnd() {
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(h.0 as _, windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE) };
        return;
    }
    let _ = w.hide();
}
