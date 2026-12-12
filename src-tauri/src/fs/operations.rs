use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use sysinfo::Disks;
use tauri::{AppHandle, State};
use walkdir::WalkDir;

use super::types::{
    build_entry_from_dir_entry, build_file_entry, copy_dir_recursive, unique_dest_path,
    BatchMoveItem, DriveInfo, FileEntry, FolderSummary, QuickAccessItem, TextPreview,
};
use super::watcher::WatcherState;

#[tauri::command]
pub async fn list_directory(path: String, show_hidden: bool) -> Result<Vec<FileEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if path.starts_with("phone://") {
            return crate::phone::engine().list_phone_directory(&path, show_hidden);
        }
        let dir_path = PathBuf::from(&path);
        if !dir_path.exists() {
            return Err(format!("Path does not exist: {}", path));
        }
        let read_dir = fs::read_dir(&dir_path).map_err(|e| format!("Cannot open {}: {}", path, e))?;

        let mut entries = Vec::with_capacity(256);
        for item in read_dir.flatten() {
            if let Some(entry) = build_entry_from_dir_entry(&item) {
                if !show_hidden && entry.is_hidden {
                    continue;
                }
                entries.push(entry);
            }
        }
        Ok(entries)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_drives() -> Result<Vec<DriveInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let disks = Disks::new_with_refreshed_list();
        let mut drives: Vec<DriveInfo> = disks
            .iter()
            .map(|d| {
                let mount = d.mount_point().to_string_lossy().to_string();
                let vol = d.name().to_string_lossy().to_string();
                let name = if vol.is_empty() {
                    format!("Local Disk ({})", mount.trim_end_matches('\\'))
                } else {
                    format!("{} ({})", vol, mount.trim_end_matches('\\'))
                };
                DriveInfo {
                    name,
                    mount_point: mount,
                    total_space: d.total_space(),
                    available_space: d.available_space(),
                    is_removable: d.is_removable(),
                }
            })
            .collect();
        drives.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
        Ok(drives)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn get_quick_access() -> Vec<QuickAccessItem> {
    let mut items = Vec::new();
    let candidates: Vec<(&str, Option<PathBuf>, &str)> = vec![
        ("Home", dirs::home_dir(), "home"),
        ("Desktop", dirs::desktop_dir(), "monitor"),
        ("Downloads", dirs::download_dir(), "download"),
        ("Documents", dirs::document_dir(), "file-text"),
        ("Pictures", dirs::picture_dir(), "image"),
        ("Music", dirs::audio_dir(), "music"),
        ("Videos", dirs::video_dir(), "film"),
    ];
    for (name, opt_path, icon) in candidates {
        if let Some(p) = opt_path {
            if p.exists() {
                items.push(QuickAccessItem {
                    name: name.to_string(),
                    path: p.to_string_lossy().to_string(),
                    icon: icon.to_string(),
                });
            }
        }
    }
    items
}

#[tauri::command]
pub async fn search_recursive(
    root: String,
    query: String,
    max_results: Option<usize>,
) -> Result<Vec<FileEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if root.starts_with("phone://") {
            return crate::phone::engine().search_phone_recursive(
                &root,
                &query,
                max_results.unwrap_or(300),
            );
        }
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let limit = max_results.unwrap_or(300);
        let mut results = Vec::new();

        for entry in WalkDir::new(&root)
            .min_depth(1)
            .max_depth(8)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                name != ".git"
                    && name != "node_modules"
                    && name != "$RECYCLE.BIN"
                    && name != "System Volume Information"
            })
            .flatten()
        {
            let fname = entry.file_name().to_string_lossy().to_lowercase();
            if fname.contains(&q) {
                if let Some(fe) = build_file_entry(entry.path()) {
                    results.push(fe);
                    if results.len() >= limit {
                        break;
                    }
                }
            }
        }
        Ok(results)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn read_text_preview(path: String, max_bytes: Option<usize>) -> Result<TextPreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let resolved_path = if path.starts_with("phone://") {
            crate::phone::engine()
                .ensure_full_file_cached(&path)?
                .to_string_lossy()
                .to_string()
        } else {
            path
        };
        let limit = max_bytes.unwrap_or(131_072); // 128 KB
        let meta = fs::metadata(&resolved_path).map_err(|e| e.to_string())?;
        let total_size = meta.len();

        let mut file = fs::File::open(&resolved_path).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; limit.min(total_size as usize)];
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        buf.truncate(n);

        // Support UTF-16LE with BOM (common for Windows .reg / .ini / PowerShell logs)
        let content = if n >= 2 && buf[0] == 0xFF && buf[1] == 0xFE {
            let u16s: Vec<u16> = buf[2..n]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&u16s)
        } else {
            // Quick binary detection (null bytes in first 2KB)
            let check_len = n.min(2048);
            if buf[..check_len].contains(&0) {
                return Err("Binary file cannot be previewed as text".to_string());
            }
            String::from_utf8_lossy(&buf).to_string()
        };
        let line_count = content.lines().count();
        Ok(TextPreview {
            content,
            truncated: total_size as usize > n,
            total_size,
            line_count,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_folder_summary(path: String) -> Result<FolderSummary, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if path.starts_with("phone://") {
            return crate::phone::engine().get_phone_folder_summary(&path);
        }
        let read_dir = fs::read_dir(&path).map_err(|e| e.to_string())?;
        let mut file_count = 0usize;
        let mut dir_count = 0usize;
        let mut immediate_size = 0u64;
        let mut sample_items = Vec::new();

        for item in read_dir.flatten() {
            if let Ok(meta) = item.metadata() {
                if meta.is_dir() {
                    dir_count += 1;
                } else {
                    file_count += 1;
                    immediate_size += meta.len();
                }
                if sample_items.len() < 16 {
                    sample_items.push(item.file_name().to_string_lossy().to_string());
                }
            }
        }
        Ok(FolderSummary {
            file_count,
            dir_count,
            immediate_size,
            sample_items,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn create_folder(parent: String, name: String) -> Result<String, String> {
    if parent.starts_with("phone://") {
        return crate::phone::engine().create_phone_folder(&parent, &name);
    }
    let dest = unique_dest_path(Path::new(&parent), name.trim());
    fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().to_string())
}

#[tauri::command]
pub fn create_file(parent: String, name: String) -> Result<String, String> {
    if parent.starts_with("phone://") {
        return crate::phone::engine().create_phone_file(&parent, &name);
    }
    let dest = unique_dest_path(Path::new(&parent), name.trim());
    fs::File::create(&dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().to_string())
}

#[tauri::command]
pub fn rename_entry(old_path: String, new_name: String) -> Result<String, String> {
    if old_path.starts_with("phone://") {
        return crate::phone::engine().rename_phone_entry(&old_path, &new_name);
    }
    let src = PathBuf::from(&old_path);
    let parent = src.parent().ok_or("Cannot determine parent folder")?;
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err("Name cannot be empty".to_string());
    }
    let dst = parent.join(trimmed);
    if dst == src {
        return Ok(old_path);
    }
    fs::rename(&src, &dst).map_err(|e| e.to_string())?;
    Ok(dst.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn delete_entries(paths: Vec<String>, permanent: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut phone_paths = Vec::new();
        let mut local_paths = Vec::new();
        for p in paths {
            if p.starts_with("phone://") {
                phone_paths.push(p);
            } else {
                local_paths.push(p);
            }
        }
        if !phone_paths.is_empty() {
            crate::phone::engine().delete_phone_entries(&phone_paths)?;
        }
        if !local_paths.is_empty() {
            if permanent {
                for p in &local_paths {
                    let pb = PathBuf::from(p);
                    if pb.is_dir() {
                        fs::remove_dir_all(&pb).map_err(|e| e.to_string())?;
                    } else if pb.exists() {
                        fs::remove_file(&pb).map_err(|e| e.to_string())?;
                    }
                }
            } else {
                trash::delete_all(&local_paths).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn copy_entries(sources: Vec<String>, dest_dir: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let eng = crate::phone::engine();
        let dest_is_phone = dest_dir.starts_with("phone://");
        let mut created = Vec::new();

        for s in sources {
            let src_is_phone = s.starts_with("phone://");
            match (src_is_phone, dest_is_phone) {
                (true, false) => {
                    let dst = eng.download_phone_to_local(&s, Path::new(&dest_dir))?;
                    created.push(dst.to_string_lossy().to_string());
                }
                (false, true) => {
                    let dst_uri = eng.upload_local_to_phone(Path::new(&s), &dest_dir)?;
                    created.push(dst_uri);
                }
                (true, true) => {
                    let dst_uri = eng.copy_phone_to_phone(&s, &dest_dir, false)?;
                    created.push(dst_uri);
                }
                (false, false) => {
                    let dest = PathBuf::from(&dest_dir);
                    let src = PathBuf::from(&s);
                    let fname = src
                        .file_name()
                        .ok_or("Invalid source path")?
                        .to_string_lossy()
                        .to_string();
                    let target = unique_dest_path(&dest, &fname);
                    if src.is_dir() {
                        copy_dir_recursive(&src, &target)?;
                    } else {
                        fs::copy(&src, &target).map_err(|e| e.to_string())?;
                    }
                    created.push(target.to_string_lossy().to_string());
                }
            }
        }
        Ok(created)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn move_entries(sources: Vec<String>, dest_dir: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let eng = crate::phone::engine();
        let dest_is_phone = dest_dir.starts_with("phone://");
        let mut moved = Vec::new();

        for s in sources {
            let src_is_phone = s.starts_with("phone://");
            match (src_is_phone, dest_is_phone) {
                (true, false) => {
                    let dst = eng.download_phone_to_local(&s, Path::new(&dest_dir))?;
                    eng.delete_phone_entries(&[s])?;
                    moved.push(dst.to_string_lossy().to_string());
                }
                (false, true) => {
                    let src_pb = PathBuf::from(&s);
                    let dst_uri = eng.upload_local_to_phone(&src_pb, &dest_dir)?;
                    if src_pb.is_dir() {
                        let _ = fs::remove_dir_all(&src_pb);
                    } else {
                        let _ = fs::remove_file(&src_pb);
                    }
                    moved.push(dst_uri);
                }
                (true, true) => {
                    let dst_uri = eng.copy_phone_to_phone(&s, &dest_dir, true)?;
                    moved.push(dst_uri);
                }
                (false, false) => {
                    let dest = PathBuf::from(&dest_dir);
                    let src = PathBuf::from(&s);
                    if src.parent() == Some(dest.as_path()) {
                        continue;
                    }
                    let fname = src
                        .file_name()
                        .ok_or("Invalid source path")?
                        .to_string_lossy()
                        .to_string();
                    let target = unique_dest_path(&dest, &fname);
                    if fs::rename(&src, &target).is_err() {
                        if src.is_dir() {
                            copy_dir_recursive(&src, &target)?;
                            fs::remove_dir_all(&src).map_err(|e| e.to_string())?;
                        } else {
                            fs::copy(&src, &target).map_err(|e| e.to_string())?;
                            fs::remove_file(&src).map_err(|e| e.to_string())?;
                        }
                    }
                    moved.push(target.to_string_lossy().to_string());
                }
            }
        }
        Ok(moved)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn batch_move(moves: Vec<BatchMoveItem>) -> Result<Vec<BatchMoveItem>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut executed = Vec::new();
        for item in moves {
            let src = PathBuf::from(&item.from);
            if !src.exists() {
                continue;
            }
            let dst_raw = PathBuf::from(&item.to);
            if let Some(parent) = dst_raw.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                let fname = dst_raw
                    .file_name()
                    .map(|f| f.to_string_lossy().to_string())
                    .unwrap_or_default();
                let final_dst = unique_dest_path(parent, &fname);
                fs::rename(&src, &final_dst).map_err(|e| e.to_string())?;
                executed.push(BatchMoveItem {
                    from: final_dst.to_string_lossy().to_string(),
                    to: item.from,
                });
            }
        }
        Ok(executed)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn watch_directory(
    app: AppHandle,
    state: State<'_, WatcherState>,
    path: String,
) -> Result<(), String> {
    state.watch(app, path)
}

#[tauri::command]
pub async fn list_gallery_images(max_results: Option<usize>) -> Result<Vec<FileEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let limit = max_results.unwrap_or(400);
        let mut roots = Vec::new();
        if let Some(p) = dirs::picture_dir() {
            if p.exists() {
                roots.push(p);
            }
        }
        if let Some(d) = dirs::download_dir() {
            if d.exists() {
                roots.push(d);
            }
        }

        let mut images = Vec::new();
        for root in roots {
            for entry in WalkDir::new(&root)
                .min_depth(1)
                .max_depth(3)
                .into_iter()
                .flatten()
            {
                if entry.file_type().is_file() {
                    if let Some(fe) = build_file_entry(entry.path()) {
                        if fe.category == "image" && !fe.is_hidden {
                            images.push(fe);
                            if images.len() >= limit * 2 {
                                break;
                            }
                        }
                    }
                }
            }
        }
        images.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));
        images.truncate(limit);
        Ok(images)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn calculate_folder_size(path: String) -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if path.starts_with("phone://") {
            let entries = crate::phone::engine().list_phone_directory(&path, true)?;
            return Ok(entries.iter().map(|e| e.size).sum());
        }
        let mut total: u64 = 0;
        for entry in WalkDir::new(&path).into_iter().flatten() {
            if entry.file_type().is_file() {
                if let Ok(meta) = entry.metadata() {
                    total = total.saturating_add(meta.len());
                }
            }
        }
        Ok(total)
    })
    .await
    .map_err(|e| e.to_string())?
}
