use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::fs::{classify_extension_pub, FileEntry, FolderSummary};

use super::crypto::now_ms;
use super::media_proxy::url_encode;
use super::types::PhoneRemoteEntry;
use super::PhoneEngine;

static ACTIVE_THUMB_FETCHES: AtomicUsize = AtomicUsize::new(0);

pub fn normalize_phone_rel_path(phone_url: &str) -> String {
    let stripped = phone_url
        .trim()
        .trim_start_matches("phone://")
        .replace('\\', "/");
    if stripped == "downloads" || stripped.starts_with("downloads/") {
        let rest = stripped.trim_start_matches("downloads").trim_matches('/');
        if rest.is_empty() {
            return "Download".to_string();
        }
        return format!("Download/{}", rest);
    }
    if stripped == "photos" {
        return "DCIM/Camera".to_string();
    }
    if stripped == "storage" || stripped.starts_with("storage/") {
        return stripped
            .trim_start_matches("storage")
            .trim_matches('/')
            .to_string();
    }
    stripped.trim_matches('/').to_string()
}

pub fn rel_path_to_phone_uri(rel_path: &str) -> String {
    let clean = rel_path
        .replace('\\', "/")
        .trim_start_matches("/storage/emulated/0/")
        .trim_start_matches("/sdcard/")
        .trim_matches('/')
        .to_string();
    if clean.is_empty() {
        "phone://storage".to_string()
    } else {
        format!("phone://storage/{}", clean)
    }
}

pub(crate) fn remote_to_file_entry(r: PhoneRemoteEntry) -> FileEntry {
    let path = rel_path_to_phone_uri(&r.remote_path);
    let extension = if r.is_dir {
        String::new()
    } else {
        Path::new(&r.name)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    let category = classify_extension_pub(&extension, r.is_dir);
    FileEntry {
        name: r.name,
        path,
        is_dir: r.is_dir,
        is_hidden: r.is_hidden,
        is_symlink: false,
        size: if r.is_dir { 0 } else { r.size },
        modified_ms: r.modified_ms,
        created_ms: if r.created_ms > 0 {
            r.created_ms
        } else {
            r.modified_ms
        },
        extension,
        category,
    }
}

pub(crate) fn cache_key_for_path(phone_uri: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(phone_uri.to_lowercase().as_bytes());
    hex::encode(hasher.finalize())
}

pub(crate) fn default_android_root_folders() -> Vec<FileEntry> {
    let now = now_ms();
    let names = [
        "DCIM",
        "Download",
        "Pictures",
        "Documents",
        "Movies",
        "Music",
        "Notifications",
        "Podcasts",
    ];
    names
        .iter()
        .map(|n| FileEntry {
            name: n.to_string(),
            path: format!("phone://storage/{}", n),
            is_dir: true,
            is_hidden: false,
            is_symlink: false,
            size: 0,
            modified_ms: now,
            created_ms: now,
            extension: String::new(),
            category: "folder".to_string(),
        })
        .collect()
}

impl PhoneEngine {
    /// Lists `phone://photos`, `phone://downloads`, or `phone://storage/...` with instant cache + delta sync
    pub fn list_phone_directory(
        &self,
        phone_uri: &str,
        show_hidden: bool,
    ) -> Result<Vec<FileEntry>, String> {
        let trimmed = phone_uri.trim();
        if trimmed.eq_ignore_ascii_case("phone://photos") {
            return self.list_phone_photos(show_hidden);
        }

        let rel_path = normalize_phone_rel_path(trimmed);
        let encoded_rel = url_encode(&rel_path);
        let query_path = format!("/api/v1/fs/list?path={}", encoded_rel);

        match self.signed_request("GET", &query_path, &[], false) {
            Ok(bytes) => {
                let remote_items: Vec<PhoneRemoteEntry> = serde_json::from_slice(&bytes)
                    .map_err(|e| format!("Invalid phone response: {}", e))?;
                let mut entries: Vec<FileEntry> =
                    remote_items.into_iter().map(remote_to_file_entry).collect();
                if let Ok(mut idx) = self.index.lock() {
                    idx.directories.insert(rel_path.clone(), entries.clone());
                    idx.last_sync_ms = now_ms();
                }
                self.save_index();
                if !show_hidden {
                    entries.retain(|e| !e.is_hidden);
                }
                Ok(entries)
            }
            Err(_err) => {
                if let Ok(idx) = self.index.lock() {
                    if let Some(cached) = idx.directories.get(&rel_path) {
                        let mut out = cached.clone();
                        if !show_hidden {
                            out.retain(|e| !e.is_hidden);
                        }
                        return Ok(out);
                    }
                    if rel_path.is_empty() {
                        return Ok(default_android_root_folders());
                    }
                }
                Ok(Vec::new())
            }
        }
    }

    /// Instant MediaStore Photos & Videos index with delta sync (`?since=last_photo_sync_ms`)
    pub fn list_phone_photos(&self, show_hidden: bool) -> Result<Vec<FileEntry>, String> {
        let last_sync = self
            .index
            .lock()
            .map(|i| {
                if i.photos.is_empty() {
                    0
                } else {
                    i.last_photo_sync_ms
                }
            })
            .unwrap_or(0);
        let query = format!("/api/v1/media/photos?since={}", last_sync);

        if let Ok(bytes) = self.signed_request("GET", &query, &[], false) {
            if let Ok(remote_items) = serde_json::from_slice::<Vec<PhoneRemoteEntry>>(&bytes) {
                if let Ok(mut idx) = self.index.lock() {
                    if last_sync == 0 || idx.photos.is_empty() {
                        idx.photos = remote_items.into_iter().map(remote_to_file_entry).collect();
                    } else if !remote_items.is_empty() {
                        let mut existing: HashMap<String, FileEntry> = idx
                            .photos
                            .drain(..)
                            .map(|e| (e.path.to_lowercase(), e))
                            .collect();
                        for r in remote_items {
                            let fe = remote_to_file_entry(r);
                            existing.insert(fe.path.to_lowercase(), fe);
                        }
                        idx.photos = existing.into_values().collect();
                    }
                    idx.photos.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));
                    let now = now_ms();
                    idx.last_photo_sync_ms = now;
                    idx.last_sync_ms = now;
                }
                self.save_index();
            }
        }

        let mut photos = self
            .index
            .lock()
            .map(|i| i.photos.clone())
            .unwrap_or_default();
        if !show_hidden {
            photos.retain(|e| !e.is_hidden);
        }
        Ok(photos)
    }

    pub fn search_phone_recursive(
        &self,
        root_uri: &str,
        query: &str,
        max_results: usize,
    ) -> Result<Vec<FileEntry>, String> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let rel = normalize_phone_rel_path(root_uri);
        let api_path = format!(
            "/api/v1/fs/search?root={}&q={}&limit={}",
            url_encode(&rel),
            url_encode(&q),
            max_results
        );
        if let Ok(bytes) = self.signed_request("GET", &api_path, &[], false) {
            if let Ok(remote_items) = serde_json::from_slice::<Vec<PhoneRemoteEntry>>(&bytes) {
                return Ok(remote_items.into_iter().map(remote_to_file_entry).collect());
            }
        }

        let mut results = Vec::new();
        if let Ok(idx) = self.index.lock() {
            for p in &idx.photos {
                if p.name.to_lowercase().contains(&q) {
                    results.push(p.clone());
                    if results.len() >= max_results {
                        return Ok(results);
                    }
                }
            }
            for entries in idx.directories.values() {
                for e in entries {
                    if e.name.to_lowercase().contains(&q)
                        && !results.iter().any(|x| x.path == e.path)
                    {
                        results.push(e.clone());
                        if results.len() >= max_results {
                            return Ok(results);
                        }
                    }
                }
            }
        }
        Ok(results)
    }

    /// Fetches or returns the SSD-cached thumbnail path for a `phone://...` entry
    pub fn ensure_thumbnail_cached(&self, phone_uri: &str) -> Result<PathBuf, String> {
        let key = cache_key_for_path(phone_uri);
        let thumb_path = self.thumbs_dir.join(format!("{}.webp", key));
        if thumb_path.exists() {
            return Ok(thumb_path);
        }

        let rel = normalize_phone_rel_path(phone_uri);
        let api_path = format!("/api/v1/media/thumb?path={}", url_encode(&rel));

        while ACTIVE_THUMB_FETCHES.load(Ordering::Relaxed) >= 8 {
            std::thread::sleep(Duration::from_millis(25));
        }
        ACTIVE_THUMB_FETCHES.fetch_add(1, Ordering::Relaxed);
        let res = self.signed_request("GET", &api_path, &[], false);
        ACTIVE_THUMB_FETCHES.fetch_sub(1, Ordering::Relaxed);

        let bytes = res?;
        if bytes.is_empty() {
            return Err("Empty thumbnail response".to_string());
        }
        if fs::write(&thumb_path, &bytes).is_ok() {
            self.cached_thumb_count.fetch_add(1, Ordering::Relaxed);
        }
        Ok(thumb_path)
    }

    /// Downloads/streams a full-resolution file from the phone into the local SSD cache and returns its local `PathBuf`
    pub fn ensure_full_file_cached(&self, phone_uri: &str) -> Result<PathBuf, String> {
        let rel = normalize_phone_rel_path(phone_uri);
        let fname = Path::new(&rel)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file.bin".to_string());
        let key = cache_key_for_path(phone_uri);
        let cached_path = self.files_dir.join(format!("{}_{}", &key[0..12], fname));

        if cached_path.exists()
            && cached_path
                .metadata()
                .map(|m| m.len() > 0)
                .unwrap_or(false)
        {
            return Ok(cached_path);
        }

        let api_path = format!("/api/v1/fs/download?path={}", url_encode(&rel));
        match self.signed_request("GET", &api_path, &[], false) {
            Ok(bytes) => {
                fs::write(&cached_path, &bytes).map_err(|e| e.to_string())?;
                Ok(cached_path)
            }
            Err(e) => {
                if cached_path.exists() {
                    Ok(cached_path)
                } else {
                    Err(e)
                }
            }
        }
    }

    pub fn create_phone_folder(&self, parent_uri: &str, name: &str) -> Result<String, String> {
        let parent_rel = normalize_phone_rel_path(parent_uri);
        let new_rel = if parent_rel.is_empty() {
            name.trim().to_string()
        } else {
            format!("{}/{}", parent_rel, name.trim())
        };
        let body = serde_json::to_vec(&serde_json::json!({ "path": new_rel }))
            .map_err(|e| e.to_string())?;
        self.signed_request("POST", "/api/v1/fs/mkdir", &body, true)?;
        Ok(rel_path_to_phone_uri(&new_rel))
    }

    pub fn create_phone_file(&self, parent_uri: &str, name: &str) -> Result<String, String> {
        let parent_rel = normalize_phone_rel_path(parent_uri);
        let new_rel = if parent_rel.is_empty() {
            name.trim().to_string()
        } else {
            format!("{}/{}", parent_rel, name.trim())
        };
        let api_path = format!("/api/v1/fs/upload?path={}", url_encode(&new_rel));
        self.signed_request("POST", &api_path, &[], true)?;
        Ok(rel_path_to_phone_uri(&new_rel))
    }

    pub fn rename_phone_entry(&self, old_uri: &str, new_name: &str) -> Result<String, String> {
        let old_rel = normalize_phone_rel_path(old_uri);
        let parent_rel = Path::new(&old_rel)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let new_rel = if parent_rel.is_empty() {
            new_name.trim().to_string()
        } else {
            format!("{}/{}", parent_rel, new_name.trim())
        };
        let body = serde_json::to_vec(&serde_json::json!({
            "from": old_rel,
            "to": new_rel
        }))
        .map_err(|e| e.to_string())?;
        self.signed_request("POST", "/api/v1/fs/rename", &body, true)?;
        Ok(rel_path_to_phone_uri(&new_rel))
    }

    pub fn delete_phone_entries(&self, uris: &[String]) -> Result<(), String> {
        let rels: Vec<String> = uris.iter().map(|u| normalize_phone_rel_path(u)).collect();
        let body = serde_json::to_vec(&serde_json::json!({ "paths": rels }))
            .map_err(|e| e.to_string())?;
        self.signed_request("POST", "/api/v1/fs/delete", &body, true)?;
        Ok(())
    }

    /// Uploads a local Windows file or folder recursively to a `phone://...` destination directory
    pub fn upload_local_to_phone(
        &self,
        local_src: &Path,
        dest_phone_dir: &str,
    ) -> Result<String, String> {
        let fname = local_src
            .file_name()
            .ok_or("Invalid source filename")?
            .to_string_lossy()
            .to_string();
        let dest_rel_dir = normalize_phone_rel_path(dest_phone_dir);
        let target_rel = if dest_rel_dir.is_empty() {
            fname
        } else {
            format!("{}/{}", dest_rel_dir, fname)
        };

        if local_src.is_dir() {
            let body = serde_json::to_vec(&serde_json::json!({ "path": target_rel }))
                .map_err(|e| e.to_string())?;
            self.signed_request("POST", "/api/v1/fs/mkdir", &body, true)?;
            for item in fs::read_dir(local_src).map_err(|e| e.to_string())? {
                let item = item.map_err(|e| e.to_string())?;
                self.upload_local_to_phone(&item.path(), &rel_path_to_phone_uri(&target_rel))?;
            }
        } else {
            let bytes = fs::read(local_src).map_err(|e| e.to_string())?;
            let api_path = format!("/api/v1/fs/upload?path={}", url_encode(&target_rel));
            self.signed_request("POST", &api_path, &bytes, true)?;
        }
        Ok(rel_path_to_phone_uri(&target_rel))
    }

    /// Downloads a `phone://...` file or folder recursively to a local Windows directory
    pub fn download_phone_to_local(
        &self,
        phone_src_uri: &str,
        local_dest_dir: &Path,
    ) -> Result<PathBuf, String> {
        let rel = normalize_phone_rel_path(phone_src_uri);
        let fname = Path::new(&rel)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "PhoneFile".to_string());
        let target_path = local_dest_dir.join(&fname);

        let api_path = format!("/api/v1/fs/download?path={}", url_encode(&rel));
        match self.signed_request("GET", &api_path, &[], false) {
            Ok(bytes) => {
                fs::write(&target_path, &bytes).map_err(|e| e.to_string())?;
                Ok(target_path)
            }
            Err(_) => {
                let children = self.list_phone_directory(phone_src_uri, true)?;
                fs::create_dir_all(&target_path).map_err(|e| e.to_string())?;
                for child in children {
                    self.download_phone_to_local(&child.path, &target_path)?;
                }
                Ok(target_path)
            }
        }
    }

    /// Copies an entry from one `phone://...` folder to another `phone://...` folder directly on the phone
    pub fn copy_phone_to_phone(
        &self,
        src_uri: &str,
        dest_dir_uri: &str,
        is_move: bool,
    ) -> Result<String, String> {
        let src_rel = normalize_phone_rel_path(src_uri);
        let fname = Path::new(&src_rel)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or("Invalid source path")?;
        let dest_dir_rel = normalize_phone_rel_path(dest_dir_uri);
        let dst_rel = if dest_dir_rel.is_empty() {
            fname
        } else {
            format!("{}/{}", dest_dir_rel, fname)
        };
        let endpoint = if is_move {
            "/api/v1/fs/rename"
        } else {
            "/api/v1/fs/copy"
        };
        let body = serde_json::to_vec(&serde_json::json!({
            "from": src_rel,
            "to": dst_rel
        }))
        .map_err(|e| e.to_string())?;
        self.signed_request("POST", endpoint, &body, true)?;
        Ok(rel_path_to_phone_uri(&dst_rel))
    }

    pub fn get_phone_folder_summary(&self, phone_uri: &str) -> Result<FolderSummary, String> {
        let entries = self.list_phone_directory(phone_uri, false)?;
        let mut file_count = 0;
        let mut dir_count = 0;
        let mut immediate_size = 0u64;
        let mut sample_items = Vec::new();
        for e in entries {
            if e.is_dir {
                dir_count += 1;
            } else {
                file_count += 1;
                immediate_size += e.size;
            }
            if sample_items.len() < 16 {
                sample_items.push(e.name);
            }
        }
        Ok(FolderSummary {
            file_count,
            dir_count,
            immediate_size,
            sample_items,
        })
    }
}
