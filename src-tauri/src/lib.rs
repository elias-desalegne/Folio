mod convert;
mod fs;
mod icons;
mod phone;
mod preview;
mod system;

use fs::watcher::WatcherState;
use std::path::PathBuf;
use std::sync::Mutex;
use system::power;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager, WindowEvent,
};

pub struct StartupPath(pub Mutex<Option<String>>);

fn extract_path_from_args(args: &[String]) -> Option<String> {
    for arg in args.iter().skip(1) {
        let trimmed = arg.trim().trim_matches('"');
        if trimmed.is_empty() || trimmed.starts_with('-') {
            continue;
        }
        let pb = PathBuf::from(trimmed);
        if pb.exists() {
            if pb.is_dir() {
                return Some(pb.to_string_lossy().to_string());
            } else if let Some(parent) = pb.parent() {
                return Some(parent.to_string_lossy().to_string());
            }
        }
    }
    None
}

fn enter_background_mode(app: &tauri::AppHandle) {
    phone::set_window_visible(false);
    app.state::<WatcherState>().pause();
    power::set_background_efficiency_mode(true);
}

fn enter_foreground_mode(app: &tauri::AppHandle) {
    power::set_background_efficiency_mode(false);
    phone::set_window_visible(true);
    app.state::<WatcherState>().resume(app.clone());
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    phone::init_windows_app_identity();
    let initial_args: Vec<String> = std::env::args().collect();
    let start_in_background = initial_args.iter().any(|a| a == "--background");
    let initial_protocol_uri = initial_args
        .iter()
        .skip(1)
        .find(|a| a.trim_matches('"').starts_with("folio://"))
        .map(|a| a.trim_matches('"').to_string());
    let initial_path = extract_path_from_args(&initial_args);

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(uri) = args
                .iter()
                .skip(1)
                .map(|a| a.trim_matches('"'))
                .find(|a| a.starts_with("folio://"))
            {
                if phone::handle_folio_protocol_uri(app, uri) {
                    return;
                }
            }
            enter_foreground_mode(app);
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
            if let Some(path) = extract_path_from_args(&args) {
                let _ = app.emit("open-path", path);
            }
        }))
        .manage(WatcherState::new())
        .manage(StartupPath(Mutex::new(initial_path)))
        .on_window_event(|window, event| {
            if window.label() == "main" {
                match event {
                    WindowEvent::CloseRequested { .. } => {}
                    WindowEvent::Focused(true) => {
                        phone::on_window_focused();
                    }
                    _ => {}
                }
            }
        })
        .setup(move |app| {
            if start_in_background {
                phone::set_initial_window_visible(false);
            }
            phone::set_app_handle(app.handle().clone());
            phone::start_global_notif_hotkey_listener(app.handle().clone());
            if let Some(ref uri) = initial_protocol_uri {
                let _ = phone::handle_folio_protocol_uri(app.handle(), uri);
            }
            #[cfg(target_os = "windows")]
            {
                if let Some(window) = app.get_webview_window("main") {
                    // Cool-toned airy Windows 11 Acrylic frosted glass
                    let _ = window_vibrancy::apply_acrylic(&window, Some((10, 13, 18, 96)));
                    if start_in_background {
                        let _ = window.hide();
                        enter_background_mode(app.handle());
                    }
                }
            }

            // Build Windows System Tray so Phone -> PC & PC browsing work even when window is closed
            let notif_i = MenuItem::with_id(app, "notifications", "Notification Center", true, None::<&str>)?;
            let open_i = MenuItem::with_id(app, "open", "Open Folio", true, None::<&str>)?;
            let from_phone_i = MenuItem::with_id(
                app,
                "from_phone",
                "Open Downloads\\From Phone",
                true,
                None::<&str>,
            )?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit Folio Completely", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&notif_i, &open_i, &from_phone_i, &quit_i])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("Folio — File Manager & Always-On Phone Bridge")
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "notifications" => {
                        phone::toggle_notif_overlay(app.clone());
                    }
                    "open" => {
                        enter_foreground_mode(app);
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.unminimize();
                            let _ = win.set_focus();
                        }
                    }
                    "from_phone" => {
                        let dest = dirs::download_dir()
                            .unwrap_or_else(|| PathBuf::from("C:\\"))
                            .join("From Phone");
                        let _ = std::fs::create_dir_all(&dest);
                        let _ = open::that(&dest);
                    }
                    "quit" => {
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        enter_foreground_mode(app);
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.unminimize();
                            let _ = win.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _ = tray_builder.build(app)?;

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            fs::operations::list_directory,
            fs::operations::get_drives,
            fs::operations::get_quick_access,
            fs::operations::search_recursive,
            fs::operations::read_text_preview,
            fs::operations::get_folder_summary,
            fs::operations::create_folder,
            fs::operations::create_file,
            fs::operations::rename_entry,
            fs::operations::delete_entries,
            fs::operations::copy_entries,
            fs::operations::move_entries,
            fs::operations::batch_move,
            fs::operations::watch_directory,
            fs::operations::list_gallery_images,
            fs::operations::calculate_folder_size,
            fs::archive::inspect_zip,
            fs::archive::extract_zip,
            fs::archive::compress_to_zip,
            fs::recycle_bin::list_recycle_bin,
            fs::recycle_bin::restore_recycle_bin_items,
            fs::recycle_bin::purge_recycle_bin_items,
            fs::recycle_bin::empty_recycle_bin,
            system::shell_integration::get_startup_path,
            system::shell_integration::is_default_file_manager,
            system::shell_integration::set_default_file_manager,
            system::shell_integration::is_startup_background_enabled,
            system::shell_integration::set_startup_background_enabled,
            system::shell_integration::open_file,
            system::shell_integration::open_with_dialog,
            system::shell_integration::reveal_in_explorer,
            system::shell_integration::open_in_terminal,
            system::shell_integration::open_special_folder,
            system::shell_integration::show_native_properties,
            system::window_effects::set_window_effect,
            convert::get_converter_capabilities,
            convert::convert_documents,
            icons::get_file_icons,
            preview::inspect_office_document,
            preview::inspect_executable,
            preview::list_subfolders,
            phone::get_phone_status,
            phone::discovery::discover_unpaired_phones,
            phone::start_phone_pairing,
            phone::complete_phone_pairing_direct,
            phone::unpair_phone,
            phone::sync_phone_now,
            phone::send_to_phone,
            phone::push_apk_update_to_phone,
            phone::notifications::get_phone_notifications,
            phone::notifications::reply_phone_notification,
            phone::notifications::trigger_phone_notification_action,
            phone::notifications::dismiss_phone_notification,
            phone::notifications::clear_all_phone_notifications,
            phone::notifications::set_notification_preferences,
            phone::notifications::copy_text_to_clipboard,
            phone::notifications::copy_base64_image_to_clipboard,
            phone::overlay_windows::hide_notif_overlay,
            phone::overlay_windows::resize_notif_overlay,
            phone::overlay_windows::open_notif_overlay,
            phone::overlay_windows::toggle_notif_overlay,
            phone::overlay_windows::hide_notif_toast,
            phone::overlay_windows::resize_notif_toast,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Folio");
}
