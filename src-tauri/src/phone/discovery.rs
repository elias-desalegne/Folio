use hmac::Mac;
use qrcodegen::{QrCode, QrCodeEcc};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::crypto::{now_ms, run_hidden_command, save_encrypted_vault, HmacSha256};
use super::tunnel::spawn_immediate_bridge_tunnel_dial;
use super::types::{DiscoveredPhone, PhonePairingConfig, PHONE_BEACON_UDP_PORT, PHONE_DISCOVER_UDP_PORT};
use super::{engine, PhoneEngine, FORCE_VERIFY_CONTROL_LINK, LOCAL_IP_CACHE};

/// Discover local LAN IPv4 and Tailscale IPv4 addresses on this Windows laptop.
/// Uses a 120s cache keyed by primary outbound IP so repeated heartbeats spawn zero child processes.
pub fn discover_local_ips_cached(force_refresh: bool) -> (Vec<String>, Option<String>) {
    let mut primary_ip = String::new();

    // 1. Primary outbound LAN IP via UDP socket connect trick (no packets sent, <0.05ms)
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip().to_string();
                if !ip.starts_with("127.") && !ip.starts_with("100.") {
                    primary_ip = ip;
                }
            }
        }
    }

    let cache = LOCAL_IP_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if !force_refresh {
        if let Ok(guard) = cache.lock() {
            if let Some((ts, ref cached_primary, ref lans, ref ts_ip)) = *guard {
                if ts.elapsed() < Duration::from_secs(120) && *cached_primary == primary_ip {
                    return (lans.clone(), ts_ip.clone());
                }
            }
        }
    }

    let mut lan_ips = Vec::new();
    let mut tailscale_ip = None;
    if !primary_ip.is_empty() {
        lan_ips.push(primary_ip.clone());
    }

    // 2. Check Tailscale CLI if installed (hidden, zero window flash)
    if let Ok(out) = run_hidden_command("tailscale", &["ip", "-4"]) {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if let Some(first_line) = s.lines().next() {
                let ip = first_line.trim();
                if ip.starts_with("100.") {
                    tailscale_ip = Some(ip.to_string());
                }
            }
        }
    }

    // 3. Also inspect `ipconfig` on Windows for additional physical LAN & Tailscale adapters (hidden),
    // skipping virtual adapters (WSL, Hyper-V, Docker, VMware, VirtualBox) that waste phone connect time.
    if let Ok(out) = run_hidden_command("ipconfig", &[]) {
        let text = String::from_utf8_lossy(&out.stdout);
        let mut current_adapter_virtual = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !line.starts_with(' ') && !line.starts_with('\t') && trimmed.ends_with(':') {
                let lower = trimmed.to_lowercase();
                current_adapter_virtual = lower.contains("wsl")
                    || lower.contains("hyper-v")
                    || lower.contains("vethernet")
                    || lower.contains("vmware")
                    || lower.contains("virtualbox")
                    || lower.contains("docker")
                    || lower.contains("loopback")
                    || lower.contains("bluetooth")
                    || lower.contains("teredo")
                    || lower.contains("isatap")
                    || lower.contains("npcap");
                continue;
            }
            if line.contains("IPv4") {
                if let Some(colon) = line.find(':') {
                    let ip = line[colon + 1..].trim().to_string();
                    if ip.starts_with("100.") && tailscale_ip.is_none() {
                        tailscale_ip = Some(ip);
                    } else if !current_adapter_virtual
                        && (ip.starts_with("192.168.")
                            || ip.starts_with("10.")
                            || ip.starts_with("172."))
                        && !lan_ips.contains(&ip)
                    {
                        lan_ips.push(ip);
                    }
                }
            }
        }
    }

    if let Ok(mut guard) = cache.lock() {
        *guard = Some((
            Instant::now(),
            primary_ip,
            lan_ips.clone(),
            tailscale_ip.clone(),
        ));
    }

    (lan_ips, tailscale_ip)
}

/// Discover local LAN IPv4 and Tailscale IPv4 addresses (fresh lookup for pairing).
pub fn discover_local_ips() -> (Vec<String>, Option<String>) {
    discover_local_ips_cached(true)
}

/// Generate a crisp inline SVG string for a QR code
pub(crate) fn render_qr_svg(payload: &str) -> String {
    let qr = match QrCode::encode_text(payload, QrCodeEcc::Medium) {
        Ok(q) => q,
        Err(_) => return String::new(),
    };
    let size = qr.size();
    let border = 2;
    let dim = size + border * 2;
    let mut path_data = String::with_capacity((size * size) as usize * 12);
    for y in 0..size {
        for x in 0..size {
            if qr.get_module(x, y) {
                path_data.push_str(&format!("M{},{}h1v1h-1z ", x + border, y + border));
            }
        }
    }
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {dim} {dim}" shape-rendering="crispEdges"><rect width="100%" height="100%" fill="#ffffff" rx="2"/><path d="{path_data}" fill="#090d16"/></svg>"##
    )
}

/// Extracts `(a, b, c, d)` octets for a valid private LAN IPv4 address (excluding loopback, APIPA, Tailscale).
pub(crate) fn parse_private_lan_ipv4(ip: &str) -> Option<[u8; 4]> {
    let addr: std::net::Ipv4Addr = ip.trim().parse().ok()?;
    let o = addr.octets();
    if o[0] == 127 || (o[0] == 169 && o[1] == 254) || o[0] == 100 {
        return None;
    }
    let is_private = o[0] == 10
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 172 && (16..=31).contains(&o[1]));
    if is_private {
        Some(o)
    } else {
        None
    }
}

/// Parallel Happy-Eyeballs TCP connector across all candidate `(transport, "ip:port", timeout)` entries.
/// Returns the first connected `(transport, addr_str, latency_ms, TcpStream)` so the caller can reuse
/// the connected socket immediately without a second TCP handshake!
pub(crate) fn connect_candidates_parallel(
    candidates: &[(String, String, Duration)],
) -> Option<(String, String, u64, TcpStream)> {
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() == 1 {
        let (transport, addr_str, timeout) = &candidates[0];
        let sock_addr = addr_str.parse::<SocketAddr>().ok()?;
        let start = Instant::now();
        if let Ok(stream) = TcpStream::connect_timeout(&sock_addr, *timeout) {
            return Some((
                transport.clone(),
                addr_str.clone(),
                start.elapsed().as_millis() as u64,
                stream,
            ));
        }
        return None;
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let mut max_timeout = Duration::from_millis(900);
    for (transport, addr_str, timeout) in candidates {
        if *timeout > max_timeout {
            max_timeout = *timeout;
        }
        let Ok(sock_addr) = addr_str.parse::<SocketAddr>() else {
            continue;
        };
        let tx_c = tx.clone();
        let t_c = transport.clone();
        let a_c = addr_str.clone();
        let to = *timeout;
        std::thread::spawn(move || {
            let start = Instant::now();
            if let Ok(stream) = TcpStream::connect_timeout(&sock_addr, to) {
                let _ = tx_c.send((t_c, a_c, start.elapsed().as_millis() as u64, stream));
            }
        });
    }
    drop(tx);
    rx.recv_timeout(max_timeout + Duration::from_millis(100)).ok()
}

#[cfg(test)]
pub(crate) fn probe_candidates_parallel(
    candidates: &[(String, String, Duration)],
) -> Option<(String, String, u64)> {
    connect_candidates_parallel(candidates).map(|(t, a, l, _s)| (t, a, l))
}

/// Reads UDP datagrams from `sock` until `deadline` or until `on_packet` returns `Some(T)`.
/// Crucially ignores Windows `WSAECONNRESET` (10054) caused by ICMP Port Unreachable responses
/// during a `/24` unicast sweep, instead of aborting the receive loop prematurely.
pub(crate) fn recv_udp_until<T, F>(
    sock: &UdpSocket,
    deadline: Instant,
    mut on_packet: F,
) -> Option<T>
where
    F: FnMut(&[u8], SocketAddr) -> Option<T>,
{
    let mut buf = [0u8; 1024];
    loop {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return None;
        }
        let _ = sock.set_read_timeout(Some(rem));
        match sock.recv_from(&mut buf) {
            Ok((n, src)) => {
                if let Some(found) = on_packet(&buf[..n], src) {
                    return Some(found);
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => return None,
        }
    }
}

/// Quietly discovers the paired phone via UDP without any `/24` host-range scanning.
/// Sends unicast `DISCOVER` to the saved LAN/Tailscale IPs and at most a single local broadcast packet per interface.
pub(crate) fn discover_phone_via_udp(eng: &PhoneEngine) -> Option<(String, Option<String>)> {
    let cfg = eng.config.lock().ok()?.clone()?;
    let master = hex::decode(&cfg.master_key_hex).ok()?;
    let mut mac = <HmacSha256 as Mac>::new_from_slice(&master).ok()?;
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
    let pkt_bytes = pkt.as_bytes();

    if !cfg.lan_ip.is_empty() {
        if let Ok(unicast_sock) = UdpSocket::bind("0.0.0.0:0") {
            let _ = unicast_sock.send_to(pkt_bytes, (cfg.lan_ip.as_str(), PHONE_DISCOVER_UDP_PORT));
            let fast_deadline = Instant::now() + Duration::from_millis(350);
            if let Some((resolved_lan, ts_ip)) = recv_udp_until(&unicast_sock, fast_deadline, |data, src| {
                let val = serde_json::from_slice::<serde_json::Value>(data).ok()?;
                let phone_id = val.get("phoneDeviceId").and_then(|v| v.as_str()).unwrap_or("");
                if phone_id != cfg.phone_device_id {
                    return None;
                }
                let reported_lan = val.get("lanIp").and_then(|v| v.as_str()).unwrap_or("");
                let ts_ip = val
                    .get("tailscaleIp")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                let sig = val.get("hmacHex").and_then(|v| v.as_str()).unwrap_or("");
                let mut mac2 = <HmacSha256 as Mac>::new_from_slice(&master).ok()?;
                mac2.update(
                    format!("HERE:{}:{}:{}", phone_id, reported_lan, ts_ip.as_deref().unwrap_or("")).as_bytes(),
                );
                let expected = hex::encode(mac2.finalize().into_bytes());
                if !expected.eq_ignore_ascii_case(sig) {
                    return None;
                }
                let src_ip = src.ip().to_string();
                let resolved_lan = if parse_private_lan_ipv4(&src_ip).is_some() {
                    src_ip
                } else if !reported_lan.is_empty() {
                    reported_lan.to_string()
                } else {
                    src_ip
                };
                Some((resolved_lan, ts_ip))
            }) {
                return Some((resolved_lan, ts_ip));
            }
        }
    }

    let (lan_ips, _ts_ip) = discover_local_ips_cached(true);
    let mut bound_sockets: Vec<UdpSocket> = Vec::new();

    for local_ip in &lan_ips {
        let Some(octets) = parse_private_lan_ipv4(local_ip) else {
            continue;
        };
        if let Ok(sock) = UdpSocket::bind(format!("{}:0", local_ip)) {
            let _ = sock.set_broadcast(true);
            let _ = sock.send_to(pkt_bytes, ("255.255.255.255", PHONE_DISCOVER_UDP_PORT));
            let _ = sock.send_to(
                pkt_bytes,
                (format!("{}.{}.{}.255", octets[0], octets[1], octets[2]), PHONE_DISCOVER_UDP_PORT),
            );
            bound_sockets.push(sock);
        }
    }

    if bound_sockets.is_empty() {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            let _ = sock.set_broadcast(true);
            let _ = sock.send_to(pkt_bytes, ("255.255.255.255", PHONE_DISCOVER_UDP_PORT));
            bound_sockets.push(sock);
        }
    }

    let parse_here_reply = |data: &[u8], src: SocketAddr| -> Option<(String, Option<String>)> {
        let val = serde_json::from_slice::<serde_json::Value>(data).ok()?;
        let phone_id = val.get("phoneDeviceId").and_then(|v| v.as_str()).unwrap_or("");
        if phone_id != cfg.phone_device_id {
            return None;
        }
        let reported_lan = val.get("lanIp").and_then(|v| v.as_str()).unwrap_or("");
        let ts_ip = val
            .get("tailscaleIp")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let sig = val.get("hmacHex").and_then(|v| v.as_str()).unwrap_or("");

        let mut mac2 = <HmacSha256 as Mac>::new_from_slice(&master).ok()?;
        mac2.update(
            format!(
                "HERE:{}:{}:{}",
                phone_id,
                reported_lan,
                ts_ip.as_deref().unwrap_or("")
            )
            .as_bytes(),
        );
        let expected = hex::encode(mac2.finalize().into_bytes());
        if !expected.eq_ignore_ascii_case(sig) {
            return None;
        }

        let src_ip = src.ip().to_string();
        let resolved_lan = if parse_private_lan_ipv4(&src_ip).is_some() {
            src_ip
        } else if !reported_lan.is_empty() {
            reported_lan.to_string()
        } else {
            src_ip
        };
        Some((resolved_lan, ts_ip))
    };

    for sock in &bound_sockets {
        let deadline = Instant::now() + Duration::from_millis(320);
        if let Some((resolved_lan, ts_ip)) = recv_udp_until(sock, deadline, parse_here_reply) {
            if let Ok(mut g) = eng.config.lock() {
                if let Some(ref mut c) = *g {
                    c.lan_ip = resolved_lan.clone();
                    if ts_ip.is_some() {
                        c.tailscale_ip = ts_ip.clone();
                    }
                    let _ = save_encrypted_vault(&eng.vault_path, c);
                }
            }
            return Some((resolved_lan, ts_ip));
        }
    }
    None
}

#[cfg(target_os = "windows")]
pub(crate) fn start_windows_network_change_listener(eng: Arc<PhoneEngine>) {
    use std::ffi::c_void;
    use std::mem::transmute;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(lp_lib_file_name: *const u8) -> isize;
        fn GetProcAddress(h_module: isize, lp_proc_name: *const u8) -> *const c_void;
    }

    type FnNotifyAddrChange = unsafe extern "system" fn(*mut c_void, *mut c_void) -> u32;

    std::thread::spawn(move || {
        let notify_fn: Option<FnNotifyAddrChange> = unsafe {
            let h = LoadLibraryA(b"iphlpapi.dll\0".as_ptr());
            if h == 0 {
                None
            } else {
                let p = GetProcAddress(h, b"NotifyAddrChange\0".as_ptr());
                if p.is_null() {
                    None
                } else {
                    Some(transmute(p))
                }
            }
        };
        let Some(notify_addr_change) = notify_fn else {
            return;
        };
        loop {
            let rc = unsafe { notify_addr_change(std::ptr::null_mut(), std::ptr::null_mut()) };
            if rc == 0 {
                std::thread::sleep(Duration::from_millis(150));
                let _ = discover_local_ips_cached(true);
                FORCE_VERIFY_CONTROL_LINK.store(true, Ordering::Relaxed);
                eng.wake_probe();
            } else {
                std::thread::sleep(Duration::from_secs(5));
            }
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn start_windows_network_change_listener(_eng: Arc<PhoneEngine>) {}

#[cfg(target_os = "windows")]
pub(crate) fn start_windows_power_resume_listener(eng: Arc<PhoneEngine>) {
    use std::ffi::c_void;
    use std::mem::transmute;

    const DEVICE_NOTIFY_CALLBACK: u32 = 2;
    const PBT_APMRESUMESUSPEND: u32 = 0x0007;
    const PBT_APMRESUMEAUTOMATIC: u32 = 0x0012;

    #[repr(C)]
    struct DeviceNotifySubscribeParameters {
        callback: unsafe extern "system" fn(
            context: *mut c_void,
            type_: u32,
            setting: *mut c_void,
        ) -> u32,
        context: *mut c_void,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(lp_lib_file_name: *const u8) -> isize;
        fn GetProcAddress(h_module: isize, lp_proc_name: *const u8) -> *const c_void;
    }

    type FnPowerRegisterSuspendResumeNotification = unsafe extern "system" fn(
        flags: u32,
        recipient: *const DeviceNotifySubscribeParameters,
        registration_handle: *mut *mut c_void,
    ) -> u32;

    unsafe extern "system" fn on_power_event(
        _context: *mut c_void,
        type_: u32,
        _setting: *mut c_void,
    ) -> u32 {
        if type_ == PBT_APMRESUMEAUTOMATIC || type_ == PBT_APMRESUMESUSPEND {
            std::thread::spawn(|| {
                let _ = discover_local_ips_cached(true);
                FORCE_VERIFY_CONTROL_LINK.store(true, Ordering::Relaxed);
                engine().wake_probe();
            });
        }
        0
    }

    let _ = eng;
    std::thread::spawn(move || unsafe {
        let h = LoadLibraryA(b"powrprof.dll\0".as_ptr());
        if h == 0 {
            return;
        }
        let p = GetProcAddress(h, b"PowerRegisterSuspendResumeNotification\0".as_ptr());
        if p.is_null() {
            return;
        }
        let register_fn: FnPowerRegisterSuspendResumeNotification = transmute(p);
        let params = Box::leak(Box::new(DeviceNotifySubscribeParameters {
            callback: on_power_event,
            context: std::ptr::null_mut(),
        }));
        let mut handle: *mut c_void = std::ptr::null_mut();
        let _ = register_fn(
            DEVICE_NOTIFY_CALLBACK,
            params as *const DeviceNotifySubscribeParameters,
            &mut handle,
        );
    });
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn start_windows_power_resume_listener(_eng: Arc<PhoneEngine>) {}

pub(crate) fn start_background_probe(eng: Arc<PhoneEngine>) {
    std::thread::spawn(move || {
        let mut offline_streak: u32 = 0;
        let mut last_loop_wall_ms: u64 = now_ms();
        let mut last_wait_ms: u64 = 0;
        loop {
            let visible = eng.window_visible.load(Ordering::Relaxed);
            let has_config = eng.config.lock().map(|c| c.is_some()).unwrap_or(false);

            if !visible || !has_config {
                offline_streak = 0;
                let (lock, cvar) = &eng.probe_wake;
                if let Ok(woken) = lock.lock() {
                    if let Ok(mut guard) = cvar.wait_while(woken, |w| !*w) {
                        *guard = false;
                    }
                }
                last_loop_wall_ms = now_ms();
                last_wait_ms = 0;
                continue;
            }

            let current_ms = now_ms();
            let sleep_resumed =
                last_wait_ms > 0 && current_ms.saturating_sub(last_loop_wall_ms) > last_wait_ms + 3_500;
            if sleep_resumed {
                offline_streak = 0;
                let _ = discover_local_ips_cached(true);
                FORCE_VERIFY_CONTROL_LINK.store(true, Ordering::Relaxed);
            }
            last_loop_wall_ms = now_ms();

            let last_seen = eng.last_phone_seen_ms.load(Ordering::Relaxed);
            let age_ms = now_ms().saturating_sub(last_seen);
            let has_link = eng.has_live_control_link();
            let force_check = FORCE_VERIFY_CONTROL_LINK.swap(false, Ordering::Relaxed);

            if has_link {
                if force_check || age_ms > 15_000 {
                    let _ = eng.send_control_wake();
                }
                offline_streak = 0;
            } else {
                offline_streak = (offline_streak + 1).min(10);
            }

            let wait_secs = if has_link {
                8
            } else if offline_streak <= 6 {
                2
            } else {
                4
            };
            last_wait_ms = wait_secs * 1000;

            let (lock, cvar) = &eng.probe_wake;
            if let Ok(mut woken) = lock.lock() {
                if !*woken {
                    if let Ok((g, _)) = cvar.wait_timeout(woken, Duration::from_secs(wait_secs)) {
                        woken = g;
                    } else {
                        continue;
                    }
                }
                *woken = false;
            }
        }
    });
}

#[tauri::command]
pub async fn discover_unpaired_phones() -> Result<Vec<DiscoveredPhone>, String> {
    Ok(Vec::new())
}

/// Builds an HMAC-signed `PC_HERE` UDP reply so a roaming phone that sent a `BEACON`
/// immediately learns the laptop's current LAN & Tailscale IPs (even if the laptop's DHCP IP changed!).
pub(crate) fn build_pc_here_reply(
    cfg: &PhonePairingConfig,
    pc_lans: &[String],
    pc_ts: Option<&str>,
) -> Option<Vec<u8>> {
    let master = hex::decode(&cfg.master_key_hex).ok()?;
    let mut mac = <HmacSha256 as Mac>::new_from_slice(&master).ok()?;
    let lans_joined = pc_lans.join(",");
    let ts_str = pc_ts.unwrap_or("");
    mac.update(format!("PC_HERE:{}:{}:{}", cfg.laptop_device_id, lans_joined, ts_str).as_bytes());
    let hmac_hex = hex::encode(mac.finalize().into_bytes());
    let payload = serde_json::json!({
        "laptopDeviceId": cfg.laptop_device_id,
        "laptopLanIps": pc_lans,
        "laptopTailscaleIp": ts_str,
        "hmacHex": hmac_hex
    })
    .to_string();
    Some(payload.into_bytes())
}

pub(crate) fn start_udp_roaming_beacon_listener(eng: Arc<PhoneEngine>) {
    std::thread::spawn(move || {
        let sock = loop {
            match UdpSocket::bind(("0.0.0.0", PHONE_BEACON_UDP_PORT)) {
                Ok(s) => break s,
                Err(_) => std::thread::sleep(Duration::from_secs(1)),
            }
        };
        let mut buf = [0u8; 1024];
        loop {
            let Ok((n, src)) = sock.recv_from(&mut buf) else {
                continue;
            };
            let Ok(val) = serde_json::from_slice::<serde_json::Value>(&buf[..n]) else {
                continue;
            };
            if val.get("type").and_then(|v| v.as_str()) == Some("FOLIO_PAIR_FIND") {
                if let Ok(p_guard) = eng.pending_pair.lock() {
                    if let Some(ref pending) = *p_guard {
                        if pending.expires_at_ms > now_ms() {
                            let (pc_lans, pc_ts) = discover_local_ips_cached(false);
                            let offer = serde_json::json!({
                                "type": "FOLIO_PAIR_OFFER",
                                "sid": pending.session_id,
                                "pcId": pending.laptop_device_id,
                                "pcName": pending.laptop_name,
                                "lanIps": pc_lans,
                                "tsIp": pc_ts.unwrap_or_default(),
                                "port": pending.callback_port,
                            })
                            .to_string();
                            let _ = sock.send_to(offer.as_bytes(), src);
                        }
                    }
                }
                continue;
            }
            let phone_id = val.get("phoneDeviceId").and_then(|v| v.as_str()).unwrap_or("");
            let reported_lan = val.get("lanIp").and_then(|v| v.as_str()).unwrap_or("");
            let ts_ip = val.get("tailscaleIp").and_then(|v| v.as_str()).unwrap_or("");
            let sig = val.get("hmacHex").and_then(|v| v.as_str()).unwrap_or("");

            let mut verified_cfg: Option<PhonePairingConfig> = None;
            let mut seen_hint: Option<(String, String)> = None;

            if let Ok(mut g) = eng.config.lock() {
                if let Some(ref mut cfg) = *g {
                    if cfg.phone_device_id != phone_id {
                        continue;
                    }
                    if let Ok(master) = hex::decode(&cfg.master_key_hex) {
                        if let Ok(mut mac) = <HmacSha256 as Mac>::new_from_slice(&master) {
                            mac.update(
                                format!("BEACON:{}:{}:{}", phone_id, reported_lan, ts_ip).as_bytes(),
                            );
                            let expected = hex::encode(mac.finalize().into_bytes());
                            if !expected.eq_ignore_ascii_case(sig) {
                                continue;
                            }
                            let src_ip = src.ip().to_string();
                            let resolved_lan = if parse_private_lan_ipv4(&src_ip).is_some() {
                                src_ip
                            } else {
                                reported_lan.to_string()
                            };
                            let mut changed = false;
                            if !resolved_lan.is_empty() && cfg.lan_ip != resolved_lan {
                                cfg.lan_ip = resolved_lan;
                                changed = true;
                            }
                            if !ts_ip.is_empty() && cfg.tailscale_ip.as_deref() != Some(ts_ip) {
                                cfg.tailscale_ip = Some(ts_ip.to_string());
                                changed = true;
                            }
                            if changed {
                                let _ = save_encrypted_vault(&eng.vault_path, cfg);
                            }
                            if !cfg.lan_ip.is_empty() {
                                seen_hint = Some((
                                    "direct-lan".to_string(),
                                    format!("http://{}:{}", cfg.lan_ip, cfg.port),
                                ));
                            } else if let Some(ref ts) = cfg.tailscale_ip {
                                seen_hint = Some((
                                    "tailscale".to_string(),
                                    format!("http://{}:{}", ts, cfg.port),
                                ));
                            }
                            verified_cfg = Some(cfg.clone());
                        }
                    }
                }
            }

            if let Some(cfg_snap) = verified_cfg {
                if eng.has_live_control_link() {
                    if let Some((ref t, ref ep)) = seen_hint {
                        eng.mark_phone_seen(Some((t.as_str(), ep.as_str())));
                    } else {
                        eng.mark_phone_seen(None);
                    }
                } else {
                    eng.last_phone_seen_ms.store(now_ms(), Ordering::Relaxed);
                }
                let (pc_lans, pc_ts) = discover_local_ips_cached(false);
                if let Some(reply_bytes) = build_pc_here_reply(&cfg_snap, &pc_lans, pc_ts.as_deref())
                {
                    let _ = sock.send_to(&reply_bytes, src);
                }
                if !eng.has_live_control_link() {
                    let target_ip = cfg_snap.lan_ip.clone();
                    spawn_immediate_bridge_tunnel_dial(Arc::clone(&eng), cfg_snap, target_ip);
                    eng.wake_probe();
                }
            }
        }
    });
}
