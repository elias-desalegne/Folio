use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[cfg(target_os = "windows")]
use std::os::windows::fs::MetadataExt;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_hidden: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified_ms: u64,
    pub created_ms: u64,
    pub extension: String,
    pub category: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveInfo {
    pub name: String,
    pub mount_point: String,
    pub total_space: u64,
    pub available_space: u64,
    pub is_removable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickAccessItem {
    pub name: String,
    pub path: String,
    pub icon: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextPreview {
    pub content: String,
    pub truncated: bool,
    pub total_size: u64,
    pub line_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ZipEntryInfo {
    pub name: String,
    pub size: u64,
    pub compressed_size: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSummary {
    pub file_count: usize,
    pub dir_count: usize,
    pub immediate_size: u64,
    pub sample_items: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchMoveItem {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecycleBinItem {
    pub id: String,
    pub name: String,
    pub original_path: String,
    pub original_parent: String,
    pub deleted_ms: u64,
    pub size: u64,
    pub is_dir: bool,
    pub extension: String,
    pub category: String,
}

pub fn classify_extension_pub(ext: &str, is_dir: bool) -> String {
    classify_extension(ext, is_dir)
}

pub(crate) fn classify_extension(ext: &str, is_dir: bool) -> String {
    if is_dir {
        return "folder".to_string();
    }
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "tiff" | "tif"
        | "avif" | "heic" | "raw" | "psd" | "ai" => "image",
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "wmv" | "flv" | "m4v" | "mpg" | "mpeg" => {
            "video"
        }
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "wma" | "opus" | "mid" => "audio",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp"
        | "rtf" | "txt" | "md" | "markdown" | "csv" | "epub" | "pages" | "numbers" => "document",
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst" | "iso" | "cab" | "tgz" => {
            "archive"
        }
        "exe" | "msi" | "msix" | "appx" | "bat" | "cmd" | "ps1" | "vbs" | "lnk" | "dmg"
        | "pkg" | "deb" | "rpm" => "installer",
        "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go" | "c" | "cpp" | "cc" | "h" | "hpp"
        | "cs" | "java" | "kt" | "swift" | "rb" | "php" | "html" | "htm" | "css" | "scss"
        | "less" | "json" | "yaml" | "yml" | "toml" | "xml" | "sql" | "sh" | "bash" | "zsh"
        | "ini" | "cfg" | "conf" | "env" | "log" | "lock" | "vue" | "svelte" | "dart" | "lua"
        | "r" | "ipynb" => "code",
        _ => "other",
    }
    .to_string()
}

pub(crate) fn system_time_to_ms(time: Result<std::time::SystemTime, std::io::Error>) -> u64 {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn is_hidden_file(name: &str, metadata: &fs::Metadata) -> bool {
    if name.starts_with('.') {
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
        let attrs = metadata.file_attributes();
        if (attrs & FILE_ATTRIBUTE_HIDDEN) != 0 || (attrs & FILE_ATTRIBUTE_SYSTEM) != 0 {
            return true;
        }
    }
    false
}

pub(crate) fn build_entry_from_dir_entry(item: &fs::DirEntry) -> Option<FileEntry> {
    let path = item.path();
    let name = item.file_name().to_string_lossy().to_string();
    // On Windows, DirEntry::metadata() reuses WIN32_FIND_DATA from FindNextFile (zero extra syscalls)
    let meta = item.metadata().ok()?;
    let is_symlink = meta.file_type().is_symlink();
    let is_dir = if is_symlink {
        fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(meta.is_dir())
    } else {
        meta.is_dir()
    };
    let is_hidden = is_hidden_file(&name, &meta);
    let extension = if is_dir {
        String::new()
    } else {
        path.extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    let category = classify_extension(&extension, is_dir);

    Some(FileEntry {
        name,
        path: path.to_string_lossy().to_string(),
        is_dir,
        is_hidden,
        is_symlink,
        size: if is_dir { 0 } else { meta.len() },
        modified_ms: system_time_to_ms(meta.modified()),
        created_ms: system_time_to_ms(meta.created()),
        extension,
        category,
    })
}

pub(crate) fn build_file_entry(path: &Path) -> Option<FileEntry> {
    let name = path.file_name()?.to_string_lossy().to_string();
    let symlink_meta = fs::symlink_metadata(path).ok()?;
    let is_symlink = symlink_meta.file_type().is_symlink();
    let meta = fs::metadata(path).unwrap_or(symlink_meta);
    let is_dir = meta.is_dir();
    let is_hidden = is_hidden_file(&name, &meta);
    let extension = if is_dir {
        String::new()
    } else {
        path.extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    let category = classify_extension(&extension, is_dir);

    Some(FileEntry {
        name,
        path: path.to_string_lossy().to_string(),
        is_dir,
        is_hidden,
        is_symlink,
        size: if is_dir { 0 } else { meta.len() },
        modified_ms: system_time_to_ms(meta.modified()),
        created_ms: system_time_to_ms(meta.created()),
        extension,
        category,
    })
}

pub(crate) fn unique_dest_path(dest_dir: &Path, file_name: &str) -> PathBuf {
    let candidate = dest_dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| file_name.to_string());
    let ext = Path::new(file_name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();

    for i in 1..10_000 {
        let next = dest_dir.join(format!("{} ({}){}", stem, i, ext));
        if !next.exists() {
            return next;
        }
    }
    candidate
}

pub(crate) fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        let dest_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dest_path)?;
        } else {
            fs::copy(entry.path(), &dest_path).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
