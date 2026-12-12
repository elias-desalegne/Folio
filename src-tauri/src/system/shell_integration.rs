use std::path::PathBuf;
use std::process::Command;
use tauri::State;

#[tauri::command]
pub fn open_file(path: String) -> Result<(), String> {
    let resolved = if path.starts_with("phone://") {
        crate::phone::engine()
            .ensure_full_file_cached(&path)?
            .to_string_lossy()
            .to_string()
    } else {
        path
    };
    open::that(&resolved).map_err(|e| format!("Failed to open {}: {}", resolved, e))
}

#[tauri::command]
pub fn open_with_dialog(path: String) -> Result<(), String> {
    let resolved = if path.starts_with("phone://") {
        crate::phone::engine()
            .ensure_full_file_cached(&path)?
            .to_string_lossy()
            .to_string()
    } else {
        path
    };
    #[cfg(target_os = "windows")]
    {
        Command::new("rundll32.exe")
            .args(["shell32.dll,OpenAs_RunDLL", &resolved])
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        open::that(&resolved).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub fn reveal_in_explorer(path: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer.exe")
            .arg(format!("/select,{}", path))
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        open::that(&path).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub fn open_in_terminal(path: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let wt = Command::new("wt.exe").args(["-d", &path]).spawn();
        if wt.is_ok() {
            return Ok(());
        }
        Command::new("cmd.exe")
            .args([
                "/c",
                "start",
                "powershell.exe",
                "-NoExit",
                "-Command",
                &format!("Set-Location -LiteralPath '{}'", path.replace('\'', "''")),
            ])
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        Ok(())
    }
}

#[tauri::command]
pub fn open_special_folder(target: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let shell_uri = match target.as_str() {
            "recycle-bin" => "shell:RecycleBinFolder",
            "network" => "shell:NetworkPlacesFolder",
            _ => return Err("Unknown special folder".to_string()),
        };
        Command::new("explorer.exe")
            .arg(shell_uri)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = target;
        Ok(())
    }
}

#[tauri::command]
pub fn show_native_properties(path: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let pb = PathBuf::from(&path);
        let parent = pb
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let name = pb
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if parent.is_empty() || name.is_empty() {
            return Err("Cannot open properties for root drive".to_string());
        }
        let script = format!(
            "$s = New-Object -ComObject Shell.Application; $f = $s.Namespace('{}'); if ($f) {{ $i = $f.ParseName('{}'); if ($i) {{ $i.InvokeVerb('properties'); Start-Sleep -Milliseconds 1500 }} }}",
            parent.replace('\'', "''"),
            name.replace('\'', "''")
        );
        Command::new("powershell.exe")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        Ok(())
    }
}

#[tauri::command]
pub fn get_startup_path(state: State<'_, crate::StartupPath>) -> Option<String> {
    state.0.lock().ok().and_then(|mut g| g.take())
}

#[tauri::command]
pub fn is_default_file_manager() -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = Command::new("reg.exe")
            .args(["query", r"HKCU\Software\Classes\Directory\shell", "/ve"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        if let Ok(o) = out {
            let text = String::from_utf8_lossy(&o.stdout);
            return text.contains("open_in_folio");
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[tauri::command]
pub fn set_default_file_manager(enable: bool) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let run_reg = |args: &[&str]| -> Result<(), String> {
            let status = Command::new("reg.exe")
                .args(args)
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .map_err(|e| e.to_string())?;
            if status.success() {
                Ok(())
            } else {
                Err(format!("reg.exe failed for {:?}", args))
            }
        };

        if enable {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let exe_str = exe.to_string_lossy().to_string();
            let cmd_val = format!("\"{}\" \"%1\"", exe_str);
            let icon_val = format!("\"{}\",0", exe_str);

            for class_root in [
                r"HKCU\Software\Classes\Directory\shell",
                r"HKCU\Software\Classes\Drive\shell",
            ] {
                let verb_key = format!(r"{}\open_in_folio", class_root);
                let cmd_key = format!(r"{}\command", verb_key);
                run_reg(&["add", &verb_key, "/ve", "/d", "Open in Folio", "/f"])?;
                run_reg(&["add", &verb_key, "/v", "Icon", "/d", &icon_val, "/f"])?;
                run_reg(&["add", &cmd_key, "/ve", "/d", &cmd_val, "/f"])?;
                run_reg(&["add", class_root, "/ve", "/d", "open_in_folio", "/f"])?;
            }
            Ok(true)
        } else {
            for class_root in [
                r"HKCU\Software\Classes\Directory\shell",
                r"HKCU\Software\Classes\Drive\shell",
            ] {
                let verb_key = format!(r"{}\open_in_folio", class_root);
                let _ = run_reg(&["delete", &verb_key, "/f"]);
                let _ = run_reg(&["add", class_root, "/ve", "/d", "none", "/f"]);
            }
            Ok(false)
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enable;
        Ok(false)
    }
}

#[tauri::command]
pub fn is_startup_background_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = Command::new("reg.exe")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "FolioBackground",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        return out.map(|o| o.status.success()).unwrap_or(false);
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[tauri::command]
pub fn set_startup_background_enabled(enable: bool) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if enable {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let val = format!("\"{}\" --background", exe.to_string_lossy());
            let status = Command::new("reg.exe")
                .args([
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "FolioBackground",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &val,
                    "/f",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .map_err(|e| e.to_string())?;
            if status.success() {
                Ok(true)
            } else {
                Err("Failed to register startup entry".to_string())
            }
        } else {
            let _ = Command::new("reg.exe")
                .args([
                    "delete",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "FolioBackground",
                    "/f",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            Ok(false)
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = enable;
        Ok(false)
    }
}
