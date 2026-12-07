pub mod secrets;
pub mod sidecar;

use tauri::Manager;
use tauri_plugin_autostart::MacosLauncher;

use crate::secrets::SecretsState;
use crate::sidecar::SidecarManager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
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
        .invoke_handler(tauri::generate_handler![
            sidecar::sidecar_send,
            secrets::secrets_get,
            secrets::secrets_set,
            secrets::secrets_delete,
            secrets::secrets_clear_all,
        ])
        .setup(|app| {
            let sidecar = app.state::<SidecarManager>();
            sidecar.spawn_loop(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                let sidecar = window.app_handle().state::<SidecarManager>();
                sidecar.shutdown();
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running Unstuck Desktop");
}
