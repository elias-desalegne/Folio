use rand::RngCore;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::crypto::{decrypt_e2ee_payload, encrypt_e2ee_payload, now_ms, sign_request};
use super::discovery::discover_local_ips_cached;
use super::pc_server::dispatch_pc_rpc_route;
use super::types::{ControlLinkWriter, PhonePairingConfig};
use super::{PhoneEngine, FORCE_VERIFY_CONTROL_LINK};

static IMMEDIATE_DIAL_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
const MAX_TUNNEL_FRAME_LEN: usize = 64 * 1024 * 1024;

pub(crate) fn write_tunnel_frame(
    writer_mtx: &Mutex<TcpStream>,
    master_key_hex: &str,
    hdr_json: &str,
    body: &[u8],
) -> Result<(), String> {
    let hdr_bytes = hdr_json.as_bytes();
    if hdr_bytes.len() > u16::MAX as usize {
        return Err("Tunnel frame header too large".to_string());
    }
    let mut plain = Vec::with_capacity(2 + hdr_bytes.len() + body.len());
    plain.extend_from_slice(&(hdr_bytes.len() as u16).to_be_bytes());
    plain.extend_from_slice(hdr_bytes);
    plain.extend_from_slice(body);

    let enc = encrypt_e2ee_payload(master_key_hex, &plain)?;
    if enc.len() > MAX_TUNNEL_FRAME_LEN {
        return Err("Tunnel frame exceeds max size".to_string());
    }
    let len_be = (enc.len() as u32).to_be_bytes();
    let mut guard = writer_mtx.lock().map_err(|_| "Tunnel lock poisoned".to_string())?;
    let _ = guard.set_write_timeout(Some(Duration::from_secs(20)));
    guard.write_all(&len_be).map_err(|e| e.to_string())?;
    guard.write_all(&enc).map_err(|e| e.to_string())?;
    guard.flush().map_err(|e| e.to_string())
}

pub(crate) fn read_tunnel_frame(
    stream: &mut TcpStream,
    master_key_hex: &str,
) -> std::io::Result<(serde_json::Value, Vec<u8>)> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf)?;
    let frame_len = u32::from_be_bytes(len_buf) as usize;
    if frame_len == 0 || frame_len > MAX_TUNNEL_FRAME_LEN {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Invalid tunnel frame length",
        ));
    }
    let mut enc = vec![0u8; frame_len];
    stream.read_exact(&mut enc)?;
    let plain = decrypt_e2ee_payload(master_key_hex, &enc, true)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if plain.len() < 2 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Tunnel plaintext too short",
        ));
    }
    let hdr_len = u16::from_be_bytes([plain[0], plain[1]]) as usize;
    if plain.len() < 2 + hdr_len {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Truncated tunnel header",
        ));
    }
    let hdr_val: serde_json::Value = serde_json::from_slice(&plain[2..2 + hdr_len])
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let body = plain[2 + hdr_len..].to_vec();
    Ok((hdr_val, body))
}

pub(crate) fn send_tunnel_rpc(
    eng: &PhoneEngine,
    master_key_hex: &str,
    writer_mtx: &Mutex<TcpStream>,
    method: &str,
    path_and_query: &str,
    body: &[u8],
    timeout: Duration,
) -> Result<(u16, Vec<u8>), String> {
    let req_id = eng.next_rpc_id.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    if let Ok(mut pending) = eng.pending_rpc.lock() {
        pending.insert(req_id, tx);
    }

    let req_hdr = serde_json::json!({
        "t": "req",
        "id": req_id,
        "m": method,
        "p": path_and_query,
    })
    .to_string();

    if let Err(e) = write_tunnel_frame(writer_mtx, master_key_hex, &req_hdr, body) {
        if let Ok(mut pending) = eng.pending_rpc.lock() {
            pending.remove(&req_id);
        }
        return Err(e);
    }

    match rx.recv_timeout(timeout) {
        Ok(res) => Ok(res),
        Err(_) => {
            if let Ok(mut pending) = eng.pending_rpc.lock() {
                pending.remove(&req_id);
            }
            Err("Tunnel RPC timed out".to_string())
        }
    }
}

pub(crate) fn run_pc_framed_tunnel_session(
    mut stream: TcpStream,
    eng: Arc<PhoneEngine>,
    cfg: PhonePairingConfig,
    resolved_peer: String,
    seen_hint: Option<(String, String)>,
) {
    let Ok(writer_stream) = stream.try_clone() else {
        return;
    };
    let _ = stream.set_nodelay(true);
    let _ = writer_stream.set_nodelay(true);
    let writer_mtx = Arc::new(Mutex::new(writer_stream));

    let link_id = eng.next_link_id.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut g) = eng.control_link.lock() {
        *g = Some((
            link_id,
            resolved_peer,
            ControlLinkWriter::FramedTunnel(Arc::clone(&writer_mtx), cfg.master_key_hex.clone()),
        ));
    }

    if let Some((ref t, ref ep)) = seen_hint {
        eng.mark_phone_seen(Some((t.as_str(), ep.as_str())));
    } else {
        eng.mark_phone_seen(None);
    }

    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut missed_pongs: u8 = 0;

    loop {
        match read_tunnel_frame(&mut stream, &cfg.master_key_hex) {
            Ok((hdr, body)) => {
                missed_pongs = 0;
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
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

                let ftype = hdr.get("t").and_then(|v| v.as_str()).unwrap_or("");
                match ftype {
                    "ping" | "wake" => {
                        if write_tunnel_frame(&writer_mtx, &cfg.master_key_hex, r#"{"t":"pong"}"#, &[]).is_err() {
                            break;
                        }
                    }
                    "pong" => {}
                    "res" => {
                        let req_id = hdr.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                        let status = hdr.get("s").and_then(|v| v.as_u64()).unwrap_or(500) as u16;
                        if let Ok(mut pending) = eng.pending_rpc.lock() {
                            if let Some(tx) = pending.remove(&req_id) {
                                let _ = tx.send((status, body));
                            }
                        }
                    }
                    "req" => {
                        let req_id = hdr.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                        let method = hdr
                            .get("m")
                            .and_then(|v| v.as_str())
                            .unwrap_or("GET")
                            .to_uppercase();
                        let path_q = hdr
                            .get("p")
                            .and_then(|v| v.as_str())
                            .unwrap_or("/")
                            .to_string();
                        let eng_c = Arc::clone(&eng);
                        let cfg_c = cfg.clone();
                        let writer_c = Arc::clone(&writer_mtx);
                        std::thread::spawn(move || {
                            let (status, _ctype, resp_bytes) =
                                dispatch_pc_rpc_route(&eng_c, &cfg_c, &method, &path_q, &body);
                            let res_hdr = serde_json::json!({
                                "t": "res",
                                "id": req_id,
                                "s": status,
                            })
                            .to_string();
                            let _ = write_tunnel_frame(
                                &writer_c,
                                &cfg_c.master_key_hex,
                                &res_hdr,
                                &resp_bytes,
                            );
                        });
                    }
                    _ => {}
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                missed_pongs += 1;
                if missed_pongs > 4 {
                    break;
                }
                let nudge = if missed_pongs <= 2 {
                    r#"{"t":"ping"}"#
                } else {
                    r#"{"t":"wake"}"#
                };
                if write_tunnel_frame(&writer_mtx, &cfg.master_key_hex, nudge, &[]).is_err() {
                    break;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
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
        if let Ok(mut pending) = eng.pending_rpc.lock() {
            pending.clear();
        }
        eng.wake_probe();
    }
}

pub(crate) fn establish_bridge_tunnel_on_stream(
    mut sock: TcpStream,
    eng: Arc<PhoneEngine>,
    fresh_cfg: PhonePairingConfig,
    peer_ip: String,
    transport: String,
    endpoint: String,
) -> bool {
    let host_port = endpoint.trim_start_matches("http://");
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(6)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(6)));
    let (pc_lans, pc_ts) = discover_local_ips_cached(false);
    let plain_body = serde_json::json!({
        "laptopLanIps": pc_lans,
        "laptopTailscaleIp": pc_ts,
    })
    .to_string();
    let Ok(enc_body) = encrypt_e2ee_payload(&fresh_cfg.master_key_hex, plain_body.as_bytes()) else {
        return false;
    };
    let route = "/api/v1/bridge/tunnel";
    let ts = now_ms();
    let mut nonce_raw = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut nonce_raw);
    let nonce_hex = hex::encode(nonce_raw);
    let Ok(sig) = sign_request(
        &fresh_cfg.master_key_hex,
        &fresh_cfg.laptop_device_id,
        &fresh_cfg.phone_device_id,
        "POST",
        route,
        ts,
        &nonce_hex,
        &enc_body,
    ) else {
        return false;
    };
    let req_hdr = format!(
        "POST {route} HTTP/1.1\r\nHost: {host_port}\r\nContent-Length: {}\r\nX-Folio-Device-Id: {}\r\nX-Folio-Target-Id: {}\r\nX-Folio-Timestamp: {ts}\r\nX-Folio-Nonce: {nonce_hex}\r\nX-Folio-Signature: {sig}\r\nX-Folio-Encrypted: 1\r\nConnection: keep-alive\r\n\r\n",
        enc_body.len(),
        fresh_cfg.laptop_device_id,
        fresh_cfg.phone_device_id
    );
    if sock.write_all(req_hdr.as_bytes()).is_ok()
        && sock.write_all(&enc_body).is_ok()
        && sock.flush().is_ok()
    {
        if let Some((status_line, _p, _h, _resp_b)) = read_http_response_head_and_body(&mut sock) {
            if status_line.contains("200") {
                let hint = Some((transport, endpoint));
                run_pc_framed_tunnel_session(sock, eng, fresh_cfg, peer_ip, hint);
                return true;
            }
        }
    }
    false
}

pub(crate) fn spawn_immediate_bridge_tunnel_dial(
    eng: Arc<PhoneEngine>,
    cfg: PhonePairingConfig,
    peer_ip: String,
) {
    if peer_ip.is_empty() || eng.has_live_control_link() {
        return;
    }
    if IMMEDIATE_DIAL_IN_FLIGHT
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    std::thread::spawn(move || {
        let host_port = format!("{}:{}", peer_ip, cfg.port);
        let transport = if peer_ip.starts_with("100.") {
            "tailscale".to_string()
        } else {
            "direct-lan".to_string()
        };
        let endpoint = format!("http://{}", host_port);
        if let Ok(sock_addr) = host_port.parse::<SocketAddr>() {
            if let Ok(sock) = TcpStream::connect_timeout(&sock_addr, Duration::from_millis(2500)) {
                IMMEDIATE_DIAL_IN_FLIGHT.store(false, Ordering::SeqCst);
                if !eng.has_live_control_link() {
                    let _ = establish_bridge_tunnel_on_stream(
                        sock,
                        eng,
                        cfg,
                        peer_ip,
                        transport,
                        endpoint,
                    );
                }
                return;
            }
        }
        IMMEDIATE_DIAL_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
}

pub(crate) fn start_outbound_phone_tunnel(eng: Arc<PhoneEngine>) {
    std::thread::spawn(move || {
        let mut backoff_ms = 1000u64;
        let mut last_tick_wall_ms = now_ms();
        loop {
            let now = now_ms();
            let sleep_resumed = now.saturating_sub(last_tick_wall_ms) > 8_000;
            last_tick_wall_ms = now;
            if sleep_resumed {
                let _ = discover_local_ips_cached(true);
                FORCE_VERIFY_CONTROL_LINK.store(true, Ordering::Relaxed);
            }

            let cfg_opt = eng.config.lock().ok().and_then(|c| c.clone());
            if cfg_opt.is_none() {
                backoff_ms = 1000;
                let (lock, cvar) = &eng.probe_wake;
                if let Ok(woken) = lock.lock() {
                    let _ = cvar.wait_timeout(woken, Duration::from_secs(3));
                }
                last_tick_wall_ms = now_ms();
                continue;
            }

            if eng.has_live_control_link() {
                if FORCE_VERIFY_CONTROL_LINK.swap(false, Ordering::Relaxed) {
                    let _ = eng.send_control_wake();
                }
                backoff_ms = 1000;
                let (lock, cvar) = &eng.probe_wake;
                if let Ok(woken) = lock.lock() {
                    let _ = cvar.wait_timeout(woken, Duration::from_secs(3));
                }
                last_tick_wall_ms = now_ms();
                continue;
            }

            if let Some((transport, endpoint, _latency, fresh_cfg, sock)) =
                eng.connect_endpoint_stream()
            {
                if !eng.has_live_control_link() {
                    let host_port = endpoint.trim_start_matches("http://");
                    let peer_ip = sock
                        .peer_addr()
                        .ok()
                        .map(|a| a.ip().to_string())
                        .unwrap_or_else(|| {
                            host_port
                                .split(':')
                                .next()
                                .unwrap_or_default()
                                .to_string()
                        });
                    if establish_bridge_tunnel_on_stream(
                        sock,
                        Arc::clone(&eng),
                        fresh_cfg,
                        peer_ip,
                        transport,
                        endpoint,
                    ) {
                        backoff_ms = 1000;
                        continue;
                    }
                }
            }

            let (lock, cvar) = &eng.probe_wake;
            if let Ok(woken) = lock.lock() {
                let _ = cvar.wait_timeout(woken, Duration::from_millis(backoff_ms));
            }
            backoff_ms = (backoff_ms * 2).min(3_000);
        }
    });
}

pub(crate) fn read_http_response_head_and_body(
    stream: &mut TcpStream,
) -> Option<(String, String, HashMap<String, String>, Vec<u8>)> {
    let mut raw = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    while raw.len() < 16_384 {
        let n = stream.read(&mut byte).ok()?;
        if n == 0 {
            return None;
        }
        raw.push(byte[0]);
        if raw.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    if !raw.ends_with(b"\r\n\r\n") {
        return None;
    }
    let header_str = String::from_utf8_lossy(&raw[..raw.len() - 4]);
    let mut lines = header_str.split("\r\n");
    let first = lines.next()?.to_string();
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
    let mut body = vec![0u8; content_len];
    if content_len > 0 {
        stream.read_exact(&mut body).ok()?;
    }
    Some((first, String::new(), headers, body))
}
