use std::collections::HashMap;
use std::fs;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use super::PhoneEngine;

pub(crate) fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub(crate) fn url_decode(s: &str) -> String {
    let mut bytes = Vec::with_capacity(s.len());
    let raw = s.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            if let Ok(hex_str) = std::str::from_utf8(&raw[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    bytes.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if raw[i] == b'+' {
            bytes.push(b' ');
            i += 1;
            continue;
        }
        bytes.push(raw[i]);
        i += 1;
    }
    String::from_utf8_lossy(&bytes).to_string()
}

pub(crate) fn parse_query_params(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(url_decode(k), url_decode(v));
        }
    }
    map
}

pub(crate) fn mime_for_ext(ext: &str) -> &'static str {
    match ext.to_lowercase().as_str() {
        "webp" => "image/webp",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "m4a" | "aac" => "audio/mp4",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Parses an HTTP `Range: bytes=start-end` header against `total_len`.
pub(crate) fn parse_http_range(range_hdr: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = range_hdr.trim().strip_prefix("bytes=")?;
    let (start_s, end_s) = spec.split_once('-')?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();

    if start_s.is_empty() {
        let suffix_len: u64 = end_s.parse().ok()?;
        if suffix_len == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix_len);
        return Some((start, total_len - 1));
    }

    let start: u64 = start_s.parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_s.is_empty() {
        total_len - 1
    } else {
        end_s.parse::<u64>().ok()?.min(total_len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

fn stream_file_range(
    stream: &mut TcpStream,
    file: &mut fs::File,
    start: u64,
    len: u64,
) -> std::io::Result<()> {
    file.seek(SeekFrom::Start(start))?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf = [0u8; 64 * 1024];
    let mut remaining = len;
    while remaining > 0 {
        let to_read = (remaining as usize).min(buf.len());
        let n = reader.read(&mut buf[..to_read])?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    stream.flush()
}

/// Fast multi-threaded local loopback proxy (`127.0.0.1:<port>`) that serves cached thumbnails
/// in <0.1ms from SSD or fetches & decrypts them from the phone on the fly.
pub(crate) fn start_loopback_media_proxy(listener: TcpListener, eng: Arc<PhoneEngine>) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let eng_clone = Arc::clone(&eng);
            std::thread::spawn(move || {
                handle_loopback_client(stream, eng_clone);
            });
        }
    });
}

fn handle_loopback_client(mut stream: TcpStream, eng: Arc<PhoneEngine>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0u8; 4096];
    let n = match stream.read(&mut buf) {
        Ok(n) if n > 0 => n,
        _ => return,
    };
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let first_line = match req_str.lines().next() {
        Some(l) => l,
        None => return,
    };
    let mut parts = first_line.split_whitespace();
    let _method = parts.next().unwrap_or("GET");
    let full_target = parts.next().unwrap_or("/");

    let mut range_header: Option<String> = None;
    for line in req_str.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("range") {
                range_header = Some(v.trim().to_string());
                break;
            }
        }
    }

    let (route, query) = full_target.split_once('?').unwrap_or((full_target, ""));
    let params = parse_query_params(query);

    // Verify ephemeral session token so only this Folio WebView can access the loopback proxy
    let token = params.get("st").map(|s| s.as_str()).unwrap_or("");
    if token != eng.media_session_token {
        let resp = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes());
        return;
    }

    let phone_uri = match params.get("path") {
        Some(p) => p.clone(),
        None => {
            let resp = "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(resp.as_bytes());
            return;
        }
    };

    if route == "/thumb" {
        if let Ok(path) = eng.ensure_thumbnail_cached(&phone_uri) {
            if let Ok(bytes) = fs::read(&path) {
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/webp\r\nContent-Length: {}\r\nCache-Control: public, max-age=31536000, immutable\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
                    bytes.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(&bytes);
                return;
            }
        }
        // Fallback sleek SVG thumbnail placeholder if offline & not cached yet
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 120"><rect width="120" height="120" fill="#131924" rx="12"/><circle cx="44" cy="44" r="10" fill="#38bdf8" opacity="0.6"/><path d="M20 92 L50 60 L72 80 L88 64 L104 92 Z" fill="#60a5fa" opacity="0.45"/></svg>"##;
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: image/svg+xml\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
            svg.len()
        );
        let _ = stream.write_all(hdr.as_bytes());
        let _ = stream.write_all(svg);
    } else if route == "/file" {
        if let Ok(local_path) = eng.ensure_full_file_cached(&phone_uri) {
            if let Ok(mut file) = fs::File::open(&local_path) {
                let total_len = file.metadata().map(|m| m.len()).unwrap_or(0);
                let ext = local_path
                    .extension()
                    .map(|e| e.to_string_lossy().to_string())
                    .unwrap_or_default();
                let mime = mime_for_ext(&ext);

                if let Some(ref rh) = range_header {
                    if let Some((start, end)) = parse_http_range(rh, total_len) {
                        let chunk_len = end - start + 1;
                        let hdr = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Type: {}\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
                            mime, chunk_len, start, end, total_len
                        );
                        if stream.write_all(hdr.as_bytes()).is_ok() {
                            let _ = stream_file_range(&mut stream, &mut file, start, chunk_len);
                        }
                        return;
                    }
                    let hdr = format!(
                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        total_len
                    );
                    let _ = stream.write_all(hdr.as_bytes());
                    return;
                }

                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
                    mime, total_len
                );
                if stream.write_all(hdr.as_bytes()).is_ok() {
                    let _ = stream_file_range(&mut stream, &mut file, 0, total_len);
                }
                return;
            }
        }
        let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let _ = stream.write_all(resp.as_bytes());
    }
}
