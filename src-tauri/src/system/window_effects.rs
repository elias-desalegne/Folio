use tauri::WebviewWindow;

#[tauri::command]
pub fn set_window_effect(window: WebviewWindow, effect: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use window_vibrancy::{
            apply_acrylic, apply_mica, apply_tabbed, clear_acrylic, clear_mica, clear_tabbed,
        };
        let _ = clear_acrylic(&window);
        let _ = clear_mica(&window);
        let _ = clear_tabbed(&window);

        match effect.as_str() {
            "glass" => {
                // Ultra-clear frosted acrylic block: minimal DWM tint so blurred backdrop shines through
                let _ = apply_acrylic(&window, Some((18, 20, 24, 16)));
            }
            "acrylic" => {
                let _ = apply_acrylic(&window, Some((10, 13, 18, 96)));
            }
            "mica" => {
                let _ = apply_mica(&window, Some(true));
            }
            "tabbed" => {
                let _ = apply_tabbed(&window, Some(true));
            }
            _ => {}
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, effect);
    }
    Ok(())
}
