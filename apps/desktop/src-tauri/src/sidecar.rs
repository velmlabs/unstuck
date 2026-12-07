use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_shell::process::{CommandChild, CommandEvent};
use tauri_plugin_shell::ShellExt;

use crate::secrets::{SecretsState, StoredSidecarSecrets};

pub const SIDECAR_BIN_NAME: &str = "binaries/unstuck-engine";
pub const SIDECAR_ARGS: &[&str] = &["desktop-host"];
pub const SIDECAR_EVENT_NAME: &str = "sidecar";

pub const BACKOFF_INITIAL_SECS: u64 = 1;
pub const BACKOFF_MAX_SECS: u64 = 30;

/// Exponential restart backoff starting at 1s and capped at 30s:
/// attempt 0 -> 1s, 1 -> 2s, 2 -> 4s, 3 -> 8s, 4 -> 16s, 5+ -> 30s.
pub fn restart_backoff(attempt: u32) -> Duration {
    let shift = attempt.min(5);
    let secs = (BACKOFF_INITIAL_SECS.saturating_mul(1u64 << shift)).min(BACKOFF_MAX_SECS);
    Duration::from_secs(secs)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnSpec {
    pub program: String,
    pub args: Vec<String>,
}

/// Builds the sidecar command invocation. Secrets are NEVER placed in argv;
/// they are transmitted strictly via the `start` JSON-lines command on stdin.
pub fn build_spawn_spec() -> SpawnSpec {
    SpawnSpec {
        program: SIDECAR_BIN_NAME.to_string(),
        args: SIDECAR_ARGS.iter().map(|s| (*s).to_string()).collect(),
    }
}

pub fn build_start_command(
    secrets: &StoredSidecarSecrets,
    profiles_dir: &str,
    downloads_dir: &str,
    allow_private: bool,
    ask_every_connect: bool,
    allowed_keys: &[String],
) -> serde_json::Value {
    serde_json::json!({
        "t": "start",
        "relayUrl": secrets.relay_url,
        "desktopToken": secrets.desktop_token,
        "privateKeyJwk": secrets.private_key_jwk,
        "profilesDir": profiles_dir,
        "downloadsDir": downloads_dir,
        "allowPrivate": allow_private,
        "askEveryConnect": ask_every_connect,
        "allowedKeys": allowed_keys,
    })
}

pub fn encode_json_line(cmd: &serde_json::Value) -> Result<String, String> {
    let mut line = serde_json::to_string(cmd).map_err(|e| e.to_string())?;
    line.push('\n');
    Ok(line)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SidecarEvent(pub serde_json::Value);

impl SidecarEvent {
    pub fn event_type(&self) -> Option<&str> {
        self.0.get("t").and_then(|v| v.as_str())
    }

    pub fn status_state(&self) -> Option<&str> {
        if self.event_type() == Some("status") {
            self.0.get("state").and_then(|v| v.as_str())
        } else {
            None
        }
    }

    /// Returns `true` only for healthy connected states so restart backoff is not
    /// reset by `"offline"` status frames.
    pub fn should_reset_backoff(&self) -> bool {
        matches!(self.status_state(), Some("ready" | "agent" | "needs_you"))
    }

    /// Returns `Some(true)` while an agent session is active (`agent` or `needs_you`),
    /// `Some(false)` when idle/offline (`ready` or `offline`), and `None` for events
    /// that do not affect sleep prevention.
    pub fn should_keep_awake(&self) -> Option<bool> {
        match self.event_type() {
            Some("status") => self
                .status_state()
                .map(|s| matches!(s, "agent" | "needs_you")),
            Some("needs_you") => Some(true),
            _ => None,
        }
    }
}

/// Incremental JSON-lines parser that buffers raw bytes so multi-byte UTF-8
/// characters and partial JSON frames split across arbitrary chunk boundaries
/// decode cleanly.
#[derive(Default)]
pub struct JsonLineParser {
    buf: Vec<u8>,
}

impl JsonLineParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: &str) -> Vec<Result<SidecarEvent, String>> {
        self.push_bytes(chunk.as_bytes())
    }

    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<Result<SidecarEvent, String>> {
        self.buf.extend_from_slice(chunk);
        let mut events = Vec::new();

        while let Some(newline_idx) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=newline_idx).collect();
            let decoded = String::from_utf8_lossy(&line);
            let trimmed = decoded.trim();
            if trimmed.is_empty() {
                continue;
            }
            events.push(parse_line(trimmed));
        }

        events
    }

    pub fn flush(&mut self) -> Option<Result<SidecarEvent, String>> {
        let remaining = std::mem::take(&mut self.buf);
        let decoded = String::from_utf8_lossy(&remaining);
        let trimmed = decoded.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(parse_line(trimmed))
        }
    }
}

fn parse_line(line: &str) -> Result<SidecarEvent, String> {
    serde_json::from_str::<serde_json::Value>(line)
        .map(SidecarEvent)
        .map_err(|e| format!("invalid sidecar JSON line: {e}"))
}

#[derive(Default)]
pub struct KeepAwakeController {
    guard: Mutex<Option<keepawake::KeepAwake>>,
}

impl KeepAwakeController {
    pub fn set_active(&self, active: bool) {
        let mut slot = match self.guard.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if active {
            if slot.is_none() {
                if let Ok(guard) = keepawake::Builder::default().idle(true).create() {
                    *slot = Some(guard);
                }
            }
        } else {
            *slot = None;
        }
    }
}

pub struct SidecarManager {
    child: Arc<Mutex<Option<CommandChild>>>,
    keepawake: Arc<KeepAwakeController>,
    last_start_cmd: Arc<Mutex<Option<serde_json::Value>>>,
    stopping: Arc<AtomicBool>,
}

impl Default for SidecarManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SidecarManager {
    pub fn new() -> Self {
        Self {
            child: Arc::new(Mutex::new(None)),
            keepawake: Arc::new(KeepAwakeController::default()),
            last_start_cmd: Arc::new(Mutex::new(None)),
            stopping: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn send(&self, cmd: serde_json::Value) -> Result<(), String> {
        let cmd_type = cmd.get("t").and_then(|v| v.as_str()).map(str::to_string);
        if cmd_type.as_deref() == Some("start") {
            if let Ok(mut slot) = self.last_start_cmd.lock() {
                *slot = Some(cmd.clone());
            }
        } else if cmd_type.as_deref() == Some("quit") {
            self.stopping.store(true, Ordering::SeqCst);
        }

        let line = encode_json_line(&cmd)?;
        let mut guard = self.child.lock().map_err(|_| "sidecar lock poisoned".to_string())?;
        let child = guard
            .as_mut()
            .ok_or_else(|| "sidecar process is not running".to_string())?;
        child
            .write(line.as_bytes())
            .map_err(|e| format!("failed to write to sidecar stdin: {e}"))
    }

    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.send(serde_json::json!({ "t": "quit" }));
        self.keepawake.set_active(false);
    }

    pub fn spawn_loop(&self, app: AppHandle) {
        let child_slot = Arc::clone(&self.child);
        let keepawake = Arc::clone(&self.keepawake);
        let last_start_cmd = Arc::clone(&self.last_start_cmd);
        let stopping = Arc::clone(&self.stopping);

        tauri::async_runtime::spawn(async move {
            let mut attempt: u32 = 0;

            loop {
                if stopping.load(Ordering::SeqCst) {
                    break;
                }

                let spec = build_spawn_spec();
                let sidecar_cmd = match app.shell().sidecar(&spec.program) {
                    Ok(cmd) => cmd.args(&spec.args),
                    Err(err) => {
                        let _ = app.emit(
                            SIDECAR_EVENT_NAME,
                            serde_json::json!({
                                "t": "error",
                                "error": "desktop_offline",
                                "detail": format!("failed to locate sidecar: {err}"),
                            }),
                        );
                        tokio::time::sleep(restart_backoff(attempt)).await;
                        attempt = attempt.saturating_add(1);
                        continue;
                    }
                };

                let (mut rx, mut child) = match sidecar_cmd.spawn() {
                    Ok(pair) => pair,
                    Err(err) => {
                        let _ = app.emit(
                            SIDECAR_EVENT_NAME,
                            serde_json::json!({
                                "t": "error",
                                "error": "desktop_offline",
                                "detail": format!("failed to spawn sidecar: {err}"),
                            }),
                        );
                        tokio::time::sleep(restart_backoff(attempt)).await;
                        attempt = attempt.saturating_add(1);
                        continue;
                    }
                };

                // Send cached `start` command or bootstrap from keychain if already provisioned.
                let initial_start = {
                    let cached = last_start_cmd.lock().ok().and_then(|g| g.clone());
                    cached.or_else(|| load_initial_start_command(&app))
                };
                if let Some(start_cmd) = initial_start {
                    if let Ok(line) = encode_json_line(&start_cmd) {
                        let _ = child.write(line.as_bytes());
                    }
                }

                if let Ok(mut slot) = child_slot.lock() {
                    *slot = Some(child);
                }

                let mut parser = JsonLineParser::new();

                while let Some(event) = rx.recv().await {
                    match event {
                        CommandEvent::Stdout(bytes) => {
                            for parsed in parser.push_bytes(&bytes) {
                                if let Ok(ev) = parsed {
                                    if ev.should_reset_backoff() {
                                        attempt = 0;
                                    }
                                    if let Some(active) = ev.should_keep_awake() {
                                        keepawake.set_active(active);
                                    }
                                    let _ = app.emit(SIDECAR_EVENT_NAME, &ev.0);
                                }
                            }
                        }
                        CommandEvent::Terminated(_) => {
                            if let Some(Ok(ev)) = parser.flush() {
                                if let Some(active) = ev.should_keep_awake() {
                                    keepawake.set_active(active);
                                }
                                let _ = app.emit(SIDECAR_EVENT_NAME, &ev.0);
                            }
                            break;
                        }
                        _ => {}
                    }
                }

                if let Ok(mut slot) = child_slot.lock() {
                    *slot = None;
                }
                keepawake.set_active(false);
                let _ = app.emit(
                    SIDECAR_EVENT_NAME,
                    serde_json::json!({ "t": "status", "state": "offline" }),
                );

                if stopping.load(Ordering::SeqCst) {
                    break;
                }

                tokio::time::sleep(restart_backoff(attempt)).await;
                attempt = attempt.saturating_add(1);
            }
        });
    }
}

fn load_initial_start_command(app: &AppHandle) -> Option<serde_json::Value> {
    let secrets_state = app.try_state::<SecretsState>()?;
    let secrets = secrets_state.load_start_secrets().ok()??;
    let app_data = app.path().app_data_dir().ok()?;
    let profiles_dir = app_data.join("profiles");
    let downloads_dir = app
        .path()
        .download_dir()
        .unwrap_or_else(|_| app_data.join("downloads"));

    Some(build_start_command(
        &secrets,
        &profiles_dir.to_string_lossy(),
        &downloads_dir.to_string_lossy(),
        false,
        true,
        &[],
    ))
}

#[tauri::command]
pub fn sidecar_send(
    state: State<'_, SidecarManager>,
    cmd: serde_json::Value,
) -> Result<(), String> {
    state.send(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_line_parser_splits_partial_reads_across_chunks() {
        let mut parser = JsonLineParser::new();
        let stream = concat!(
            "{\"t\":\"status\",\"state\":\"ready\"}\n",
            "{\"t\":\"activity\",\"at\":1700000000000,\"text\":\"Opened page\"}\r\n",
            "\n",
            "{\"t\":\"needs_you\",\"site\":\"bank.example\",\"kind\":\"2fa\"}\n"
        );

        let mut parsed = Vec::new();
        // Feed irregular 7-byte slices to force splits mid-JSON, mid-UTF-8-safe ASCII, and mid-CRLF.
        for chunk in stream.as_bytes().chunks(7) {
            let s = std::str::from_utf8(chunk).expect("ascii test input");
            for item in parser.push(s) {
                parsed.push(item.expect("valid json line"));
            }
        }
        assert!(parser.flush().is_none());
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].status_state(), Some("ready"));
        assert_eq!(parsed[1].event_type(), Some("activity"));
        assert_eq!(parsed[2].event_type(), Some("needs_you"));
    }

    #[test]
    fn json_line_parser_handles_invalid_json_and_flushes_trailing_line() {
        let mut parser = JsonLineParser::new();
        let out = parser.push("not-json\n{\"t\":\"status\",\"state\":\"agent\"}");
        assert_eq!(out.len(), 1);
        assert!(out[0].is_err());

        let flushed = parser.flush().expect("trailing event").expect("valid json");
        assert_eq!(flushed.status_state(), Some("agent"));
    }

    #[test]
    fn spawn_spec_never_contains_secrets_in_args() {
        let secrets = StoredSidecarSecrets {
            relay_url: "wss://relay.unstuck.sh".to_string(),
            desktop_token: "usdt_super_secret_token_999".to_string(),
            private_key_jwk: serde_json::json!({
                "kty": "EC",
                "crv": "P-256",
                "d": "super_secret_private_key_material"
            }),
            mode: "cloud".to_string(),
            user_session_token: Some("session_secret_xyz".to_string()),
        };

        let spec = build_spawn_spec();
        assert_eq!(spec.program, SIDECAR_BIN_NAME);
        assert_eq!(spec.args, vec!["desktop-host"]);

        let joined_args = spec.args.join(" ");
        assert!(!joined_args.contains(&secrets.desktop_token));
        assert!(!joined_args.contains(&secrets.relay_url));
        assert!(!joined_args.contains("super_secret_private_key_material"));
        assert!(!joined_args.contains("session_secret_xyz"));

        // Secrets are only serialized into the stdin `start` command.
        let start_cmd = build_start_command(
            &secrets,
            "/tmp/profiles",
            "/tmp/downloads",
            false,
            true,
            &[],
        );
        assert_eq!(start_cmd["t"], "start");
        assert_eq!(start_cmd["desktopToken"], secrets.desktop_token);
        assert_eq!(start_cmd["relayUrl"], secrets.relay_url);
        assert_eq!(
            start_cmd["privateKeyJwk"]["d"],
            "super_secret_private_key_material"
        );
        let encoded = encode_json_line(&start_cmd).expect("encode json line");
        assert!(encoded.ends_with('\n'));
        assert_eq!(encoded.matches('\n').count(), 1);
    }

    #[test]
    fn restart_backoff_scales_from_1s_to_30s_cap() {
        let secs: Vec<u64> = (0..8).map(|i| restart_backoff(i).as_secs()).collect();
        assert_eq!(secs, vec![1, 2, 4, 8, 16, 30, 30, 30]);
        assert_eq!(restart_backoff(u32::MAX).as_secs(), 30);
    }

    #[test]
    fn keep_awake_predicate_matches_agent_and_needs_you() {
        let agent = SidecarEvent(serde_json::json!({ "t": "status", "state": "agent" }));
        let needs_you_status =
            SidecarEvent(serde_json::json!({ "t": "status", "state": "needs_you" }));
        let needs_you_event =
            SidecarEvent(serde_json::json!({ "t": "needs_you", "site": "x.com", "kind": "2fa" }));
        let ready = SidecarEvent(serde_json::json!({ "t": "status", "state": "ready" }));
        let offline = SidecarEvent(serde_json::json!({ "t": "status", "state": "offline" }));
        let activity =
            SidecarEvent(serde_json::json!({ "t": "activity", "at": 1, "text": "clicked" }));

        assert_eq!(agent.should_keep_awake(), Some(true));
        assert_eq!(needs_you_status.should_keep_awake(), Some(true));
        assert_eq!(needs_you_event.should_keep_awake(), Some(true));
        assert_eq!(ready.should_keep_awake(), Some(false));
        assert_eq!(offline.should_keep_awake(), Some(false));
        assert_eq!(activity.should_keep_awake(), None);
    }

    #[test]
    fn json_line_parser_preserves_multibyte_utf8_across_chunks() {
        let mut parser = JsonLineParser::new();
        let line = "{\"t\":\"activity\",\"at\":1,\"text\":\"Launch 🚀 日本語\"}\n";
        let bytes = line.as_bytes();
        // Find the 4-byte emoji '🚀' (starts with 0xF0) and split right in the middle of it.
        let emoji_start = bytes
            .iter()
            .position(|&b| b == 0xF0)
            .expect("emoji byte present");
        let split_at = emoji_start + 2;

        assert!(parser.push_bytes(&bytes[..split_at]).is_empty());
        let events = parser.push_bytes(&bytes[split_at..]);
        assert_eq!(events.len(), 1);
        let ev = events[0].as_ref().expect("valid utf-8 json line");
        assert_eq!(ev.0["text"], "Launch 🚀 日本語");
    }

    #[test]
    fn backoff_reset_only_on_healthy_status_states() {
        let ready = SidecarEvent(serde_json::json!({ "t": "status", "state": "ready" }));
        let agent = SidecarEvent(serde_json::json!({ "t": "status", "state": "agent" }));
        let needs_you = SidecarEvent(serde_json::json!({ "t": "status", "state": "needs_you" }));
        let offline = SidecarEvent(serde_json::json!({ "t": "status", "state": "offline" }));
        let activity =
            SidecarEvent(serde_json::json!({ "t": "activity", "at": 1, "text": "tick" }));

        assert!(ready.should_reset_backoff());
        assert!(agent.should_reset_backoff());
        assert!(needs_you.should_reset_backoff());
        assert!(!offline.should_reset_backoff());
        assert!(!activity.should_reset_backoff());
    }
}
