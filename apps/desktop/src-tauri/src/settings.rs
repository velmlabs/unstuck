//! Host settings the engine needs (local network, ask-every-connect, always-allowed
//! key/profile pairs). Rust keeps its own copy on disk so they are applied at boot,
//! before (and without) the webview.

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

pub const SETTINGS_FILE: &str = "host-settings.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowedKey {
    pub key_id: String,
    pub profile_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSettings {
    pub allow_private: bool,
    pub ask_every_connect: bool,
    pub allowed_keys: Vec<AllowedKey>,
}

impl Default for HostSettings {
    fn default() -> Self {
        Self {
            allow_private: false,
            ask_every_connect: true,
            allowed_keys: Vec::new(),
        }
    }
}

fn parse_allowed_key(v: &serde_json::Value) -> Option<AllowedKey> {
    let key_id = v.get("keyId")?.as_str()?;
    let profile_id = v.get("profileId")?.as_str()?;
    if key_id.is_empty() || profile_id.is_empty() {
        return None;
    }
    Some(AllowedKey {
        key_id: key_id.to_string(),
        profile_id: profile_id.to_string(),
    })
}

impl HostSettings {
    /// Lenient parse of a stored file: missing fields take defaults and old-style
    /// `allowedKeys` entries (plain key hints) are dropped, so the user re-approves.
    pub fn from_stored(value: &serde_json::Value) -> Self {
        let d = Self::default();
        Self {
            allow_private: value
                .get("allowPrivate")
                .and_then(|v| v.as_bool())
                .unwrap_or(d.allow_private),
            ask_every_connect: value
                .get("askEveryConnect")
                .and_then(|v| v.as_bool())
                .unwrap_or(d.ask_every_connect),
            allowed_keys: value
                .get("allowedKeys")
                .and_then(|v| v.as_array())
                .map(|a| dedupe(a.iter().filter_map(parse_allowed_key).collect()))
                .unwrap_or_default(),
        }
    }

    /// Strict parse of a `settings` command coming from the main window.
    pub fn from_command(cmd: &serde_json::Value) -> Result<Self, String> {
        let allow_private = cmd.get("allowPrivate").and_then(|v| v.as_bool());
        let ask = cmd.get("askEveryConnect").and_then(|v| v.as_bool());
        let keys = cmd.get("allowedKeys").and_then(|v| v.as_array());
        match (allow_private, ask, keys) {
            (Some(allow_private), Some(ask_every_connect), Some(keys)) => {
                let parsed: Vec<AllowedKey> = keys.iter().filter_map(parse_allowed_key).collect();
                if parsed.len() != keys.len() {
                    return Err("invalid allowedKeys entry".to_string());
                }
                Ok(Self {
                    allow_private,
                    ask_every_connect,
                    allowed_keys: dedupe(parsed),
                })
            }
            _ => Err("invalid settings command".to_string()),
        }
    }

    pub fn to_command(&self) -> serde_json::Value {
        serde_json::json!({
            "t": "settings",
            "allowPrivate": self.allow_private,
            "askEveryConnect": self.ask_every_connect,
            "allowedKeys": self.allowed_keys,
        })
    }

    /// Adds a pair; returns `false` when it was already present.
    pub fn allow(&mut self, key: AllowedKey) -> bool {
        if self.allowed_keys.contains(&key) {
            return false;
        }
        self.allowed_keys.push(key);
        true
    }
}

fn dedupe(keys: Vec<AllowedKey>) -> Vec<AllowedKey> {
    let mut out: Vec<AllowedKey> = Vec::with_capacity(keys.len());
    for k in keys {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// In-memory settings plus the file they persist to (`None` in tests).
#[derive(Default)]
pub struct SettingsStore {
    path: Mutex<Option<PathBuf>>,
    current: Mutex<HostSettings>,
}

impl SettingsStore {
    pub fn load_from(&self, path: PathBuf) {
        let loaded = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .map(|v| HostSettings::from_stored(&v))
            .unwrap_or_default();
        if let Ok(mut g) = self.current.lock() {
            *g = loaded;
        }
        if let Ok(mut g) = self.path.lock() {
            *g = Some(path);
        }
    }

    pub fn get(&self) -> HostSettings {
        self.current.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn set(&self, next: HostSettings) {
        if let Ok(mut g) = self.current.lock() {
            *g = next;
        }
        self.persist();
    }

    pub fn allow(&self, key: AllowedKey) {
        let changed = self
            .current
            .lock()
            .map(|mut g| g.allow(key))
            .unwrap_or(false);
        if changed {
            self.persist();
        }
    }

    fn persist(&self) {
        let path = self.path.lock().ok().and_then(|g| g.clone());
        if let Some(path) = path {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(raw) = serde_json::to_string_pretty(&self.get()) {
                let _ = std::fs::write(path, raw);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stored_settings_drop_old_hint_entries() {
        let old = json!({ "allowPrivate": true, "askEveryConnect": false, "allowedKeys": ["ab12", "cd34"] });
        let s = HostSettings::from_stored(&old);
        assert!(s.allow_private);
        assert!(!s.ask_every_connect);
        assert!(s.allowed_keys.is_empty());

        let mixed = json!({ "allowedKeys": ["ab12", { "keyId": "k1", "profileId": "p1" }, { "keyId": "k1", "profileId": "p1" }, { "keyId": "", "profileId": "p" }] });
        let s = HostSettings::from_stored(&mixed);
        assert!(s.ask_every_connect);
        assert_eq!(
            s.allowed_keys,
            vec![AllowedKey {
                key_id: "k1".into(),
                profile_id: "p1".into()
            }]
        );
        assert_eq!(
            HostSettings::from_stored(&json!(null)),
            HostSettings::default()
        );
    }

    #[test]
    fn command_parse_is_strict_and_round_trips() {
        let cmd = json!({ "t": "settings", "allowPrivate": false, "askEveryConnect": true, "allowedKeys": [{ "keyId": "k", "profileId": "p", "extra": 1 }] });
        let s = HostSettings::from_command(&cmd).unwrap();
        assert_eq!(
            s.to_command(),
            json!({ "t": "settings", "allowPrivate": false, "askEveryConnect": true, "allowedKeys": [{ "keyId": "k", "profileId": "p" }] })
        );
        assert!(HostSettings::from_command(&json!({ "t": "settings", "allowPrivate": false, "askEveryConnect": true, "allowedKeys": ["hint"] })).is_err());
        assert!(HostSettings::from_command(&json!({ "t": "settings", "allowPrivate": "yes", "askEveryConnect": true, "allowedKeys": [] })).is_err());
    }

    #[test]
    fn store_persists_and_reloads() {
        let dir = std::env::temp_dir().join(format!("unstuck-settings-{}", std::process::id()));
        let path = dir.join(SETTINGS_FILE);
        let _ = std::fs::remove_dir_all(&dir);

        let store = SettingsStore::default();
        store.load_from(path.clone());
        assert_eq!(store.get(), HostSettings::default());
        store.allow(AllowedKey {
            key_id: "k".into(),
            profile_id: "p".into(),
        });
        store.allow(AllowedKey {
            key_id: "k".into(),
            profile_id: "p".into(),
        });

        let again = SettingsStore::default();
        again.load_from(path);
        assert_eq!(again.get().allowed_keys.len(), 1);
        again.set(HostSettings {
            allow_private: true,
            ..HostSettings::default()
        });
        assert!(again.get().allow_private);
        assert!(again.get().allowed_keys.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
