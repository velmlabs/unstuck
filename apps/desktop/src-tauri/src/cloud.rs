//! Unstuck Cloud calls made by Rust on behalf of the webview. The webview never sees the
//! user session token, the desktop token or the device private key: it asks for an
//! allow-listed path and gets back the status and JSON body.

use std::time::Duration;

use serde::Serialize;
use tauri::{State, Url};

use crate::crypto;
use crate::secrets::{
    SecretsState, KEY_DESKTOP_ID, KEY_DESKTOP_TOKEN, KEY_PRIVATE_KEY_JWK, KEY_USER_SESSION_TOKEN,
};
use crate::windows::validate_viewer_url;

pub const CLOUD_ORIGIN: &str = "https://unstuck.sh";
/// Accepted only in debug builds, via `UNSTUCK_CLOUD_ORIGIN`.
pub const STAGING_CLOUD_ORIGIN: &str = "https://unstuck-cloud-staging.zeandcode.workers.dev";

const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

pub fn resolve_cloud_origin(debug: bool, env: Option<&str>) -> &'static str {
    if debug && env.map(|e| e.trim().trim_end_matches('/')) == Some(STAGING_CLOUD_ORIGIN) {
        STAGING_CLOUD_ORIGIN
    } else {
        CLOUD_ORIGIN
    }
}

pub fn cloud_origin() -> &'static str {
    resolve_cloud_origin(
        cfg!(debug_assertions),
        std::env::var("UNSTUCK_CLOUD_ORIGIN").ok().as_deref(),
    )
}

/// Routes the app calls with the user session token. `*` is one id segment.
const ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/v1/history"),
    ("GET", "/api/v1/history/stats"),
    ("GET", "/api/v1/keys"),
    ("POST", "/api/v1/keys"),
    ("PATCH", "/api/v1/keys/*"),
    ("DELETE", "/api/v1/keys/*"),
    ("GET", "/api/v1/billing"),
    ("POST", "/api/v1/billing/checkout"),
    ("POST", "/api/v1/billing/plan-checkout"),
    ("GET", "/api/v1/billing/portal"),
    ("PATCH", "/api/v1/desktop/self"),
    ("GET", "/api/v1/devices"),
    ("POST", "/api/v1/devices/pairing-codes"),
    ("PATCH", "/api/v1/devices/*"),
    ("DELETE", "/api/v1/devices/*"),
    ("POST", "/api/v1/devices/*/test"),
];

/// The only routes that take a query string.
const QUERY_ROUTES: &[&str] = &["/api/v1/history", "/api/v1/history/stats"];

fn is_id_segment(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.chars().all(|c| c == '.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '~'))
}

fn path_matches(pattern: &str, path: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').collect();
    let a: Vec<&str> = path.split('/').collect();
    p.len() == a.len()
        && p.iter()
            .zip(a.iter())
            .all(|(p, a)| if *p == "*" { is_id_segment(a) } else { p == a })
}

/// Validates `method` + `path_and_query` against the allow-list and returns the full URL.
pub fn build_cloud_url(origin: &str, method: &str, path_and_query: &str) -> Result<Url, String> {
    let (path, query) = match path_and_query.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path_and_query, None),
    };
    if !ROUTES
        .iter()
        .any(|(m, pat)| *m == method && path_matches(pat, path))
    {
        return Err(format!("cloud route not allowed: {method} {path}"));
    }
    if let Some(q) = query {
        let ok_chars = q.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '~' | '%' | '=' | '&' | '+')
        });
        if !QUERY_ROUTES.contains(&path) || !ok_chars {
            return Err(format!("cloud query not allowed: {path}"));
        }
    }
    url_at(origin, path_and_query)
}

/// The address of this path, and never one with another origin.
pub(crate) fn url_at(origin: &str, path_and_query: &str) -> Result<Url, String> {
    let url = Url::parse(&format!("{origin}{path_and_query}")).map_err(|e| e.to_string())?;
    let path = path_and_query.split('?').next().unwrap_or_default();
    if url.origin().ascii_serialization() != origin || url.path() != path {
        return Err("cloud URL mismatch".to_string());
    }
    Ok(url)
}

pub struct HttpClient(pub reqwest::Client);

impl Default for HttpClient {
    fn default() -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("http client");
        Self(client)
    }
}

#[derive(Debug, Serialize)]
pub struct HttpResult {
    pub status: u16,
    pub body: serde_json::Value,
}

pub async fn send_json(
    client: &reqwest::Client,
    method: &str,
    url: Url,
    bearer: Option<&str>,
    body: Option<&serde_json::Value>,
) -> Result<HttpResult, String> {
    let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
    let mut req = client.request(method, url);
    if let Some(token) = bearer {
        req = req.bearer_auth(token);
    }
    if let Some(body) = body {
        req = req.json(body);
    }
    let res = req
        .send()
        .await
        .map_err(|_| "network request failed".to_string())?;
    let status = res.status().as_u16();
    let bytes = res
        .bytes()
        .await
        .map_err(|_| "network request failed".to_string())?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err("response too large".to_string());
    }
    let body = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    Ok(HttpResult { status, body })
}

#[tauri::command]
pub async fn cloud_request(
    secrets: State<'_, SecretsState>,
    http: State<'_, HttpClient>,
    method: String,
    path: String,
    body: Option<serde_json::Value>,
) -> Result<HttpResult, String> {
    let url = build_cloud_url(cloud_origin(), &method, &path)?;
    let token = secrets
        .get(KEY_USER_SESSION_TOKEN)?
        .filter(|t| !t.is_empty())
        .ok_or_else(|| "not signed in to Unstuck Cloud".to_string())?;
    send_json(&http.0, &method, url, Some(&token), body.as_ref()).await
}

// ---------------------------------------------------------------- Inbox

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InboxItem {
    pub session_id: String,
    pub kind: String,
    pub agent_name: String,
    pub key_name: String,
    pub created_at: f64,
    pub expires_at: f64,
    pub site: String,
    pub reason: String,
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    pub viewer_url: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxResult {
    pub status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub items: Vec<InboxItem>,
    pub rejected_count: u32,
}

/// Reads `#x=<device id>.<blob>`.
fn fragment_device_id(url: &Url) -> Option<String> {
    let rest = url.fragment()?.strip_prefix("x=")?;
    let (device, blob) = rest.split_once('.')?;
    let ok = |s: &str| !s.is_empty() && !s.contains(['.', '&', '=']);
    (ok(device) && ok(blob)).then(|| device.to_string())
}

fn str_field<'a>(v: &'a serde_json::Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(|x| x.as_str())
}

/// Cloud sends the link without its secret, which is sealed for this computer: puts it back as the `#t=…&k=…` the
/// viewer reads, with the `&m=` hint of a question or an approval.
fn with_secret(mut viewer: Url, payload: &serde_json::Value) -> Option<Url> {
    let secret = |k| str_field(payload, k).filter(|v| !v.is_empty());
    let mut form = viewer.clone();
    form.set_query(None);
    form.query_pairs_mut()
        .append_pair("t", secret("t")?)
        .append_pair("k", secret("k")?);
    match str_field(payload, "mode") {
        Some("question") => drop(form.query_pairs_mut().append_pair("m", "q")),
        Some("approval") => drop(form.query_pairs_mut().append_pair("m", "a")),
        _ => {}
    }
    viewer.set_fragment(form.query());
    Some(viewer)
}

/// Unseals each alert with the device key; alerts with an untrusted viewer URL or a blob
/// that does not open are counted as rejected.
pub fn open_inbox(
    body: &serde_json::Value,
    secret: &p256::SecretKey,
    configured_device_id: Option<&str>,
) -> (Vec<InboxItem>, u32) {
    let mut items = Vec::new();
    let mut rejected = 0u32;
    let alerts = body
        .get("alerts")
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();
    for raw in &alerts {
        let item = (|| {
            let session_id = str_field(raw, "sessionId")?;
            let blob = str_field(raw, "blob")?;
            let viewer = validate_viewer_url(str_field(raw, "viewerUrl")?).ok()?;
            let device_id = configured_device_id
                .map(str::to_string)
                .or_else(|| fragment_device_id(&viewer))
                .or_else(|| str_field(raw, "deviceId").map(str::to_string))
                .unwrap_or_default();
            let payload = crypto::open_alert(secret, &device_id, session_id, blob)?;
            let viewer = with_secret(viewer, &payload)?;
            let mode = str_field(&payload, "mode").unwrap_or("control").to_string();
            let agent_name = str_field(raw, "agentName")
                .or_else(|| str_field(raw, "keyName"))
                .unwrap_or("Agent")
                .to_string();
            Some(InboxItem {
                session_id: session_id.to_string(),
                kind: str_field(raw, "kind")
                    .map(str::to_string)
                    .unwrap_or_else(|| mode.clone()),
                key_name: str_field(raw, "keyName")
                    .map(str::to_string)
                    .unwrap_or_else(|| agent_name.clone()),
                agent_name,
                created_at: raw.get("createdAt").and_then(|v| v.as_f64()).unwrap_or(0.0),
                expires_at: payload.get("expiresAt")?.as_f64()?,
                site: str_field(&payload, "site")?.to_string(),
                reason: str_field(&payload, "reason")?.to_string(),
                question: str_field(&payload, "question").map(str::to_string),
                mode,
                viewer_url: viewer.to_string(),
            })
        })();
        match item {
            Some(i) => items.push(i),
            None => rejected += 1,
        }
    }
    (items, rejected)
}

#[tauri::command]
pub async fn inbox_poll(
    secrets: State<'_, SecretsState>,
    http: State<'_, HttpClient>,
) -> Result<InboxResult, String> {
    let token = secrets
        .get(KEY_DESKTOP_TOKEN)?
        .ok_or_else(|| "not signed in".to_string())?;
    let jwk = secrets
        .get(KEY_PRIVATE_KEY_JWK)?
        .ok_or_else(|| "not signed in".to_string())?;
    let device_id = secrets.get(KEY_DESKTOP_ID)?;
    let url = Url::parse(&format!("{}/api/v1/devices/self/inbox", cloud_origin()))
        .map_err(|e| e.to_string())?;
    let res = send_json(&http.0, "GET", url, Some(&token), None).await?;
    if !(200..300).contains(&res.status) {
        let error = str_field(&res.body, "error")
            .map(str::to_string)
            .unwrap_or_else(|| format!("Inbox request failed ({})", res.status));
        return Ok(InboxResult {
            status: res.status,
            error: Some(error),
            items: vec![],
            rejected_count: 0,
        });
    }
    let secret = crypto::secret_from_jwk(&jwk)?;
    let (items, rejected_count) = open_inbox(
        &res.body,
        &secret,
        device_id.as_deref().filter(|d| !d.is_empty()),
    );
    Ok(InboxResult {
        status: res.status,
        error: None,
        items,
        rejected_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand_core::OsRng;
    use serde_json::json;

    #[test]
    fn cloud_origin_is_pinned_outside_debug() {
        assert_eq!(
            resolve_cloud_origin(false, Some(STAGING_CLOUD_ORIGIN)),
            CLOUD_ORIGIN
        );
        assert_eq!(
            resolve_cloud_origin(
                true,
                Some("https://staging.unstuck-cloud-staging.zeandcode.workers.dev.evil")
            ),
            CLOUD_ORIGIN
        );
        assert_eq!(
            resolve_cloud_origin(true, Some("https://evil.example")),
            CLOUD_ORIGIN
        );
        assert_eq!(resolve_cloud_origin(true, None), CLOUD_ORIGIN);
        assert_eq!(
            resolve_cloud_origin(
                true,
                Some("https://unstuck-cloud-staging.zeandcode.workers.dev/")
            ),
            STAGING_CLOUD_ORIGIN
        );
    }

    #[test]
    fn allow_list_accepts_app_routes() {
        let ok = [
            ("GET", "/api/v1/history/stats?tz=-420"),
            ("GET", "/api/v1/history?before=abc&key=key_1&state=opened"),
            ("GET", "/api/v1/history"),
            ("GET", "/api/v1/keys"),
            ("POST", "/api/v1/keys"),
            ("PATCH", "/api/v1/keys/key_123"),
            ("DELETE", "/api/v1/keys/key_123"),
            ("GET", "/api/v1/billing"),
            ("POST", "/api/v1/billing/checkout"),
            ("POST", "/api/v1/billing/plan-checkout"),
            ("GET", "/api/v1/billing/portal"),
            ("PATCH", "/api/v1/desktop/self"),
            ("GET", "/api/v1/devices"),
            ("POST", "/api/v1/devices/pairing-codes"),
            ("PATCH", "/api/v1/devices/dev_1"),
            ("DELETE", "/api/v1/devices/dev_1"),
            ("POST", "/api/v1/devices/dev_1/test"),
        ];
        for (m, p) in ok {
            let url =
                build_cloud_url(CLOUD_ORIGIN, m, p).unwrap_or_else(|e| panic!("{m} {p}: {e}"));
            assert_eq!(url.host_str(), Some("unstuck.sh"));
        }
    }

    #[test]
    fn allow_list_rejects_everything_else() {
        let bad = [
            ("DELETE", "/api/v1/account"),
            ("DELETE", "/api/v1/desktop/self"),
            ("GET", "/api/v1/devices/self/inbox"),
            ("POST", "/api/v1/history"),
            ("GET", "/api/v1/keys?x=1"),
            ("GET", "/api/v1/history?x=<script>"),
            ("PATCH", "/api/v1/keys/.."),
            ("PATCH", "/api/v1/keys/a/b"),
            ("PATCH", "/api/v1/keys/"),
            ("GET", "//evil.example/api/v1/keys"),
            ("GET", "@evil.example/api/v1/keys"),
            ("GET", "/api/v1/history#frag"),
            ("GET", "https://evil.example/api/v1/keys"),
            ("get", "/api/v1/keys"),
        ];
        for (m, p) in bad {
            assert!(
                build_cloud_url(CLOUD_ORIGIN, m, p).is_err(),
                "{m} {p} should be refused"
            );
        }
    }

    #[test]
    fn an_address_keeps_its_origin_and_path() {
        assert!(url_at(CLOUD_ORIGIN, "/api/v1/desktop/runs/a_b-1/ended").is_ok());
        for path in [".evil.example/x", "@evil.example/x", "/a/../b", "/a#b"] {
            assert!(url_at(CLOUD_ORIGIN, path).is_err(), "{path}");
        }
    }

    #[test]
    fn open_inbox_unseals_and_rejects() {
        let secret = p256::SecretKey::random(&mut OsRng);
        let payload = json!({ "t": "to+k/n=", "k": "key_1", "reason": "captcha", "site": "a.example", "expiresAt": 99, "question": "Pick?" });
        let good = crypto::seal_alert(&secret.public_key(), "dev1", "s1", &payload);
        let frag_blob = crypto::seal_alert(
            &secret.public_key(),
            "devF",
            "s2",
            &json!({ "t": "t2", "k": "k2", "reason": "r", "site": "b", "expiresAt": 1, "mode": "question" }),
        );
        // Without its secret a link opens nothing.
        let no_secret = crypto::seal_alert(
            &secret.public_key(),
            "dev1",
            "s4",
            &json!({ "t": "", "k": "k", "reason": "r", "site": "b", "expiresAt": 1 }),
        );
        let body = json!({ "alerts": [
            { "sessionId": "s1", "blob": good, "viewerUrl": "https://view.unstuck.sh/v/0.7.0/s/s1?r=wss%3A%2F%2Frelay.unstuck.sh", "createdAt": 5, "keyName": "Claude" },
            { "sessionId": "s2", "blob": frag_blob, "viewerUrl": "https://view.unstuck.sh/s/s2#x=devF.abc", "createdAt": 6, "agentName": "Bot", "kind": "ask" },
            { "sessionId": "s3", "blob": good, "viewerUrl": "https://evil.example/s/s3" },
            { "sessionId": "s1", "blob": "AAAA", "viewerUrl": "https://view.unstuck.sh/s/s1" },
            { "blob": good },
            { "sessionId": "s4", "blob": no_secret, "viewerUrl": "https://view.unstuck.sh/s/s4" }
        ]});

        let (items, rejected) = open_inbox(&body, &secret, None);
        // s1 has no fragment and no device id: it does not open without the configured id.
        assert_eq!(items.len(), 1);
        assert_eq!(rejected, 5);
        assert_eq!(items[0].session_id, "s2");
        assert_eq!(items[0].mode, "question");
        assert_eq!(
            items[0].viewer_url,
            "https://view.unstuck.sh/s/s2#t=t2&k=k2&m=q"
        );
        assert_eq!(items[0].kind, "ask");
        assert_eq!(items[0].agent_name, "Bot");
        assert_eq!(items[0].key_name, "Bot");

        let (items, rejected) = open_inbox(&body, &secret, Some("dev1"));
        assert_eq!(items.len(), 1);
        assert_eq!(rejected, 5);
        assert_eq!(items[0].session_id, "s1");
        assert_eq!(
            items[0].viewer_url,
            "https://view.unstuck.sh/v/0.7.0/s/s1?r=wss%3A%2F%2Frelay.unstuck.sh#t=to%2Bk%2Fn%3D&k=key_1"
        );
        assert_eq!(items[0].agent_name, "Claude");
        assert_eq!(items[0].kind, "control");
        assert_eq!(items[0].question.as_deref(), Some("Pick?"));
        assert_eq!(items[0].expires_at, 99.0);

        assert_eq!(open_inbox(&json!({}), &secret, None), (vec![], 0));
    }
}
