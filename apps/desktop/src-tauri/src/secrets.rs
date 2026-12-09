use serde::{Deserialize, Serialize};
use tauri::State;

pub const SERVICE_NAME: &str = "sh.unstuck.desktop";

pub const KEY_DESKTOP_TOKEN: &str = "desktop-token";
pub const KEY_USER_SESSION_TOKEN: &str = "user-session-token";
pub const KEY_PRIVATE_KEY_JWK: &str = "private-key-jwk";
pub const KEY_RELAY_URL: &str = "relay-url";
pub const KEY_MODE: &str = "mode";

pub const ALLOWED_KEYS: &[&str] = &[
    KEY_DESKTOP_TOKEN,
    KEY_USER_SESSION_TOKEN,
    KEY_PRIVATE_KEY_JWK,
    KEY_RELAY_URL,
    KEY_MODE,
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

pub trait SecretBackend: Send + Sync {
    fn get(&self, service: &str, key: &str) -> Result<Option<String>, String>;
    fn set(&self, service: &str, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, service: &str, key: &str) -> Result<(), String>;
}

#[derive(Default)]
pub struct KeyringBackend;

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

pub struct SecretsStore<B: SecretBackend = KeyringBackend> {
    service: String,
    backend: B,
}

impl Default for SecretsStore<KeyringBackend> {
    fn default() -> Self {
        Self::new(SERVICE_NAME, KeyringBackend)
    }
}

impl<B: SecretBackend> SecretsStore<B> {
    pub fn new(service: impl Into<String>, backend: B) -> Self {
        Self {
            service: service.into(),
            backend,
        }
    }

    pub fn get(&self, key: &str) -> Result<Option<String>, String> {
        validate_key(key)?;
        self.backend.get(&self.service, key)
    }

    pub fn set(&self, key: &str, value: &str) -> Result<(), String> {
        validate_key(key)?;
        validate_value(key, value)?;
        self.backend.set(&self.service, key, value)
    }

    pub fn delete(&self, key: &str) -> Result<(), String> {
        validate_key(key)?;
        self.backend.delete(&self.service, key)
    }

    pub fn clear_all(&self) -> Result<(), String> {
        for key in ALLOWED_KEYS {
            self.backend.delete(&self.service, key)?;
        }
        Ok(())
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

pub type SecretsState = SecretsStore<KeyringBackend>;

#[tauri::command]
pub fn secrets_get(state: State<'_, SecretsState>, key: String) -> Result<Option<String>, String> {
    state.get(&key)
}

#[tauri::command]
pub fn secrets_set(
    state: State<'_, SecretsState>,
    key: String,
    value: String,
) -> Result<(), String> {
    state.set(&key, &value)
}

#[tauri::command]
pub fn secrets_delete(state: State<'_, SecretsState>, key: String) -> Result<(), String> {
    state.delete(&key)
}

#[tauri::command]
pub fn secrets_clear_all(state: State<'_, SecretsState>) -> Result<(), String> {
    state.clear_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct InMemoryBackend {
        entries: Mutex<HashMap<(String, String), String>>,
    }

    impl SecretBackend for InMemoryBackend {
        fn get(&self, service: &str, key: &str) -> Result<Option<String>, String> {
            let map = self.entries.lock().expect("lock poisoned");
            Ok(map.get(&(service.to_string(), key.to_string())).cloned())
        }

        fn set(&self, service: &str, key: &str, value: &str) -> Result<(), String> {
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
            .set(KEY_PRIVATE_KEY_JWK, r#"{"kty":"EC","crv":"P-256","d":"abc"}"#)
            .unwrap();
        store.set(KEY_MODE, MODE_CLOUD).unwrap();
        store.set(KEY_USER_SESSION_TOKEN, "user_tok").unwrap();

        let loaded = store.load_start_secrets().unwrap().expect("expected secrets");
        assert_eq!(loaded.relay_url, "wss://relay.example.com");
        assert_eq!(loaded.desktop_token, "usdt_tok");
        assert_eq!(loaded.mode, MODE_CLOUD);
        assert_eq!(loaded.user_session_token.as_deref(), Some("user_tok"));
        assert_eq!(loaded.private_key_jwk["kty"], "EC");
    }
}
