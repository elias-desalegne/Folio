use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use super::crypto::now_ms;
use super::types::PhoneNotification;

pub(crate) const NOTIF_OVERLAY_WIDTH: f64 = 396.0;
pub(crate) const DRAWER_MARGIN: f64 = 12.0;

pub(crate) const NOTIF_TOAST_WIDTH: f64 = 480.0;
pub(crate) const NOTIF_TOAST_DEFAULT_HEIGHT: f64 = 96.0;

static LAST_OVERLAY_SHOWN_MS: AtomicU64 = AtomicU64::new(0);

#[cfg(target_os = "windows")]
fn configure_shell_overlay_hwnd(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_EX_TOOLWINDOW,
        WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
    };

    if let Ok(raw) = win.hwnd() {
        let hwnd = HWND(raw.0 as _);
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let next_style = style & !((WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0) as isize);
            let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, next_style);

            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let next_ex_style = ex_style | (WS_EX_TOOLWINDOW.0 as isize);
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex_style);

            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

#[cfg(target_os = "windows")]
fn configure_toast_island_hwnd(win: &tauri::WebviewWindow) {
    configure_shell_overlay_hwnd(win);

    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_DONOTROUND,
    };

    const DWMWA_COLOR_NONE: u32 = 0xFFFFFFFE;

    if let Ok(raw) = win.hwnd() {
        let hwnd = HWND(raw.0 as _);
        unsafe {
            let corner_pref = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner_pref as *const _ as *const _,
                std::mem::size_of_val(&corner_pref) as u32,
            );
            let border_none = DWMWA_COLOR_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &border_none as *const _ as *const _,
                std::mem::size_of_val(&border_none) as u32,
            );
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn configure_toast_island_hwnd(_win: &tauri::WebviewWindow) {}

#[cfg(not(target_os = "windows"))]
fn configure_shell_overlay_hwnd(_win: &tauri::WebviewWindow) {}

/// Computes `(x, y, width, height)` for the Full-Height Right-Edge Glass Drawer within a monitor work area.
pub(crate) fn compute_drawer_geometry(
    wa_left: f64,
    wa_top: f64,
    wa_width: f64,
    wa_height: f64,
) -> (f64, f64, f64, f64) {
    let width = NOTIF_OVERLAY_WIDTH;
    let height = (wa_height - DRAWER_MARGIN * 2.0).max(420.0).floor();
    let x = (wa_left + wa_width - width - DRAWER_MARGIN).max(wa_left + DRAWER_MARGIN);
    let y = wa_top + DRAWER_MARGIN;
    (x, y, width, height)
}

/// Computes `(x, y)` for the Top-Center Dynamic Island pill within a monitor work area.
pub(crate) fn compute_island_position(
    wa_left: f64,
    wa_top: f64,
    wa_width: f64,
    width: f64,
) -> (f64, f64) {
    let x = wa_left + ((wa_width - width) / 2.0).max(DRAWER_MARGIN);
    let y = wa_top + DRAWER_MARGIN;
    (x, y)
}

fn position_notif_drawer(win: &tauri::WebviewWindow) {
    if let Ok(Some(monitor)) = win.primary_monitor() {
        let scale = monitor.scale_factor();
        let wa = monitor.work_area();
        let wa_left = (wa.position.x as f64) / scale;
        let wa_top = (wa.position.y as f64) / scale;
        let wa_width = (wa.size.width as f64) / scale;
        let wa_height = (wa.size.height as f64) / scale;
        let (x, y, w, h) = compute_drawer_geometry(wa_left, wa_top, wa_width, wa_height);
        let _ = win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(w, h)));
        let _ = win.set_position(tauri::Position::Logical(tauri::LogicalPosition::new(x, y)));
    }
}

fn position_notif_island(win: &tauri::WebviewWindow, width: f64) {
    if let Ok(Some(monitor)) = win.primary_monitor() {
        let scale = monitor.scale_factor();
        let wa = monitor.work_area();
        let wa_left = (wa.position.x as f64) / scale;
        let wa_top = (wa.position.y as f64) / scale;
        let wa_width = (wa.size.width as f64) / scale;
        let (x, y) = compute_island_position(wa_left, wa_top, wa_width, width);
        let _ = win.set_position(tauri::Position::Logical(tauri::LogicalPosition::new(x, y)));
    }
}

pub fn show_or_focus_notif_overlay(
    app: &AppHandle,
    focus_key: Option<(String, bool)>,
    toggle_if_visible: bool,
) {
    if let Some(win) = app.get_webview_window("notif-overlay") {
        if toggle_if_visible && win.is_visible().unwrap_or(false) {
            let _ = win.hide();
            return;
        }
        // Hide live toast pill if user opens the full drawer
        if let Some(toast) = app.get_webview_window("notif-toast") {
            let _ = toast.hide();
        }
        configure_shell_overlay_hwnd(&win);
        position_notif_drawer(&win);
        LAST_OVERLAY_SHOWN_MS.store(now_ms(), Ordering::Relaxed);
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        let _ = app.emit("folio-drawer-opened", serde_json::json!({}));
        if let Some((key, reply)) = focus_key {
            let _ = app.emit(
                "folio-open-notification",
                serde_json::json!({ "key": key, "reply": reply }),
            );
        }
        return;
    }

    if let Some(toast) = app.get_webview_window("notif-toast") {
        let _ = toast.hide();
    }

    if let Ok(win) = WebviewWindowBuilder::new(
        app,
        "notif-overlay",
        WebviewUrl::App("index.html?overlay=notif".into()),
    )
    .title("Folio Notifications")
    .inner_size(NOTIF_OVERLAY_WIDTH, 760.0)
    .resizable(false)
    .minimizable(false)
    .maximizable(false)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible(false)
    .build()
    {
        #[cfg(target_os = "windows")]
        {
            let _ = window_vibrancy::apply_acrylic(&win, Some((10, 14, 22, 165)));
        }
        configure_shell_overlay_hwnd(&win);
        position_notif_drawer(&win);

        // True OS drawer behavior: auto-hide on click-outside and never allow minimizing
        let win_clone = win.clone();
        win.on_window_event(move |event| match event {
            WindowEvent::Focused(false) => {
                let opened_ago = now_ms().saturating_sub(LAST_OVERLAY_SHOWN_MS.load(Ordering::Relaxed));
                if opened_ago > 350 {
                    let _ = win_clone.hide();
                }
            }
            WindowEvent::Resized(_) => {
                if win_clone.is_minimized().unwrap_or(false) {
                    let _ = win_clone.unminimize();
                    let _ = win_clone.hide();
                }
            }
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = win_clone.hide();
            }
            _ => {}
        });

        LAST_OVERLAY_SHOWN_MS.store(now_ms(), Ordering::Relaxed);
        let _ = win.show();
        let _ = win.set_focus();
        if let Some((key, reply)) = focus_key {
            let app_clone = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(220));
                let _ = app_clone.emit(
                    "folio-open-notification",
                    serde_json::json!({ "key": key, "reply": reply }),
                );
            });
        }
    }
}

#[tauri::command]
pub fn open_notif_overlay(app: AppHandle) {
    show_or_focus_notif_overlay(&app, None, false);
}

#[tauri::command]
pub fn toggle_notif_overlay(app: AppHandle) {
    show_or_focus_notif_overlay(&app, None, true);
}

#[tauri::command]
pub fn resize_notif_overlay(app: AppHandle, _height: f64) {
    if let Some(win) = app.get_webview_window("notif-overlay") {
        position_notif_drawer(&win);
    }
}

#[tauri::command]
pub fn hide_notif_overlay(app: AppHandle) {
    if let Some(win) = app.get_webview_window("notif-overlay") {
        let _ = win.hide();
    }
}

pub fn show_notif_toast(app: &AppHandle, notif: &PhoneNotification) {
    if let Some(center) = app.get_webview_window("notif-overlay") {
        if center.is_visible().unwrap_or(false) {
            return;
        }
    }

    if let Some(win) = app.get_webview_window("notif-toast") {
        configure_toast_island_hwnd(&win);
        position_notif_island(&win, NOTIF_TOAST_WIDTH);
        let _ = win.unminimize();
        let _ = win.show();
        let _ = app.emit("folio-toast-notification", notif);
        return;
    }

    if let Ok(win) = WebviewWindowBuilder::new(
        app,
        "notif-toast",
        WebviewUrl::App("index.html?overlay=toast".into()),
    )
    .title("Folio Notification")
    .inner_size(NOTIF_TOAST_WIDTH, NOTIF_TOAST_DEFAULT_HEIGHT)
    .resizable(false)
    .minimizable(false)
    .maximizable(false)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .focused(false)
    .visible(false)
    .build()
    {
        configure_toast_island_hwnd(&win);
        position_notif_island(&win, NOTIF_TOAST_WIDTH);

        let win_clone = win.clone();
        win.on_window_event(move |event| match event {
            WindowEvent::Resized(_) => {
                if win_clone.is_minimized().unwrap_or(false) {
                    let _ = win_clone.unminimize();
                    let _ = win_clone.hide();
                }
            }
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = win_clone.hide();
            }
            _ => {}
        });

        let _ = win.show();
        let app_clone = app.clone();
        let notif_clone = notif.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(240));
            let _ = app_clone.emit("folio-toast-notification", &notif_clone);
        });
    }
}

#[tauri::command]
pub fn resize_notif_toast(app: AppHandle, height: f64) {
    if let Some(win) = app.get_webview_window("notif-toast") {
        let clamped_h = height.clamp(56.0, 420.0).ceil();
        let _ = win.set_size(tauri::Size::Logical(tauri::LogicalSize::new(
            NOTIF_TOAST_WIDTH,
            clamped_h,
        )));
        position_notif_island(&win, NOTIF_TOAST_WIDTH);
    }
}

#[tauri::command]
pub fn hide_notif_toast(app: AppHandle) {
    if let Some(win) = app.get_webview_window("notif-toast") {
        let _ = win.hide();
    }
}

pub fn start_global_notif_hotkey_listener(app: AppHandle) {
    #[cfg(target_os = "windows")]
    {
        std::thread::spawn(move || {
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
            };
            use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

            const HOTKEY_ID: i32 = 0x464E; // 'FN'
            const VK_N: u32 = 0x4E;
            unsafe {
                if RegisterHotKey(
                    None,
                    HOTKEY_ID,
                    MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                    VK_N,
                )
                .is_err()
                {
                    return;
                }
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == HOTKEY_ID {
                        show_or_focus_notif_overlay(&app, None, true);
                    }
                }
                let _ = UnregisterHotKey(None, HOTKEY_ID);
            }
        });
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = app;
    }
}
