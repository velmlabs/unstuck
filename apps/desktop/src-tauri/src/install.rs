//! Tells Unstuck Cloud which computer this is: its system, and a random id made on first use and kept in the app's
//! settings folder. Cloud uses the id to keep this computer's entry when the person signs in again.

use std::path::Path;
use std::time::Duration;

use rand_core::{OsRng, RngCore};
use serde_json::json;
use tauri::{AppHandle, Manager, Url};

use crate::cloud::{cloud_origin, send_json, HttpClient};
use crate::crypto::b64url;
use crate::secrets::{
    SecretBackend, SecretsState, SecretsStore, KEY_DESKTOP_TOKEN, KEY_MODE, MODE_CLOUD,
};

pub const INSTALL_ID_FILE: &str = "install-id";

/// Started at login, the app can be up before the network is.
const RETRY_AFTER: [Duration; 4] = [
    Duration::from_secs(15),
    Duration::from_secs(60),
    Duration::from_secs(300),
    Duration::from_secs(1800),
];

/// This computer's install id. `None` when it can't be saved: an id that changes each time is worse than none.
#[derive(Default)]
pub struct InstallId(std::sync::OnceLock<Option<String>>);

impl InstallId {
    pub fn get(&self, app: &AppHandle) -> Option<String> {
        self.0
            .get_or_init(|| {
                load_or_create(&app.path().app_config_dir().ok()?.join(INSTALL_ID_FILE))
            })
            .clone()
    }
}

fn is_install_id(s: &str) -> bool {
    (16..=64).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

fn load_or_create(file: &Path) -> Option<String> {
    if let Ok(raw) = std::fs::read_to_string(file) {
        let id = raw.trim();
        if is_install_id(id) {
            return Some(id.to_string());
        }
    }
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    let id = b64url(&bytes);
    std::fs::create_dir_all(file.parent()?).ok()?;
    std::fs::write(file, &id).ok()?;
    Some(id)
}

/// Cloud uses Node's names for systems.
fn platform_name(os: &str) -> &str {
    match os {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

pub fn platform() -> &'static str {
    platform_name(std::env::consts::OS)
}

/// The desktop token and what to send with it; `None` unless signed in to Cloud.
fn report<B: SecretBackend>(
    store: &SecretsStore<B>,
    install_id: Option<&str>,
) -> Option<(String, serde_json::Value)> {
    if store.get(KEY_MODE).ok()?.as_deref() != Some(MODE_CLOUD) {
        return None;
    }
    let token = store.get(KEY_DESKTOP_TOKEN).ok()??;
    let mut body = json!({ "platform": platform() });
    if let Some(id) = install_id {
        body["installId"] = id.into();
    }
    Some((token, body))
}

fn should_retry(result: &Result<u16, String>) -> bool {
    !matches!(result, Ok(status) if *status < 500)
}

/// Reports a desktop that is already signed in, at every start; a new sign-in sends the same details itself. Runs on
/// its own thread: reading the keychain can wait for the person.
pub fn report_at_start(app: AppHandle) {
    std::thread::spawn(move || {
        let id = app.state::<InstallId>().get(&app);
        let mut waits = RETRY_AFTER.iter();
        while let Some((token, body)) = report(&app.state::<SecretsState>(), id.as_deref()) {
            let result = tauri::async_runtime::block_on(async {
                let url = Url::parse(&format!("{}/api/v1/desktop/self", cloud_origin()))
                    .map_err(|e| e.to_string())?;
                let http = app.state::<HttpClient>();
                let res = send_json(&http.0, "PATCH", url, Some(&token), Some(&body)).await?;
                Ok(res.status)
            });
            match waits.next() {
                Some(wait) if should_retry(&result) => std::thread::sleep(*wait),
                _ => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::tests::InMemoryBackend;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("unstuck-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_install_id_is_made_once_and_kept() {
        let dir = temp_dir("install-id");
        let file = dir.join(INSTALL_ID_FILE);
        let id = load_or_create(&file).unwrap();
        assert!(is_install_id(&id) && id.len() == 22, "{id}");
        assert_eq!(load_or_create(&file), Some(id.clone()));

        // A damaged file is replaced, not sent.
        std::fs::write(&file, "not an id!").unwrap();
        let next = load_or_create(&file).unwrap();
        assert!(is_install_id(&next) && next != id);
        assert_eq!(load_or_create(&file), Some(next));

        // Nowhere to keep it: no id.
        std::fs::write(dir.join("blocked"), "").unwrap();
        assert_eq!(load_or_create(&dir.join("blocked").join("x")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_system_uses_the_names_cloud_knows() {
        assert_eq!(platform_name("macos"), "darwin");
        assert_eq!(platform_name("windows"), "win32");
        assert_eq!(platform_name("linux"), "linux");
    }

    #[test]
    fn reports_only_when_signed_in_to_cloud() {
        let s = SecretsStore::new("test", InMemoryBackend::default());
        assert_eq!(report(&s, Some("id")), None);
        s.set(KEY_DESKTOP_TOKEN, "usdt_1").unwrap();
        s.set(KEY_MODE, crate::secrets::MODE_SELF_HOSTED).unwrap();
        assert_eq!(report(&s, Some("id")), None);
        s.set(KEY_MODE, MODE_CLOUD).unwrap();
        assert_eq!(
            report(&s, Some("id")),
            Some((
                "usdt_1".to_string(),
                json!({ "platform": platform(), "installId": "id" })
            ))
        );
        assert_eq!(
            report(&s, None).unwrap().1,
            json!({ "platform": platform() })
        );
    }

    #[test]
    fn tries_again_only_when_cloud_could_not_answer() {
        assert!(should_retry(&Err("network request failed".into())));
        assert!(should_retry(&Ok(503)));
        for status in [200, 400, 401, 403] {
            assert!(!should_retry(&Ok(status)), "{status}");
        }
    }
}
