use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use super::types::{unique_dest_path, ZipEntryInfo};

#[tauri::command]
pub async fn inspect_zip(path: String) -> Result<Vec<ZipEntryInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let resolved_path = if path.starts_with("phone://") {
            crate::phone::engine()
                .ensure_full_file_cached(&path)?
                .to_string_lossy()
                .to_string()
        } else {
            path
        };
        let file = fs::File::open(&resolved_path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        let count = archive.len().min(500);
        let mut items = Vec::with_capacity(count);
        for i in 0..count {
            if let Ok(entry) = archive.by_index(i) {
                items.push(ZipEntryInfo {
                    name: entry.name().to_string(),
                    size: entry.size(),
                    compressed_size: entry.compressed_size(),
                    is_dir: entry.is_dir(),
                });
            }
        }
        Ok(items)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extract_zip(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let resolved_path = if path.starts_with("phone://") {
            crate::phone::engine()
                .ensure_full_file_cached(&path)?
                .to_string_lossy()
                .to_string()
        } else {
            path
        };
        let src = PathBuf::from(&resolved_path);
        let parent = src.parent().ok_or("No parent directory")?;
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Extracted".to_string());
        let dest = unique_dest_path(parent, &stem);

        let file = fs::File::open(&src).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        archive.extract(&dest).map_err(|e| e.to_string())?;
        Ok(dest.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn compress_to_zip(
    paths: Vec<String>,
    dest_dir: String,
    zip_name: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use std::io::Write;
        use zip::write::SimpleFileOptions;

        let final_name = if zip_name.to_lowercase().ends_with(".zip") {
            zip_name
        } else {
            format!("{}.zip", zip_name)
        };
        let out_path = unique_dest_path(Path::new(&dest_dir), &final_name);
        let file = fs::File::create(&out_path).map_err(|e| e.to_string())?;
        let mut zip = zip::ZipWriter::new(file);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

        let mut buf = Vec::new();
        for p in paths {
            let src = PathBuf::from(&p);
            if !src.exists() {
                continue;
            }
            let base_name = src
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();

            if src.is_file() {
                zip.start_file(&base_name, options)
                    .map_err(|e| e.to_string())?;
                buf.clear();
                fs::File::open(&src)
                    .and_then(|mut f| f.read_to_end(&mut buf))
                    .map_err(|e| e.to_string())?;
                zip.write_all(&buf).map_err(|e| e.to_string())?;
            } else if src.is_dir() {
                for entry in WalkDir::new(&src).into_iter().flatten() {
                    let ep = entry.path();
                    let rel = ep.strip_prefix(&src).unwrap_or(ep);
                    let zip_entry_name = if rel.as_os_str().is_empty() {
                        base_name.clone()
                    } else {
                        format!(
                            "{}/{}",
                            base_name,
                            rel.to_string_lossy().replace('\\', "/")
                        )
                    };
                    if ep.is_dir() {
                        let _ = zip.add_directory(&zip_entry_name, options);
                    } else if ep.is_file() {
                        zip.start_file(&zip_entry_name, options)
                            .map_err(|e| e.to_string())?;
                        buf.clear();
                        fs::File::open(ep)
                            .and_then(|mut f| f.read_to_end(&mut buf))
                            .map_err(|e| e.to_string())?;
                        zip.write_all(&buf).map_err(|e| e.to_string())?;
                    }
                }
            }
        }
        zip.finish().map_err(|e| e.to_string())?;
        Ok(out_path.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
