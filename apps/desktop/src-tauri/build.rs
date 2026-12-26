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
    "cu_support",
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

const DRIVER: &str = "binaries/driver.jar";

/// A debug build goes on without the phone driver, for people who don't work on phones: the app then says that phones
/// are not part of this build. Everything that is given to others needs it, and Tauri stops when it is missing.
fn allow_missing_driver() {
    // The folder, so that a driver that comes later is noticed. The engine is in it too.
    println!("cargo:rerun-if-changed=binaries");
    let is_debug = std::env::var("PROFILE").is_ok_and(|p| p == "debug");
    if !is_debug || std::path::Path::new(DRIVER).exists() {
        return;
    }
    // One from an earlier build, which Tauri put beside the program (target/debug).
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let _ = std::fs::remove_file(out.join("../../../driver.jar"));
    println!("cargo:warning={DRIVER} is missing, so phones are not part of this build");
    let mut config: serde_json::Value = std::env::var("TAURI_CONFIG")
        .ok()
        .and_then(|c| serde_json::from_str(&c).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    config["bundle"]["resources"] = serde_json::Value::Null;
    std::env::set_var("TAURI_CONFIG", config.to_string());
}

fn main() {
    allow_missing_driver();
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
