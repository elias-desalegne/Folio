pub mod crypto;
pub mod discovery;
pub mod media_proxy;
pub mod notifications;
pub mod overlay_windows;
pub mod pc_server;
pub mod remote_fs;
pub mod tunnel;
pub mod types;

#[cfg(test)]
mod tests;

use hmac::Mac;
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

pub use notifications::{handle_folio_protocol_uri, init_windows_app_identity};
pub use overlay_windows::{start_global_notif_hotkey_listener, toggle_notif_overlay};
pub use types::*;

use crypto::{
    compute_key_fingerprint, decrypt_e2ee_payload, encrypt_e2ee_payload, load_encrypted_vault,
    now_ms, save_encrypted_vault, sign_request,
};
use discovery::{
    connect_candidates_parallel, discover_local_ips, discover_phone_via_udp,
    parse_private_lan_ipv4, render_qr_svg, start_background_probe,
    start_udp_roaming_beacon_listener, start_windows_network_change_listener,
    start_windows_power_resume_listener,
};
use media_proxy::start_loopback_media_proxy;
use notifications::ensure_windows_toast_and_protocol_registered;
use pc_server::{start_pairing_callback_listener, start_pc_file_server};
#[allow(unused_imports)]
use tunnel::{send_tunnel_rpc, start_outbound_phone_tunnel, write_tunnel_frame};

pub struct PhoneEngine {
    pub(crate) app_handle: Mutex<Option<AppHandle>>,
    pub(crate) thumbs_dir: PathBuf,
    pub(crate) files_dir: PathBuf,
    pub(crate) vault_path: PathBuf,
    pub(crate) index_path: PathBuf,
    pub(crate) notif_prefs_path: PathBuf,
    pub(crate) app_icons_path: PathBuf,
    pub(crate) seen_notifs_path: PathBuf,
    pub(crate) config: Mutex<Option<PhonePairingConfig>>,
    pub(crate) pending_pair: Mutex<Option<PendingPairingSession>>,
    pub(crate) index: Mutex<PersistentCacheIndex>,
    pub(crate) connection_state: Mutex<(bool, String, Option<String>, Option<u64>)>,
    pub(crate) media_proxy_port: u16,
    pub(crate) media_session_token: String,
    pub(crate) http_agent: ureq::Agent,
    pub(crate) window_visible: AtomicBool,
    pub(crate) last_phone_seen_ms: AtomicU64,
    pub(crate) cached_thumb_count: AtomicUsize,
    pub(crate) probe_wake: (Mutex<bool>, Condvar),
    pub(crate) control_link: Mutex<Option<(u64, String, ControlLinkWriter)>>,
    pub(crate) next_link_id: AtomicU64,
    pub(crate) next_rpc_id: AtomicU64,
    pub(crate) pending_rpc: Mutex<HashMap<u64, std::sync::mpsc::Sender<(u16, Vec<u8>)>>>,
    pub(crate) notifications: Mutex<Vec<PhoneNotification>>,
    pub(crate) notif_prefs: Mutex<NotificationPrefs>,
    pub(crate) app_icons: Mutex<HashMap<String, String>>,
    pub(crate) seen_notifs: Mutex<HashMap<String, String>>,
}

static PHONE_ENGINE: OnceLock<Arc<PhoneEngine>> = OnceLock::new();
static INITIAL_WINDOW_VISIBLE: AtomicBool = AtomicBool::new(true);
pub(crate) static FORCE_VERIFY_CONTROL_LINK: AtomicBool = AtomicBool::new(false);
static LAST_MULTI_SUBNET_SWEEP_MS: AtomicU64 = AtomicU64::new(0);
static CONSECUTIVE_PROBE_MISSES: AtomicUsize = AtomicUsize::new(0);
pub(crate) static LOCAL_IP_CACHE: OnceLock<
    Mutex<Option<(Instant, String, Vec<String>, Option<String>)>>,
> = OnceLock::new();

pub fn set_initial_window_visible(visible: bool) {
    INITIAL_WINDOW_VISIBLE.store(visible, Ordering::Relaxed);
}

pub fn engine() -> Arc<PhoneEngine> {
    PHONE_ENGINE
        .get_or_init(|| {
            let base = dirs::data_local_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Folio")
                .join("phone-cache");
            let thumbs_dir = base.join("thumbs");
            let files_dir = base.join("files");
            let _ = fs::create_dir_all(&thumbs_dir);
            let _ = fs::create_dir_all(&files_dir);

            let vault_path = base.join("phone-vault.sec");
            let index_path = base.join("index.json");
            let notif_prefs_path = base.join("notif-prefs.json");
            let app_icons_path = base.join("app-icons.json");
            let seen_notifs_path = base.join("seen-notifs.json");

            let config = load_encrypted_vault(&vault_path);
            let index = fs::read_to_string(&index_path)
                .ok()
                .and_then(|s| serde_json::from_str::<PersistentCacheIndex>(&s).ok())
                .unwrap_or_default();
            let notif_prefs = fs::read_to_string(&notif_prefs_path)
                .ok()
                .and_then(|s| serde_json::from_str::<NotificationPrefs>(&s).ok())
                .unwrap_or_default();
            let app_icons = fs::read_to_string(&app_icons_path)
                .ok()
                .and_then(|s| serde_json::from_str::<HashMap<String, String>>(&s).ok())
                .unwrap_or_default();
            let seen_notifs = fs::read_to_string(&seen_notifs_path)
                .ok()
                .and_then(|s| serde_json::from_str::<HashMap<String, String>>(&s).ok())
                .unwrap_or_default();

            let mut token_bytes = [0u8; 32];
            rand::thread_rng().fill_bytes(&mut token_bytes);
            let media_session_token = hex::encode(token_bytes);

            let media_proxy_port = 0;

            let http_agent = ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_millis(3800))
                .timeout_read(Duration::from_secs(30))
                .timeout_write(Duration::from_secs(30))
                .build();

            let initial_thumb_count = fs::read_dir(&thumbs_dir).map(|rd| rd.count()).unwrap_or(0);

            let eng = Arc::new(PhoneEngine {
                app_handle: Mutex::new(None),
                thumbs_dir,
                files_dir,
                vault_path,
                index_path,
                notif_prefs_path,
                app_icons_path,
                seen_notifs_path,
                config: Mutex::new(config),
                pending_pair: Mutex::new(None),
                index: Mutex::new(index),
                connection_state: Mutex::new((false, "unpaired".to_string(), None, None)),
                media_proxy_port,
                media_session_token,
                http_agent,
                window_visible: AtomicBool::new(INITIAL_WINDOW_VISIBLE.load(Ordering::Relaxed)),
                last_phone_seen_ms: AtomicU64::new(0),
                cached_thumb_count: AtomicUsize::new(initial_thumb_count),
                probe_wake: (Mutex::new(false), Condvar::new()),
                control_link: Mutex::new(None),
                next_link_id: AtomicU64::new(1),
                next_rpc_id: AtomicU64::new(1),
                pending_rpc: Mutex::new(HashMap::new()),
                notifications: Mutex::new(Vec::new()),
                notif_prefs: Mutex::new(notif_prefs),
                app_icons: Mutex::new(app_icons),
                seen_notifs: Mutex::new(seen_notifs),
            });

            // Phone connection and file sharing are disabled.
            let _ = (
                start_loopback_media_proxy,
                start_pairing_callback_listener,
                start_pc_file_server,
                start_udp_roaming_beacon_listener,
                start_windows_network_change_listener,
                start_windows_power_resume_listener,
                start_outbound_phone_tunnel,
                start_background_probe,
                ensure_windows_toast_and_protocol_registered,
            );

            eng
        })
        .clone()
}

pub fn set_app_handle(app: AppHandle) {
    let eng = engine();
    if let Ok(mut g) = eng.app_handle.lock() {
        *g = Some(app);
    };
}

pub fn set_window_visible(visible: bool) {
    let eng = engine();
    eng.window_visible.store(visible, Ordering::Relaxed);
    if visible {
        eng.wake_probe();
    }
}

pub fn on_window_focused() {
    let eng = engine();
    eng.window_visible.store(true, Ordering::Relaxed);
    let age_ms = now_ms().saturating_sub(eng.last_phone_seen_ms.load(Ordering::Relaxed));
    let connected = eng
        .connection_state
        .lock()
        .map(|s| s.0)
        .unwrap_or(false);
    if !connected || !eng.has_live_control_link() || age_ms > 1_500 {
        FORCE_VERIFY_CONTROL_LINK.store(true, Ordering::Relaxed);
        eng.wake_probe();
    }
}

impl PhoneEngine {
    pub fn wake_probe(&self) {
        let (lock, cvar) = &self.probe_wake;
        if let Ok(mut woken) = lock.lock() {
            *woken = true;
            cvar.notify_all();
        }
    }

    pub fn emit_status_changed(&self) {
        let app_opt = self.app_handle.lock().ok().and_then(|g| g.clone());
        if let Some(app) = app_opt {
            let status = self.get_status();
            let _ = app.emit("phone-status-changed", status);
        }
    }

    pub fn has_live_control_link(&self) -> bool {
        self.control_link
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false)
    }

    pub fn control_link_peer_ip(&self) -> Option<String> {
        self.control_link
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|(_, ip, _)| ip.clone()))
    }

    pub fn send_control_wake(&self) -> bool {
        let mut guard = match self.control_link.lock() {
            Ok(g) => g,
            Err(_) => return false,
        };
        if let Some((_, _, ref mut mode)) = *guard {
            let ok = match mode {
                ControlLinkWriter::LegacyLine(ref mut stream) => {
                    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
                    if stream.write_all(b"WAKE\n").is_ok() {
                        let _ = stream.flush();
                        true
                    } else {
                        false
                    }
                }
                ControlLinkWriter::FramedTunnel(ref writer_mtx, ref master_key_hex) => {
                    write_tunnel_frame(writer_mtx, master_key_hex, r#"{"t":"wake"}"#, &[]).is_ok()
                }
            };
            if ok {
                return true;
            }
            *guard = None;
        }
        false
    }

    pub fn mark_phone_seen(&self, transport_hint: Option<(&str, &str)>) {
        self.last_phone_seen_ms.store(now_ms(), Ordering::Relaxed);
        CONSECUTIVE_PROBE_MISSES.store(0, Ordering::Relaxed);
        let mut changed = false;
        if let Some((transport, endpoint)) = transport_hint {
            if let Ok(mut st) = self.connection_state.lock() {
                if !st.0 {
                    *st = (
                        true,
                        transport.to_string(),
                        Some(endpoint.to_string()),
                        st.3,
                    );
                    changed = true;
                } else if st.1 != transport || st.2.as_deref() != Some(endpoint) {
                    st.1 = transport.to_string();
                    st.2 = Some(endpoint.to_string());
                    changed = true;
                }
            }
        }
        if changed {
            self.emit_status_changed();
        }
    }

    pub fn save_index(&self) {
        if let Ok(idx) = self.index.lock() {
            if let Ok(json) = serde_json::to_string(&*idx) {
                let _ = fs::write(&self.index_path, json);
            }
        }
    }

    pub(crate) fn update_connection_state(
        &self,
        connected: bool,
        transport: String,
        endpoint: Option<String>,
        latency: Option<u64>,
    ) {
        let mut changed = false;
        if let Ok(mut st) = self.connection_state.lock() {
            if st.0 != connected || st.1 != transport || st.2 != endpoint {
                changed = true;
            }
            *st = (connected, transport, endpoint, latency);
        }
        if changed {
            self.emit_status_changed();
        }
    }

    fn send_unicast_udp_wake_nudge(&self, cfg: &PhonePairingConfig, target_ip: &str) {
        if target_ip.is_empty() {
            return;
        }
        let Ok(master) = hex::decode(&cfg.master_key_hex) else {
            return;
        };
        let Ok(mut mac) = <crypto::HmacSha256 as Mac>::new_from_slice(&master) else {
            return;
        };
        let ts = now_ms();
        mac.update(
            format!("DISCOVER:{}:{}:{}", cfg.laptop_device_id, cfg.phone_device_id, ts).as_bytes(),
        );
        let hmac_hex = hex::encode(mac.finalize().into_bytes());
        let pkt = serde_json::json!({
            "laptopDeviceId": cfg.laptop_device_id,
            "phoneDeviceId": cfg.phone_device_id,
            "ts": ts,
            "hmacHex": hmac_hex
        })
        .to_string();
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            let _ = sock.send_to(pkt.as_bytes(), (target_ip, PHONE_DISCOVER_UDP_PORT));
        }
    }

    pub fn connect_endpoint_stream(
        &self,
    ) -> Option<(String, String, u64, PhonePairingConfig, TcpStream)> {
        let cfg = self.config.lock().ok()?.clone()?;

        if !self.has_live_control_link() && !cfg.lan_ip.is_empty() {
            self.send_unicast_udp_wake_nudge(&cfg, &cfg.lan_ip);
        }

        let lan_timeout = Duration::from_millis(4200);
        let mut candidates: Vec<(String, String, Duration)> = Vec::new();
        if !cfg.lan_ip.is_empty() {
            candidates.push((
                "direct-lan".to_string(),
                format!("{}:{}", cfg.lan_ip, cfg.port),
                lan_timeout,
            ));
        }
        if let Some(peer_ip) = self.control_link_peer_ip() {
            if !peer_ip.is_empty() && peer_ip != cfg.lan_ip && !peer_ip.starts_with("100.") {
                candidates.push((
                    "direct-lan".to_string(),
                    format!("{}:{}", peer_ip, cfg.port),
                    lan_timeout,
                ));
            }
        }
        if let Some(ref ts) = cfg.tailscale_ip {
            if !ts.is_empty() {
                candidates.push((
                    "tailscale".to_string(),
                    format!("{}:{}", ts, cfg.port),
                    Duration::from_millis(2800),
                ));
            }
        }

        if let Some((transport, addr_str, latency, stream)) = connect_candidates_parallel(&candidates) {
            let mut active_cfg = cfg;
            if transport == "direct-lan" {
                if let Some((host, _)) = addr_str.rsplit_once(':') {
                    if !host.is_empty()
                        && host != active_cfg.lan_ip
                        && parse_private_lan_ipv4(host).is_some()
                    {
                        active_cfg.lan_ip = host.to_string();
                        if let Ok(mut g) = self.config.lock() {
                            if let Some(ref mut c) = *g {
                                c.lan_ip = host.to_string();
                                let _ = save_encrypted_vault(&self.vault_path, c);
                            }
                        }
                    }
                }
            }
            let endpoint = format!("http://{}", addr_str);
            CONSECUTIVE_PROBE_MISSES.store(0, Ordering::Relaxed);
            return Some((transport, endpoint, latency, active_cfg, stream));
        }

        let now = now_ms();
        let last_seen = self.last_phone_seen_ms.load(Ordering::Relaxed);
        let last_sweep = LAST_MULTI_SUBNET_SWEEP_MS.load(Ordering::Relaxed);
        if (cfg.lan_ip.is_empty() || now.saturating_sub(last_seen) >= 45_000)
            && now.saturating_sub(last_sweep) >= 30_000
        {
            LAST_MULTI_SUBNET_SWEEP_MS.store(now, Ordering::Relaxed);
            if let Some((new_lan, new_ts)) = discover_phone_via_udp(self) {
                let mut retry_candidates: Vec<(String, String, Duration)> = Vec::new();
                if !new_lan.is_empty() {
                    retry_candidates.push((
                        "direct-lan".to_string(),
                        format!("{}:{}", new_lan, cfg.port),
                        Duration::from_millis(4200),
                    ));
                }
                if let Some(ref ts) = new_ts {
                    if !ts.is_empty() {
                        retry_candidates.push((
                            "tailscale".to_string(),
                            format!("{}:{}", ts, cfg.port),
                            Duration::from_millis(2800),
                        ));
                    }
                }
                if let Some((transport, addr_str, latency, stream)) =
                    connect_candidates_parallel(&retry_candidates)
                {
                    let updated_cfg = self.config.lock().ok().and_then(|c| c.clone()).unwrap_or(cfg);
                    let endpoint = format!("http://{}", addr_str);
                    CONSECUTIVE_PROBE_MISSES.store(0, Ordering::Relaxed);
                    return Some((transport, endpoint, latency, updated_cfg, stream));
                }
            }
        }

        if !self.has_live_control_link() {
            let misses = CONSECUTIVE_PROBE_MISSES.fetch_add(1, Ordering::Relaxed) + 1;
            if misses >= 2 {
                self.update_connection_state(false, "offline-cache".to_string(), None, None);
            }
        }
        None
    }

    pub fn probe_and_select_endpoint(&self) -> Option<(String, String, u64, PhonePairingConfig)> {
        let (transport, endpoint, latency, cfg, _stream) = self.connect_endpoint_stream()?;
        self.last_phone_seen_ms.store(now_ms(), Ordering::Relaxed);
        self.update_connection_state(true, transport.clone(), Some(endpoint.clone()), Some(latency));
        Some((transport, endpoint, latency, cfg))
    }

    fn execute_signed_http(
        &self,
        cfg: &PhonePairingConfig,
        base_url: &str,
        method: &str,
        path_and_query: &str,
        payload_bytes: &[u8],
        encrypt_body: bool,
    ) -> Result<Vec<u8>, String> {
        let ts = now_ms();
        let mut nonce_raw = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut nonce_raw);
        let nonce_hex = hex::encode(nonce_raw);

        let sig = sign_request(
            &cfg.master_key_hex,
            &cfg.laptop_device_id,
            &cfg.phone_device_id,
            method,
            path_and_query,
            ts,
            &nonce_hex,
            payload_bytes,
        )?;

        let url = format!("{}{}", base_url, path_and_query);
        let req = self
            .http_agent
            .request(method, &url)
            .set("X-Folio-Device-Id", &cfg.laptop_device_id)
            .set("X-Folio-Target-Id", &cfg.phone_device_id)
            .set("X-Folio-Timestamp", &ts.to_string())
            .set("X-Folio-Nonce", &nonce_hex)
            .set("X-Folio-Signature", &sig)
            .set("X-Folio-Encrypted", if encrypt_body { "1" } else { "0" });

        let resp = if method == "GET" || method == "DELETE" {
            req.call()
        } else {
            req.send_bytes(payload_bytes)
        }
        .map_err(|e| format!("Phone request failed: {}", e))?;

        let is_enc_resp = resp
            .header("X-Folio-Encrypted")
            .map(|v| v == "1")
            .unwrap_or(false);

        let mut raw_resp = Vec::new();
        resp.into_reader()
            .read_to_end(&mut raw_resp)
            .map_err(|e| e.to_string())?;

        self.last_phone_seen_ms.store(now_ms(), Ordering::Relaxed);
        decrypt_e2ee_payload(&cfg.master_key_hex, &raw_resp, is_enc_resp)
    }

    pub(crate) fn signed_request(
        &self,
        _method: &str,
        _path_and_query: &str,
        _body: &[u8],
        _encrypt_body: bool,
    ) -> Result<Vec<u8>, String> {
        Err("Phone connection and file sharing are disabled.".to_string())
    }

    #[allow(dead_code)]
    pub(crate) fn signed_request_disabled_impl(
        &self,
        method: &str,
        path_and_query: &str,
        body: &[u8],
        encrypt_body: bool,
    ) -> Result<Vec<u8>, String> {
        // 1. Prefer the active bidirectional E2EE tunnel (0 TCP handshakes, NAT/firewall friendly).
        let tunnel_handle = self.control_link.lock().ok().and_then(|g| {
            g.as_ref().and_then(|(_, _, writer)| match writer {
                ControlLinkWriter::FramedTunnel(mtx, key) => Some((Arc::clone(mtx), key.clone())),
                ControlLinkWriter::LegacyLine(_) => None,
            })
        });

        if let Some((writer_mtx, master_key_hex)) = tunnel_handle {
            if body.len() <= 48 * 1024 * 1024 {
                if let Ok((status, resp_bytes)) = send_tunnel_rpc(
                    self,
                    &master_key_hex,
                    &writer_mtx,
                    method,
                    path_and_query,
                    body,
                    Duration::from_secs(20),
                ) {
                    self.last_phone_seen_ms.store(now_ms(), Ordering::Relaxed);
                    if (200..300).contains(&status) {
                        return Ok(resp_bytes);
                    }
                    return Err(format!(
                        "Phone returned HTTP {}: {}",
                        status,
                        String::from_utf8_lossy(&resp_bytes)
                    ));
                }
            }
        }

        // 2. Fall back to direct signed HTTP if no tunnel is live or payload is oversized.
        let cfg = self
            .config
            .lock()
            .ok()
            .and_then(|c| c.clone())
            .ok_or_else(|| "Phone is not paired yet".to_string())?;

        let payload_bytes = if encrypt_body && !body.is_empty() {
            encrypt_e2ee_payload(&cfg.master_key_hex, body)?
        } else {
            body.to_vec()
        };

        let warm_endpoint = {
            let age_ms = now_ms().saturating_sub(self.last_phone_seen_ms.load(Ordering::Relaxed));
            if age_ms < 15_000 || self.has_live_control_link() {
                self.connection_state
                    .lock()
                    .ok()
                    .and_then(|st| if st.0 { st.2.clone() } else { None })
            } else {
                None
            }
        };

        if let Some(ep) = warm_endpoint {
            if let Ok(bytes) = self.execute_signed_http(
                &cfg,
                &ep,
                method,
                path_and_query,
                &payload_bytes,
                encrypt_body,
            ) {
                return Ok(bytes);
            }
        }

        let (_transport, base_url, _latency, fresh_cfg) = self
            .probe_and_select_endpoint()
            .ok_or_else(|| {
                "Phone is currently unreachable on LAN or Tailscale (using offline cache)".to_string()
            })?;

        self.execute_signed_http(
            &fresh_cfg,
            &base_url,
            method,
            path_and_query,
            &payload_bytes,
            encrypt_body,
        )
    }

    pub fn get_status(&self) -> PhoneStatus {
        let cfg_opt = self.config.lock().ok().and_then(|c| c.clone());
        let cached_thumbs = self.cached_thumb_count.load(Ordering::Relaxed);

        if let Some(cfg) = cfg_opt {
            let (connected, transport, active_endpoint, latency_ms) = self
                .connection_state
                .lock()
                .map(|s| s.clone())
                .unwrap_or((false, "offline-cache".to_string(), None, None));

            let (total_space, available_space, photo_count, last_sync_ms) = self
                .index
                .lock()
                .map(|idx| {
                    (
                        idx.total_space,
                        idx.available_space,
                        idx.photos.len(),
                        idx.last_sync_ms,
                    )
                })
                .unwrap_or((0, 0, 0, 0));

            PhoneStatus {
                paired: true,
                connected,
                transport,
                active_endpoint,
                latency_ms,
                phone_name: cfg.phone_name,
                phone_model: cfg.phone_model,
                lan_ip: cfg.lan_ip,
                tailscale_ip: cfg.tailscale_ip,
                key_fingerprint: cfg.key_fingerprint,
                total_space,
                available_space,
                photo_count,
                cached_thumb_count: cached_thumbs,
                last_sync_ms,
                media_proxy_port: self.media_proxy_port,
                media_session_token: self.media_session_token.clone(),
                security_mode: "Zero-Trust E2EE (AES-256-GCM + HMAC-SHA256 + DPAPI Vault)"
                    .to_string(),
            }
        } else {
            PhoneStatus {
                paired: false,
                connected: false,
                transport: "unpaired".to_string(),
                active_endpoint: None,
                latency_ms: None,
                phone_name: String::new(),
                phone_model: String::new(),
                lan_ip: String::new(),
                tailscale_ip: None,
                key_fingerprint: String::new(),
                total_space: 0,
                available_space: 0,
                photo_count: 0,
                cached_thumb_count: cached_thumbs,
                last_sync_ms: 0,
                media_proxy_port: self.media_proxy_port,
                media_session_token: self.media_session_token.clone(),
                security_mode: "Zero-Trust E2EE (AES-256-GCM + HMAC-SHA256 + DPAPI Vault)"
                    .to_string(),
            }
        }
    }

    pub fn refresh_live_status(&self) -> PhoneStatus {
        if let Ok(bytes) = self.signed_request("GET", "/api/v1/status", &[], false) {
            if let Ok(remote) = serde_json::from_slice::<RemoteStatusResponse>(&bytes) {
                if let Ok(mut idx) = self.index.lock() {
                    idx.total_space = remote.total_space;
                    idx.available_space = remote.available_space;
                    idx.last_sync_ms = now_ms();
                }
                if let Ok(mut cfg_guard) = self.config.lock() {
                    if let Some(ref mut cfg) = *cfg_guard {
                        if let Some(ts) = remote.tailscale_ip {
                            if !ts.is_empty() {
                                cfg.tailscale_ip = Some(ts);
                            }
                        }
                        if let Some(lan) = remote.lan_ip {
                            if !lan.is_empty() {
                                cfg.lan_ip = lan;
                            }
                        }
                        let _ = save_encrypted_vault(&self.vault_path, cfg);
                    }
                }
                self.save_index();
            }
        }
        self.get_status()
    }

    pub fn start_pairing_session(&self) -> Result<PendingPairingSession, String> {
        let (lan_ips, tailscale_ip) = discover_local_ips();
        let laptop_name =
            std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Folio-Laptop".to_string());

        let mut id_bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut id_bytes);
        let laptop_device_id = format!("folio-pc-{}", hex::encode(&id_bytes[0..8]));
        let session_id = hex::encode(&id_bytes[8..16]);

        let mut secret_bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut secret_bytes);
        let pairing_secret_hex = hex::encode(secret_bytes);

        let mut pin_num = [0u8; 4];
        rand::thread_rng().fill_bytes(&mut pin_num);
        let pin_val = (u32::from_le_bytes(pin_num) % 900_000) + 100_000;
        let pin_code = pin_val.to_string();

        let qr_json = serde_json::json!({
            "v": 1,
            "sid": session_id,
            "pcId": laptop_device_id,
            "pcName": laptop_name,
            "lanIps": lan_ips,
            "tsIp": tailscale_ip,
            "port": LAPTOP_PAIR_PORT,
            "secret": pairing_secret_hex,
            "pin": pin_code
        });
        let qr_payload = qr_json.to_string();
        let qr_svg = render_qr_svg(&qr_payload);

        let session = PendingPairingSession {
            session_id,
            laptop_device_id,
            laptop_name,
            laptop_lan_ips: lan_ips,
            laptop_tailscale_ip: tailscale_ip,
            callback_port: LAPTOP_PAIR_PORT,
            pairing_secret_hex,
            pin_code,
            qr_svg,
            qr_payload,
            expires_at_ms: now_ms() + 10 * 60 * 1000,
        };

        if let Ok(mut guard) = self.pending_pair.lock() {
            *guard = Some(session.clone());
        }
        Ok(session)
    }

    pub fn pair_with_phone_direct(
        &self,
        phone_ip: &str,
        phone_tailscale_ip: Option<String>,
        port: u16,
        pin_code: &str,
        shared_secret_override: Option<String>,
    ) -> Result<PhoneStatus, String> {
        let clean_ip = phone_ip.trim();
        if clean_ip.is_empty() {
            return Err("Please enter your phone's IP address".to_string());
        }

        let pending = self.pending_pair.lock().ok().and_then(|p| p.clone());
        let laptop_device_id = pending
            .as_ref()
            .map(|p| p.laptop_device_id.clone())
            .unwrap_or_else(|| {
                let mut b = [0u8; 8];
                rand::thread_rng().fill_bytes(&mut b);
                format!("folio-pc-{}", hex::encode(b))
            });
        let laptop_name =
            std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Folio-Laptop".to_string());

        let base_secret = shared_secret_override
            .filter(|s| !s.trim().is_empty())
            .or_else(|| pending.as_ref().map(|p| p.pairing_secret_hex.clone()))
            .unwrap_or_else(|| {
                let mut h = Sha256::new();
                h.update(b"FOLIO_PIN_PAIR_V1:");
                h.update(pin_code.trim().as_bytes());
                hex::encode(h.finalize())
            });

        let (laptop_lan_ips, laptop_ts_ip) = discover_local_ips();
        let pair_url = format!("http://{}:{}/api/v1/pair/request", clean_ip, port);
        let req_body = serde_json::json!({
            "laptopDeviceId": laptop_device_id,
            "laptopName": laptop_name,
            "laptopLanIps": laptop_lan_ips,
            "laptopTailscaleIp": laptop_ts_ip,
            "pinCode": pin_code.trim(),
            "pairingSecretHex": base_secret,
        });

        let resp = match self.http_agent.post(&pair_url).send_json(req_body) {
            Ok(r) => r,
            Err(ureq::Error::Status(403, _)) => {
                return Err("Incorrect 6-digit Pairing PIN. Check the PIN shown in Folio on your phone.".to_string());
            }
            Err(ureq::Error::Status(code, _)) => {
                return Err(format!("Phone rejected pairing request (HTTP {})", code));
            }
            Err(_) => {
                return Err(format!(
                    "Could not reach your phone at {}:{}. Make sure Folio is open on your phone on the same Wi-Fi or Tailscale.",
                    clean_ip, port
                ));
            }
        };

        let val = resp
            .into_json::<serde_json::Value>()
            .map_err(|e| format!("Invalid pairing response from phone: {}", e))?;

        let phone_device_id = val
            .get("phoneDeviceId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Phone did not return a valid device ID".to_string())?
            .to_string();
        let phone_name = val
            .get("phoneName")
            .and_then(|v| v.as_str())
            .unwrap_or("Android Phone")
            .to_string();
        let phone_model = val
            .get("phoneModel")
            .and_then(|v| v.as_str())
            .unwrap_or("Android Companion")
            .to_string();
        let mut detected_ts = phone_tailscale_ip.filter(|s| !s.trim().is_empty());
        if let Some(ts) = val.get("tailscaleIp").and_then(|v| v.as_str()) {
            if !ts.is_empty() {
                detected_ts = Some(ts.to_string());
            }
        }
        let master_key_hex = val
            .get("masterKeyHex")
            .and_then(|v| v.as_str())
            .filter(|mk| mk.len() == 64)
            .ok_or_else(|| "Phone did not return a valid mutual encryption key".to_string())?
            .to_string();
        let total_space = val
            .get("totalSpace")
            .and_then(|v| v.as_u64())
            .unwrap_or(128_000_000_000u64);
        let available_space = val
            .get("availableSpace")
            .and_then(|v| v.as_u64())
            .unwrap_or(64_000_000_000u64);

        let key_fingerprint =
            compute_key_fingerprint(&master_key_hex, &laptop_device_id, &phone_device_id);

        let cfg = PhonePairingConfig {
            laptop_device_id,
            laptop_name,
            phone_device_id,
            phone_name,
            phone_model,
            lan_ip: clean_ip.to_string(),
            tailscale_ip: detected_ts,
            port,
            master_key_hex,
            key_fingerprint,
            paired_at_ms: now_ms(),
        };

        save_encrypted_vault(&self.vault_path, &cfg)?;
        if let Ok(mut guard) = self.config.lock() {
            *guard = Some(cfg);
        }
        if let Ok(mut idx) = self.index.lock() {
            idx.total_space = total_space;
            idx.available_space = available_space;
        }
        self.save_index();
        self.wake_probe();
        Ok(self.refresh_live_status())
    }

    pub fn unpair_phone(&self) -> Result<PhoneStatus, String> {
        if let Ok(mut guard) = self.config.lock() {
            *guard = None;
        }
        if let Ok(mut link) = self.control_link.lock() {
            *link = None;
        }
        let _ = fs::remove_file(&self.vault_path);
        self.update_connection_state(false, "unpaired".to_string(), None, None);
        Ok(self.get_status())
    }
}

#[tauri::command]
pub async fn get_phone_status(_refresh_live: Option<bool>) -> Result<PhoneStatus, String> {
    Ok(PhoneStatus {
        paired: false,
        connected: false,
        transport: "disabled".to_string(),
        active_endpoint: None,
        latency_ms: None,
        phone_name: String::new(),
        phone_model: String::new(),
        lan_ip: String::new(),
        tailscale_ip: None,
        key_fingerprint: String::new(),
        total_space: 0,
        available_space: 0,
        photo_count: 0,
        cached_thumb_count: 0,
        last_sync_ms: 0,
        media_proxy_port: 0,
        media_session_token: String::new(),
        security_mode: "Disabled".to_string(),
    })
}

#[tauri::command]
pub async fn start_phone_pairing() -> Result<PendingPairingSession, String> {
    Err("Phone connection and file sharing are disabled.".to_string())
}

#[tauri::command]
pub async fn complete_phone_pairing_direct(
    _phone_ip: String,
    _phone_tailscale_ip: Option<String>,
    _port: Option<u16>,
    _pin_code: String,
    _shared_secret: Option<String>,
) -> Result<PhoneStatus, String> {
    Err("Phone connection and file sharing are disabled.".to_string())
}

#[tauri::command]
pub async fn unpair_phone() -> Result<PhoneStatus, String> {
    tauri::async_runtime::spawn_blocking(move || engine().unpair_phone())
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn sync_phone_now() -> Result<PhoneStatus, String> {
    Err("Phone connection and file sharing are disabled.".to_string())
}

#[tauri::command]
pub async fn send_to_phone(
    _sources: Vec<String>,
    _target_uri: Option<String>,
) -> Result<Vec<String>, String> {
    Err("Phone connection and file sharing are disabled.".to_string())
}

#[tauri::command]
pub async fn push_apk_update_to_phone(_apk_path: Option<String>) -> Result<String, String> {
    Err("Phone connection and file sharing are disabled.".to_string())
}
