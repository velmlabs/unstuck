//! Host settings the engine needs (local network, ask-every-connect, always-allowed
//! key/profile pairs). Rust keeps its own copy on disk so they are applied at boot,
//! before (and without) the webview.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

pub const SETTINGS_FILE: &str = "host-settings.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllowedKey {
    pub key_id: String,
    pub profile_id: String,
}

impl AllowedKey {
    /// The device this pair is for, if it is for one with a device key.
    pub fn device_id(&self) -> Option<&str> {
        self.key_id.strip_prefix("device:")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSettings {
    pub allow_private: bool,
    pub ask_every_connect: bool,
    pub allowed_keys: Vec<AllowedKey>,
    /// Refuse agents without a device key. Goes to the engine with the device list, not with `to_command`.
    pub only_keyed: bool,
}

impl Default for HostSettings {
    fn default() -> Self {
        Self {
            allow_private: false,
            ask_every_connect: true,
            allowed_keys: Vec::new(),
            only_keyed: false,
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
            // Damaged counts as on, as in the engine.
            only_keyed: value
                .get("onlyKeyed")
                .is_some_and(|v| v.as_bool().unwrap_or(true)),
        }
    }

    /// Strict parse of a `settings` command coming from the main window, which says nothing about `only_keyed`.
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
                    only_keyed: false,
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

/// Written to a new file that then takes the old one's place, so it is never half written.
pub fn write_atomic(file: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;

    let new = file.with_extension("new");
    let write = || {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut out = std::fs::File::create(&new)?;
        out.write_all(text.as_bytes())?;
        out.sync_all()?;
        std::fs::rename(&new, file)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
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
        self.change(|s| *s = next);
    }

    /// Takes over what the main window sends and returns the result. The switch for device keys has its own command.
    pub fn set_from_window(&self, next: HostSettings) -> HostSettings {
        self.change(|s| {
            *s = HostSettings {
                only_keyed: s.only_keyed,
                ..next
            }
        })
    }

    pub fn allow(&self, key: AllowedKey) {
        self.change(|s| {
            s.allow(key);
        });
    }

    /// Drops the "always allow" pairs of a device.
    pub fn forget_device(&self, id: &str) {
        self.change(|s| s.allowed_keys.retain(|k| k.device_id() != Some(id)));
    }

    /// Changes nothing when it cannot be saved: a switch that is off again after a restart must not look on.
    pub fn set_only_keyed(&self, on: bool) -> Result<(), String> {
        let mut current = self.lock();
        let next = HostSettings {
            only_keyed: on,
            ..current.clone()
        };
        self.save(&next)
            .map_err(|e| format!("The setting could not be saved: {e}"))?;
        *current = next;
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, HostSettings> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds the lock until the file is written, so that an older version cannot be written last.
    fn change(&self, work: impl FnOnce(&mut HostSettings)) -> HostSettings {
        let mut current = self.lock();
        let before = current.clone();
        work(&mut current);
        if *current != before {
            let _ = self.save(&current);
        }
        current.clone()
    }

    fn save(&self, settings: &HostSettings) -> std::io::Result<()> {
        let path = self.path.lock().ok().and_then(|g| g.clone());
        let Some(path) = path else { return Ok(()) };
        write_atomic(&path, &serde_json::to_string_pretty(settings)?)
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

    #[test]
    fn only_keyed_is_off_unless_stored_and_the_window_cannot_change_it() {
        assert!(!HostSettings::from_stored(&json!({ "allowPrivate": true })).only_keyed);
        assert!(HostSettings::from_stored(&json!({ "onlyKeyed": true })).only_keyed);
        // Damaged: the engine reads it the same way.
        assert!(HostSettings::from_stored(&json!({ "onlyKeyed": "no" })).only_keyed);

        let dir = std::env::temp_dir().join(format!("unstuck-only-keyed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = SettingsStore::default();
        store.load_from(dir.join(SETTINGS_FILE));
        store.set_only_keyed(true).unwrap();
        let cmd = json!({ "t": "settings", "allowPrivate": true, "askEveryConnect": true, "allowedKeys": [] });
        let next = store.set_from_window(HostSettings::from_command(&cmd).unwrap());
        assert!(next.only_keyed && next.allow_private);

        let again = SettingsStore::default();
        again.load_from(dir.join(SETTINGS_FILE));
        assert_eq!(again.get(), next);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_keyed_stays_as_it_was_when_it_cannot_be_saved() {
        let dir = std::env::temp_dir().join(format!("unstuck-unsaved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A folder with something in it where the file should be.
        std::fs::create_dir_all(dir.join(SETTINGS_FILE).join("x")).unwrap();
        let store = SettingsStore::default();
        store.load_from(dir.join(SETTINGS_FILE));
        assert!(store.set_only_keyed(true).is_err());
        assert!(!store.get().only_keyed);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
