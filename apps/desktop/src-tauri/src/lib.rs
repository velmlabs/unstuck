pub mod secrets;
pub mod sidecar;
pub mod tray;
pub mod windows;

use tauri::Manager;
use tauri_plugin_autostart::MacosLauncher;

use crate::secrets::SecretsState;
use crate::sidecar::SidecarManager;
use crate::tray::TrayManager;
use crate::windows::AuxiliaryPromptState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            windows::show_main_window(app);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_shell::init())
        .manage(SecretsState::default())
        .manage(SidecarManager::new())
        .manage(TrayManager::new())
        .manage(AuxiliaryPromptState::default())
        .invoke_handler(tauri::generate_handler![
            sidecar::sidecar_send,
            secrets::secrets_get,
            secrets::secrets_set,
            secrets::secrets_delete,
            secrets::secrets_clear_all,
            tray::tray_set_status,
            windows::window_open_approve,
            windows::window_open_needs_you,
            windows::window_open_viewer,
            windows::window_get_prompt,
            windows::window_close_auxiliary,
        ])
        .setup(|app| {
            let sidecar = app.state::<SidecarManager>();
            sidecar.spawn_loop(app.handle().clone());
            let tray = app.state::<TrayManager>();
            tray::init_tray(app.handle(), tray.current_state())?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                if window.label() == windows::MAIN_WINDOW_LABEL {
                    let sidecar = window.app_handle().state::<SidecarManager>();
                    sidecar.shutdown();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Unstuck Desktop");
}
