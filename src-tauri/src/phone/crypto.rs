use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use super::types::{EncryptedEnvelope, PhonePairingConfig};

pub(crate) type HmacSha256 = Hmac<Sha256>;

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Derives a machine+user bound 256-bit vault key on Windows so that even if `phone-vault.sec`
/// is copied to another PC running Folio, it cannot be decrypted.
pub(crate) fn derive_local_vault_key() -> [u8; 32] {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "folio-user".to_string());
    let computer = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "folio-pc".to_string());
    let appdata = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(b"FOLIO_ZERO_TRUST_LOCAL_VAULT_V1:");
    hasher.update(user.as_bytes());
    hasher.update(b"|");
    hasher.update(computer.as_bytes());
    hasher.update(b"|");
    hasher.update(appdata.as_bytes());
    let digest = hasher.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&digest);
    key
}

pub(crate) fn save_encrypted_vault(path: &Path, cfg: &PhonePairingConfig) -> Result<(), String> {
    let json = serde_json::to_vec(cfg).map_err(|e| e.to_string())?;
    let key = derive_local_vault_key();
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?;
    let mut iv = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut iv);
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&iv), json.as_ref())
        .map_err(|e| format!("Vault encryption error: {}", e))?;
    let env = EncryptedEnvelope {
        iv_hex: hex::encode(iv),
        ciphertext_b64: B64.encode(ciphertext),
    };
    let serialized = serde_json::to_string_pretty(&env).map_err(|e| e.to_string())?;
    fs::write(path, serialized).map_err(|e| e.to_string())
}

pub(crate) fn load_encrypted_vault(path: &Path) -> Option<PhonePairingConfig> {
    let raw = fs::read_to_string(path).ok()?;
    let env: EncryptedEnvelope = serde_json::from_str(&raw).ok()?;
    let iv = hex::decode(&env.iv_hex).ok()?;
    if iv.len() != 12 {
        return None;
    }
    let ciphertext = B64.decode(&env.ciphertext_b64).ok()?;
    let key = derive_local_vault_key();
    let cipher = Aes256Gcm::new_from_slice(&key).ok()?;
    let plain = cipher
        .decrypt(Nonce::from_slice(&iv), ciphertext.as_ref())
        .ok()?;
    serde_json::from_slice(&plain).ok()
}

/// Derive the 256-bit payload encryption key from the master pairing key
pub(crate) fn derive_payload_key(master_key_hex: &str) -> Result<[u8; 32], String> {
    let master = hex::decode(master_key_hex).map_err(|e| e.to_string())?;
    let mut mac = <HmacSha256 as Mac>::new_from_slice(&master).map_err(|e| e.to_string())?;
    mac.update(b"FOLIO_E2EE_AES256GCM_KEY_V1");
    let res = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&res);
    Ok(out)
}

/// Encrypts a byte payload with AES-256-GCM using the paired E2EE key
pub fn encrypt_e2ee_payload(master_key_hex: &str, plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let key = derive_payload_key(master_key_hex)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?;
    let mut iv = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut iv);
    let ct = cipher
        .encrypt(Nonce::from_slice(&iv), plaintext)
        .map_err(|e| format!("AES-256-GCM encrypt failed: {}", e))?;
    let mut framed = Vec::with_capacity(12 + ct.len());
    framed.extend_from_slice(&iv);
    framed.extend_from_slice(&ct);
    Ok(framed)
}

/// Decrypts an AES-256-GCM framed payload (`[12-byte IV][ciphertext + 16-byte GCM tag]`)
/// If the phone sent raw bytes (when `X-Folio-Encrypted: 0`), handles both transparently.
pub fn decrypt_e2ee_payload(
    master_key_hex: &str,
    framed: &[u8],
    is_encrypted_header: bool,
) -> Result<Vec<u8>, String> {
    if !is_encrypted_header {
        return Ok(framed.to_vec());
    }
    if framed.len() < 28 {
        return Err("Encrypted payload too short".to_string());
    }
    let key = derive_payload_key(master_key_hex)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?;
    let iv = &framed[0..12];
    let ct = &framed[12..];
    cipher
        .decrypt(Nonce::from_slice(iv), ct)
        .map_err(|_| "AES-256-GCM authentication tag verification failed".to_string())
}

/// Computes the replay-protected HMAC-SHA256 request signature
pub(crate) fn sign_request(
    master_key_hex: &str,
    laptop_device_id: &str,
    phone_device_id: &str,
    method: &str,
    path_and_query: &str,
    timestamp_ms: u64,
    nonce_hex: &str,
    body_bytes: &[u8],
) -> Result<String, String> {
    let master = hex::decode(master_key_hex).map_err(|e| e.to_string())?;
    let mut body_hasher = Sha256::new();
    body_hasher.update(body_bytes);
    let body_hash_hex = hex::encode(body_hasher.finalize());

    let canonical = format!(
        "FOLIO-V1\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        laptop_device_id,
        phone_device_id,
        method.to_uppercase(),
        path_and_query,
        timestamp_ms,
        nonce_hex,
        body_hash_hex
    );

    let mut mac = <HmacSha256 as Mac>::new_from_slice(&master).map_err(|e| e.to_string())?;
    mac.update(canonical.as_bytes());
    Ok(hex::encode(mac.finalize().into_bytes()))
}

pub(crate) fn compute_key_fingerprint(
    master_key_hex: &str,
    laptop_id: &str,
    phone_id: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"FOLIO_KEY_FINGERPRINT_V1:");
    hasher.update(master_key_hex.as_bytes());
    hasher.update(b":");
    hasher.update(laptop_id.as_bytes());
    hasher.update(b":");
    hasher.update(phone_id.as_bytes());
    let h = hex::encode_upper(hasher.finalize());
    format!("{}-{}-{}-{}", &h[0..4], &h[4..8], &h[8..12], &h[12..16])
}

/// Helper to run a CLI command silently without flashing a console window on Windows
pub(crate) fn run_hidden_command(
    program: &str,
    args: &[&str],
) -> std::io::Result<std::process::Output> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.output()
}
