//! Sign-in, pairing and sign-out. The device key is generated here and every secret goes
//! straight to the keychain; the webview only learns the mode, relay URL and desktop id.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State, Url};

use crate::cloud::{cloud_origin, send_json, HttpClient};
use crate::crypto;
use crate::install::{self, InstallId};
use crate::secrets::{
    SecretBackend, SecretsState, SecretsStore, KEY_DESKTOP_ID, KEY_DESKTOP_TOKEN, KEY_MODE,
    KEY_PRIVATE_KEY_JWK, KEY_RELAY_URL, KEY_USER_SESSION_TOKEN, MODE_CLOUD, MODE_SELF_HOSTED,
};
use crate::sidecar::SidecarManager;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub mode: String,
    pub relay_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub desktop_id: Option<String>,
}

pub fn read_status<B: SecretBackend>(
    store: &SecretsStore<B>,
) -> Result<Option<AuthStatus>, String> {
    let present =
        |k: &str| -> Result<Option<String>, String> { Ok(store.get(k)?.filter(|v| !v.is_empty())) };
    let (Some(_), Some(relay_url), Some(_)) = (
        present(KEY_DESKTOP_TOKEN)?,
        present(KEY_RELAY_URL)?,
        present(KEY_PRIVATE_KEY_JWK)?,
    ) else {
        return Ok(None);
    };
    let mode = if present(KEY_MODE)?.as_deref() == Some(MODE_CLOUD) {
        MODE_CLOUD
    } else {
        MODE_SELF_HOSTED
    };
    Ok(Some(AuthStatus {
        mode: mode.to_string(),
        relay_url,
        desktop_id: present(KEY_DESKTOP_ID)?,
    }))
}

/// Off the main thread: the keychain can be waiting for the person, and the window must keep drawing.
#[tauri::command(async)]
pub fn auth_status(secrets: State<'_, SecretsState>) -> Result<Option<AuthStatus>, String> {
    read_status(&secrets)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSignIn {
    pub verifier: String,
    pub code: Option<String>,
    pub short_code: Option<String>,
    pub name: Option<String>,
}

fn non_empty(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// Builds the `/api/v1/desktop/token` request body.
pub fn cloud_token_payload(
    req: &CloudSignIn,
    public_key: &str,
    install_id: Option<&str>,
) -> Result<serde_json::Value, String> {
    let v = req.verifier.as_str();
    if !(43..=128).contains(&v.len())
        || !v
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~'))
    {
        return Err("invalid PKCE verifier".to_string());
    }
    let mut body = serde_json::json!({ "verifier": v, "publicKey": public_key, "platform": install::platform() });
    match (non_empty(&req.code), non_empty(&req.short_code)) {
        (Some(code), None) => body["code"] = code.into(),
        (None, Some(short)) => body["shortCode"] = short.into(),
        _ => return Err("either code or shortCode is required".to_string()),
    }
    if let Some(name) = non_empty(&req.name) {
        body["name"] = name.into();
    }
    if let Some(id) = install_id {
        body["installId"] = id.into();
    }
    Ok(body)
}

fn error_from(body: &serde_json::Value, status: u16, fallback: &str) -> String {
    body.get("error")
        .and_then(|e| e.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{fallback} ({status})"))
}

fn str_of(body: &serde_json::Value, k: &str) -> Option<String> {
    body.get(k)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Stores a Cloud sign-in. The relay URL must be a `wss:` URL.
pub fn store_cloud_session<B: SecretBackend>(
    store: &SecretsStore<B>,
    body: &serde_json::Value,
    private_jwk: &str,
) -> Result<AuthStatus, String> {
    let (Some(token), Some(session), Some(relay_url)) = (
        str_of(body, "token"),
        str_of(body, "userSessionToken"),
        str_of(body, "relayUrl"),
    ) else {
        return Err("Sign-in failed (incomplete response)".to_string());
    };
    if Url::parse(&relay_url)
        .map(|u| u.scheme() != "wss")
        .unwrap_or(true)
    {
        return Err("Sign-in failed (invalid relay URL)".to_string());
    }
    let desktop_id = str_of(body, "desktopId");
    let mut entries: Vec<(&str, &str)> = vec![
        (KEY_DESKTOP_TOKEN, &token),
        (KEY_USER_SESSION_TOKEN, &session),
        (KEY_PRIVATE_KEY_JWK, private_jwk),
        (KEY_RELAY_URL, &relay_url),
        (KEY_MODE, MODE_CLOUD),
    ];
    if let Some(id) = desktop_id.as_deref() {
        entries.push((KEY_DESKTOP_ID, id));
    }
    store.replace_all(&entries)?;
    Ok(AuthStatus {
        mode: MODE_CLOUD.to_string(),
        relay_url,
        desktop_id,
    })
}

#[tauri::command]
pub async fn auth_cloud_sign_in(
    app: AppHandle,
    secrets: State<'_, SecretsState>,
    http: State<'_, HttpClient>,
    sidecar: State<'_, SidecarManager>,
    install_id: State<'_, InstallId>,
    request: CloudSignIn,
) -> Result<AuthStatus, String> {
    let key = crypto::generate_device_key();
    let payload = cloud_token_payload(&request, &key.public_key, install_id.get(&app).as_deref())?;
    let url = Url::parse(&format!("{}/api/v1/desktop/token", cloud_origin()))
        .map_err(|e| e.to_string())?;
    let res = send_json(&http.0, "POST", url, None, Some(&payload)).await?;
    if !(200..300).contains(&res.status) {
        return Err(error_from(&res.body, res.status, "Sign-in failed"));
    }
    let status = store_cloud_session(&secrets, &res.body, &key.private_jwk)?;
    sidecar.start_session(&app);
    Ok(status)
}

/// `(http origin, websocket URL)` for a self-hosted relay URL in any of the
/// `ws`, `wss`, `http` or `https` schemes.
pub fn relay_urls(relay_url: &str) -> Result<(String, String), String> {
    let u = Url::parse(relay_url.trim()).map_err(|_| "Invalid relay URL".to_string())?;
    let (http, ws) = match u.scheme() {
        "wss" | "https" => ("https", "wss"),
        "ws" | "http" => ("http", "ws"),
        _ => {
            return Err("Relay URL must start with wss://, ws://, https:// or http://".to_string())
        }
    };
    if !u.username().is_empty() || u.password().is_some() || u.fragment().is_some() {
        return Err("Invalid relay URL".to_string());
    }
    let host = u
        .host_str()
        .ok_or_else(|| "Invalid relay URL".to_string())?;
    let host_port = match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    };
    let path = if u.path() == "/" { "" } else { u.path() };
    let query = u.query().map(|q| format!("?{q}")).unwrap_or_default();
    Ok((
        format!("{http}://{host_port}"),
        format!("{ws}://{host_port}{path}{query}"),
    ))
}

pub fn store_self_hosted_session<B: SecretBackend>(
    store: &SecretsStore<B>,
    body: &serde_json::Value,
    ws_url: &str,
    private_jwk: &str,
) -> Result<AuthStatus, String> {
    let token = str_of(body, "token")
        .ok_or_else(|| "Relay pairing failed (incomplete response)".to_string())?;
    let desktop_id = str_of(body, "desktopId");
    let mut entries: Vec<(&str, &str)> = vec![
        (KEY_DESKTOP_TOKEN, &token),
        (KEY_PRIVATE_KEY_JWK, private_jwk),
        (KEY_RELAY_URL, ws_url),
        (KEY_MODE, MODE_SELF_HOSTED),
    ];
    if let Some(id) = desktop_id.as_deref() {
        entries.push((KEY_DESKTOP_ID, id));
    }
    store.replace_all(&entries)?;
    Ok(AuthStatus {
        mode: MODE_SELF_HOSTED.to_string(),
        relay_url: ws_url.to_string(),
        desktop_id,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfHostedPair {
    pub relay_url: String,
    pub code: String,
    pub name: Option<String>,
}

#[tauri::command]
pub async fn auth_pair_self_hosted(
    app: AppHandle,
    secrets: State<'_, SecretsState>,
    http: State<'_, HttpClient>,
    sidecar: State<'_, SidecarManager>,
    request: SelfHostedPair,
) -> Result<AuthStatus, String> {
    let (http_origin, ws_url) = relay_urls(&request.relay_url)?;
    let code = request.code.trim();
    if code.is_empty() {
        return Err("Pairing code is required".to_string());
    }
    let key = crypto::generate_device_key();
    let mut payload = serde_json::json!({ "code": code, "publicKey": key.public_key });
    if let Some(name) = non_empty(&request.name) {
        payload["name"] = name.into();
    }
    let url = Url::parse(&format!("{http_origin}/v1/desktop/pair")).map_err(|e| e.to_string())?;
    let res = send_json(&http.0, "POST", url, None, Some(&payload)).await?;
    if !(200..300).contains(&res.status) {
        return Err(error_from(&res.body, res.status, "Relay pairing failed"));
    }
    let status = store_self_hosted_session(&secrets, &res.body, &ws_url, &key.private_jwk)?;
    sidecar.start_session(&app);
    Ok(status)
}

/// Signs out: optionally removes this desktop from Cloud (best effort, with the desktop
/// token), clears the keychain and restarts the engine without credentials.
#[tauri::command]
pub async fn auth_sign_out(
    secrets: State<'_, SecretsState>,
    http: State<'_, HttpClient>,
    sidecar: State<'_, SidecarManager>,
    remote: bool,
) -> Result<(), String> {
    if remote && secrets.get(KEY_MODE)?.as_deref() == Some(MODE_CLOUD) {
        if let Some(token) = secrets.get(KEY_DESKTOP_TOKEN)? {
            if let Ok(url) = Url::parse(&format!("{}/api/v1/desktop/self", cloud_origin())) {
                let _ = send_json(&http.0, "DELETE", url, Some(&token), None).await;
            }
        }
    }
    secrets.clear_all()?;
    sidecar.restart_engine();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::tests::InMemoryBackend;
    use serde_json::json;

    fn store() -> SecretsStore<InMemoryBackend> {
        SecretsStore::new("test", InMemoryBackend::default())
    }

    const VERIFIER: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ";

    #[test]
    fn token_payload_requires_one_code_and_a_valid_verifier() {
        let req = |code: Option<&str>, short: Option<&str>, verifier: &str| CloudSignIn {
            verifier: verifier.to_string(),
            code: code.map(str::to_string),
            short_code: short.map(str::to_string),
            name: Some(" Laptop ".to_string()),
        };
        let body =
            cloud_token_payload(&req(Some("c1"), None, VERIFIER), "PUB", Some("i1")).unwrap();
        assert_eq!(
            body,
            json!({ "verifier": VERIFIER, "publicKey": "PUB", "code": "c1", "name": "Laptop", "platform": install::platform(), "installId": "i1" })
        );
        let body =
            cloud_token_payload(&req(None, Some(" ABCD-EFGH "), VERIFIER), "PUB", None).unwrap();
        assert_eq!(body["shortCode"], "ABCD-EFGH");
        assert!(body.get("installId").is_none());
        assert!(cloud_token_payload(&req(None, None, VERIFIER), "PUB", None).is_err());
        assert!(cloud_token_payload(&req(Some("c"), Some("s"), VERIFIER), "PUB", None).is_err());
        assert!(cloud_token_payload(&req(Some("c"), None, "short"), "PUB", None).is_err());
        assert!(
            cloud_token_payload(&req(Some("c"), None, &format!("{VERIFIER}!")), "PUB", None)
                .is_err()
        );
    }

    #[test]
    fn cloud_session_is_stored_and_status_hides_secrets() {
        let s = store();
        assert_eq!(read_status(&s).unwrap(), None);
        let body = json!({ "desktopId": "d1", "token": "usdt_x", "userSessionToken": "uss_y", "relayUrl": "wss://relay.unstuck.sh" });
        let st = store_cloud_session(&s, &body, "{\"d\":\"k\"}").unwrap();
        assert_eq!(
            st,
            AuthStatus {
                mode: "cloud".into(),
                relay_url: "wss://relay.unstuck.sh".into(),
                desktop_id: Some("d1".into())
            }
        );
        assert_eq!(read_status(&s).unwrap(), Some(st.clone()));
        let serialized = serde_json::to_string(&st).unwrap();
        assert!(!serialized.contains("usdt_x") && !serialized.contains("uss_y"));
        assert_eq!(
            s.get(KEY_USER_SESSION_TOKEN).unwrap().as_deref(),
            Some("uss_y")
        );

        assert!(store_cloud_session(&s, &json!({ "token": "t" }), "{}").is_err());
        let bad_relay =
            json!({ "token": "t", "userSessionToken": "u", "relayUrl": "https://relay.example" });
        assert!(store_cloud_session(&s, &bad_relay, "{}").is_err());

        // Cloud session without desktopId clears any previous desktopId
        let no_id = json!({ "token": "usdt_2", "userSessionToken": "uss_2", "relayUrl": "wss://relay.unstuck.sh" });
        let st2 = store_cloud_session(&s, &no_id, "{\"d\":\"k2\"}").unwrap();
        assert_eq!(st2.desktop_id, None);
        assert_eq!(s.get(KEY_DESKTOP_ID).unwrap(), None);
    }

    #[test]
    fn self_hosted_session_drops_the_user_token() {
        let s = store();
        s.set(KEY_USER_SESSION_TOKEN, "old").unwrap();
        s.set(KEY_DESKTOP_ID, "old").unwrap();
        let st = store_self_hosted_session(
            &s,
            &json!({ "token": "usdt_1" }),
            "ws://10.0.0.2:8080",
            "{}",
        )
        .unwrap();
        assert_eq!(st.mode, "self-hosted");
        assert_eq!(st.desktop_id, None);
        assert_eq!(s.get(KEY_USER_SESSION_TOKEN).unwrap(), None);
        assert_eq!(s.get(KEY_DESKTOP_ID).unwrap(), None);
        assert_eq!(
            read_status(&s).unwrap().unwrap().relay_url,
            "ws://10.0.0.2:8080"
        );
        assert!(store_self_hosted_session(&s, &json!({}), "ws://x", "{}").is_err());

        // Self-hosted session with desktopId stores desktopId while keeping user token absent
        let st_with_id = store_self_hosted_session(
            &s,
            &json!({ "token": "usdt_2", "desktopId": "sh_1" }),
            "ws://10.0.0.2:8080",
            "{}",
        )
        .unwrap();
        assert_eq!(st_with_id.desktop_id.as_deref(), Some("sh_1"));
        assert_eq!(s.get(KEY_DESKTOP_ID).unwrap().as_deref(), Some("sh_1"));
        assert_eq!(s.get(KEY_USER_SESSION_TOKEN).unwrap(), None);
    }

    #[test]
    fn relay_urls_map_schemes() {
        assert_eq!(
            relay_urls("wss://relay.example.com").unwrap(),
            (
                "https://relay.example.com".into(),
                "wss://relay.example.com".into()
            )
        );
        assert_eq!(
            relay_urls(" https://relay.example.com/base?x=1 ").unwrap(),
            (
                "https://relay.example.com".into(),
                "wss://relay.example.com/base?x=1".into()
            )
        );
        assert_eq!(
            relay_urls("http://10.0.0.2:8080/").unwrap(),
            ("http://10.0.0.2:8080".into(), "ws://10.0.0.2:8080".into())
        );
        assert_eq!(
            relay_urls("ws://localhost:9000").unwrap().0,
            "http://localhost:9000"
        );
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "not a url",
            "https://u:p@relay.example",
            "https://relay.example/#x",
        ] {
            assert!(relay_urls(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_error_is_what_the_server_said_or_else_its_number() {
        let said = json!({ "error": "code expired" });
        assert_eq!(error_from(&said, 400, "pairing failed"), "code expired");
        for body in [json!({}), json!({ "error": 5 }), json!("x")] {
            assert_eq!(
                error_from(&body, 502, "pairing failed"),
                "pairing failed (502)"
            );
        }
    }
}
