use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tauri::{AppHandle, Emitter};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConverterCapabilities {
    pub word_com: bool,
    pub excel_com: bool,
    pub powerpoint_com: bool,
    pub libreoffice: bool,
    pub edge: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertItemResult {
    pub source_path: String,
    pub output_path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvertBatchResult {
    pub succeeded: Vec<ConvertItemResult>,
    pub failed: Vec<ConvertItemResult>,
    pub engine_used: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConvertProgressEvent {
    current: usize,
    total: usize,
    file_name: String,
    status: String,
    error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct JobSpec {
    idx: usize,
    src: String,
    dst: String,
    orig_src: String,
}

fn has_reg_class(prog_id: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        let key = format!(r"HKCR\{}", prog_id);
        Command::new("reg.exe")
            .args(["query", &key])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = prog_id;
        false
    }
}

fn find_libreoffice() -> Option<PathBuf> {
    let candidates = [
        r"C:\Program Files\LibreOffice\program\soffice.exe",
        r"C:\Program Files (x86)\LibreOffice\program\soffice.exe",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.exists() {
            return Some(p);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(out) = Command::new("where.exe")
            .arg("soffice.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            if out.status.success() {
                if let Some(first) = String::from_utf8_lossy(&out.stdout).lines().next() {
                    let p = PathBuf::from(first.trim());
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

fn find_edge() -> Option<PathBuf> {
    let candidates = [
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ];
    for c in candidates {
        let p = PathBuf::from(c);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn detect_capabilities() -> ConverterCapabilities {
    ConverterCapabilities {
        word_com: has_reg_class("Word.Application"),
        excel_com: has_reg_class("Excel.Application"),
        powerpoint_com: has_reg_class("PowerPoint.Application"),
        libreoffice: find_libreoffice().is_some(),
        edge: find_edge().is_some(),
    }
}

#[tauri::command]
pub async fn get_converter_capabilities() -> Result<ConverterCapabilities, String> {
    tauri::async_runtime::spawn_blocking(detect_capabilities)
        .await
        .map_err(|e| e.to_string())
}

fn unique_output_path(dest_dir: &Path, stem: &str, ext: &str, overwrite: bool) -> PathBuf {
    let candidate = dest_dir.join(format!("{}.{}", stem, ext));
    if overwrite || !candidate.exists() {
        return candidate;
    }
    for i in 1..10_000 {
        let next = dest_dir.join(format!("{} ({}).{}", stem, i, ext));
        if !next.exists() {
            return next;
        }
    }
    candidate
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn markdown_to_html(md: &str, title: &str) -> String {
    let mut body = String::with_capacity(md.len() + 512);
    let mut in_code_block = false;
    let mut in_list = false;

    for raw_line in md.lines() {
        let line = raw_line.trim_end();
        if line.starts_with("```") {
            if in_list {
                body.push_str("</ul>\n");
                in_list = false;
            }
            if in_code_block {
                body.push_str("</code></pre>\n");
                in_code_block = false;
            } else {
                body.push_str("<pre><code>");
                in_code_block = true;
            }
            continue;
        }
        if in_code_block {
            body.push_str(&html_escape(raw_line));
            body.push('\n');
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if in_list {
                body.push_str("</ul>\n");
                in_list = false;
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### ") {
            if in_list {
                body.push_str("</ul>\n");
                in_list = false;
            }
            body.push_str(&format!("<h3>{}</h3>\n", html_escape(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            if in_list {
                body.push_str("</ul>\n");
                in_list = false;
            }
            body.push_str(&format!("<h2>{}</h2>\n", html_escape(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            if in_list {
                body.push_str("</ul>\n");
                in_list = false;
            }
            body.push_str(&format!("<h1>{}</h1>\n", html_escape(rest)));
        } else if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            if !in_list {
                body.push_str("<ul>\n");
                in_list = true;
            }
            body.push_str(&format!("<li>{}</li>\n", html_escape(rest)));
        } else {
            if in_list {
                body.push_str("</ul>\n");
                in_list = false;
            }
            body.push_str(&format!("<p>{}</p>\n", html_escape(trimmed)));
        }
    }
    if in_list {
        body.push_str("</ul>\n");
    }
    if in_code_block {
        body.push_str("</code></pre>\n");
    }

    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n<style>body{{font-family:'Segoe UI',system-ui,sans-serif;max-width:780px;margin:36px auto;padding:0 24px;line-height:1.6;color:#1f2937}}h1,h2,h3{{color:#111827}}pre{{background:#f3f4f6;padding:12px 16px;border-radius:6px;overflow-x:auto}}code{{font-family:Consolas,monospace;font-size:0.9em}}</style>\n</head>\n<body>\n{}</body>\n</html>\n",
        html_escape(title),
        body
    )
}

fn text_to_html(text: &str, title: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n<style>body{{font-family:'Segoe UI',system-ui,sans-serif;max-width:780px;margin:36px auto;padding:0 24px;line-height:1.55;color:#1f2937}}pre{{white-space:pre-wrap;word-wrap:break-word;font-family:Consolas,'Segoe UI',monospace;font-size:13px}}</style>\n</head>\n<body>\n<pre>{}</pre>\n</body>\n</html>\n",
        html_escape(title),
        html_escape(text)
    )
}

fn is_word_input(ext: &str) -> bool {
    matches!(
        ext,
        "docx" | "doc" | "rtf" | "odt" | "txt" | "html" | "htm" | "mht" | "xml" | "pdf" | "md" | "markdown"
    )
}

fn is_excel_input(ext: &str) -> bool {
    matches!(ext, "xlsx" | "xls" | "csv" | "ods")
}

fn is_ppt_input(ext: &str) -> bool {
    matches!(ext, "pptx" | "ppt" | "odp")
}

fn word_format_code(target: &str) -> Option<u32> {
    match target {
        "pdf" => Some(17),
        "docx" => Some(16),
        "doc" => Some(0),
        "rtf" => Some(6),
        "txt" => Some(7),
        "html" => Some(10),
        "odt" => Some(23),
        _ => None,
    }
}

fn excel_format_code(target: &str) -> Option<u32> {
    match target {
        "pdf" => Some(0), // ExportAsFixedFormat
        "xlsx" => Some(51),
        "csv" => Some(6),
        "html" => Some(44),
        _ => None,
    }
}

fn ppt_format_code(target: &str) -> Option<u32> {
    match target {
        "pdf" => Some(32),
        "pptx" => Some(24),
        _ => None,
    }
}

fn run_ps_batch(
    app: &AppHandle,
    script_body: &str,
    jobs: &[JobSpec],
    total: usize,
    completed_offset: usize,
) -> (Vec<ConvertItemResult>, Vec<ConvertItemResult>) {
    let mut succeeded = Vec::new();
    let mut failed = Vec::new();
    if jobs.is_empty() {
        return (succeeded, failed);
    }

    let tmp_dir = std::env::temp_dir().join(format!(
        "folio-convert-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    if let Err(e) = fs::create_dir_all(&tmp_dir) {
        for j in jobs {
            failed.push(ConvertItemResult {
                source_path: j.orig_src.clone(),
                output_path: None,
                error: Some(format!("Failed to create temp dir: {}", e)),
            });
        }
        return (succeeded, failed);
    }

    let manifest_path = tmp_dir.join("jobs.json");
    let script_path = tmp_dir.join("convert.ps1");

    let json = match serde_json::to_string(jobs) {
        Ok(s) => s,
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp_dir);
            for j in jobs {
                failed.push(ConvertItemResult {
                    source_path: j.orig_src.clone(),
                    output_path: None,
                    error: Some(e.to_string()),
                });
            }
            return (succeeded, failed);
        }
    };

    if fs::write(&manifest_path, json.as_bytes()).is_err()
        || fs::write(&script_path, script_body.as_bytes()).is_err()
    {
        let _ = fs::remove_dir_all(&tmp_dir);
        for j in jobs {
            failed.push(ConvertItemResult {
                source_path: j.orig_src.clone(),
                output_path: None,
                error: Some("Failed to write conversion script".to_string()),
            });
        }
        return (succeeded, failed);
    }

    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
        &script_path.to_string_lossy(),
        &manifest_path.to_string_lossy(),
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp_dir);
            for j in jobs {
                failed.push(ConvertItemResult {
                    source_path: j.orig_src.clone(),
                    output_path: None,
                    error: Some(format!("Failed to launch PowerShell: {}", e)),
                });
            }
            return (succeeded, failed);
        }
    };

    let mut seen_indices = std::collections::HashSet::new();
    let mut done_count = completed_offset;

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("START|") {
                if let Ok(idx) = rest.parse::<usize>() {
                    if let Some(job) = jobs.iter().find(|j| j.idx == idx) {
                        let fname = Path::new(&job.orig_src)
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| job.orig_src.clone());
                        let _ = app.emit(
                            "convert-progress",
                            ConvertProgressEvent {
                                current: done_count + 1,
                                total,
                                file_name: fname,
                                status: "converting".to_string(),
                                error: None,
                            },
                        );
                    }
                }
            } else if let Some(rest) = trimmed.strip_prefix("OK|") {
                if let Some((idx_str, dst)) = rest.split_once('|') {
                    if let Ok(idx) = idx_str.parse::<usize>() {
                        seen_indices.insert(idx);
                        done_count += 1;
                        if let Some(job) = jobs.iter().find(|j| j.idx == idx) {
                            let fname = Path::new(&job.orig_src)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| job.orig_src.clone());
                            let _ = app.emit(
                                "convert-progress",
                                ConvertProgressEvent {
                                    current: done_count,
                                    total,
                                    file_name: fname,
                                    status: "done".to_string(),
                                    error: None,
                                },
                            );
                            succeeded.push(ConvertItemResult {
                                source_path: job.orig_src.clone(),
                                output_path: Some(dst.to_string()),
                                error: None,
                            });
                        }
                    }
                }
            } else if let Some(rest) = trimmed.strip_prefix("ERR|") {
                if let Some((idx_str, msg)) = rest.split_once('|') {
                    if let Ok(idx) = idx_str.parse::<usize>() {
                        seen_indices.insert(idx);
                        done_count += 1;
                        if let Some(job) = jobs.iter().find(|j| j.idx == idx) {
                            let fname = Path::new(&job.orig_src)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| job.orig_src.clone());
                            let _ = app.emit(
                                "convert-progress",
                                ConvertProgressEvent {
                                    current: done_count,
                                    total,
                                    file_name: fname,
                                    status: "error".to_string(),
                                    error: Some(msg.to_string()),
                                },
                            );
                            failed.push(ConvertItemResult {
                                source_path: job.orig_src.clone(),
                                output_path: None,
                                error: Some(msg.to_string()),
                            });
                        }
                    }
                }
            }
        }
    }

    let output = child.wait_with_output().ok();
    let stderr_msg = output
        .as_ref()
        .map(|o| String::from_utf8_lossy(&o.stderr).trim().to_string())
        .unwrap_or_default();

    for j in jobs {
        if !seen_indices.contains(&j.idx) {
            failed.push(ConvertItemResult {
                source_path: j.orig_src.clone(),
                output_path: None,
                error: Some(if stderr_msg.is_empty() {
                    "Conversion process ended unexpectedly".to_string()
                } else {
                    stderr_msg.clone()
                }),
            });
        }
    }

    let _ = fs::remove_dir_all(&tmp_dir);
    (succeeded, failed)
}

fn build_word_ps_script(target_format: &str, wd_code: u32) -> String {
    let save_stmt = if target_format == "pdf" {
        "$doc.ExportAsFixedFormat($dst, 17)".to_string()
    } else {
        format!("$doc.SaveAs($dst, {})", wd_code)
    };
    format!(
        r#"param([string]$ManifestPath)
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$raw = [System.IO.File]::ReadAllText($ManifestPath, [System.Text.Encoding]::UTF8)
$jobs = $raw | ConvertFrom-Json
if ($jobs -isnot [System.Array]) {{ $jobs = @($jobs) }}
$word = $null
try {{
    $word = New-Object -ComObject Word.Application
    $word.Visible = $false
    $word.DisplayAlerts = 0
    foreach ($job in $jobs) {{
        Write-Output ("START|" + $job.idx)
        $doc = $null
        $src = [string]$job.src
        $dst = [string]$job.dst
        try {{
            $doc = $word.Documents.Open($src, $false, $true, $false)
            {save_stmt}
            $doc.Close($false)
            $doc = $null
            if (Test-Path -LiteralPath $dst) {{
                Write-Output ("OK|" + $job.idx + "|" + $dst)
            }} else {{
                Write-Output ("ERR|" + $job.idx + "|Output file was not created")
            }}
        }} catch {{
            if ($doc -ne $null) {{ try {{ $doc.Close($false) }} catch {{}} }}
            $msg = $_.Exception.Message -replace "`r|`n", " "
            Write-Output ("ERR|" + $job.idx + "|" + $msg)
        }}
    }}
}} finally {{
    if ($word -ne $null) {{
        try {{ $word.Quit() }} catch {{}}
        try {{ [Runtime.InteropServices.Marshal]::ReleaseComObject($word) | Out-Null }} catch {{}}
    }}
}}
"#,
        save_stmt = save_stmt
    )
}

fn build_excel_ps_script(target_format: &str, xl_code: u32) -> String {
    let save_stmt = if target_format == "pdf" {
        "$wb.ExportAsFixedFormat(0, $dst)".to_string()
    } else {
        format!("$wb.SaveAs($dst, {})", xl_code)
    };
    format!(
        r#"param([string]$ManifestPath)
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$raw = [System.IO.File]::ReadAllText($ManifestPath, [System.Text.Encoding]::UTF8)
$jobs = $raw | ConvertFrom-Json
if ($jobs -isnot [System.Array]) {{ $jobs = @($jobs) }}
$excel = $null
try {{
    $excel = New-Object -ComObject Excel.Application
    $excel.Visible = $false
    $excel.DisplayAlerts = $false
    foreach ($job in $jobs) {{
        Write-Output ("START|" + $job.idx)
        $wb = $null
        $src = [string]$job.src
        $dst = [string]$job.dst
        try {{
            $wb = $excel.Workbooks.Open($src, 0, $true)
            {save_stmt}
            $wb.Close($false)
            $wb = $null
            if (Test-Path -LiteralPath $dst) {{
                Write-Output ("OK|" + $job.idx + "|" + $dst)
            }} else {{
                Write-Output ("ERR|" + $job.idx + "|Output file was not created")
            }}
        }} catch {{
            if ($wb -ne $null) {{ try {{ $wb.Close($false) }} catch {{}} }}
            $msg = $_.Exception.Message -replace "`r|`n", " "
            Write-Output ("ERR|" + $job.idx + "|" + $msg)
        }}
    }}
}} finally {{
    if ($excel -ne $null) {{
        try {{ $excel.Quit() }} catch {{}}
        try {{ [Runtime.InteropServices.Marshal]::ReleaseComObject($excel) | Out-Null }} catch {{}}
    }}
}}
"#,
        save_stmt = save_stmt
    )
}

fn build_ppt_ps_script(ppt_code: u32) -> String {
    format!(
        r#"param([string]$ManifestPath)
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$raw = [System.IO.File]::ReadAllText($ManifestPath, [System.Text.Encoding]::UTF8)
$jobs = $raw | ConvertFrom-Json
if ($jobs -isnot [System.Array]) {{ $jobs = @($jobs) }}
$ppt = $null
try {{
    $ppt = New-Object -ComObject PowerPoint.Application
    foreach ($job in $jobs) {{
        Write-Output ("START|" + $job.idx)
        $pres = $null
        $src = [string]$job.src
        $dst = [string]$job.dst
        try {{
            $pres = $ppt.Presentations.Open($src, $true, $false, $false)
            $pres.SaveAs($dst, {ppt_code})
            $pres.Close()
            $pres = $null
            if (Test-Path -LiteralPath $dst) {{
                Write-Output ("OK|" + $job.idx + "|" + $dst)
            }} else {{
                Write-Output ("ERR|" + $job.idx + "|Output file was not created")
            }}
        }} catch {{
            if ($pres -ne $null) {{ try {{ $pres.Close() }} catch {{}} }}
            $msg = $_.Exception.Message -replace "`r|`n", " "
            Write-Output ("ERR|" + $job.idx + "|" + $msg)
        }}
    }}
}} finally {{
    if ($ppt -ne $null) {{
        try {{ $ppt.Quit() }} catch {{}}
        try {{ [Runtime.InteropServices.Marshal]::ReleaseComObject($ppt) | Out-Null }} catch {{}}
    }}
}}
"#,
        ppt_code = ppt_code
    )
}

fn convert_with_libreoffice(
    soffice: &Path,
    src: &Path,
    dst: &Path,
    target_format: &str,
) -> Result<String, String> {
    let parent = dst.parent().ok_or("Invalid destination path")?;
    let mut cmd = Command::new(soffice);
    cmd.args([
        "--headless",
        "--convert-to",
        target_format,
        "--outdir",
        &parent.to_string_lossy(),
        &src.to_string_lossy(),
    ]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let produced = parent.join(format!("{}.{}", stem, target_format));
    if produced != dst && produced.exists() {
        let _ = fs::rename(&produced, dst);
    }
    if dst.exists() {
        Ok(dst.to_string_lossy().to_string())
    } else if produced.exists() {
        Ok(produced.to_string_lossy().to_string())
    } else {
        Err("LibreOffice did not produce output file".to_string())
    }
}

fn convert_html_to_pdf_with_edge(edge: &Path, html_src: &Path, pdf_dst: &Path) -> Result<String, String> {
    let url = format!(
        "file:///{}",
        html_src.to_string_lossy().replace('\\', "/")
    );
    let mut cmd = Command::new(edge);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--no-pdf-header-footer",
        &format!("--print-to-pdf={}", pdf_dst.to_string_lossy()),
        &url,
    ]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd.output().map_err(|e| e.to_string())?;
    if pdf_dst.exists() {
        Ok(pdf_dst.to_string_lossy().to_string())
    } else {
        Err(format!(
            "Edge PDF print failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[tauri::command]
pub async fn convert_documents(
    app: AppHandle,
    paths: Vec<String>,
    target_format: String,
    output_subfolder: Option<String>,
    overwrite: bool,
) -> Result<ConvertBatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let fmt = target_format.trim().trim_start_matches('.').to_lowercase();
        if fmt.is_empty() {
            return Err("Target format cannot be empty".to_string());
        }
        if paths.is_empty() {
            return Err("No files selected for conversion".to_string());
        }

        let caps = detect_capabilities();
        let soffice = find_libreoffice();
        let edge = find_edge();

        let total = paths.len();
        let mut succeeded: Vec<ConvertItemResult> = Vec::new();
        let mut failed: Vec<ConvertItemResult> = Vec::new();
        let mut engines_used: Vec<&'static str> = Vec::new();

        let mut word_jobs: Vec<JobSpec> = Vec::new();
        let mut excel_jobs: Vec<JobSpec> = Vec::new();
        let mut ppt_jobs: Vec<JobSpec> = Vec::new();
        let mut fallback_jobs: Vec<(usize, PathBuf, PathBuf, String)> = Vec::new();
        let mut temp_files_to_clean: Vec<PathBuf> = Vec::new();

        let mut done_so_far = 0usize;

        for (idx, raw_path) in paths.iter().enumerate() {
            let src = PathBuf::from(raw_path);
            if !src.exists() || src.is_dir() {
                failed.push(ConvertItemResult {
                    source_path: raw_path.clone(),
                    output_path: None,
                    error: Some("File not found or is a folder".to_string()),
                });
                done_so_far += 1;
                continue;
            }

            let ext = src
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let stem = src
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "document".to_string());
            let parent = match src.parent() {
                Some(p) => p.to_path_buf(),
                None => {
                    failed.push(ConvertItemResult {
                        source_path: raw_path.clone(),
                        output_path: None,
                        error: Some("Cannot determine output folder".to_string()),
                    });
                    done_so_far += 1;
                    continue;
                }
            };

            let dest_dir = match &output_subfolder {
                Some(sub) if !sub.trim().is_empty() => {
                    let d = parent.join(sub.trim());
                    if let Err(e) = fs::create_dir_all(&d) {
                        failed.push(ConvertItemResult {
                            source_path: raw_path.clone(),
                            output_path: None,
                            error: Some(format!("Failed to create output folder: {}", e)),
                        });
                        done_so_far += 1;
                        continue;
                    }
                    d
                }
                _ => parent,
            };

            if ext == fmt {
                failed.push(ConvertItemResult {
                    source_path: raw_path.clone(),
                    output_path: None,
                    error: Some(format!("Already in .{} format", fmt)),
                });
                done_so_far += 1;
                continue;
            }

            let dst = unique_output_path(&dest_dir, &stem, &fmt, overwrite);

            // Fast native Rust conversions for Markdown / Plain Text -> HTML / TXT
            if (ext == "md" || ext == "markdown") && fmt == "html" {
                let fname = src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let _ = app.emit("convert-progress", ConvertProgressEvent {
                    current: done_so_far + 1,
                    total,
                    file_name: fname.clone(),
                    status: "converting".to_string(),
                    error: None,
                });
                match fs::read_to_string(&src)
                    .map(|c| markdown_to_html(&c, &stem))
                    .and_then(|html| fs::write(&dst, html))
                {
                    Ok(_) => {
                        done_so_far += 1;
                        if !engines_used.contains(&"Built-in") {
                            engines_used.push("Built-in");
                        }
                        let _ = app.emit("convert-progress", ConvertProgressEvent {
                            current: done_so_far,
                            total,
                            file_name: fname,
                            status: "done".to_string(),
                            error: None,
                        });
                        succeeded.push(ConvertItemResult {
                            source_path: raw_path.clone(),
                            output_path: Some(dst.to_string_lossy().to_string()),
                            error: None,
                        });
                    }
                    Err(e) => {
                        done_so_far += 1;
                        failed.push(ConvertItemResult {
                            source_path: raw_path.clone(),
                            output_path: None,
                            error: Some(e.to_string()),
                        });
                    }
                }
                continue;
            }

            if (ext == "md" || ext == "markdown") && fmt == "txt" {
                match fs::copy(&src, &dst) {
                    Ok(_) => {
                        done_so_far += 1;
                        if !engines_used.contains(&"Built-in") {
                            engines_used.push("Built-in");
                        }
                        succeeded.push(ConvertItemResult {
                            source_path: raw_path.clone(),
                            output_path: Some(dst.to_string_lossy().to_string()),
                            error: None,
                        });
                    }
                    Err(e) => {
                        done_so_far += 1;
                        failed.push(ConvertItemResult {
                            source_path: raw_path.clone(),
                            output_path: None,
                            error: Some(e.to_string()),
                        });
                    }
                }
                continue;
            }

            if ext == "txt" && fmt == "html" {
                match fs::read_to_string(&src)
                    .map(|c| text_to_html(&c, &stem))
                    .and_then(|html| fs::write(&dst, html))
                {
                    Ok(_) => {
                        done_so_far += 1;
                        if !engines_used.contains(&"Built-in") {
                            engines_used.push("Built-in");
                        }
                        succeeded.push(ConvertItemResult {
                            source_path: raw_path.clone(),
                            output_path: Some(dst.to_string_lossy().to_string()),
                            error: None,
                        });
                    }
                    Err(e) => {
                        done_so_far += 1;
                        failed.push(ConvertItemResult {
                            source_path: raw_path.clone(),
                            output_path: None,
                            error: Some(e.to_string()),
                        });
                    }
                }
                continue;
            }

            // Route to Office COM batches or fallbacks
            if is_word_input(&ext) && word_format_code(&fmt).is_some() && caps.word_com {
                let actual_src = if ext == "md" || ext == "markdown" {
                    let temp_html = std::env::temp_dir().join(format!("folio-md-{}-{}.html", idx, stem));
                    match fs::read_to_string(&src)
                        .map(|c| markdown_to_html(&c, &stem))
                        .and_then(|html| fs::write(&temp_html, html))
                    {
                        Ok(_) => {
                            temp_files_to_clean.push(temp_html.clone());
                            temp_html.to_string_lossy().to_string()
                        }
                        Err(e) => {
                            failed.push(ConvertItemResult {
                                source_path: raw_path.clone(),
                                output_path: None,
                                error: Some(e.to_string()),
                            });
                            done_so_far += 1;
                            continue;
                        }
                    }
                } else {
                    raw_path.clone()
                };
                word_jobs.push(JobSpec {
                    idx,
                    src: actual_src,
                    dst: dst.to_string_lossy().to_string(),
                    orig_src: raw_path.clone(),
                });
            } else if is_excel_input(&ext) && excel_format_code(&fmt).is_some() && caps.excel_com {
                excel_jobs.push(JobSpec {
                    idx,
                    src: raw_path.clone(),
                    dst: dst.to_string_lossy().to_string(),
                    orig_src: raw_path.clone(),
                });
            } else if is_ppt_input(&ext) && ppt_format_code(&fmt).is_some() && caps.powerpoint_com {
                ppt_jobs.push(JobSpec {
                    idx,
                    src: raw_path.clone(),
                    dst: dst.to_string_lossy().to_string(),
                    orig_src: raw_path.clone(),
                });
            } else {
                fallback_jobs.push((idx, src, dst, ext));
            }
        }

        // Execute batched Microsoft Word COM jobs
        if !word_jobs.is_empty() {
            if let Some(code) = word_format_code(&fmt) {
                engines_used.push("Microsoft Word");
                let script = build_word_ps_script(&fmt, code);
                let (mut ok, mut err) = run_ps_batch(&app, &script, &word_jobs, total, done_so_far);
                done_so_far += ok.len() + err.len();
                succeeded.append(&mut ok);
                failed.append(&mut err);
            }
        }

        // Execute batched Microsoft Excel COM jobs
        if !excel_jobs.is_empty() {
            if let Some(code) = excel_format_code(&fmt) {
                engines_used.push("Microsoft Excel");
                let script = build_excel_ps_script(&fmt, code);
                let (mut ok, mut err) = run_ps_batch(&app, &script, &excel_jobs, total, done_so_far);
                done_so_far += ok.len() + err.len();
                succeeded.append(&mut ok);
                failed.append(&mut err);
            }
        }

        // Execute batched Microsoft PowerPoint COM jobs
        if !ppt_jobs.is_empty() {
            if let Some(code) = ppt_format_code(&fmt) {
                engines_used.push("Microsoft PowerPoint");
                let script = build_ppt_ps_script(code);
                let (mut ok, mut err) = run_ps_batch(&app, &script, &ppt_jobs, total, done_so_far);
                done_so_far += ok.len() + err.len();
                succeeded.append(&mut ok);
                failed.append(&mut err);
            }
        }

        // Execute fallback jobs (LibreOffice or Edge headless)
        for (idx, src, dst, ext) in fallback_jobs {
            let fname = src
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let _ = app.emit(
                "convert-progress",
                ConvertProgressEvent {
                    current: done_so_far + 1,
                    total,
                    file_name: fname.clone(),
                    status: "converting".to_string(),
                    error: None,
                },
            );

            let res = if let Some(ref lo) = soffice {
                if !engines_used.contains(&"LibreOffice") {
                    engines_used.push("LibreOffice");
                }
                convert_with_libreoffice(lo, &src, &dst, &fmt)
            } else if fmt == "pdf" && matches!(ext.as_str(), "html" | "htm" | "txt" | "md" | "markdown") {
                if let Some(ref edge_exe) = edge {
                    if !engines_used.contains(&"Microsoft Edge") {
                        engines_used.push("Microsoft Edge");
                    }
                    if ext == "html" || ext == "htm" {
                        convert_html_to_pdf_with_edge(edge_exe, &src, &dst)
                    } else {
                        let stem = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                        let temp_html = std::env::temp_dir().join(format!("folio-edge-{}.html", idx));
                        let html = match fs::read_to_string(&src) {
                            Ok(c) => {
                                if ext == "md" || ext == "markdown" {
                                    markdown_to_html(&c, &stem)
                                } else {
                                    text_to_html(&c, &stem)
                                }
                            }
                            Err(e) => {
                                failed.push(ConvertItemResult {
                                    source_path: src.to_string_lossy().to_string(),
                                    output_path: None,
                                    error: Some(e.to_string()),
                                });
                                done_so_far += 1;
                                continue;
                            }
                        };
                        let _ = fs::write(&temp_html, html);
                        let r = convert_html_to_pdf_with_edge(edge_exe, &temp_html, &dst);
                        let _ = fs::remove_file(&temp_html);
                        r
                    }
                } else {
                    Err(format!("No converter installed for .{} → .{}", ext, fmt))
                }
            } else {
                Err(format!(
                    "Cannot convert .{} to .{} (install Microsoft Office or LibreOffice)",
                    ext, fmt
                ))
            };

            done_so_far += 1;
            match res {
                Ok(out_path) => {
                    let _ = app.emit(
                        "convert-progress",
                        ConvertProgressEvent {
                            current: done_so_far,
                            total,
                            file_name: fname,
                            status: "done".to_string(),
                            error: None,
                        },
                    );
                    succeeded.push(ConvertItemResult {
                        source_path: src.to_string_lossy().to_string(),
                        output_path: Some(out_path),
                        error: None,
                    });
                }
                Err(e) => {
                    let _ = app.emit(
                        "convert-progress",
                        ConvertProgressEvent {
                            current: done_so_far,
                            total,
                            file_name: fname,
                            status: "error".to_string(),
                            error: Some(e.clone()),
                        },
                    );
                    failed.push(ConvertItemResult {
                        source_path: src.to_string_lossy().to_string(),
                        output_path: None,
                        error: Some(e),
                    });
                }
            }
        }

        for tf in temp_files_to_clean {
            let _ = fs::remove_file(tf);
        }

        Ok(ConvertBatchResult {
            succeeded,
            failed,
            engine_used: if engines_used.is_empty() {
                "None".to_string()
            } else {
                engines_used.join(" + ")
            },
        })
    })
    .await
    .map_err(|e| e.to_string())?
}
