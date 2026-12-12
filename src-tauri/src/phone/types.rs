use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

use crate::fs::FileEntry;

pub const PHONE_DEFAULT_PORT: u16 = 48210;
pub const LAPTOP_PAIR_PORT: u16 = 48211;
pub const LAPTOP_PC_SERVER_PORT: u16 = 48212;
pub const PHONE_BEACON_UDP_PORT: u16 = 48213;
pub const PHONE_DISCOVER_UDP_PORT: u16 = 48214;
pub const FOLIO_AUMID: &str = "com.folio.filemanager";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhonePairingConfig {
    pub laptop_device_id: String,
    pub laptop_name: String,
    pub phone_device_id: String,
    pub phone_name: String,
    pub phone_model: String,
    pub lan_ip: String,
    pub tailscale_ip: Option<String>,
    pub port: u16,
    pub master_key_hex: String,
    pub key_fingerprint: String,
    pub paired_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPairingSession {
    pub session_id: String,
    pub laptop_device_id: String,
    pub laptop_name: String,
    pub laptop_lan_ips: Vec<String>,
    pub laptop_tailscale_ip: Option<String>,
    pub callback_port: u16,
    pub pairing_secret_hex: String,
    pub pin_code: String,
    pub qr_svg: String,
    pub qr_payload: String,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneStatus {
    pub paired: bool,
    pub connected: bool,
    pub transport: String, // "direct-lan" | "tailscale" | "offline-cache" | "unpaired"
    pub active_endpoint: Option<String>,
    pub latency_ms: Option<u64>,
    pub phone_name: String,
    pub phone_model: String,
    pub lan_ip: String,
    pub tailscale_ip: Option<String>,
    pub key_fingerprint: String,
    pub total_space: u64,
    pub available_space: u64,
    pub photo_count: usize,
    pub cached_thumb_count: usize,
    pub last_sync_ms: u64,
    pub media_proxy_port: u16,
    pub media_session_token: String,
    pub security_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneRemoteEntry {
    pub name: String,
    pub remote_path: String,
    pub is_dir: bool,
    pub is_hidden: bool,
    pub size: u64,
    pub modified_ms: u64,
    pub created_ms: u64,
    pub mime_type: Option<String>,
    pub media_id: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PersistentCacheIndex {
    pub total_space: u64,
    pub available_space: u64,
    pub last_sync_ms: u64,
    #[serde(default)]
    pub last_photo_sync_ms: u64,
    pub photos: Vec<FileEntry>,
    pub directories: HashMap<String, Vec<FileEntry>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatusResponse {
    pub device_id: String,
    pub device_name: String,
    pub device_model: String,
    pub total_space: u64,
    pub available_space: u64,
    pub photo_count: usize,
    pub tailscale_ip: Option<String>,
    pub lan_ip: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptedEnvelope {
    pub iv_hex: String,
    pub ciphertext_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairCompleteRequest {
    pub session_id: String,
    pub pin_code: String,
    pub phone_device_id: String,
    pub phone_name: String,
    pub phone_model: String,
    pub phone_lan_ip: String,
    pub phone_tailscale_ip: Option<String>,
    pub phone_port: u16,
    pub total_space: u64,
    pub available_space: u64,
    pub hmac_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneNotifMessage {
    pub sender: String,
    pub text: String,
    pub time_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneNotifAction {
    pub index: i32,
    pub source: String,
    pub title: String,
    #[serde(default)]
    pub has_remote_input: bool,
    #[serde(default)]
    pub remote_input_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneNotification {
    pub key: String,
    pub package_name: String,
    pub app_name: String,
    pub title: String,
    pub text: String,
    pub post_time_ms: u64,
    #[serde(default)]
    pub messages: Vec<PhoneNotifMessage>,
    #[serde(default)]
    pub lines: Vec<String>,
    #[serde(default)]
    pub links: Vec<String>,
    #[serde(default)]
    pub otp_code: Option<String>,
    #[serde(default)]
    pub image_base64: Option<String>,
    #[serde(default)]
    pub avatar_base64: Option<String>,
    #[serde(default)]
    pub app_icon_base64: Option<String>,
    #[serde(default)]
    pub phone_name: Option<String>,
    #[serde(default)]
    pub is_group_summary: bool,
    #[serde(default)]
    pub group_key: String,
    #[serde(default)]
    pub actions: Vec<PhoneNotifAction>,
    #[serde(default)]
    pub dismissed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NotificationPrefs {
    pub two_way_dismiss: bool,
    pub muted_packages: Vec<String>,
    #[serde(default)]
    pub muted_senders: Vec<String>,
    #[serde(default)]
    pub dnd_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationSnapshot {
    pub active: Vec<PhoneNotification>,
    pub history: Vec<PhoneNotification>,
    pub two_way_dismiss: bool,
    pub muted_packages: Vec<String>,
    pub muted_senders: Vec<String>,
    pub dnd_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredPhone {
    pub phone_device_id: String,
    pub phone_name: String,
    pub phone_model: String,
    pub lan_ip: String,
    pub tailscale_ip: Option<String>,
    pub port: u16,
    pub paired: bool,
}

pub enum ControlLinkWriter {
    LegacyLine(TcpStream),
    FramedTunnel(Arc<Mutex<TcpStream>>, String),
}
