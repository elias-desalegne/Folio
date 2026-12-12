use std::fs;
use std::path::Path;

use super::types::{classify_extension, RecycleBinItem};

#[tauri::command]
pub async fn list_recycle_bin() -> Result<Vec<RecycleBinItem>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let items =
            trash::os_limited::list().map_err(|e| format!("Failed to read Recycle Bin: {}", e))?;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let id = item.id.to_string_lossy().to_string();
            let name = item.name.to_string_lossy().to_string();
            let original_parent = item.original_parent.to_string_lossy().to_string();
            let original_path = item.original_path().to_string_lossy().to_string();
            let deleted_ms = if item.time_deleted > 0 {
                (item.time_deleted as u64).saturating_mul(1000)
            } else {
                0
            };

            let (size, is_dir) = match trash::os_limited::metadata(&item) {
                Ok(meta) => match meta.size {
                    trash::TrashItemSize::Bytes(b) => (b, false),
                    trash::TrashItemSize::Entries(_) => (0, true),
                },
                Err(_) => {
                    let is_dir_guess = Path::new(&id).is_dir();
                    let sz = if is_dir_guess {
                        0
                    } else {
                        fs::metadata(&id).map(|m| m.len()).unwrap_or(0)
                    };
                    (sz, is_dir_guess)
                }
            };

            let extension = if is_dir {
                String::new()
            } else {
                Path::new(&name)
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default()
            };
            let category = classify_extension(&extension, is_dir);

            out.push(RecycleBinItem {
                id,
                name,
                original_path,
                original_parent,
                deleted_ms,
                size,
                is_dir,
                extension,
                category,
            });
        }
        out.sort_by(|a, b| b.deleted_ms.cmp(&a.deleted_ms));
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn restore_recycle_bin_items(ids: Vec<String>) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let wanted: std::collections::HashSet<String> = ids.into_iter().collect();
        let all =
            trash::os_limited::list().map_err(|e| format!("Failed to read Recycle Bin: {}", e))?;
        let matched: Vec<_> = all
            .into_iter()
            .filter(|item| wanted.contains(&item.id.to_string_lossy().to_string()))
            .collect();
        let count = matched.len();
        if count > 0 {
            trash::os_limited::restore_all(matched)
                .map_err(|e| format!("Failed to restore items: {}", e))?;
        }
        Ok(count)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn purge_recycle_bin_items(ids: Vec<String>) -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let wanted: std::collections::HashSet<String> = ids.into_iter().collect();
        let all =
            trash::os_limited::list().map_err(|e| format!("Failed to read Recycle Bin: {}", e))?;
        let matched: Vec<_> = all
            .into_iter()
            .filter(|item| wanted.contains(&item.id.to_string_lossy().to_string()))
            .collect();
        let count = matched.len();
        if count > 0 {
            trash::os_limited::purge_all(matched)
                .map_err(|e| format!("Failed to permanently delete items: {}", e))?;
        }
        Ok(count)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn empty_recycle_bin() -> Result<usize, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let all =
            trash::os_limited::list().map_err(|e| format!("Failed to read Recycle Bin: {}", e))?;
        let count = all.len();
        if count > 0 {
            trash::os_limited::purge_all(all)
                .map_err(|e| format!("Failed to empty Recycle Bin: {}", e))?;
        }
        Ok(count)
    })
    .await
    .map_err(|e| e.to_string())?
}
