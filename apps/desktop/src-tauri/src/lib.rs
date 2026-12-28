pub mod adb;
pub mod auth;
#[cfg(test)]
#[path = "../build_source.rs"]
mod build_source;
pub mod cloud;
pub mod computer_use;
pub mod crypto;
mod cu_blocked;
pub mod cu_copy;
pub mod cu_devices;
mod cu_hidden;
pub mod cu_link;
mod cu_permits;
pub mod cu_remote;
pub mod cu_settings;
pub mod cu_storage;
pub mod devices;
pub mod install;
pub mod runs;
pub mod secrets;
pub mod settings;
pub mod sidecar;
pub mod system;
#[cfg(test)]
mod test_app;
pub mod tray;
pub mod updates;
pub mod windows;

use std::time::Duration;

use tauri::Manager;
use tauri_plugin_autostart::MacosLauncher;

use crate::cloud::HttpClient;
use crate::computer_use::CuEngines;
use crate::cu_devices::folders::Choosing;
use crate::cu_link::CuRemote;
use crate::cu_settings::CuSwitch;
use crate::devices::{DevicesState, DEVICES_FILE};
use crate::install::InstallId;
use crate::secrets::SecretsState;
use crate::settings::{SettingsStore, SETTINGS_FILE};
use crate::sidecar::SidecarManager;
use crate::tray::TrayManager;
use crate::updates::UpdateManager;
use crate::windows::AuxiliaryPromptState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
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
        // Used by Rust only (to run the engine); no window has `shell:*` permissions.
        .plugin(tauri_plugin_shell::init())
        // The same: Rust opens the windows in which a person chooses a folder.
        .plugin(tauri_plugin_dialog::init())
        .manage(SecretsState::default())
        .manage(SettingsStore::default())
        .manage(DevicesState::default())
        .manage(HttpClient::default())
        .manage(InstallId::default())
        .manage(SidecarManager::new())
        .manage(CuEngines::default())
        .manage(CuSwitch::default())
        .manage(Choosing::default())
        .manage(CuRemote::default())
        .manage(TrayManager::new())
        .manage(AuxiliaryPromptState::default())
        .manage(UpdateManager::default())
        .invoke_handler(tauri::generate_handler![
            sidecar::sidecar_send,
            auth::auth_status,
            auth::auth_cloud_sign_in,
            auth::auth_pair_self_hosted,
            auth::auth_sign_out,
            cloud::cloud_request,
            cloud::inbox_poll,
            tray::tray_set_status,
            windows::window_open_approve,
            windows::window_open_needs_you,
            windows::window_open_viewer,
            windows::window_get_prompt,
            windows::window_close_auxiliary,
            windows::window_seen,
            system::system_computer_name,
            sidecar::sidecar_snapshot,
            updates::update_status,
            updates::update_check,
            updates::update_install,
            computer_use::cu_send,
            computer_use::cu_snapshot,
            cu_settings::cu_get_settings,
            cu_settings::cu_set_settings,
            cu_settings::cu_set_model_key,
            cu_settings::cu_has_model_key,
            cu_settings::cu_delete_runs,
            cu_devices::cu_devices,
            cu_devices::cu_support,
            cu_devices::cu_find_phones,
            cu_devices::cu_phone_answers,
            cu_devices::cu_consent,
            cu_devices::cu_give_consent,
            cu_devices::cu_add_phone,
            cu_devices::cu_change_device,
            cu_devices::cu_remove_device,
            cu_devices::folders::cu_storage_share,
            cu_devices::folders::cu_storage_choose_shared,
            cu_devices::folders::cu_storage_phone_folder,
            cu_devices::folders::cu_storage_add_media,
            cu_devices::folders::cu_storage_remove_media,
            cu_devices::folders::cu_storage_open_shared,
            cu_devices::folders::cu_storage_copy_now,
            cu_devices::folders::cu_storage_check_again,
            cu_devices::folders::cu_storage_media_consent,
            cu_devices::folders::cu_storage_give_media_consent,
            windows::window_open_cu_approve,
            windows::window_open_cu_needs_you,
            devices::devices_list,
            devices::devices_add_agent,
            devices::devices_remove,
            devices::devices_set_only_keyed,
            devices::devices_only_keyed,
        ])
        .setup(|app| {
            // The updater is only configured when the build had a signing public key
            // (`desktop-manifest.mjs updater-config` in CI); otherwise it stays off.
            if app.config().plugins.0.contains_key("updater") {
                app.handle()
                    .plugin(tauri_plugin_updater::Builder::new().build())?;
                updates::start(app.handle());
            }
            if let Ok(dir) = app.path().app_config_dir() {
                app.state::<SettingsStore>()
                    .load_from(dir.join(SETTINGS_FILE));
            }
            if let Ok(dir) = app.path().app_data_dir() {
                app.state::<DevicesState>()
                    .load_from(dir.join(DEVICES_FILE));
            }
            cu_link::run(app.handle().clone());
            let sidecar = app.state::<SidecarManager>();
            sidecar.spawn_loop(app.handle().clone());
            cu_settings::start_in_background(app.handle().clone());
            install::report_at_start(app.handle().clone());
            let tray = app.state::<TrayManager>();
            tray::init_tray(app.handle(), tray.current_state())?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if windows::may_change_seen(window.label(), event) {
                windows::tell_main_window_seen(window.app_handle(), None);
            }
            // Closing the main window keeps Unstuck running in the tray.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == windows::MAIN_WINDOW_LABEL {
                    api.prevent_close();
                    windows::hide_main_window(window.app_handle());
                } else {
                    windows::window_closing(window.app_handle(), window.label());
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building Unstuck Desktop");

    app.run(|app, event| match event {
        tauri::RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Destroyed,
            ..
        } => windows::window_gone(app, &label),
        tauri::RunEvent::Exit => {
            // Covers exits that did not go through the tray's Quit (e.g. Cmd+Q).
            // Computer use first: its agent must leave the mouse and keyboard alone.
            computer_use::stop_all(app, Duration::from_secs(5));
            app.state::<SidecarManager>()
                .quit_and_wait(Duration::from_secs(2));
            updates::install_on_quit(app);
        }
        _ => {}
    });
}
