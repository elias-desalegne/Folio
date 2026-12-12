use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

use super::crypto::run_hidden_command;
use super::media_proxy::{parse_query_params, url_encode};
use super::overlay_windows::show_or_focus_notif_overlay;
use super::types::{NotificationPrefs, NotificationSnapshot, PhoneNotification, FOLIO_AUMID};
use super::{engine, set_window_visible, PhoneEngine};

pub fn init_windows_app_identity() {
    #[cfg(target_os = "windows")]
    {
        unsafe {
            let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(
                windows::core::w!("com.folio.filemanager"),
            );
        }
    }
}

pub(crate) fn ensure_windows_toast_and_protocol_registered(base_dir: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = fs::create_dir_all(base_dir);
        let icon_path = base_dir.join("folio-app-icon.png");
        if !icon_path.exists() {
            let _ = fs::write(&icon_path, include_bytes!("../../icons/icon.png"));
        }
        let icon_str = icon_path.to_string_lossy().to_string();
        let exe_str = std::env::current_exe()
            .ok()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();

        std::thread::spawn(move || {
            let aumid_key = format!(r"HKCU\Software\Classes\AppUserModelId\{}", FOLIO_AUMID);
            let _ = run_hidden_command(
                "reg.exe",
                &["add", &aumid_key, "/v", "DisplayName", "/t", "REG_SZ", "/d", "Folio", "/f"],
            );
            let _ = run_hidden_command(
                "reg.exe",
                &["add", &aumid_key, "/v", "IconUri", "/t", "REG_SZ", "/d", &icon_str, "/f"],
            );
            let _ = run_hidden_command(
                "reg.exe",
                &["add", &aumid_key, "/v", "IconBackgroundColor", "/t", "REG_SZ", "/d", "00000000", "/f"],
            );

            if !exe_str.is_empty() {
                let _ = run_hidden_command(
                    "reg.exe",
                    &["add", r"HKCU\Software\Classes\folio", "/ve", "/t", "REG_SZ", "/d", "URL:Folio Protocol", "/f"],
                );
                let _ = run_hidden_command(
                    "reg.exe",
                    &["add", r"HKCU\Software\Classes\folio", "/v", "URL Protocol", "/t", "REG_SZ", "/d", "", "/f"],
                );
                let cmd_val = format!("\"{}\" \"%1\"", exe_str);
                let _ = run_hidden_command(
                    "reg.exe",
                    &[
                        "add",
                        r"HKCU\Software\Classes\folio\shell\open\command",
                        "/ve",
                        "/t",
                        "REG_SZ",
                        "/d",
                        &cmd_val,
                        "/f",
                    ],
                );
            }
        });
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = base_dir;
    }
}

pub fn handle_folio_protocol_uri(app: &AppHandle, raw_uri: &str) -> bool {
    let trimmed = raw_uri.trim().trim_matches('"');
    let Some(rest) = trimmed.strip_prefix("folio://") else {
        return false;
    };
    let (action_raw, query) = rest.split_once('?').unwrap_or((rest, ""));
    let action = action_raw.trim_matches('/');
    let params = parse_query_params(query);

    match action {
        "notif/copy-otp" => {
            if let Some(code) = params.get("code") {
                if !code.is_empty() {
                    let _ = set_clipboard_text(code);
                }
            }
            true
        }
        "notif/open-url" => {
            if let Some(url) = params.get("url") {
                if url.starts_with("http://") || url.starts_with("https://") {
                    let _ = open::that(url);
                }
            }
            true
        }
        "notif/dismiss" => {
            if let Some(key) = params.get("key").cloned() {
                std::thread::spawn(move || {
                    let eng = engine();
                    let mut pkg = String::new();
                    if let Ok(mut list) = eng.notifications.lock() {
                        if let Some(item) = list.iter_mut().find(|n| n.key == key) {
                            item.dismissed = true;
                            pkg = item.package_name.clone();
                        }
                    }
                    if !pkg.is_empty() {
                        remove_windows_phone_notification_toast(&key, &pkg);
                    }
                    if let Ok(g) = eng.app_handle.lock() {
                        if let Some(ref a) = *g {
                            let _ = a.emit(
                                "phone-notification-removed",
                                serde_json::json!({ "key": key }),
                            );
                        }
                    }
                    if let Ok(body_bytes) = serde_json::to_vec(&serde_json::json!({ "key": key })) {
                        let _ = eng.signed_request("POST", "/api/v1/notifications/dismiss", &body_bytes, true);
                    }
                });
            }
            true
        }
        "open-from-phone" => {
            let dest = dirs::download_dir()
                .unwrap_or_else(|| PathBuf::from("C:\\"))
                .join("From Phone");
            let _ = fs::create_dir_all(&dest);
            if let Some(win) = app.get_webview_window("main") {
                crate::system::power::set_background_efficiency_mode(false);
                set_window_visible(true);
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
                let _ = app.emit("open-path", dest.to_string_lossy().to_string());
            } else {
                let _ = open::that(&dest);
            }
            true
        }
        "notif/reply" | "notif/open" => {
            let key = params.get("key").cloned().unwrap_or_default();
            let reply = action == "notif/reply";
            show_or_focus_notif_overlay(app, Some((key, reply)), false);
            true
        }
        _ => false,
    }
}

#[cfg(target_os = "windows")]
fn escape_toast_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(target_os = "windows")]
fn toast_tag_and_group(key: &str, pkg: &str) -> (String, String) {
    let mut h1 = Sha256::new();
    h1.update(key.as_bytes());
    let tag = format!("f_{}", &hex::encode(h1.finalize())[0..14]);
    let mut h2 = Sha256::new();
    h2.update(pkg.as_bytes());
    let grp = format!("g_{}", &hex::encode(h2.finalize())[0..14]);
    (tag, grp)
}

#[cfg(target_os = "windows")]
fn handle_toast_activated_args(args_str: &str, reply_text: Option<String>) {
    let params = parse_query_params(args_str);
    if params.get("action").map(|s| s.as_str()) != Some("reply") {
        return;
    }
    let Some(key) = params.get("key").cloned() else {
        return;
    };
    let text = reply_text.unwrap_or_default();
    if text.trim().is_empty() {
        return;
    }
    let action_index = params
        .get("idx")
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(0);
    let source = params
        .get("src")
        .cloned()
        .unwrap_or_else(|| "standard".to_string());

    std::thread::spawn(move || {
        let eng = engine();
        let body = serde_json::json!({
            "key": key,
            "actionIndex": action_index,
            "source": source,
            "replyText": text,
        });
        if let Ok(body_bytes) = serde_json::to_vec(&body) {
            let _ = eng.signed_request("POST", "/api/v1/notifications/action", &body_bytes, true);
        }
    });
}

#[cfg(target_os = "windows")]
fn show_native_winrt_toast(
    xml_str: &str,
    tag: Option<&str>,
    group: Option<&str>,
    suppress_popup: bool,
) {
    use windows::core::{IInspectable, Interface, HSTRING};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::{IPropertyValue, TypedEventHandler};
    use windows::UI::Notifications::{
        ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
    };

    let Ok(doc) = XmlDocument::new() else {
        return;
    };
    if doc.LoadXml(&HSTRING::from(xml_str)).is_err() {
        return;
    }
    let Ok(toast) = ToastNotification::CreateToastNotification(&doc) else {
        return;
    };
    if suppress_popup {
        let _ = toast.SetSuppressPopup(true);
    }
    if let Some(t) = tag {
        let _ = toast.SetTag(&HSTRING::from(t));
    }
    if let Some(g) = group {
        let _ = toast.SetGroup(&HSTRING::from(g));
    }
    let handler = TypedEventHandler::<ToastNotification, IInspectable>::new(|_sender, args| {
        if let Some(insp) = args {
            if let Ok(activated) = insp.cast::<ToastActivatedEventArgs>() {
                let args_str = activated.Arguments().map(|h| h.to_string()).unwrap_or_default();
                let reply_text = activated.UserInput().ok().and_then(|inputs| {
                    let key = HSTRING::from("reply");
                    inputs.Lookup(&key).ok().and_then(|val| {
                        val.cast::<IPropertyValue>()
                            .ok()
                            .and_then(|pv| pv.GetString().ok())
                            .map(|h| h.to_string())
                    })
                });
                handle_toast_activated_args(&args_str, reply_text);
            }
        }
        Ok(())
    });
    let _ = toast.Activated(&handler);
    if let Ok(notifier) = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(FOLIO_AUMID)) {
        let _ = notifier.Show(&toast);
    }
}

pub(crate) fn remove_windows_phone_notification_toast(key: &str, pkg: &str) {
    #[cfg(target_os = "windows")]
    {
        use windows::core::HSTRING;
        use windows::UI::Notifications::ToastNotificationManager;
        let (tag, grp) = toast_tag_and_group(key, pkg);
        if let Ok(hist) = ToastNotificationManager::History() {
            let _ = hist.RemoveGroupedTagWithId(
                &HSTRING::from(tag),
                &HSTRING::from(grp),
                &HSTRING::from(FOLIO_AUMID),
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (key, pkg);
    }
}

pub(crate) fn show_windows_background_toast(phone_name: &str, file_name: &str) {
    #[cfg(target_os = "windows")]
    {
        let p_esc = escape_toast_xml(phone_name);
        let f_esc = escape_toast_xml(file_name);
        let xml = format!(
            "<toast launch=\"folio://open-from-phone\" activationType=\"protocol\"><visual><binding template=\"ToastGeneric\"><text>Received from {p_esc}</text><text>{f_esc}</text><text placement=\"attribution\">Saved to Downloads\\From Phone</text></binding></visual><actions><action content=\"Open Folder\" arguments=\"folio://open-from-phone\" activationType=\"protocol\"/></actions></toast>"
        );
        show_native_winrt_toast(&xml, None, None, false);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (phone_name, file_name);
    }
}

pub(crate) fn show_windows_phone_notification_toast(
    eng: &PhoneEngine,
    notif: &PhoneNotification,
    suppress_popup: bool,
) {
    #[cfg(target_os = "windows")]
    {
        let raw_title = if notif.title.trim().is_empty() {
            notif.app_name.as_str()
        } else {
            notif.title.as_str()
        };
        let raw_body = if !notif.messages.is_empty() {
            let start = notif.messages.len().saturating_sub(2);
            notif.messages[start..]
                .iter()
                .map(|m| {
                    if !m.sender.trim().is_empty()
                        && !m.sender.trim().eq_ignore_ascii_case(raw_title.trim())
                    {
                        format!("{}: {}", m.sender.trim(), m.text.trim())
                    } else {
                        m.text.trim().to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else if !notif.lines.is_empty() {
            notif
                .lines
                .iter()
                .take(3)
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            notif.text.trim().to_string()
        };

        let title_esc = escape_toast_xml(raw_title);
        let body_esc = escape_toast_xml(&raw_body);
        let attr_raw = match notif.phone_name.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(pn) => format!("{} · {}", notif.app_name, pn),
            None => notif.app_name.clone(),
        };
        let attr_esc = escape_toast_xml(&attr_raw);

        let (tag, grp) = toast_tag_and_group(&notif.key, &notif.package_name);
        let icons_dir = eng.thumbs_dir.join("toast-icons");
        let _ = fs::create_dir_all(&icons_dir);

        let mut icon_xml = String::new();
        let chosen_icon = notif
            .avatar_base64
            .as_ref()
            .filter(|s| !s.is_empty())
            .map(|s| (format!("av_{}.png", tag), s))
            .or_else(|| {
                notif
                    .app_icon_base64
                    .as_ref()
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        let safe_pkg: String = notif
                            .package_name
                            .chars()
                            .map(|c| {
                                if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
                                    c
                                } else {
                                    '_'
                                }
                            })
                            .collect();
                        (format!("app_{}.png", safe_pkg), s)
                    })
            });
        if let Some((fname, b64)) = chosen_icon {
            if let Ok(bytes) = B64.decode(b64.as_bytes()) {
                let icon_path = icons_dir.join(fname);
                if fs::write(&icon_path, &bytes).is_ok() {
                    let uri = escape_toast_xml(&icon_path.to_string_lossy().replace('\\', "/"));
                    icon_xml = format!(
                        "<image placement=\"appLogoOverride\" hint-crop=\"circle\" src=\"file:///{uri}\"/>"
                    );
                }
            }
        }

        let mut hero_xml = String::new();
        if let Some(ref img_b64) = notif.image_base64 {
            if !img_b64.is_empty() {
                if let Ok(bytes) = B64.decode(img_b64.as_bytes()) {
                    let ext = if img_b64.starts_with("iVBOR") {
                        "png"
                    } else {
                        "jpg"
                    };
                    let hero_path = icons_dir.join(format!("hero_{}.{}", tag, ext));
                    if fs::write(&hero_path, &bytes).is_ok() {
                        let uri = escape_toast_xml(&hero_path.to_string_lossy().replace('\\', "/"));
                        hero_xml = format!("<image placement=\"hero\" src=\"file:///{uri}\"/>");
                    }
                }
            }
        }

        let enc_key = url_encode(&notif.key);
        let launch_uri = escape_toast_xml(&format!("folio://notif/open?key={}", enc_key));

        let mut action_buttons = String::new();
        if let Some(reply_act) = notif.actions.iter().find(|a| a.has_remote_input) {
            let lbl = if reply_act.title.trim().is_empty() {
                "Send".to_string()
            } else {
                escape_toast_xml(reply_act.title.trim())
            };
            let reply_args = escape_toast_xml(&format!(
                "action=reply&key={}&idx={}&src={}",
                enc_key,
                reply_act.index,
                url_encode(&reply_act.source)
            ));
            action_buttons.push_str(&format!(
                "<input id=\"reply\" type=\"text\" placeHolderContent=\"Reply...\"/><action content=\"{lbl}\" arguments=\"{reply_args}\" activationType=\"foreground\" hint-inputId=\"reply\"/>"
            ));
        }
        if let Some(ref otp) = notif.otp_code {
            let clean_otp = escape_toast_xml(otp);
            let otp_arg = escape_toast_xml(&format!("folio://notif/copy-otp?code={}", url_encode(otp)));
            action_buttons.push_str(&format!(
                "<action content=\"Copy {clean_otp}\" arguments=\"{otp_arg}\" activationType=\"protocol\"/>"
            ));
        } else if let Some(first_url) = notif.links.first() {
            let url_arg =
                escape_toast_xml(&format!("folio://notif/open-url?url={}", url_encode(first_url)));
            action_buttons.push_str(&format!(
                "<action content=\"Open Link\" arguments=\"{url_arg}\" activationType=\"protocol\"/>"
            ));
        }
        let dismiss_arg = escape_toast_xml(&format!("folio://notif/dismiss?key={}", enc_key));
        action_buttons.push_str(&format!(
            "<action content=\"Clear on Phone\" arguments=\"{dismiss_arg}\" activationType=\"protocol\"/>"
        ));

        let xml = format!(
            "<toast launch=\"{launch_uri}\" activationType=\"protocol\"><visual><binding template=\"ToastGeneric\">{hero_xml}{icon_xml}<text>{title_esc}</text><text>{body_esc}</text><text placement=\"attribution\">{attr_esc}</text></binding></visual><actions>{action_buttons}</actions></toast>"
        );
        show_native_winrt_toast(&xml, Some(&tag), Some(&grp), suppress_popup);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (eng, notif, suppress_popup);
    }
}

pub(crate) fn show_windows_clipboard_toast(title: &str, message: &str) {
    #[cfg(target_os = "windows")]
    {
        let t_esc = escape_toast_xml(title);
        let m_esc = escape_toast_xml(message);
        let xml = format!(
            "<toast><visual><binding template=\"ToastGeneric\"><text>{t_esc}</text><text>{m_esc}</text><text placement=\"attribution\">Folio Clipboard Bridge</text></binding></visual></toast>"
        );
        show_native_winrt_toast(&xml, Some("folio_clip"), Some("folio_clip"), false);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (title, message);
    }
}

pub(crate) fn set_clipboard_text(text: &str) -> Result<(), String> {
    let mut last_err = String::new();
    for attempt in 0..3 {
        match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text)) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e.to_string();
                if attempt < 2 {
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        }
    }
    Err(last_err)
}

pub(crate) fn set_clipboard_image(image_bytes: &[u8]) -> Result<(), String> {
    let dynamic_img = image::load_from_memory(image_bytes).map_err(|e| e.to_string())?;
    let rgba = dynamic_img.to_rgba8();
    let (width, height) = rgba.dimensions();
    let raw = rgba.into_raw();
    let mut last_err = String::new();
    for attempt in 0..3 {
        let img_data = arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: std::borrow::Cow::Borrowed(&raw),
        };
        match arboard::Clipboard::new().and_then(|mut cb| cb.set_image(img_data)) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e.to_string();
                if attempt < 2 {
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        }
    }
    Err(last_err)
}

pub(crate) fn effective_post_time_ms(notif: &PhoneNotification) -> u64 {
    let latest_msg = notif
        .messages
        .iter()
        .map(|m| m.time_ms)
        .filter(|&t| t > 0)
        .max()
        .unwrap_or(0);
    if latest_msg > 0 {
        latest_msg
    } else {
        notif.post_time_ms
    }
}

fn notif_content_matches(a: &PhoneNotification, b: &PhoneNotification) -> bool {
    if a.title != b.title || a.text != b.text || a.otp_code != b.otp_code || a.lines != b.lines {
        return false;
    }
    if a.messages.len() != b.messages.len() {
        return false;
    }
    a.messages
        .iter()
        .zip(b.messages.iter())
        .all(|(ma, mb)| ma.sender == mb.sender && ma.text == mb.text)
}

pub(crate) fn ingest_notification(
    list: &mut Vec<PhoneNotification>,
    mut notif: PhoneNotification,
) -> (bool, bool, Vec<String>) {
    notif.post_time_ms = effective_post_time_ms(&notif);

    if notif.is_group_summary {
        let has_active_child = list.iter().any(|n| {
            !n.dismissed
                && !n.is_group_summary
                && n.package_name == notif.package_name
                && (notif.group_key.is_empty() || n.group_key == notif.group_key)
        });
        if has_active_child {
            return (false, false, Vec::new());
        }
    }

    let mut superseded_keys = Vec::new();
    if !notif.is_group_summary {
        list.retain(|existing| {
            let is_superseded = !existing.dismissed
                && existing.is_group_summary
                && existing.package_name == notif.package_name
                && (notif.group_key.is_empty() || existing.group_key == notif.group_key);
            if is_superseded {
                superseded_keys.push(existing.key.clone());
                false
            } else {
                true
            }
        });
    }

    if let Some(existing) = list.iter_mut().find(|n| n.key == notif.key) {
        if notif_content_matches(existing, &notif) {
            if !existing.dismissed {
                existing.actions = notif.actions;
                if notif.avatar_base64.is_some() {
                    existing.avatar_base64 = notif.avatar_base64;
                }
                if notif.app_icon_base64.is_some() {
                    existing.app_icon_base64 = notif.app_icon_base64;
                }
            }
            return (false, false, superseded_keys);
        }
    }

    let newest_active_ts = list
        .iter()
        .filter(|n| !n.dismissed && n.key != notif.key)
        .map(effective_post_time_ms)
        .max()
        .unwrap_or(0);
    let is_stale_replay = newest_active_ts > notif.post_time_ms.saturating_add(60_000);
    let should_toast = !is_stale_replay;

    if let Some(pos) = list.iter().position(|n| n.key == notif.key) {
        list.remove(pos);
    }
    list.insert(0, notif);
    list.sort_by(|a, b| effective_post_time_ms(b).cmp(&effective_post_time_ms(a)));
    if list.len() > 150 {
        list.truncate(150);
    }

    (true, should_toast, superseded_keys)
}

#[tauri::command]
pub async fn get_phone_notifications() -> Result<NotificationSnapshot, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let eng = engine();
        let list = eng.notifications.lock().map(|g| g.clone()).unwrap_or_default();
        let prefs = eng.notif_prefs.lock().map(|g| g.clone()).unwrap_or_default();
        let active = list.iter().filter(|n| !n.dismissed).cloned().collect();
        let history = list;
        Ok(NotificationSnapshot {
            active,
            history,
            two_way_dismiss: prefs.two_way_dismiss,
            muted_packages: prefs.muted_packages,
            muted_senders: prefs.muted_senders,
            dnd_enabled: prefs.dnd_enabled,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn reply_phone_notification(
    key: String,
    action_index: i32,
    source: String,
    reply_text: String,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let eng = engine();
        let body = serde_json::json!({
            "key": key,
            "actionIndex": action_index,
            "source": source,
            "replyText": reply_text,
        });
        let body_bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
        let resp = eng.signed_request("POST", "/api/v1/notifications/action", &body_bytes, true)?;
        let val: serde_json::Value = serde_json::from_slice(&resp).unwrap_or_default();
        Ok(val.get("ok").and_then(|v| v.as_bool()).unwrap_or(false))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn trigger_phone_notification_action(
    key: String,
    action_index: i32,
    source: String,
) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let eng = engine();
        let body = serde_json::json!({
            "key": key,
            "actionIndex": action_index,
            "source": source,
        });
        let body_bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
        let resp = eng.signed_request("POST", "/api/v1/notifications/action", &body_bytes, true)?;
        let val: serde_json::Value = serde_json::from_slice(&resp).unwrap_or_default();
        Ok(val.get("ok").and_then(|v| v.as_bool()).unwrap_or(false))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn dismiss_phone_notification(key: String, also_on_phone: bool) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let eng = engine();
        let mut pkg = String::new();
        if let Ok(mut list) = eng.notifications.lock() {
            if let Some(item) = list.iter_mut().find(|n| n.key == key) {
                item.dismissed = true;
                pkg = item.package_name.clone();
            }
        }
        if !pkg.is_empty() {
            remove_windows_phone_notification_toast(&key, &pkg);
        }
        if let Ok(g) = eng.app_handle.lock() {
            if let Some(ref app) = *g {
                let _ = app.emit(
                    "phone-notification-removed",
                    serde_json::json!({ "key": key }),
                );
            }
        }
        if also_on_phone {
            let body = serde_json::json!({ "key": key });
            let body_bytes = serde_json::to_vec(&body).map_err(|e| e.to_string())?;
            let _ = eng.signed_request("POST", "/api/v1/notifications/dismiss", &body_bytes, true);
        }
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn clear_all_phone_notifications(also_on_phone: bool) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let eng = engine();
        let mut keys_and_pkgs: Vec<(String, String)> = Vec::new();
        if let Ok(mut list) = eng.notifications.lock() {
            for item in list.iter_mut() {
                if !item.dismissed {
                    item.dismissed = true;
                    keys_and_pkgs.push((item.key.clone(), item.package_name.clone()));
                }
            }
        }
        if let Ok(g) = eng.app_handle.lock() {
            if let Some(ref app) = *g {
                let _ = app.emit("phone-notifications-cleared", serde_json::json!({}));
            }
        }
        for (key, pkg) in &keys_and_pkgs {
            remove_windows_phone_notification_toast(key, pkg);
            if also_on_phone {
                if let Ok(body_bytes) = serde_json::to_vec(&serde_json::json!({ "key": key })) {
                    let _ = eng.signed_request(
                        "POST",
                        "/api/v1/notifications/dismiss",
                        &body_bytes,
                        true,
                    );
                }
            }
        }
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn set_notification_preferences(
    two_way_dismiss: bool,
    muted_packages: Vec<String>,
    muted_senders: Option<Vec<String>>,
    dnd_enabled: Option<bool>,
) -> Result<NotificationPrefs, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let eng = engine();
        let prev = eng.notif_prefs.lock().map(|g| g.clone()).unwrap_or_default();
        let next = NotificationPrefs {
            two_way_dismiss,
            muted_packages,
            muted_senders: muted_senders.unwrap_or(prev.muted_senders),
            dnd_enabled: dnd_enabled.unwrap_or(prev.dnd_enabled),
        };
        if let Ok(mut g) = eng.notif_prefs.lock() {
            *g = next.clone();
        }
        if let Ok(json) = serde_json::to_string_pretty(&next) {
            let _ = fs::write(&eng.notif_prefs_path, json);
        }
        if let Ok(g) = eng.app_handle.lock() {
            if let Some(ref app) = *g {
                let _ = app.emit("phone-notification-prefs-changed", &next);
            }
        }
        Ok(next)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn copy_text_to_clipboard(text: String) -> Result<(), String> {
    set_clipboard_text(&text)
}

#[tauri::command]
pub fn copy_base64_image_to_clipboard(data_base64: String) -> Result<(), String> {
    let bytes = B64.decode(&data_base64).map_err(|e| e.to_string())?;
    set_clipboard_image(&bytes)
}
