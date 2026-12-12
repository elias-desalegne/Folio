use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use hmac::Mac;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};
use tauri::{Emitter, Manager};

use super::crypto::{
    compute_key_fingerprint, decrypt_e2ee_payload, encrypt_e2ee_payload, now_ms,
    save_encrypted_vault, sign_request, HmacSha256,
};
use super::discovery::{discover_local_ips_cached, parse_private_lan_ipv4};
use super::media_proxy::parse_query_params;
use super::notifications::{
    effective_post_time_ms, ingest_notification, remove_windows_phone_notification_toast,
    set_clipboard_image, set_clipboard_text, show_windows_background_toast,
    show_windows_clipboard_toast, show_windows_phone_notification_toast,
};
use super::overlay_windows::show_notif_toast;
use super::tunnel::{run_pc_framed_tunnel_session, spawn_immediate_bridge_tunnel_dial};
use super::types::{
    ControlLinkWriter, PairCompleteRequest, PhoneNotification, PhonePairingConfig,
    LAPTOP_PAIR_PORT, LAPTOP_PC_SERVER_PORT, PHONE_DEFAULT_PORT,
};
use super::PhoneEngine;

static USED_PHONE_TO_PC_NONCES: OnceLock<Mutex<Vec<String>>> = OnceLock::new();

/// Listens on `0.0.0.0:48211` so when the user scans the QR code on their Android phone,
/// the phone completes the mutual HMAC handshake automatically without typing IPs.
pub(crate) fn start_pairing_callback_listener(eng: Arc<PhoneEngine>) {
    std::thread::spawn(move || {
        let listener = loop {
            match TcpListener::bind(("0.0.0.0", LAPTOP_PAIR_PORT)) {
                Ok(l) => break l,
                Err(_) => std::thread::sleep(Duration::from_secs(1)),
            }
        };
        for mut stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut buf = [0u8; 8192];
            let n = match stream.read(&mut buf) {
                Ok(n) if n > 0 => n,
                _ => continue,
            };
            let raw_req = String::from_utf8_lossy(&buf[..n]);
            if !raw_req.starts_with("POST /api/v1/pair/complete") {
                continue;
            }
            let peer_ip = stream
                .peer_addr()
                .map(|a| a.ip())
                .ok()
                .map(|ip| match ip {
                    IpAddr::V4(v4) => v4.to_string(),
                    IpAddr::V6(v6) => v6.to_string(),
                })
                .unwrap_or_default();

            let body_start = match raw_req.find("\r\n\r\n") {
                Some(idx) => idx + 4,
                None => continue,
            };
            let body_str = &raw_req[body_start..];
            let req: PairCompleteRequest = match serde_json::from_str(body_str) {
                Ok(r) => r,
                Err(_) => continue,
            };

            let pending_opt = eng.pending_pair.lock().ok().and_then(|p| p.clone());
            let Some(pending) = pending_opt else {
                let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
                continue;
            };

            if pending.session_id != req.session_id || pending.pin_code != req.pin_code {
                let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
                continue;
            }

            let msg = format!(
                "{}:{}:{}:{}",
                req.session_id, req.pin_code, req.phone_device_id, pending.laptop_device_id
            );
            let mut pin_hasher = Sha256::new();
            pin_hasher.update(
                format!("FOLIO_PIN_PAIR_V1:{}:{}", req.session_id, req.pin_code).as_bytes(),
            );
            let pin_secret_hex = hex::encode(pin_hasher.finalize());

            let mut verified_secret_hex: Option<String> = None;
            for candidate_secret in [&pending.pairing_secret_hex, &pin_secret_hex] {
                if let Ok(secret_bytes) = hex::decode(candidate_secret) {
                    if let Ok(mut mac) = <HmacSha256 as Mac>::new_from_slice(&secret_bytes) {
                        mac.update(msg.as_bytes());
                        let expected_hmac = hex::encode(mac.finalize().into_bytes());
                        if expected_hmac.eq_ignore_ascii_case(&req.hmac_hex) {
                            verified_secret_hex = Some(candidate_secret.clone());
                            break;
                        }
                    }
                }
            }
            let Some(chosen_secret_hex) = verified_secret_hex else {
                let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n");
                continue;
            };

            let mut kdf = Sha256::new();
            kdf.update(b"FOLIO_MUTUAL_MASTER_KEY_V1:");
            kdf.update(chosen_secret_hex.as_bytes());
            kdf.update(b":");
            kdf.update(pending.laptop_device_id.as_bytes());
            kdf.update(b":");
            kdf.update(req.phone_device_id.as_bytes());
            let master_key_hex = hex::encode(kdf.finalize());

            let key_fingerprint = compute_key_fingerprint(
                &master_key_hex,
                &pending.laptop_device_id,
                &req.phone_device_id,
            );

            let resolved_lan_ip = if !req.phone_lan_ip.is_empty() {
                req.phone_lan_ip
            } else {
                peer_ip
            };

            let cfg = PhonePairingConfig {
                laptop_device_id: pending.laptop_device_id.clone(),
                laptop_name: pending.laptop_name.clone(),
                phone_device_id: req.phone_device_id,
                phone_name: req.phone_name,
                phone_model: req.phone_model,
                lan_ip: resolved_lan_ip,
                tailscale_ip: req.phone_tailscale_ip,
                port: if req.phone_port > 0 {
                    req.phone_port
                } else {
                    PHONE_DEFAULT_PORT
                },
                master_key_hex: master_key_hex.clone(),
                key_fingerprint: key_fingerprint.clone(),
                paired_at_ms: now_ms(),
            };

            let _ = save_encrypted_vault(&eng.vault_path, &cfg);
            if let Ok(mut g) = eng.config.lock() {
                *g = Some(cfg);
            }
            if let Ok(mut p) = eng.pending_pair.lock() {
                *p = None;
            }
            if let Ok(mut idx) = eng.index.lock() {
                idx.total_space = req.total_space;
                idx.available_space = req.available_space;
            }
            eng.save_index();

            let resp_json = serde_json::json!({
                "ok": true,
                "laptopDeviceId": pending.laptop_device_id,
                "laptopName": pending.laptop_name,
                "keyFingerprint": key_fingerprint
            })
            .to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_json.len(),
                resp_json
            );
            let _ = stream.write_all(http_resp.as_bytes());
            let _ = eng.probe_and_select_endpoint();
            eng.wake_probe();
        }
    });
}

pub(crate) fn start_pc_file_server(eng: Arc<PhoneEngine>) {
    std::thread::spawn(move || {
        let listener = loop {
            match TcpListener::bind(("0.0.0.0", LAPTOP_PC_SERVER_PORT)) {
                Ok(l) => break l,
                Err(_) => std::thread::sleep(Duration::from_secs(1)),
            }
        };
        for stream in listener.incoming().flatten() {
            let eng_clone = Arc::clone(&eng);
            std::thread::spawn(move || {
                handle_pc_server_client(stream, eng_clone);
            });
        }
    });
}

fn read_http_request_full(
    stream: &mut TcpStream,
) -> Option<(String, String, HashMap<String, String>, Vec<u8>)> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    let mut raw = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&chunk[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if raw.len() > 32_768 {
            return None;
        }
    }
    let header_str = String::from_utf8_lossy(&raw[..header_end - 4]);
    let mut lines = header_str.split("\r\n");
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_uppercase();
    let target = parts.next()?.to_string();

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_lowercase(), v.trim().to_string());
        }
    }

    let content_len = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);

    let mut body = raw[header_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_len);
    Some((method, target, headers, body))
}

fn verify_phone_to_pc_hmac(
    cfg: &PhonePairingConfig,
    headers: &HashMap<String, String>,
    method: &str,
    path_and_query: &str,
    raw_body: &[u8],
) -> bool {
    let dev_id = headers.get("x-folio-device-id").map(|s| s.as_str()).unwrap_or("");
    let target_id = headers.get("x-folio-target-id").map(|s| s.as_str()).unwrap_or("");
    let ts_str = headers.get("x-folio-timestamp").map(|s| s.as_str()).unwrap_or("");
    let nonce = headers.get("x-folio-nonce").map(|s| s.as_str()).unwrap_or("");
    let sig = headers.get("x-folio-signature").map(|s| s.as_str()).unwrap_or("");

    if dev_id != cfg.phone_device_id {
        return false;
    }
    if !target_id.is_empty() && target_id != cfg.laptop_device_id {
        return false;
    }
    let ts = match ts_str.parse::<u64>() {
        Ok(t) if t > 0 => t,
        _ => return false,
    };
    if nonce.len() < 16 {
        return false;
    }

    let nonce_cache = USED_PHONE_TO_PC_NONCES.get_or_init(|| Mutex::new(Vec::with_capacity(512)));
    if let Ok(g) = nonce_cache.lock() {
        if g.iter().any(|n| n == nonce) {
            return false;
        }
    }

    let verified = if let Ok(expected) = sign_request(
        &cfg.master_key_hex,
        &cfg.phone_device_id,
        &cfg.laptop_device_id,
        method,
        path_and_query,
        ts,
        nonce,
        raw_body,
    ) {
        expected.eq_ignore_ascii_case(sig)
    } else {
        false
    };

    if verified {
        if let Ok(mut g) = nonce_cache.lock() {
            g.push(nonce.to_string());
            if g.len() > 512 {
                g.remove(0);
            }
        }
    }
    verified
}

fn write_e2ee_pc_resp(
    stream: &mut TcpStream,
    master_key_hex: &str,
    content_type: &str,
    plain: &[u8],
) {
    if let Ok(enc) = encrypt_e2ee_payload(master_key_hex, plain) {
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nX-Folio-Encrypted: 1\r\nConnection: close\r\n\r\n",
            content_type,
            enc.len()
        );
        let _ = stream.write_all(hdr.as_bytes());
        let _ = stream.write_all(&enc);
    }
}

fn write_e2ee_pc_resp_status(
    stream: &mut TcpStream,
    status: u16,
    master_key_hex: &str,
    content_type: &str,
    plain: &[u8],
) {
    let status_text = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Internal Error",
    };
    if status == 200 {
        if let Ok(enc) = encrypt_e2ee_payload(master_key_hex, plain) {
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nX-Folio-Encrypted: 1\r\nConnection: close\r\n\r\n",
                content_type,
                enc.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.write_all(&enc);
        }
    } else {
        let hdr = format!(
            "HTTP/1.1 {} {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            status, status_text
        );
        let _ = stream.write_all(hdr.as_bytes());
    }
}

/// Shared authenticated RPC dispatcher used by BOTH direct HTTP (`48212`) and the Symmetric E2EE Tunnel!
pub(crate) fn dispatch_pc_rpc_route(
    eng: &Arc<PhoneEngine>,
    cfg: &PhonePairingConfig,
    _method: &str,
    target: &str,
    body: &[u8],
) -> (u16, &'static str, Vec<u8>) {
    let (route, query) = target.split_once('?').unwrap_or((target, ""));
    let params = parse_query_params(query);

    match route {
        "/api/v1/pc/roots" => {
            let mut roots = Vec::new();
            let candidates = [
                ("Desktop", dirs::desktop_dir()),
                ("Downloads", dirs::download_dir()),
                ("Documents", dirs::document_dir()),
                ("Pictures", dirs::picture_dir()),
                ("Music", dirs::audio_dir()),
                ("Videos", dirs::video_dir()),
            ];
            for (name, opt) in candidates {
                if let Some(pb) = opt {
                    if pb.exists() {
                        roots.push(serde_json::json!({
                            "name": name,
                            "path": pb.to_string_lossy().to_string(),
                            "isDir": true,
                            "size": 0u64,
                            "modifiedMs": 0u64,
                        }));
                    }
                }
            }
            for d in sysinfo::Disks::new_with_refreshed_list().iter() {
                let mount = d.mount_point().to_string_lossy().to_string();
                let vol = d.name().to_string_lossy().to_string();
                let label = if vol.is_empty() {
                    format!("Local Disk ({})", mount.trim_end_matches('\\'))
                } else {
                    format!("{} ({})", vol, mount.trim_end_matches('\\'))
                };
                roots.push(serde_json::json!({
                    "name": label,
                    "path": mount,
                    "isDir": true,
                    "size": d.total_space(),
                    "modifiedMs": 0u64,
                }));
            }
            let json = serde_json::to_vec(&roots).unwrap_or_default();
            (200, "application/json", json)
        }
        "/api/v1/pc/list" => {
            let path = params.get("path").cloned().unwrap_or_default();
            let mut items = Vec::new();
            if let Ok(rd) = fs::read_dir(&path) {
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with('.') {
                        continue;
                    }
                    if let Ok(meta) = entry.metadata() {
                        let is_dir = meta.is_dir();
                        let mod_ms = meta
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                        items.push(serde_json::json!({
                            "name": name,
                            "path": entry.path().to_string_lossy().to_string(),
                            "isDir": is_dir,
                            "size": if is_dir { 0 } else { meta.len() },
                            "modifiedMs": mod_ms,
                        }));
                    }
                }
            }
            let json = serde_json::to_vec(&items).unwrap_or_default();
            (200, "application/json", json)
        }
        "/api/v1/pc/download" => {
            let path = params.get("path").cloned().unwrap_or_default();
            if let Ok(bytes) = fs::read(&path) {
                (200, "application/octet-stream", bytes)
            } else {
                (404, "text/plain", Vec::new())
            }
        }
        "/api/v1/pc/upload" => {
            let raw_name = params
                .get("name")
                .cloned()
                .unwrap_or_else(|| "phone_file.bin".to_string());
            let safe_name = Path::new(&raw_name)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "phone_file.bin".to_string());
            let dest_dir = params
                .get("dest")
                .filter(|d| !d.trim().is_empty())
                .map(PathBuf::from)
                .filter(|p| p.exists() && p.is_dir())
                .unwrap_or_else(|| {
                    dirs::download_dir()
                        .unwrap_or_else(|| PathBuf::from("C:\\"))
                        .join("From Phone")
                });
            let _ = fs::create_dir_all(&dest_dir);
            let target_path = dest_dir.join(&safe_name);
            if fs::write(&target_path, body).is_ok() {
                let target_str = target_path.to_string_lossy().to_string();
                if let Ok(g) = eng.app_handle.lock() {
                    if let Some(ref app) = *g {
                        let _ = app.emit(
                            "phone-file-received",
                            serde_json::json!({
                                "name": safe_name,
                                "path": target_str,
                                "size": body.len(),
                                "phoneName": cfg.phone_name,
                            }),
                        );
                        let is_hidden = app
                            .get_webview_window("main")
                            .and_then(|w| w.is_visible().ok())
                            .map(|v| !v)
                            .unwrap_or(true);
                        if is_hidden {
                            show_windows_background_toast(&cfg.phone_name, &safe_name);
                        }
                    }
                }
                let resp = serde_json::json!({ "ok": true, "savedTo": target_path.to_string_lossy() })
                    .to_string();
                (200, "application/json", resp.into_bytes())
            } else {
                (500, "text/plain", Vec::new())
            }
        }
        "/api/v1/pc/clipboard" => {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) {
                let item_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("text");
                if item_type == "text" {
                    let text = val.get("text").and_then(|v| v.as_str()).unwrap_or("");
                    if !text.is_empty() {
                        let _ = set_clipboard_text(text);
                        let preview = if text.chars().count() > 60 {
                            let head: String = text.chars().take(60).collect();
                            format!("{}…", head)
                        } else {
                            text.to_string()
                        };
                        if let Ok(g) = eng.app_handle.lock() {
                            if let Some(ref app) = *g {
                                let _ = app.emit(
                                    "phone-clipboard-received",
                                    serde_json::json!({
                                        "type": "text",
                                        "text": text,
                                        "preview": preview,
                                        "phoneName": cfg.phone_name,
                                    }),
                                );
                                let is_hidden = app
                                    .get_webview_window("main")
                                    .and_then(|w| w.is_visible().ok())
                                    .map(|v| !v)
                                    .unwrap_or(true);
                                if is_hidden {
                                    show_windows_clipboard_toast(
                                        &format!("Copied from {}", cfg.phone_name),
                                        &preview,
                                    );
                                }
                            }
                        }
                        let resp = serde_json::json!({ "ok": true, "type": "text" }).to_string();
                        (200, "application/json", resp.into_bytes())
                    } else {
                        (400, "text/plain", Vec::new())
                    }
                } else if item_type == "image" {
                    let b64 = val.get("dataBase64").and_then(|v| v.as_str()).unwrap_or("");
                    let filename = val
                        .get("filename")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Screenshot.png");
                    if let Ok(bytes) = B64.decode(b64) {
                        let _ = set_clipboard_image(&bytes);
                        let dest_dir = dirs::download_dir()
                            .unwrap_or_else(|| PathBuf::from("C:\\"))
                            .join("From Phone")
                            .join("Screenshots");
                        let _ = fs::create_dir_all(&dest_dir);
                        let target_path = dest_dir.join(filename);
                        let _ = fs::write(&target_path, &bytes);
                        let target_str = target_path.to_string_lossy().to_string();

                        if let Ok(g) = eng.app_handle.lock() {
                            if let Some(ref app) = *g {
                                let _ = app.emit(
                                    "phone-clipboard-received",
                                    serde_json::json!({
                                        "type": "image",
                                        "filename": filename,
                                        "path": target_str,
                                        "phoneName": cfg.phone_name,
                                    }),
                                );
                                let is_hidden = app
                                    .get_webview_window("main")
                                    .and_then(|w| w.is_visible().ok())
                                    .map(|v| !v)
                                    .unwrap_or(true);
                                if is_hidden {
                                    show_windows_clipboard_toast(
                                        &format!("Screenshot from {}", cfg.phone_name),
                                        "Copied to clipboard and saved to Downloads\\From Phone\\Screenshots",
                                    );
                                }
                            }
                        }
                        let resp = serde_json::json!({ "ok": true, "type": "image", "savedTo": target_str })
                            .to_string();
                        (200, "application/json", resp.into_bytes())
                    } else {
                        (400, "text/plain", Vec::new())
                    }
                } else {
                    (400, "text/plain", Vec::new())
                }
            } else {
                (400, "text/plain", Vec::new())
            }
        }
        "/api/v1/pc/notification" => {
            if let Ok(mut notif) = serde_json::from_slice::<PhoneNotification>(body) {
                notif.dismissed = false;
                notif.phone_name = Some(cfg.phone_name.clone());
                let sender_key =
                    format!("{}::{}", notif.package_name, notif.title.trim().to_lowercase());
                let (muted, dnd_enabled) = eng
                    .notif_prefs
                    .lock()
                    .map(|p| {
                        let is_muted = p.muted_packages.iter().any(|m| m == &notif.package_name)
                            || p.muted_senders.iter().any(|s| s == &sender_key);
                        (is_muted, p.dnd_enabled)
                    })
                    .unwrap_or((false, false));
                if muted {
                    let resp = serde_json::json!({ "ok": true, "muted": true }).to_string();
                    return (200, "application/json", resp.into_bytes());
                }
                if let Ok(mut icons) = eng.app_icons.lock() {
                    if let Some(ref b64) = notif.app_icon_base64 {
                        if !b64.is_empty() {
                            let changed = icons.get(&notif.package_name).map(|s| s != b64).unwrap_or(true);
                            if changed {
                                icons.insert(notif.package_name.clone(), b64.clone());
                                if let Ok(json) = serde_json::to_string(&*icons) {
                                    let _ = fs::write(&eng.app_icons_path, json);
                                }
                            }
                        }
                    } else if let Some(cached) = icons.get(&notif.package_name) {
                        notif.app_icon_base64 = Some(cached.clone());
                    }
                }
                let (should_emit, should_toast, superseded_keys) =
                    if let Ok(mut list) = eng.notifications.lock() {
                        ingest_notification(&mut list, notif.clone())
                    } else {
                        (true, true, Vec::new())
                    };
                let mut sig_h = Sha256::new();
                sig_h.update(notif.title.as_bytes());
                sig_h.update(b"|");
                sig_h.update(notif.text.as_bytes());
                for m in &notif.messages {
                    sig_h.update(b"|");
                    sig_h.update(m.sender.as_bytes());
                    sig_h.update(b":");
                    sig_h.update(m.text.as_bytes());
                }
                for l in &notif.lines {
                    sig_h.update(b"|");
                    sig_h.update(l.as_bytes());
                }
                if let Some(ref otp) = notif.otp_code {
                    sig_h.update(b"|");
                    sig_h.update(otp.as_bytes());
                }
                let content_sig = hex::encode(&sig_h.finalize()[..12]);
                let already_seen = if let Ok(mut seen) = eng.seen_notifs.lock() {
                    if seen.get(&notif.key).map(|s| s == &content_sig).unwrap_or(false) {
                        true
                    } else {
                        if seen.len() >= 500 {
                            seen.clear();
                        }
                        seen.insert(notif.key.clone(), content_sig);
                        if let Ok(json) = serde_json::to_string(&*seen) {
                            let _ = fs::write(&eng.seen_notifs_path, json);
                        }
                        false
                    }
                } else {
                    false
                };
                if should_emit && !already_seen {
                    if let Some(ref otp) = notif.otp_code {
                        if !otp.is_empty() {
                            let _ = set_clipboard_text(otp);
                        }
                    }
                }
                if let Ok(g) = eng.app_handle.lock() {
                    if let Some(ref app) = *g {
                        for sup_key in superseded_keys {
                            remove_windows_phone_notification_toast(&sup_key, &notif.package_name);
                            let _ = app.emit(
                                "phone-notification-removed",
                                serde_json::json!({ "key": sup_key }),
                            );
                        }
                        if should_toast {
                            let effective_ts = effective_post_time_ms(&notif);
                            let is_old_notif = now_ms().saturating_sub(effective_ts) > 120_000;
                            let show_live_hud = !dnd_enabled && !already_seen && !is_old_notif;
                            if show_live_hud {
                                // Show Folio's sleek Top-Center Dynamic Island pill HUD
                                show_notif_toast(app, &notif);
                            }
                            // Place silently into Windows Action Center without double bottom-right banner
                            show_windows_phone_notification_toast(eng, &notif, true);
                        }
                        if should_emit {
                            let _ = app.emit("phone-notification-received", &notif);
                        }
                    }
                }
                let resp = serde_json::json!({ "ok": true }).to_string();
                (200, "application/json", resp.into_bytes())
            } else {
                (400, "text/plain", Vec::new())
            }
        }
        "/api/v1/pc/notification/removed" => {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) {
                let key = val.get("key").and_then(|v| v.as_str()).unwrap_or("");
                if !key.is_empty() {
                    let mut pkg = String::new();
                    if let Ok(mut list) = eng.notifications.lock() {
                        if let Some(item) = list.iter_mut().find(|n| n.key == key) {
                            item.dismissed = true;
                            pkg = item.package_name.clone();
                        }
                    }
                    if !pkg.is_empty() {
                        remove_windows_phone_notification_toast(key, &pkg);
                    }
                    if let Ok(g) = eng.app_handle.lock() {
                        if let Some(ref app) = *g {
                            let _ = app.emit(
                                "phone-notification-removed",
                                serde_json::json!({ "key": key }),
                            );
                        }
                    }
                }
            }
            let resp = serde_json::json!({ "ok": true }).to_string();
            (200, "application/json", resp.into_bytes())
        }
        _ => (404, "text/plain", Vec::new()),
    }
}

fn update_phone_peer_from_handshake(
    eng: &PhoneEngine,
    peer_ip: &str,
    body: &[u8],
) -> (String, Option<(String, String)>) {
    let mut seen_hint: Option<(String, String)> = None;
    let mut resolved_peer = peer_ip.to_string();
    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(body) {
        let reported_lan = val
            .get("lanIp")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let new_lan = if parse_private_lan_ipv4(peer_ip).is_some() {
            peer_ip.to_string()
        } else {
            reported_lan
        };
        if !new_lan.is_empty() {
            resolved_peer = new_lan.clone();
        }
        let new_ts = val
            .get("tailscaleIp")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let phone_port = val.get("port").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
        if let Ok(mut g) = eng.config.lock() {
            if let Some(ref mut c) = *g {
                let mut changed = false;
                if !new_lan.is_empty() && c.lan_ip != new_lan {
                    c.lan_ip = new_lan;
                    changed = true;
                }
                if !new_ts.is_empty() && c.tailscale_ip.as_deref() != Some(new_ts.as_str()) {
                    c.tailscale_ip = Some(new_ts);
                    changed = true;
                }
                if phone_port > 0 && c.port != phone_port {
                    c.port = phone_port;
                    changed = true;
                }
                if changed {
                    let _ = save_encrypted_vault(&eng.vault_path, c);
                }
                if peer_ip.starts_with("100.") {
                    seen_hint = Some((
                        "tailscale".to_string(),
                        format!("http://{}:{}", peer_ip, c.port),
                    ));
                } else if !c.lan_ip.is_empty() {
                    seen_hint = Some((
                        "direct-lan".to_string(),
                        format!("http://{}:{}", c.lan_ip, c.port),
                    ));
                } else if let Some(ref ts) = c.tailscale_ip {
                    seen_hint = Some((
                        "tailscale".to_string(),
                        format!("http://{}:{}", ts, c.port),
                    ));
                }
            }
        }
    }
    (resolved_peer, seen_hint)
}

pub(crate) fn handle_pc_server_client(mut stream: TcpStream, eng: Arc<PhoneEngine>) {
    let Some((method, target, headers, raw_body)) = read_http_request_full(&mut stream) else {
        return;
    };
    let cfg_opt = eng.config.lock().ok().and_then(|c| c.clone());
    let Some(cfg) = cfg_opt else {
        let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
        return;
    };

    if !verify_phone_to_pc_hmac(&cfg, &headers, &method, &target, &raw_body) {
        let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n");
        return;
    }

    let is_enc = headers
        .get("x-folio-encrypted")
        .map(|s| s == "1")
        .unwrap_or(false);
    let body = match decrypt_e2ee_payload(&cfg.master_key_hex, &raw_body, is_enc) {
        Ok(b) => b,
        Err(_) => {
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
            return;
        }
    };

    let peer_ip = stream
        .peer_addr()
        .ok()
        .map(|a| a.ip().to_string())
        .unwrap_or_default();
    eng.last_phone_seen_ms.store(now_ms(), Ordering::Relaxed);
    if eng.has_live_control_link() {
        if peer_ip.starts_with("100.") {
            let ep = format!("http://{}:{}", peer_ip, cfg.port);
            eng.mark_phone_seen(Some(("tailscale", &ep)));
        } else if parse_private_lan_ipv4(&peer_ip).is_some() {
            let ep = format!("http://{}:{}", peer_ip, cfg.port);
            eng.mark_phone_seen(Some(("direct-lan", &ep)));
        }
    }

    let (route, _query) = target.split_once('?').unwrap_or((&target, ""));

    match route {
        "/api/v1/pc/heartbeat" => {
            let (resolved_peer, seen_hint) = update_phone_peer_from_handshake(&eng, &peer_ip, &body);
            if eng.has_live_control_link() {
                if let Some((ref t, ref ep)) = seen_hint {
                    eng.mark_phone_seen(Some((t.as_str(), ep.as_str())));
                }
            } else {
                let fresh_cfg = eng
                    .config
                    .lock()
                    .ok()
                    .and_then(|c| c.clone())
                    .unwrap_or_else(|| cfg.clone());
                spawn_immediate_bridge_tunnel_dial(Arc::clone(&eng), fresh_cfg, resolved_peer);
            }
            let (pc_lans, pc_ts) = discover_local_ips_cached(false);
            let resp = serde_json::json!({
                "ok": true,
                "laptopLanIps": pc_lans,
                "laptopTailscaleIp": pc_ts
            })
            .to_string();
            write_e2ee_pc_resp(&mut stream, &cfg.master_key_hex, "application/json", resp.as_bytes());
        }
        "/api/v1/pc/tunnel" => {
            let (resolved_peer, seen_hint) = update_phone_peer_from_handshake(&eng, &peer_ip, &body);
            let (pc_lans, pc_ts) = discover_local_ips_cached(false);
            let resp_plain = serde_json::json!({
                "ok": true,
                "laptopLanIps": pc_lans,
                "laptopTailscaleIp": pc_ts
            })
            .to_string();
            let Ok(enc) = encrypt_e2ee_payload(&cfg.master_key_hex, resp_plain.as_bytes()) else {
                let _ = stream.write_all(b"HTTP/1.1 500 Internal Error\r\nContent-Length: 0\r\n\r\n");
                return;
            };
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nX-Folio-Encrypted: 1\r\nX-Folio-Tunnel: 1\r\nConnection: keep-alive\r\n\r\n",
                enc.len()
            );
            if stream.write_all(hdr.as_bytes()).is_err() || stream.write_all(&enc).is_err() {
                return;
            }
            let _ = stream.flush();
            run_pc_framed_tunnel_session(stream, eng, cfg, resolved_peer, seen_hint);
        }
        "/api/v1/pc/link" => {
            let (resolved_peer, seen_hint) = update_phone_peer_from_handshake(&eng, &peer_ip, &body);
            let (pc_lans, pc_ts) = discover_local_ips_cached(false);
            let resp_plain = serde_json::json!({
                "ok": true,
                "laptopLanIps": pc_lans,
                "laptopTailscaleIp": pc_ts
            })
            .to_string();
            let Ok(enc) = encrypt_e2ee_payload(&cfg.master_key_hex, resp_plain.as_bytes()) else {
                let _ = stream.write_all(b"HTTP/1.1 500 Internal Error\r\nContent-Length: 0\r\n\r\n");
                return;
            };
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nX-Folio-Encrypted: 1\r\nX-Folio-Control-Link: 1\r\nConnection: keep-alive\r\n\r\n",
                enc.len()
            );
            if stream.write_all(hdr.as_bytes()).is_err() || stream.write_all(&enc).is_err() {
                return;
            }
            let _ = stream.flush();

            let link_id = eng.next_link_id.fetch_add(1, Ordering::Relaxed);
            if let Ok(writer_clone) = stream.try_clone() {
                let _ = writer_clone.set_nodelay(true);
                if let Ok(mut g) = eng.control_link.lock() {
                    *g = Some((
                        link_id,
                        resolved_peer.clone(),
                        ControlLinkWriter::LegacyLine(writer_clone),
                    ));
                }
            }

            if let Some((ref t, ref ep)) = seen_hint {
                eng.mark_phone_seen(Some((t.as_str(), ep.as_str())));
            } else {
                eng.mark_phone_seen(None);
            }

            let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
            let _ = stream.set_nodelay(true);
            let mut line_buf = [0u8; 256];
            let mut awaiting_pong = false;
            loop {
                match stream.read(&mut line_buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        awaiting_pong = false;
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
                        let msg = String::from_utf8_lossy(&line_buf[..n]);
                        let is_conn = eng.connection_state.lock().map(|s| s.0).unwrap_or(false);
                        if !is_conn {
                            if let Some((ref t, ref ep)) = seen_hint {
                                eng.mark_phone_seen(Some((t.as_str(), ep.as_str())));
                            } else {
                                eng.mark_phone_seen(None);
                            }
                        } else {
                            eng.last_phone_seen_ms.store(now_ms(), Ordering::Relaxed);
                        }
                        if msg.contains("PING") {
                            if let Ok(mut g) = eng.control_link.lock() {
                                if let Some((id, _, ControlLinkWriter::LegacyLine(ref mut w))) = *g
                                {
                                    if id == link_id {
                                        if w.write_all(b"PONG\n").is_err() {
                                            break;
                                        }
                                        let _ = w.flush();
                                    }
                                }
                            }
                        }
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        if awaiting_pong {
                            break;
                        }
                        let mut sent = false;
                        if let Ok(mut g) = eng.control_link.lock() {
                            if let Some((id, _, ControlLinkWriter::LegacyLine(ref mut w))) = *g {
                                if id == link_id {
                                    let _ = w.set_write_timeout(Some(Duration::from_millis(500)));
                                    if w.write_all(b"PING\n").is_ok() {
                                        let _ = w.flush();
                                        sent = true;
                                    }
                                }
                            }
                        }
                        if !sent {
                            break;
                        }
                        awaiting_pong = true;
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(8)));
                    }
                    Err(_) => break,
                }
            }

            let mut cleared = false;
            if let Ok(mut g) = eng.control_link.lock() {
                if let Some((id, _, _)) = *g {
                    if id == link_id {
                        *g = None;
                        cleared = true;
                    }
                }
            }
            if cleared {
                eng.wake_probe();
            }
        }
        _ => {
            let (status, ctype, resp_bytes) =
                dispatch_pc_rpc_route(&eng, &cfg, &method, &target, &body);
            write_e2ee_pc_resp_status(&mut stream, status, &cfg.master_key_hex, ctype, &resp_bytes);
        }
    }
}
