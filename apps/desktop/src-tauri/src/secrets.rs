//! Where the sign-in is kept: the OS keychain, or on macOS a file only the person's account can read. Nothing here is
//! exposed to the webview: tokens and the private key are read only by Rust (sidecar `start`, Cloud requests, Inbox
//! unsealing).
//!
//! Why not the keychain on macOS: it recognises an app by its code signature, and without an Apple Developer ID every
//! version has a different one, so each update asked for the person's password. Versions up to 0.1.7 used it; their
//! entries are left alone (reading or deleting them would ask too) and the person signs in once. Go back to the
//! keychain when the builds are signed with a Developer ID.
//!
//! All credentials live in a single JSON entry (`KEY_BUNDLE`) and are cached in memory for the lifetime of the process
//! so periodic background calls (e.g. 5s inbox polling) never re-query the store. A refused read is remembered too, so
//! the app asks once per launch.
//!
//! Model keys for computer use are a second entry (`KEY_MODEL_KEYS`), because signing in and out replace the first one.
//!
//! Each device that may control this computer has an entry of its own (`device-key.<id>`): it outlives a sign-in too,
//! and Windows holds at most 2,560 bytes per entry. They are cached in `devices.rs`.
//!
//! Versions 0.1.0-0.1.2 used one keychain entry per key. Elsewhere than on macOS they are migrated on first read.
use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::crypto::{b64url, b64url_decode};
use crate::devices::{is_device_id, DeviceKind};

pub const SERVICE_NAME: &str = "sh.unstuck.desktop";

/// Single entry holding all credential fields as a JSON object.
pub const KEY_BUNDLE: &str = "credentials";

/// Entry with the model keys for computer use: a JSON object from the name of an environment variable to its value.
pub const KEY_MODEL_KEYS: &str = "computer-use-keys";
const MAX_MODEL_KEY_NAME: usize = 64;
const MAX_MODEL_KEY_VALUE: usize = 512;

pub const KEY_DESKTOP_TOKEN: &str = "desktop-token";
pub const KEY_USER_SESSION_TOKEN: &str = "user-session-token";
pub const KEY_PRIVATE_KEY_JWK: &str = "private-key-jwk";
pub const KEY_RELAY_URL: &str = "relay-url";
pub const KEY_MODE: &str = "mode";
pub const KEY_DESKTOP_ID: &str = "desktop-id";

pub const ALLOWED_KEYS: &[&str] = &[
    KEY_DESKTOP_TOKEN,
    KEY_USER_SESSION_TOKEN,
    KEY_PRIVATE_KEY_JWK,
    KEY_RELAY_URL,
    KEY_MODE,
    KEY_DESKTOP_ID,
];

pub const MODE_CLOUD: &str = "cloud";
pub const MODE_SELF_HOSTED: &str = "self-hosted";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredSidecarSecrets {
    pub relay_url: String,
    pub desktop_token: String,
    pub private_key_jwk: serde_json::Value,
    pub mode: String,
    pub user_session_token: Option<String>,
}

pub fn validate_key(key: &str) -> Result<(), String> {
    if ALLOWED_KEYS.contains(&key) {
        Ok(())
    } else {
        Err(format!("unsupported secret key: {key}"))
    }
}

pub fn validate_value(key: &str, value: &str) -> Result<(), String> {
    if key == KEY_MODE && value != MODE_CLOUD && value != MODE_SELF_HOSTED {
        return Err(format!(
            "invalid mode value: {value} (expected '{MODE_CLOUD}' or '{MODE_SELF_HOSTED}')"
        ));
    }
    Ok(())
}

pub const MODEL_KEY_NAME_RULE: &str =
    "The name of a model key must look like MODEL_API_KEY and end in _KEY or _TOKEN.";

/// Whether this can be the name of an environment variable with a model key. The ending keeps out names that change how
/// a program runs, such as PATH or LD_PRELOAD.
pub fn is_model_key_name(name: &str) -> bool {
    name.len() <= MAX_MODEL_KEY_NAME
        && (name.ends_with("_KEY") || name.ends_with("_TOKEN"))
        && name.starts_with(|c: char| c.is_ascii_uppercase())
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn device_entry(id: &str) -> Result<String, String> {
    if is_device_id(id) {
        Ok(format!("device-key.{id}"))
    } else {
        Err("invalid device id".into())
    }
}

/// `None` unless it is what `set_device_key` wrote.
fn parse_device_key(value: &str) -> Option<(DeviceKind, [u8; 32])> {
    let (kind, key) = value.split_once('.')?;
    let kind = match kind {
        "phone" => DeviceKind::Phone,
        "agent" => DeviceKind::Agent,
        _ => return None,
    };
    Some((kind, b64url_decode(key)?.try_into().ok()?))
}

pub trait SecretBackend: Send + Sync {
    fn get(&self, service: &str, key: &str) -> Result<Option<String>, String>;
    fn set(&self, service: &str, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, service: &str, key: &str) -> Result<(), String>;
}

/// One JSON file per entry in `root/<service>/`, readable and writable by the person's account only.
#[cfg(any(target_os = "macos", all(test, unix)))]
pub struct FileBackend {
    root: Option<std::path::PathBuf>,
}

#[cfg(target_os = "macos")]
impl Default for FileBackend {
    /// The app's own folder: its bundle identifier is `SERVICE_NAME`.
    fn default() -> Self {
        Self {
            root: std::env::home_dir().map(|home| home.join("Library/Application Support")),
        }
    }
}

#[cfg(any(target_os = "macos", all(test, unix)))]
impl FileBackend {
    fn file(&self, service: &str, key: &str) -> Result<std::path::PathBuf, String> {
        let root = self.root.as_ref().ok_or("no home folder")?;
        Ok(root.join(service).join(format!("{key}.json")))
    }
}

#[cfg(any(target_os = "macos", all(test, unix)))]
impl SecretBackend for FileBackend {
    fn get(&self, service: &str, key: &str) -> Result<Option<String>, String> {
        match std::fs::read_to_string(self.file(service, key)?) {
            Ok(secret) => Ok(Some(secret)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Written to a new private file that then takes the old one's place: never readable by others, never half written.
    fn set(&self, service: &str, key: &str, value: &str) -> Result<(), String> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;

        let file = self.file(service, key)?;
        let new = file.with_extension("new");
        let write = || -> std::io::Result<()> {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            // Left by a write that was cut short.
            let _ = std::fs::remove_file(&new);
            let mut out = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&new)?;
            out.write_all(value.as_bytes())?;
            out.sync_all()?;
            std::fs::rename(&new, &file)
        };
        write().map_err(|e| {
            let _ = std::fs::remove_file(&new);
            e.to_string()
        })
    }

    fn delete(&self, service: &str, key: &str) -> Result<(), String> {
        match std::fs::remove_file(self.file(service, key)?) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

#[cfg(target_os = "macos")]
pub type SystemBackend = FileBackend;
#[cfg(not(target_os = "macos"))]
pub type SystemBackend = KeyringBackend;

#[cfg(not(target_os = "macos"))]
#[derive(Default)]
pub struct KeyringBackend;

#[cfg(not(target_os = "macos"))]
impl SecretBackend for KeyringBackend {
    fn get(&self, service: &str, key: &str) -> Result<Option<String>, String> {
        let entry = keyring::Entry::new(service, key).map_err(|e| e.to_string())?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }

    fn set(&self, service: &str, key: &str, value: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(service, key).map_err(|e| e.to_string())?;
        entry.set_password(value).map_err(|e| e.to_string())
    }

    fn delete(&self, service: &str, key: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(service, key).map_err(|e| e.to_string())?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    }
}

pub struct SecretsStore<B: SecretBackend = SystemBackend> {
    service: String,
    backend: B,
    legacy: bool,
    cache: Mutex<Option<Loaded>>,
    model_keys: Mutex<Option<Loaded>>,
}

/// What the store answered: the values of an entry, or why they could not be read.
type Loaded = Result<HashMap<String, String>, String>;

impl Default for SecretsStore<SystemBackend> {
    fn default() -> Self {
        Self::new(SERVICE_NAME, SystemBackend::default())
    }
}

impl<B: SecretBackend> SecretsStore<B> {
    pub fn new(service: impl Into<String>, backend: B) -> Self {
        Self::with_legacy(service, backend, !cfg!(target_os = "macos"))
    }

    /// `legacy`: whether the per-key entries of 0.1.0-0.1.2 may be read and deleted.
    pub fn with_legacy(service: impl Into<String>, backend: B, legacy: bool) -> Self {
        Self {
            service: service.into(),
            backend,
            legacy,
            cache: Mutex::new(None),
            model_keys: Mutex::new(None),
        }
    }

    fn persist_bundle(&self, map: &HashMap<String, String>) -> Result<(), String> {
        if map.is_empty() {
            self.backend.delete(&self.service, KEY_BUNDLE)
        } else {
            let json = serde_json::to_string(map).map_err(|e| e.to_string())?;
            self.backend.set(&self.service, KEY_BUNDLE, &json)
        }
    }

    fn load(&self) -> Loaded {
        if let Some(raw) = self.backend.get(&self.service, KEY_BUNDLE)? {
            return Ok(serde_json::from_str::<HashMap<String, String>>(&raw)
                .map(|m| {
                    m.into_iter()
                        .filter(|(k, _)| ALLOWED_KEYS.contains(&k.as_str()))
                        .collect()
                })
                .unwrap_or_default());
        }
        let mut migrated = HashMap::new();
        if self.legacy {
            for key in ALLOWED_KEYS {
                if let Some(val) = self.backend.get(&self.service, key)? {
                    if !val.is_empty() {
                        migrated.insert((*key).to_string(), val);
                    }
                }
            }
            if !migrated.is_empty() {
                self.persist_bundle(&migrated)?;
                self.delete_legacy();
            }
        }
        Ok(migrated)
    }

    fn delete_legacy(&self) {
        if self.legacy {
            for key in ALLOWED_KEYS {
                let _ = self.backend.delete(&self.service, key);
            }
        }
    }

    fn ensure_loaded<'a>(
        &self,
        guard: &'a mut Option<Loaded>,
    ) -> Result<&'a mut HashMap<String, String>, String> {
        guard
            .get_or_insert_with(|| self.load())
            .as_mut()
            .map_err(|e| e.clone())
    }

    pub fn get(&self, key: &str) -> Result<Option<String>, String> {
        validate_key(key)?;
        let mut guard = self.cache.lock().expect("lock poisoned");
        let map = self.ensure_loaded(&mut guard)?;
        Ok(map.get(key).cloned())
    }

    pub fn set(&self, key: &str, value: &str) -> Result<(), String> {
        validate_key(key)?;
        validate_value(key, value)?;
        let mut guard = self.cache.lock().expect("lock poisoned");
        let map = self.ensure_loaded(&mut guard)?;
        let mut next = map.clone();
        next.insert(key.to_string(), value.to_string());
        self.persist_bundle(&next)?;
        *map = next;
        Ok(())
    }

    pub fn delete(&self, key: &str) -> Result<(), String> {
        validate_key(key)?;
        let mut guard = self.cache.lock().expect("lock poisoned");
        let map = self.ensure_loaded(&mut guard)?;
        if !map.contains_key(key) {
            return Ok(());
        }
        let mut next = map.clone();
        next.remove(key);
        self.persist_bundle(&next)?;
        *map = next;
        Ok(())
    }

    /// Atomically replaces all stored credentials in a single write.
    pub fn replace_all(&self, entries: &[(&str, &str)]) -> Result<(), String> {
        let mut next = HashMap::with_capacity(entries.len());
        for (key, value) in entries {
            validate_key(key)?;
            validate_value(key, value)?;
            next.insert((*key).to_string(), (*value).to_string());
        }
        let mut guard = self.cache.lock().expect("lock poisoned");
        self.persist_bundle(&next)?;
        self.delete_legacy();
        *guard = Some(Ok(next));
        Ok(())
    }

    pub fn clear_all(&self) -> Result<(), String> {
        let mut guard = self.cache.lock().expect("lock poisoned");
        self.backend.delete(&self.service, KEY_BUNDLE)?;
        self.delete_legacy();
        *guard = Some(Ok(HashMap::new()));
        Ok(())
    }

    /// Works on the model keys, which are read from the store once.
    fn with_model_keys<T>(
        &self,
        work: impl FnOnce(&mut HashMap<String, String>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut guard = self.model_keys.lock().expect("lock poisoned");
        let keys = guard.get_or_insert_with(|| {
            let raw = self.backend.get(&self.service, KEY_MODEL_KEYS)?;
            let mut keys: HashMap<String, String> = raw
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();
            keys.retain(|name, _| is_model_key_name(name));
            Ok(keys)
        });
        work(keys.as_mut().map_err(|e| e.clone())?)
    }

    /// The errors repeat neither the name nor the value: a key may have been put in the wrong field.
    pub fn set_model_key(&self, name: &str, value: &str) -> Result<(), String> {
        if !is_model_key_name(name) {
            return Err(MODEL_KEY_NAME_RULE.into());
        }
        if value.is_empty()
            || value.len() > MAX_MODEL_KEY_VALUE
            || !value.chars().all(|c| matches!(c, ' '..='~'))
        {
            return Err(format!(
                "A model key has 1 to {MAX_MODEL_KEY_VALUE} letters, digits and signs on one line."
            ));
        }
        self.with_model_keys(|keys| {
            let mut next = keys.clone();
            next.insert(name.to_string(), value.to_string());
            let json = serde_json::to_string(&next).map_err(|e| e.to_string())?;
            self.backend.set(&self.service, KEY_MODEL_KEYS, &json)?;
            *keys = next;
            Ok(())
        })
    }

    pub fn has_model_key(&self, name: &str) -> bool {
        self.with_model_keys(|keys| Ok(keys.contains_key(name)))
            .unwrap_or(false)
    }

    /// All model keys, for the environment of the computer-use engine only.
    pub fn model_key_env(&self) -> Vec<(String, String)> {
        self.with_model_keys(|keys| Ok(keys.clone().into_iter().collect()))
            .unwrap_or_else(|e| {
                eprintln!("unstuck-desktop: the model keys could not be read: {e}");
                Vec::new()
            })
    }

    pub fn set_device_key(&self, id: &str, kind: DeviceKind, key: &[u8; 32]) -> Result<(), String> {
        let kind = match kind {
            DeviceKind::Phone => "phone",
            DeviceKind::Agent => "agent",
        };
        let value = format!("{kind}.{}", b64url(key));
        self.backend.set(&self.service, &device_entry(id)?, &value)
    }

    /// `None` when there is no usable key; an error when the store refused, which says nothing about the key.
    pub fn device_key(&self, id: &str) -> Result<Option<(DeviceKind, [u8; 32])>, String> {
        let value = self.backend.get(&self.service, &device_entry(id)?)?;
        Ok(value.as_deref().and_then(parse_device_key))
    }

    pub fn delete_device_key(&self, id: &str) -> Result<(), String> {
        self.backend.delete(&self.service, &device_entry(id)?)
    }

    /// The desktop token when this computer is signed in to Unstuck Cloud, `None` when it has a relay of one's own, and
    /// an error when it is signed in nowhere. Both are looked at in
    /// one go, so that the token of another relay is never taken for one of Cloud.
    pub fn cloud_desktop_token(&self) -> Result<Option<String>, String> {
        let mut guard = self.cache.lock().expect("lock poisoned");
        let map = self.ensure_loaded(&mut guard)?;
        let present = |key: &str| map.get(key).filter(|v| !v.is_empty());
        let token = present(KEY_DESKTOP_TOKEN);
        match present(KEY_MODE).map(String::as_str) {
            Some(MODE_CLOUD) => token.cloned().map(Some).ok_or("not signed in".into()),
            // Before there were modes, a token was that of a relay of one's own.
            None if token.is_none() => Err("not signed in".into()),
            _ => Ok(None),
        }
    }

    pub fn load_start_secrets(&self) -> Result<Option<StoredSidecarSecrets>, String> {
        let relay_url = match self.get(KEY_RELAY_URL)? {
            Some(v) if !v.is_empty() => v,
            _ => return Ok(None),
        };
        let desktop_token = match self.get(KEY_DESKTOP_TOKEN)? {
            Some(v) if !v.is_empty() => v,
            _ => return Ok(None),
        };
        let raw_jwk = match self.get(KEY_PRIVATE_KEY_JWK)? {
            Some(v) if !v.is_empty() => v,
            _ => return Ok(None),
        };
        let private_key_jwk: serde_json::Value =
            serde_json::from_str(&raw_jwk).map_err(|e| format!("invalid private-key-jwk: {e}"))?;
        let mode = self
            .get(KEY_MODE)?
            .unwrap_or_else(|| MODE_SELF_HOSTED.to_string());
        let user_session_token = self.get(KEY_USER_SESSION_TOKEN)?;

        Ok(Some(StoredSidecarSecrets {
            relay_url,
            desktop_token,
            private_key_jwk,
            mode,
            user_session_token,
        }))
    }
}

pub type SecretsState = SecretsStore<SystemBackend>;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[derive(Default)]
    pub struct InMemoryBackend {
        entries: Mutex<HashMap<(String, String), String>>,
        get_calls: Arc<AtomicUsize>,
        set_calls: Arc<AtomicUsize>,
    }

    impl InMemoryBackend {
        pub fn get_count(&self) -> usize {
            self.get_calls.load(Ordering::SeqCst)
        }

        pub fn set_count(&self) -> usize {
            self.set_calls.load(Ordering::SeqCst)
        }

        pub fn raw_set(&self, service: &str, key: &str, value: &str) {
            let mut map = self.entries.lock().expect("lock poisoned");
            map.insert((service.to_string(), key.to_string()), value.to_string());
        }

        pub fn raw_keys(&self) -> Vec<String> {
            let map = self.entries.lock().expect("lock poisoned");
            map.keys().map(|(_, k)| k.clone()).collect()
        }
    }

    impl SecretBackend for InMemoryBackend {
        fn get(&self, service: &str, key: &str) -> Result<Option<String>, String> {
            self.get_calls.fetch_add(1, Ordering::SeqCst);
            let map = self.entries.lock().expect("lock poisoned");
            Ok(map.get(&(service.to_string(), key.to_string())).cloned())
        }

        fn set(&self, service: &str, key: &str, value: &str) -> Result<(), String> {
            self.set_calls.fetch_add(1, Ordering::SeqCst);
            let mut map = self.entries.lock().expect("lock poisoned");
            map.insert((service.to_string(), key.to_string()), value.to_string());
            Ok(())
        }

        fn delete(&self, service: &str, key: &str) -> Result<(), String> {
            let mut map = self.entries.lock().expect("lock poisoned");
            map.remove(&(service.to_string(), key.to_string()));
            Ok(())
        }
    }

    /// As in the app, but without a look at what this computer has stored.
    pub fn with_own_relay() -> SecretsState {
        let store = SecretsState::default();
        let stored = HashMap::from([(KEY_MODE.into(), MODE_SELF_HOSTED.into())]);
        *store.cache.lock().unwrap() = Some(Ok(stored));
        *store.model_keys.lock().unwrap() = Some(Ok(HashMap::new()));
        store
    }

    /// The same, with all that the engine needs to start.
    pub fn signed_in() -> SecretsState {
        let store = SecretsState::default();
        let stored = HashMap::from([
            (KEY_MODE.into(), MODE_SELF_HOSTED.into()),
            (KEY_RELAY_URL.into(), "wss://relay.example.com".into()),
            (KEY_DESKTOP_TOKEN.into(), "usdt_1".into()),
            (KEY_PRIVATE_KEY_JWK.into(), r#"{"kty":"EC"}"#.into()),
        ]);
        *store.cache.lock().unwrap() = Some(Ok(stored));
        store
    }

    #[test]
    fn the_token_for_cloud_is_never_that_of_another_relay() {
        let store = SecretsStore::new(SERVICE_NAME, InMemoryBackend::default());
        // Signed out: nobody knows whether it costs something.
        assert!(store.cloud_desktop_token().is_err());
        store.set(KEY_DESKTOP_TOKEN, "").unwrap();
        assert!(store.cloud_desktop_token().is_err());
        // Paired with a relay of one's own before there was a mode.
        store.set(KEY_DESKTOP_TOKEN, "usdt_1").unwrap();
        assert_eq!(store.cloud_desktop_token(), Ok(None));
        store.set(KEY_MODE, MODE_SELF_HOSTED).unwrap();
        assert_eq!(store.cloud_desktop_token(), Ok(None));
        store.set(KEY_DESKTOP_TOKEN, "").unwrap();
        assert_eq!(store.cloud_desktop_token(), Ok(None));
        store.set(KEY_DESKTOP_TOKEN, "usdt_1").unwrap();
        store.set(KEY_MODE, MODE_CLOUD).unwrap();
        assert_eq!(store.cloud_desktop_token(), Ok(Some("usdt_1".into())));
        store.delete(KEY_DESKTOP_TOKEN).unwrap();
        assert!(store.cloud_desktop_token().is_err());
    }

    #[test]
    fn round_trip_get_set_delete_and_clear_all() {
        let store = SecretsStore::new(SERVICE_NAME, InMemoryBackend::default());

        assert_eq!(store.get(KEY_DESKTOP_TOKEN).unwrap(), None);
        store.set(KEY_DESKTOP_TOKEN, "usdt_secret_123").unwrap();
        store.set(KEY_MODE, MODE_CLOUD).unwrap();
        store.set(KEY_USER_SESSION_TOKEN, "sess_abc").unwrap();

        assert_eq!(
            store.get(KEY_DESKTOP_TOKEN).unwrap().as_deref(),
            Some("usdt_secret_123")
        );
        assert_eq!(store.get(KEY_MODE).unwrap().as_deref(), Some("cloud"));

        store.delete(KEY_USER_SESSION_TOKEN).unwrap();
        assert_eq!(store.get(KEY_USER_SESSION_TOKEN).unwrap(), None);

        store.clear_all().unwrap();
        assert_eq!(store.get(KEY_DESKTOP_TOKEN).unwrap(), None);
        assert_eq!(store.get(KEY_MODE).unwrap(), None);
    }

    #[cfg(unix)]
    fn temp_root(name: &str) -> std::path::PathBuf {
        let root =
            std::env::temp_dir().join(format!("unstuck-secrets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[cfg(unix)]
    fn file_store(root: &std::path::Path) -> SecretsStore<FileBackend> {
        let root = Some(root.to_path_buf());
        SecretsStore::with_legacy(SERVICE_NAME, FileBackend { root }, false)
    }

    #[cfg(unix)]
    #[test]
    fn the_file_keeps_the_sign_in_across_restarts_and_only_its_owner_can_read_it() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root("restart");
        let file = root.join(SERVICE_NAME).join("credentials.json");

        let store = file_store(&root);
        assert_eq!(store.get(KEY_DESKTOP_TOKEN).unwrap(), None);
        // A copy others can read, and a write that was cut short, don't change what the next write leaves.
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for old in [&file, &file.with_extension("new")] {
            std::fs::write(old, "old").unwrap();
            std::fs::set_permissions(old, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        store
            .replace_all(&[(KEY_DESKTOP_TOKEN, "tok"), (KEY_MODE, MODE_CLOUD)])
            .unwrap();
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);

        let restarted = file_store(&root);
        assert_eq!(
            restarted.get(KEY_DESKTOP_TOKEN).unwrap().as_deref(),
            Some("tok")
        );
        restarted.clear_all().unwrap();
        restarted.clear_all().unwrap();
        // Nothing of the sign-in is left behind.
        let left = std::fs::read_dir(file.parent().unwrap()).unwrap().count();
        assert_eq!(left, 0);
        assert_eq!(file_store(&root).get(KEY_DESKTOP_TOKEN).unwrap(), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_read_or_written_is_an_error_not_signed_out() {
        let root = temp_root("broken");
        let entry = root.join(SERVICE_NAME).join("credentials.json");
        std::fs::create_dir_all(entry.join("not-a-file")).unwrap();
        let store = file_store(&root);
        assert!(store.get(KEY_DESKTOP_TOKEN).is_err());
        assert!(store.replace_all(&[(KEY_DESKTOP_TOKEN, "tok")]).is_err());
        assert!(!entry.with_extension("new").exists());
        assert!(store.clear_all().is_err());
        std::fs::remove_dir_all(&root).unwrap();

        let homeless = SecretsStore::with_legacy(SERVICE_NAME, FileBackend { root: None }, false);
        assert!(homeless.get(KEY_DESKTOP_TOKEN).is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn on_macos_the_app_uses_the_file_in_its_own_folder() {
        let store = SecretsState::default();
        let file = store.backend.file(SERVICE_NAME, KEY_BUNDLE).unwrap();
        assert!(file.ends_with("Library/Application Support/sh.unstuck.desktop/credentials.json"));
        assert!(!store.legacy);
    }

    #[test]
    fn rejects_unknown_keys_and_invalid_modes() {
        let store = SecretsStore::new(SERVICE_NAME, InMemoryBackend::default());

        assert!(store.get("arbitrary-key").is_err());
        assert!(store.set("arbitrary-key", "v").is_err());
        assert!(store.delete("arbitrary-key").is_err());
        assert!(store.set(KEY_MODE, "invalid-mode").is_err());
        assert!(store.set(KEY_MODE, MODE_SELF_HOSTED).is_ok());
    }

    #[test]
    fn load_start_secrets_requires_core_entries() {
        let store = SecretsStore::new(SERVICE_NAME, InMemoryBackend::default());
        assert_eq!(store.load_start_secrets().unwrap(), None);

        store.set(KEY_RELAY_URL, "wss://relay.example.com").unwrap();
        store.set(KEY_DESKTOP_TOKEN, "usdt_tok").unwrap();
        assert_eq!(store.load_start_secrets().unwrap(), None);

        store
            .set(
                KEY_PRIVATE_KEY_JWK,
                r#"{"kty":"EC","crv":"P-256","d":"abc"}"#,
            )
            .unwrap();
        store.set(KEY_MODE, MODE_CLOUD).unwrap();
        store.set(KEY_USER_SESSION_TOKEN, "user_tok").unwrap();

        let loaded = store
            .load_start_secrets()
            .unwrap()
            .expect("expected secrets");
        assert_eq!(loaded.relay_url, "wss://relay.example.com");
        assert_eq!(loaded.desktop_token, "usdt_tok");
        assert_eq!(loaded.mode, MODE_CLOUD);
        assert_eq!(loaded.user_session_token.as_deref(), Some("user_tok"));
        assert_eq!(loaded.private_key_jwk["kty"], "EC");
    }

    #[test]
    fn caches_reads_in_memory_and_uses_single_keychain_entry() {
        let backend = InMemoryBackend::default();
        backend.raw_set(
            SERVICE_NAME,
            KEY_BUNDLE,
            r#"{"desktop-token":"tok1","relay-url":"wss://relay.unstuck.sh","mode":"cloud","private-key-jwk":"{\"kty\":\"EC\"}"}"#,
        );
        let store = SecretsStore::new(SERVICE_NAME, backend);

        // Multiple reads + load_start_secrets only touch the backend ONCE.
        assert_eq!(
            store.get(KEY_DESKTOP_TOKEN).unwrap().as_deref(),
            Some("tok1")
        );
        assert_eq!(store.get(KEY_MODE).unwrap().as_deref(), Some("cloud"));
        assert!(store.load_start_secrets().unwrap().is_some());
        assert_eq!(store.backend.get_count(), 1);
    }

    #[test]
    fn migrates_legacy_per_key_entries_into_single_bundle() {
        let backend = InMemoryBackend::default();
        backend.raw_set(SERVICE_NAME, KEY_DESKTOP_TOKEN, "legacy_tok");
        backend.raw_set(SERVICE_NAME, KEY_RELAY_URL, "wss://relay.unstuck.sh");
        backend.raw_set(SERVICE_NAME, KEY_MODE, MODE_CLOUD);
        let store = SecretsStore::with_legacy(SERVICE_NAME, backend, true);

        assert_eq!(
            store.get(KEY_DESKTOP_TOKEN).unwrap().as_deref(),
            Some("legacy_tok")
        );
        // Only the consolidated KEY_BUNDLE entry remains in the backend.
        assert_eq!(store.backend.raw_keys(), vec![KEY_BUNDLE.to_string()]);
        assert_eq!(store.backend.set_count(), 1);
    }

    /// Counts what would be a keychain prompt on macOS: every read, and every delete (it reads first).
    #[derive(Default)]
    struct Prompting {
        inner: InMemoryBackend,
        prompts: AtomicUsize,
        denied: bool,
    }

    impl Prompting {
        fn ask(&self, key: &str) -> Result<(), String> {
            if self.inner.raw_keys().iter().any(|k| k == key) {
                self.prompts.fetch_add(1, Ordering::SeqCst);
                if self.denied {
                    return Err("User canceled the operation.".to_string());
                }
            }
            Ok(())
        }
    }

    impl SecretBackend for Prompting {
        fn get(&self, service: &str, key: &str) -> Result<Option<String>, String> {
            self.ask(key)?;
            self.inner.get(service, key)
        }
        fn set(&self, service: &str, key: &str, value: &str) -> Result<(), String> {
            self.inner.set(service, key, value)
        }
        fn delete(&self, service: &str, key: &str) -> Result<(), String> {
            self.ask(key)?;
            self.inner.delete(service, key)
        }
    }

    #[test]
    fn without_legacy_access_old_entries_never_prompt() {
        let backend = Prompting::default();
        for key in ALLOWED_KEYS {
            backend.inner.raw_set(SERVICE_NAME, key, "old");
        }
        let store = SecretsStore::with_legacy(SERVICE_NAME, backend, false);
        // Signed out, signs in once, signs out: no prompt for the old entries.
        assert_eq!(store.load_start_secrets().unwrap(), None);
        store
            .replace_all(&[(KEY_DESKTOP_TOKEN, "new"), (KEY_MODE, MODE_CLOUD)])
            .unwrap();
        assert_eq!(
            store.get(KEY_DESKTOP_TOKEN).unwrap().as_deref(),
            Some("new")
        );
        assert_eq!(store.backend.prompts.load(Ordering::SeqCst), 0);
        store.clear_all().unwrap();
        // Only the app's own entry was touched.
        assert_eq!(store.backend.prompts.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_denied_keychain_is_asked_once_until_the_next_sign_in() {
        let backend = Prompting {
            denied: true,
            ..Default::default()
        };
        backend.inner.raw_set(SERVICE_NAME, KEY_BUNDLE, "{}");
        let store = SecretsStore::with_legacy(SERVICE_NAME, backend, false);
        for _ in 0..5 {
            assert!(store.get(KEY_DESKTOP_TOKEN).is_err());
            assert!(store.load_start_secrets().is_err());
        }
        assert_eq!(store.backend.prompts.load(Ordering::SeqCst), 1);
        // Nothing is written over an entry that could not be read, except by signing in.
        assert!(store.set(KEY_DESKTOP_TOKEN, "x").is_err());
        store.replace_all(&[(KEY_DESKTOP_TOKEN, "new")]).unwrap();
        assert_eq!(
            store.get(KEY_DESKTOP_TOKEN).unwrap().as_deref(),
            Some("new")
        );
    }

    #[test]
    fn replace_all_persists_in_a_single_write() {
        let store = SecretsStore::new(SERVICE_NAME, InMemoryBackend::default());
        store
            .replace_all(&[
                (KEY_DESKTOP_TOKEN, "tok"),
                (KEY_RELAY_URL, "wss://relay.unstuck.sh"),
                (KEY_MODE, MODE_CLOUD),
            ])
            .unwrap();

        assert_eq!(store.backend.set_count(), 1);
        assert_eq!(store.backend.get_count(), 0);
        assert_eq!(
            store.get(KEY_DESKTOP_TOKEN).unwrap().as_deref(),
            Some("tok")
        );
        assert_eq!(store.backend.get_count(), 0);
    }

    #[test]
    fn handles_corrupt_bundle_json_and_filters_unknown_keys() {
        let corrupt = InMemoryBackend::default();
        corrupt.raw_set(SERVICE_NAME, KEY_BUNDLE, "{not valid json");
        let store_corrupt = SecretsStore::new(SERVICE_NAME, corrupt);
        assert_eq!(store_corrupt.get(KEY_DESKTOP_TOKEN).unwrap(), None);

        let extra = InMemoryBackend::default();
        extra.raw_set(
            SERVICE_NAME,
            KEY_BUNDLE,
            r#"{"desktop-token":"tok","rogue-key":"ignored"}"#,
        );
        let store_extra = SecretsStore::new(SERVICE_NAME, extra);
        assert_eq!(
            store_extra.get(KEY_DESKTOP_TOKEN).unwrap().as_deref(),
            Some("tok")
        );
        assert!(store_extra.get("rogue-key").is_err());
    }

    #[test]
    fn delete_missing_key_is_noop_and_deleting_last_key_removes_bundle() {
        let store = SecretsStore::new(SERVICE_NAME, InMemoryBackend::default());
        store.set(KEY_DESKTOP_TOKEN, "only_tok").unwrap();
        assert_eq!(store.backend.set_count(), 1);
        assert_eq!(store.backend.raw_keys(), vec![KEY_BUNDLE.to_string()]);

        // Deleting a key that isn't present does not rewrite the bundle.
        store.delete(KEY_USER_SESSION_TOKEN).unwrap();
        assert_eq!(store.backend.set_count(), 1);

        // Deleting the last remaining key removes KEY_BUNDLE completely.
        store.delete(KEY_DESKTOP_TOKEN).unwrap();
        assert!(store.backend.raw_keys().is_empty());
        assert_eq!(store.get(KEY_DESKTOP_TOKEN).unwrap(), None);
    }

    #[test]
    fn replace_all_validates_atomically_and_clears_legacy_entries() {
        let backend = InMemoryBackend::default();
        backend.raw_set(SERVICE_NAME, KEY_DESKTOP_TOKEN, "legacy_old");
        let store = SecretsStore::with_legacy(SERVICE_NAME, backend, true);

        // Invalid key/mode fails before mutating backend or cache.
        assert!(store
            .replace_all(&[(KEY_MODE, MODE_CLOUD), ("bad-key", "x")])
            .is_err());
        assert!(store.replace_all(&[(KEY_MODE, "bogus")]).is_err());
        assert_eq!(store.backend.set_count(), 0);

        // Valid replace_all writes KEY_BUNDLE once and removes legacy entries.
        store
            .replace_all(&[(KEY_DESKTOP_TOKEN, "fresh"), (KEY_MODE, MODE_CLOUD)])
            .unwrap();
        assert_eq!(store.backend.set_count(), 1);
        assert_eq!(store.backend.raw_keys(), vec![KEY_BUNDLE.to_string()]);
        assert_eq!(
            store.get(KEY_DESKTOP_TOKEN).unwrap().as_deref(),
            Some("fresh")
        );
    }

    #[test]
    fn legacy_migration_skips_empty_values() {
        let backend = InMemoryBackend::default();
        backend.raw_set(SERVICE_NAME, KEY_DESKTOP_TOKEN, "");
        backend.raw_set(SERVICE_NAME, KEY_MODE, MODE_SELF_HOSTED);
        let store = SecretsStore::with_legacy(SERVICE_NAME, backend, true);

        assert_eq!(store.get(KEY_DESKTOP_TOKEN).unwrap(), None);
        assert_eq!(
            store.get(KEY_MODE).unwrap().as_deref(),
            Some(MODE_SELF_HOSTED)
        );
        assert_eq!(store.backend.raw_keys(), vec![KEY_BUNDLE.to_string()]);
    }

    #[test]
    fn model_keys_survive_signing_in_and_out() {
        let backend = InMemoryBackend::default();
        backend.raw_set(SERVICE_NAME, KEY_DESKTOP_TOKEN, "from an old version");
        let store = SecretsStore::with_legacy(SERVICE_NAME, backend, true);
        store.set_model_key("PLANNER_KEY", "sk-1").unwrap();

        store.replace_all(&[(KEY_DESKTOP_TOKEN, "tok")]).unwrap();
        let mut entries = store.backend.raw_keys();
        entries.sort();
        assert_eq!(entries, [KEY_MODEL_KEYS, KEY_BUNDLE]);
        store.clear_all().unwrap();
        assert_eq!(store.backend.raw_keys(), [KEY_MODEL_KEYS]);

        // Read again from the entry, as after a restart.
        let restarted = SecretsStore::with_legacy(SERVICE_NAME, store.backend, true);
        assert!(restarted.has_model_key("PLANNER_KEY"));
        assert_eq!(
            restarted.model_key_env(),
            [("PLANNER_KEY".to_string(), "sk-1".to_string())]
        );
        assert_eq!(restarted.get(KEY_DESKTOP_TOKEN).unwrap(), None);
    }

    #[test]
    fn model_keys_are_read_once_and_a_new_value_takes_the_place_of_the_old_one() {
        let store = SecretsStore::new(SERVICE_NAME, InMemoryBackend::default());
        assert!(!store.has_model_key("A_KEY"));
        assert!(store.model_key_env().is_empty());
        store.set_model_key("A_KEY", "1").unwrap();
        store.set_model_key("B_2_TOKEN", "2").unwrap();
        store.set_model_key("A_KEY", "3").unwrap();
        let mut env = store.model_key_env();
        env.sort();
        assert_eq!(
            env,
            [
                ("A_KEY".into(), "3".into()),
                ("B_2_TOKEN".into(), "2".into())
            ] as [(String, String); 2]
        );
        assert!(store.has_model_key("A_KEY") && !store.has_model_key("C_KEY"));
        assert_eq!(store.backend.get_count(), 1);
    }

    #[test]
    fn a_model_key_needs_a_proper_name_and_value() {
        let store = SecretsStore::new(SERVICE_NAME, InMemoryBackend::default());
        let long = format!("{}_KEY", "A".repeat(61));
        for name in [
            "",
            "a_KEY",
            "1A_KEY",
            "_KEY",
            "A-B_KEY",
            "A=B_KEY",
            "A B_KEY",
            "\u{c9}_KEY",
            "A_KEY\n",
            "A_KEY_2",
            "MONKEY",
            // These would change how the engine or its helper runs.
            "PATH",
            "LD_PRELOAD",
            "DYLD_INSERT_LIBRARIES",
            "HOME",
            &long,
        ] {
            let error = store.set_model_key(name, "sk-secret").unwrap_err();
            assert!(!error.contains("sk-secret"), "{error}");
            assert!(!store.has_model_key(name));
        }
        let long = "x".repeat(513);
        for value in ["", "a\nb", "a\r", "a\0", "a\tb", "caf\u{e9}", &long] {
            let error = store.set_model_key("A_KEY", value).unwrap_err();
            assert!(value.is_empty() || !error.contains(value), "{error}");
        }
        assert_eq!(store.backend.set_count(), 0);

        let longest = format!("{}_KEY", "A".repeat(60));
        store.set_model_key(&longest, &"x".repeat(512)).unwrap();
        store.set_model_key("CLOUDFLARE_API_TOKEN", "x").unwrap();
        // The sign-in and the model keys do not mix.
        assert!(store.get(&longest).is_err());
        assert!(!store.has_model_key(KEY_DESKTOP_TOKEN));
    }

    #[test]
    fn names_that_do_not_belong_in_the_model_keys_are_ignored() {
        let backend = InMemoryBackend::default();
        backend.raw_set(SERVICE_NAME, KEY_MODEL_KEYS, r#"{"A_KEY":"1","PATH":"2"}"#);
        let store = SecretsStore::new(SERVICE_NAME, backend);
        assert_eq!(
            store.model_key_env(),
            [("A_KEY".to_string(), "1".to_string())]
        );
    }

    #[test]
    fn model_keys_that_cannot_be_read_are_not_written_over() {
        let backend = Prompting {
            denied: true,
            ..Default::default()
        };
        backend
            .inner
            .raw_set(SERVICE_NAME, KEY_MODEL_KEYS, r#"{"A_KEY":"1"}"#);
        let store = SecretsStore::new(SERVICE_NAME, backend);
        assert!(!store.has_model_key("A_KEY"));
        assert!(store.model_key_env().is_empty());
        assert!(store.set_model_key("B_KEY", "2").is_err());
        assert_eq!(store.backend.inner.set_count(), 0);
        assert_eq!(store.backend.prompts.load(Ordering::SeqCst), 1);
    }
}
