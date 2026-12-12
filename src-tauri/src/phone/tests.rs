use super::*;
use crate::phone::crypto::{decrypt_e2ee_payload, encrypt_e2ee_payload, now_ms, sign_request};
use crate::phone::discovery::{
    build_pc_here_reply, discover_local_ips_cached, parse_private_lan_ipv4,
    probe_candidates_parallel, recv_udp_until,
};
use crate::phone::notifications::ingest_notification;
use crate::phone::overlay_windows::{compute_drawer_geometry, compute_island_position, NOTIF_OVERLAY_WIDTH};
use crate::phone::pc_server::handle_pc_server_client;
use crate::phone::remote_fs::{normalize_phone_rel_path, rel_path_to_phone_uri};
use hmac::Mac;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[test]
fn verifies_zero_trust_e2ee_and_hmac_signing_and_uri_mapping() {
    let master_key_hex = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let plaintext = b"Folio Zero-Trust Photo Index Payload";
    let encrypted = encrypt_e2ee_payload(master_key_hex, plaintext).expect("encrypt payload");
    assert!(encrypted.len() >= plaintext.len() + 28);
    assert_ne!(&encrypted[12..12 + plaintext.len()], plaintext);

    let decrypted =
        decrypt_e2ee_payload(master_key_hex, &encrypted, true).expect("decrypt payload");
    assert_eq!(decrypted, plaintext);

    let wrong_key = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
    assert!(decrypt_e2ee_payload(wrong_key, &encrypted, true).is_err());

    let sig1 = sign_request(
        master_key_hex,
        "folio-pc-1",
        "folio-android-1",
        "GET",
        "/api/v1/media/photos?since=0",
        1700000000000,
        "aabbccddeeff00112233445566778899",
        b"",
    )
    .expect("sign");
    let sig2 = sign_request(
        master_key_hex,
        "folio-pc-2",
        "folio-android-1",
        "GET",
        "/api/v1/media/photos?since=0",
        1700000000000,
        "aabbccddeeff00112233445566778899",
        b"",
    )
    .expect("sign 2");
    assert_ne!(sig1, sig2);

    assert_eq!(normalize_phone_rel_path("phone://downloads"), "Download");
    assert_eq!(
        normalize_phone_rel_path("phone://downloads/report.pdf"),
        "Download/report.pdf"
    );
    assert_eq!(
        normalize_phone_rel_path("phone://storage/DCIM/Camera/IMG_1.jpg"),
        "DCIM/Camera/IMG_1.jpg"
    );
    assert_eq!(
        rel_path_to_phone_uri("/storage/emulated/0/DCIM/Camera/IMG_1.jpg"),
        "phone://storage/DCIM/Camera/IMG_1.jpg"
    );
}

#[test]
fn caches_local_ips_and_tracks_phone_activity_without_disk_scan() {
    let first = discover_local_ips_cached(true);
    let t0 = Instant::now();
    let second = discover_local_ips_cached(false);
    assert!(t0.elapsed() < Duration::from_millis(50));
    assert_eq!(first, second);

    let eng = engine();
    eng.mark_phone_seen(Some(("direct-lan", "http://192.168.1.50:48210")));
    assert!(eng.last_phone_seen_ms.load(Ordering::Relaxed) > 0);
    let st = eng.connection_state.lock().unwrap().clone();
    assert!(st.0);
    assert_eq!(st.1, "direct-lan");
    assert_eq!(st.2.as_deref(), Some("http://192.168.1.50:48210"));

    eng.mark_phone_seen(Some(("direct-lan", "http://192.168.1.99:48210")));
    let st2 = eng.connection_state.lock().unwrap().clone();
    assert_eq!(st2.2.as_deref(), Some("http://192.168.1.99:48210"));

    set_window_visible(false);
    assert!(!eng.window_visible.load(Ordering::Relaxed));
    set_window_visible(true);
    assert!(eng.window_visible.load(Ordering::Relaxed));
}

#[test]
fn validates_private_lan_ipv4_and_rejects_apipa_tailscale_loopback() {
    assert_eq!(
        parse_private_lan_ipv4("10.249.181.68"),
        Some([10, 249, 181, 68])
    );
    assert_eq!(
        parse_private_lan_ipv4("192.168.0.15"),
        Some([192, 168, 0, 15])
    );
    assert_eq!(
        parse_private_lan_ipv4("172.16.5.20"),
        Some([172, 16, 5, 20])
    );
    assert_eq!(parse_private_lan_ipv4("169.254.123.115"), None);
    assert_eq!(parse_private_lan_ipv4("100.88.12.3"), None);
    assert_eq!(parse_private_lan_ipv4("127.0.0.1"), None);
    assert_eq!(parse_private_lan_ipv4("8.8.8.8"), None);
    assert_eq!(parse_private_lan_ipv4("not-an-ip"), None);
}

#[test]
fn parallel_happy_eyeballs_probe_picks_live_endpoint_fast() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
    let live_port = listener.local_addr().unwrap().port();
    let live_addr = format!("127.0.0.1:{}", live_port);

    let dead_addr = "192.0.2.1:48210".to_string();
    let candidates = vec![
        ("direct-lan".to_string(), dead_addr, Duration::from_millis(800)),
        ("tailscale".to_string(), live_addr.clone(), Duration::from_millis(800)),
    ];

    let t0 = Instant::now();
    let res = probe_candidates_parallel(&candidates).expect("should find live endpoint");
    assert_eq!(res.0, "tailscale");
    assert_eq!(res.1, live_addr);
    assert!(t0.elapsed() < Duration::from_millis(500));
}

#[test]
fn builds_authenticated_pc_here_reply_matching_android_hmac() {
    let cfg = PhonePairingConfig {
        laptop_device_id: "folio-pc-test".to_string(),
        laptop_name: "TestPC".to_string(),
        phone_device_id: "folio-android-test".to_string(),
        phone_name: "TECNO CK6".to_string(),
        phone_model: "TECNO CK6".to_string(),
        lan_ip: "10.249.181.99".to_string(),
        tailscale_ip: None,
        port: PHONE_DEFAULT_PORT,
        master_key_hex: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            .to_string(),
        key_fingerprint: "ABCD-1234-EF56-7890".to_string(),
        paired_at_ms: 1,
    };
    let lans = vec!["10.249.181.68".to_string(), "192.168.1.10".to_string()];
    let reply_bytes = build_pc_here_reply(&cfg, &lans, Some("100.64.1.2")).expect("reply");
    let val: serde_json::Value = serde_json::from_slice(&reply_bytes).expect("json");
    assert_eq!(val["laptopDeviceId"].as_str(), Some("folio-pc-test"));
    assert_eq!(val["laptopTailscaleIp"].as_str(), Some("100.64.1.2"));

    let master = hex::decode(&cfg.master_key_hex).unwrap();
    let mut mac = <crate::phone::crypto::HmacSha256 as Mac>::new_from_slice(&master).unwrap();
    mac.update(b"PC_HERE:folio-pc-test:10.249.181.68,192.168.1.10:100.64.1.2");
    let expected = hex::encode(mac.finalize().into_bytes());
    assert_eq!(val["hmacHex"].as_str(), Some(expected.as_str()));
}

#[test]
fn persistent_control_link_authenticates_pings_wakes_and_cleans_up() {
    let tmp = std::env::temp_dir().join(format!("folio_link_test_{}", now_ms()));
    let _ = fs::create_dir_all(&tmp);
    let master_key_hex =
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string();
    let cfg = PhonePairingConfig {
        laptop_device_id: "folio-pc-linktest".to_string(),
        laptop_name: "LinkPC".to_string(),
        phone_device_id: "folio-android-linktest".to_string(),
        phone_name: "TECNO CK6".to_string(),
        phone_model: "TECNO CK6".to_string(),
        lan_ip: "10.249.181.55".to_string(),
        tailscale_ip: None,
        port: PHONE_DEFAULT_PORT,
        master_key_hex: master_key_hex.clone(),
        key_fingerprint: "1111-2222-3333-4444".to_string(),
        paired_at_ms: now_ms(),
    };

    let eng = Arc::new(PhoneEngine {
        app_handle: Mutex::new(None),
        thumbs_dir: tmp.join("thumbs"),
        files_dir: tmp.join("files"),
        vault_path: tmp.join("vault.sec"),
        index_path: tmp.join("index.json"),
        notif_prefs_path: tmp.join("notif-prefs.json"),
        app_icons_path: tmp.join("app-icons.json"),
        seen_notifs_path: tmp.join("seen-notifs.json"),
        config: Mutex::new(Some(cfg.clone())),
        pending_pair: Mutex::new(None),
        index: Mutex::new(PersistentCacheIndex::default()),
        connection_state: Mutex::new((false, "offline-cache".to_string(), None, None)),
        media_proxy_port: 0,
        media_session_token: "test".to_string(),
        http_agent: ureq::AgentBuilder::new().build(),
        window_visible: AtomicBool::new(true),
        last_phone_seen_ms: AtomicU64::new(0),
        cached_thumb_count: AtomicUsize::new(0),
        probe_wake: (Mutex::new(false), Condvar::new()),
        control_link: Mutex::new(None),
        next_link_id: AtomicU64::new(1),
        next_rpc_id: AtomicU64::new(1),
        pending_rpc: Mutex::new(HashMap::new()),
        notifications: Mutex::new(Vec::new()),
        notif_prefs: Mutex::new(NotificationPrefs::default()),
        app_icons: Mutex::new(HashMap::new()),
        seen_notifs: Mutex::new(HashMap::new()),
    });

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind pc link server");
    let port = listener.local_addr().unwrap().port();
    let eng_srv = Arc::clone(&eng);
    let srv_handle = std::thread::spawn(move || {
        if let Ok((stream, _)) = listener.accept() {
            handle_pc_server_client(stream, eng_srv);
        }
    });

    let mut client = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    client.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let body_plain = serde_json::json!({
        "lanIp": "10.249.181.77",
        "tailscaleIp": "",
        "port": 48210
    })
    .to_string();
    let body_enc = encrypt_e2ee_payload(&master_key_hex, body_plain.as_bytes()).unwrap();
    let ts = now_ms();
    let nonce = "aabbccddeeff00112233445566778899";
    let sig = sign_request(
        &master_key_hex,
        &cfg.phone_device_id,
        &cfg.laptop_device_id,
        "POST",
        "/api/v1/pc/link",
        ts,
        nonce,
        &body_enc,
    )
    .unwrap();
    let hdr = format!(
        "POST /api/v1/pc/link HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\nX-Folio-Device-Id: {}\r\nX-Folio-Target-Id: {}\r\nX-Folio-Timestamp: {}\r\nX-Folio-Nonce: {}\r\nX-Folio-Signature: {}\r\nX-Folio-Encrypted: 1\r\nConnection: keep-alive\r\n\r\n",
        port,
        body_enc.len(),
        cfg.phone_device_id,
        cfg.laptop_device_id,
        ts,
        nonce,
        sig
    );
    client.write_all(hdr.as_bytes()).unwrap();
    client.write_all(&body_enc).unwrap();
    client.flush().unwrap();

    let mut resp_all = Vec::new();
    let mut tmp_buf = [0u8; 4096];
    let hdr_end = loop {
        let n = client.read(&mut tmp_buf).expect("read handshake response");
        assert!(n > 0, "unexpected EOF reading headers");
        resp_all.extend_from_slice(&tmp_buf[..n]);
        if let Some(pos) = resp_all.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let hdr_str = String::from_utf8_lossy(&resp_all[..hdr_end]).to_string();
    assert!(hdr_str.contains("200 OK"), "unexpected response: {}", hdr_str);
    assert!(hdr_str.contains("X-Folio-Control-Link: 1"));
    let content_len: usize = hdr_str
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    while resp_all.len() < hdr_end + content_len {
        let n = client.read(&mut tmp_buf).expect("read handshake body");
        assert!(n > 0, "unexpected EOF reading body");
        resp_all.extend_from_slice(&tmp_buf[..n]);
    }
    let dec_body = decrypt_e2ee_payload(
        &master_key_hex,
        &resp_all[hdr_end..hdr_end + content_len],
        true,
    )
    .expect("decrypt handshake response");
    let resp_json: serde_json::Value = serde_json::from_slice(&dec_body).expect("json");
    assert_eq!(resp_json["ok"].as_bool(), Some(true));

    std::thread::sleep(Duration::from_millis(50));
    assert!(eng.has_live_control_link());
    assert!(eng.get_status().connected);
    assert_eq!(eng.get_status().lan_ip, "10.249.181.77");

    eng.update_connection_state(false, "offline-cache".to_string(), None, None);
    assert!(!eng.get_status().connected);

    client.write_all(b"PING\n").unwrap();
    client.flush().unwrap();
    let mut pong_buf = [0u8; 64];
    let pn = client.read(&mut pong_buf).expect("read PONG");
    assert!(String::from_utf8_lossy(&pong_buf[..pn]).contains("PONG"));
    assert!(eng.get_status().connected, "PING on live link must heal offline state");

    assert!(eng.send_control_wake());
    let mut wake_buf = [0u8; 64];
    let wn = client.read(&mut wake_buf).expect("read WAKE");
    assert!(String::from_utf8_lossy(&wake_buf[..wn]).contains("WAKE"));

    drop(client);
    let _ = srv_handle.join();
    assert!(!eng.has_live_control_link());
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn udp_discovery_survives_windows_connection_reset_and_receives_reply() {
    let closed_port = {
        let tmp_sock = UdpSocket::bind("127.0.0.1:0").expect("bind temp");
        tmp_sock.local_addr().unwrap().port()
    };

    let responder = UdpSocket::bind("127.0.0.1:0").expect("bind responder");
    let responder_addr = responder.local_addr().unwrap();
    let resp_handle = std::thread::spawn(move || {
        let mut rbuf = [0u8; 256];
        if let Ok((_n, src)) = responder.recv_from(&mut rbuf) {
            std::thread::sleep(Duration::from_millis(25));
            let _ = responder.send_to(b"FOLIO_HERE_OK", src);
        }
    });

    let client = UdpSocket::bind("127.0.0.1:0").expect("bind client");
    let _ = client.send_to(b"PROBE", ("127.0.0.1", closed_port));
    let _ = client.send_to(b"PROBE", responder_addr);

    let deadline = Instant::now() + Duration::from_millis(500);
    let result = recv_udp_until(&client, deadline, |data, _src| {
        if data == b"FOLIO_HERE_OK" {
            Some(true)
        } else {
            None
        }
    });
    let _ = resp_handle.join();
    assert_eq!(result, Some(true));
}

fn make_test_notif(
    key: &str,
    pkg: &str,
    group_key: &str,
    is_group_summary: bool,
) -> PhoneNotification {
    PhoneNotification {
        key: key.to_string(),
        package_name: pkg.to_string(),
        app_name: "WhatsApp".to_string(),
        title: if is_group_summary { "WhatsApp" } else { "el" }.to_string(),
        text: "yoyo".to_string(),
        post_time_ms: 1_700_000_000_000,
        messages: Vec::new(),
        lines: Vec::new(),
        links: Vec::new(),
        otp_code: None,
        image_base64: None,
        avatar_base64: None,
        app_icon_base64: None,
        phone_name: Some("TECNO CK6".to_string()),
        is_group_summary,
        group_key: group_key.to_string(),
        actions: Vec::new(),
        dismissed: false,
    }
}

#[test]
fn ingest_notification_suppresses_group_summary_when_child_exists() {
    let mut list = Vec::new();
    let child = make_test_notif("wa:chat:el", "com.whatsapp", "grp:wa", false);
    let (emit1, toast1, sup1) = ingest_notification(&mut list, child);
    assert!(emit1);
    assert!(toast1);
    assert!(sup1.is_empty());
    assert_eq!(list.len(), 1);

    let summary = make_test_notif("wa:summary", "com.whatsapp", "grp:wa", true);
    let (emit2, toast2, sup2) = ingest_notification(&mut list, summary);
    assert!(!emit2);
    assert!(!toast2);
    assert!(sup2.is_empty());
    assert_eq!(list.len(), 1);
}

#[test]
fn ingest_notification_supersedes_earlier_summary_when_child_arrives() {
    let mut list = Vec::new();
    let summary = make_test_notif("wa:summary", "com.whatsapp", "grp:wa", true);
    let (emit1, toast1, sup1) = ingest_notification(&mut list, summary);
    assert!(emit1);
    assert!(toast1);
    assert!(sup1.is_empty());

    let child = make_test_notif("wa:chat:el", "com.whatsapp", "grp:wa", false);
    let (emit2, toast2, sup2) = ingest_notification(&mut list, child);
    assert!(emit2);
    assert!(toast2);
    assert_eq!(sup2, vec!["wa:summary".to_string()]);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].key, "wa:chat:el");
}

#[test]
fn ingest_notification_moves_updated_conversation_to_front_and_dedupes_identical() {
    let mut list = Vec::new();
    let mut n1 = make_test_notif("wa:chat:el", "com.whatsapp", "grp:wa", false);
    n1.post_time_ms = 1_700_000_000_000;
    let mut n2 = make_test_notif("tg:chat:alex", "org.telegram.messenger", "grp:tg", false);
    n2.post_time_ms = 1_700_000_050_000;
    ingest_notification(&mut list, n1.clone());
    ingest_notification(&mut list, n2);
    assert_eq!(list[0].key, "tg:chat:alex");
    assert_eq!(list[1].key, "wa:chat:el");

    let (emit_dup, toast_dup, _) = ingest_notification(&mut list, n1);
    assert!(!emit_dup);
    assert!(!toast_dup);
    assert_eq!(list[0].key, "tg:chat:alex");

    let mut n1_updated = make_test_notif("wa:chat:el", "com.whatsapp", "grp:wa", false);
    n1_updated.text = "new message".to_string();
    n1_updated.post_time_ms = 1_700_000_100_000;
    let (emit_new, toast_new, _) = ingest_notification(&mut list, n1_updated);
    assert!(emit_new);
    assert!(toast_new);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].key, "wa:chat:el");
    assert_eq!(list[0].text, "new message");
}

#[test]
fn ingest_notification_suppresses_stale_replay_toast_and_sorts_newest_first() {
    let mut list = Vec::new();
    let mut newest = make_test_notif("wa:chat:yonatan", "com.whatsapp", "grp:wa", false);
    newest.post_time_ms = 1_700_000_600_000;
    let (emit1, toast1, _) = ingest_notification(&mut list, newest);
    assert!(emit1 && toast1);

    let mut stale = make_test_notif("wa:chat:papa", "com.whatsapp", "grp:wa", false);
    stale.post_time_ms = 1_700_000_300_000;
    stale.messages.push(PhoneNotifMessage {
        sender: "papa".to_string(),
        text: "hello".to_string(),
        time_ms: 1_700_000_300_000,
    });
    let (emit2, toast2, _) = ingest_notification(&mut list, stale);
    assert!(emit2);
    assert!(!toast2);
    assert_eq!(list[0].key, "wa:chat:yonatan");
    assert_eq!(list[1].key, "wa:chat:papa");
}

#[test]
fn computes_right_edge_drawer_and_top_center_island_geometry() {
    let (dx, dy, dw, dh) = compute_drawer_geometry(0.0, 0.0, 1920.0, 1032.0);
    assert_eq!(dw, NOTIF_OVERLAY_WIDTH);
    assert_eq!(dx, 1920.0 - NOTIF_OVERLAY_WIDTH - 12.0);
    assert_eq!(dy, 12.0);
    assert_eq!(dh, 1032.0 - 24.0);

    let (ix, iy) = compute_island_position(0.0, 0.0, 1920.0, 440.0);
    assert_eq!(ix, (1920.0 - 440.0) / 2.0);
    assert_eq!(iy, 12.0);
}

#[test]
fn parses_http_byte_ranges_correctly() {
    use crate::phone::media_proxy::parse_http_range;

    assert_eq!(parse_http_range("bytes=0-99", 1000), Some((0, 99)));
    assert_eq!(parse_http_range("bytes=500-", 1000), Some((500, 999)));
    assert_eq!(parse_http_range("bytes=-200", 1000), Some((800, 999)));
    assert_eq!(parse_http_range("bytes=0-5000", 1000), Some((0, 999)));
    assert_eq!(parse_http_range("bytes=1000-", 1000), None);
    assert_eq!(parse_http_range("bytes=500-200", 1000), None);
    assert_eq!(parse_http_range("bytes=0-0", 0), None);
}

#[test]
fn bidirectional_tunnel_rpc_roundtrip_over_e2ee_stream() {
    use crate::phone::tunnel::{read_tunnel_frame, send_tunnel_rpc, write_tunnel_frame};

    let master_key_hex = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();

    let server_handle = std::thread::spawn(move || {
        let (mut srv, _) = listener.accept().expect("accept");
        let (hdr, body) = read_tunnel_frame(&mut srv, master_key_hex).expect("read req");
        assert_eq!(hdr.get("t").and_then(|v| v.as_str()), Some("req"));
        assert_eq!(hdr.get("p").and_then(|v| v.as_str()), Some("/api/v1/status"));
        assert_eq!(body, b"ping-body");

        let req_id = hdr.get("id").and_then(|v| v.as_u64()).unwrap();
        let res_hdr = serde_json::json!({ "t": "res", "id": req_id, "s": 200 }).to_string();
        let srv_mtx = Mutex::new(srv);
        write_tunnel_frame(&srv_mtx, master_key_hex, &res_hdr, b"ok-pong").expect("write res");
    });

    let client = TcpStream::connect(("127.0.0.1", port)).expect("connect");
    let reader_client = client.try_clone().expect("clone");
    let writer_mtx = Mutex::new(client);
    let eng = engine();

    let eng_c = Arc::clone(&eng);
    let reader_handle = std::thread::spawn(move || {
        let mut rc = reader_client;
        let (hdr, body) = read_tunnel_frame(&mut rc, master_key_hex).expect("read res");
        if hdr.get("t").and_then(|v| v.as_str()) == Some("res") {
            let id = hdr.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
            let s = hdr.get("s").and_then(|v| v.as_u64()).unwrap_or(500) as u16;
            if let Some(tx) = eng_c.pending_rpc.lock().unwrap().remove(&id) {
                let _ = tx.send((s, body));
            }
        }
    });

    let (status, resp) = send_tunnel_rpc(
        &eng,
        master_key_hex,
        &writer_mtx,
        "GET",
        "/api/v1/status",
        b"ping-body",
        Duration::from_secs(3),
    )
    .expect("tunnel rpc");

    assert_eq!(status, 200);
    assert_eq!(resp, b"ok-pong");
    server_handle.join().unwrap();
    reader_handle.join().unwrap();
}
