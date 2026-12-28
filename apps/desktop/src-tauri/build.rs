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
    "cu_phone_answers",
    "cu_consent",
    "cu_give_consent",
    "cu_add_phone",
    "cu_change_device",
    "cu_remove_device",
    "cu_storage_share",
    "cu_storage_choose_shared",
    "cu_storage_phone_folder",
    "cu_storage_add_media",
    "cu_storage_remove_media",
    "cu_storage_open_shared",
    "cu_storage_copy_now",
    "cu_storage_check_again",
    "cu_storage_media_consent",
    "cu_storage_give_media_consent",
    "window_open_cu_approve",
    "window_open_cu_needs_you",
    "devices_list",
    "devices_add_agent",
    "devices_remove",
    "devices_set_only_keyed",
    "devices_only_keyed",
];

use sha2::Digest;

mod build_source;

/// What a debug build can do without: the phone driver, and the computer-use engine with its notices.
const DRIVER: &str = "driver.jar";
const ENGINE: [&str; 2] = ["plan6", "plan6-desktop"];
const NOTICES: &str = "computer-use-notices.txt";

/// A debug build goes on without the phone driver or the computer-use engine, for people who don't work on them: the
/// app then says what is not part of this build. Everything that is given to others needs them, and Tauri stops when
/// one is missing.
fn allow_missing_computer_use() {
    // The folder, so that a file that comes later is noticed. The browser engine is in it too.
    println!("cargo:rerun-if-changed=binaries");
    let fits = build_source::fits(std::path::Path::new("binaries"));
    // The app checks with it that it has this driver and no other one.
    if let (true, Ok(driver)) = (fits, std::fs::read(format!("binaries/{DRIVER}"))) {
        println!(
            "cargo:rustc-env=UNSTUCK_DRIVER_SHA256={:x}",
            sha2::Sha256::digest(driver)
        );
    }
    if !std::env::var("PROFILE").is_ok_and(|p| p == "debug") {
        assert!(fits, "{}", build_source::OTHER);
        return;
    }
    let target = std::env::var("TARGET").unwrap();
    let ext = if target.contains("windows") {
        ".exe"
    } else {
        ""
    };
    let there = |name: &str| std::path::Path::new("binaries").join(name).exists();
    let mut config: serde_json::Value = std::env::var("TAURI_CONFIG")
        .ok()
        .and_then(|c| serde_json::from_str(&c).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    let mut missing = Vec::new();
    let has_other = there(DRIVER) && !fits;
    if has_other {
        println!("cargo:warning={}", build_source::OTHER);
    }
    if !there(DRIVER) || has_other {
        missing.push(DRIVER.to_string());
        config["bundle"]["resources"][format!("binaries/{DRIVER}")] = serde_json::Value::Null;
    }
    // One is of no use without the other.
    if !there(NOTICES)
        || !ENGINE
            .iter()
            .all(|name| there(&format!("{name}-{target}{ext}")))
    {
        missing.extend(ENGINE.map(|name| format!("{name}{ext}")));
        config["bundle"]["resources"][format!("binaries/{NOTICES}")] = serde_json::Value::Null;
        config["bundle"]["externalBin"] = serde_json::json!(["binaries/unstuck-engine"]);
    }
    if missing.is_empty() {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for file in &missing {
        // One from an earlier build, which Tauri put beside the program (target/debug).
        let _ = std::fs::remove_file(out.join("../../..").join(file));
    }
    println!(
        "cargo:warning={} missing in binaries, so computer use is not complete in this build",
        missing.join(", ")
    );
    std::env::set_var("TAURI_CONFIG", config.to_string());
}

fn main() {
    allow_missing_computer_use();
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("failed to run tauri-build");
}
