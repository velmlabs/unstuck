// Every app command is listed so it needs an explicit permission: each window's
// capability (capabilities/*.json) grants only the commands that window uses.
const COMMANDS: &[&str] = &[
    "sidecar_send",
    "auth_status",
    "auth_cloud_sign_in",
    "auth_pair_self_hosted",
    "auth_sign_out",
    "cloud_request",
    "inbox_poll",
    "tray_set_status",
    "window_open_approve",
    "window_open_needs_you",
    "window_open_viewer",
    "window_get_prompt",
    "window_close_auxiliary",
    "window_seen",
    "system_computer_name",
    "sidecar_snapshot",
    "update_status",
    "update_check",
    "update_install",
    "cu_send",
    "cu_snapshot",
    "cu_get_settings",
    "cu_set_settings",
    "cu_set_model_key",
    "cu_has_model_key",
    "cu_delete_runs",
    "cu_devices",
    "cu_find_phones",
    "cu_phone_consent",
    "cu_give_phone_consent",
    "cu_add_phone",
    "cu_change_device",
    "cu_remove_device",
    "window_open_cu_approve",
    "window_open_cu_needs_you",
    "devices_list",
    "devices_add_agent",
    "devices_remove",
    "devices_set_only_keyed",
    "devices_only_keyed",
];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
