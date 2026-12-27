use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tauri_plugin_shell::process::{CommandChild, CommandEvent};
use tauri_plugin_shell::ShellExt;

use crate::cu_link;
use crate::devices::{DevicesState, DEVICES_CHANGED};
use crate::secrets::{SecretsState, StoredSidecarSecrets};
use crate::settings::{AllowedKey, HostSettings, SettingsStore};
use crate::windows::{
    AuxiliaryPromptState, APPROVE_WINDOW_LABEL, MAIN_WINDOW_LABEL, NEEDS_YOU_WINDOW_LABEL,
};

/// Bare executable name passed to `tauri_plugin_shell::ShellExt::sidecar()`, which joins it
/// directly onto `current_exe().parent()` (no `binaries/` prefix — Tauri places bundled
/// `externalBin` executables alongside the main binary).
pub const SIDECAR_BIN_NAME: &str = "unstuck-engine";
pub const SIDECAR_ARGS: &[&str] = &["desktop-host"];
pub const SIDECAR_EVENT_NAME: &str = "sidecar";

pub const BACKOFF_INITIAL_SECS: u64 = 1;
pub const BACKOFF_MAX_SECS: u64 = 30;

/// Longest sidecar stdout line kept; longer lines are dropped with a warning.
pub const MAX_LINE_BYTES: usize = 1024 * 1024;
/// How long Quit waits for the engine (and its Chrome) to exit before killing it.
pub const QUIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Longest engine stderr line shown to the user when the engine stops.
pub const MAX_STDERR_CHARS: usize = 300;

/// Tells the windows that the engine could not start or stopped by itself, and why.
pub fn engine_failed(detail: &str) -> SidecarEvent {
    SidecarEvent(serde_json::json!({ "t": "error", "error": "engine_failed", "detail": detail }))
}

/// Why the engine stopped: its exit code or signal, then the last line it wrote to stderr.
pub fn exit_detail(code: Option<i32>, signal: Option<i32>, last_stderr: &str) -> String {
    let how = match (code, signal) {
        (Some(code), _) => format!("exit code {code}"),
        (None, Some(signal)) => format!("killed by signal {signal}"),
        (None, None) => "stopped unexpectedly".to_string(),
    };
    if last_stderr.is_empty() {
        how
    } else {
        format!("{how}: {last_stderr}")
    }
}

/// Keeps the last non-empty stderr line, capped at `MAX_STDERR_CHARS`.
pub fn remember_stderr(last: &mut String, chunk: &[u8]) {
    let text = String::from_utf8_lossy(chunk);
    if let Some(line) = text.lines().map(str::trim).rfind(|l| !l.is_empty()) {
        *last = line.chars().take(MAX_STDERR_CHARS).collect();
    }
}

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

/// The `start` command, built only in Rust from the keychain, the device list and the saved settings.
pub fn build_start_command(
    secrets: &StoredSidecarSecrets,
    profiles_dir: &str,
    downloads_dir: &str,
    settings: &HostSettings,
    devices: Vec<serde_json::Value>,
) -> serde_json::Value {
    serde_json::json!({
        "t": "start",
        "relayUrl": secrets.relay_url,
        "desktopToken": secrets.desktop_token,
        "privateKeyJwk": secrets.private_key_jwk,
        "profilesDir": profiles_dir,
        "downloadsDir": downloads_dir,
        "allowPrivate": settings.allow_private,
        "askEveryConnect": settings.ask_every_connect,
        "allowedKeys": settings.allowed_keys,
        "devices": devices,
        "onlyKeyed": settings.only_keyed,
    })
}

/// Which app->sidecar messages each window may send. `start` and `quit` never come
/// from the webview: Rust owns the engine's credentials and lifecycle.
pub fn allowed_for_window(label: &str, t: &str) -> bool {
    match label {
        MAIN_WINDOW_LABEL => matches!(
            t,
            "settings"
                | "stop_agent"
                | "open_agent_browser"
                | "profile_list"
                | "profile_create"
                | "profile_rename"
                | "profile_wipe"
                | "profile_delete"
                | "profile_sites"
                | "profile_clear_site"
        ),
        APPROVE_WINDOW_LABEL => t == "approve",
        NEEDS_YOU_WINDOW_LABEL => t == "needs_you_answer",
        _ => false,
    }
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

    pub fn is_computer_use(&self) -> bool {
        self.event_type().is_some_and(|t| t.starts_with("cu_"))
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

    /// The `{ keyId, profileId }` pair of an `always_allowed` event.
    pub fn always_allowed_pair(&self) -> Option<AllowedKey> {
        if self.event_type() != Some("always_allowed") {
            return None;
        }
        let key_id = self.0.get("keyId")?.as_str()?;
        let profile_id = self.0.get("profileId")?.as_str()?;
        (!key_id.is_empty() && !profile_id.is_empty()).then(|| AllowedKey {
            key_id: key_id.to_string(),
            profile_id: profile_id.to_string(),
        })
    }

    /// The device of a `device_used` event, and when it was used.
    pub fn device_used(&self) -> Option<(&str, u64)> {
        if self.event_type() != Some("device_used") {
            return None;
        }
        Some((self.0.get("id")?.as_str()?, self.0.get("at")?.as_u64()?))
    }
}

/// Incremental JSON-lines parser that buffers raw bytes so multi-byte UTF-8
/// characters and partial JSON frames split across arbitrary chunk boundaries
/// decode cleanly. Lines longer than `max_line` bytes are dropped (one `Err` each).
pub struct JsonLineParser {
    buf: Vec<u8>,
    skipping: bool,
    max_line: usize,
}

impl Default for JsonLineParser {
    fn default() -> Self {
        Self::with_max_line(MAX_LINE_BYTES)
    }
}

const OVERSIZED_LINE: &str = "sidecar output line too long; dropped";

impl JsonLineParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_max_line(max_line: usize) -> Self {
        Self {
            buf: Vec::new(),
            skipping: false,
            max_line,
        }
    }

    pub fn push(&mut self, chunk: &str) -> Vec<Result<SidecarEvent, String>> {
        self.push_bytes(chunk.as_bytes())
    }

    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<Result<SidecarEvent, String>> {
        let mut events = Vec::new();
        let mut rest = chunk;
        while !rest.is_empty() {
            match rest.iter().position(|&b| b == b'\n') {
                Some(idx) => {
                    let line = &rest[..idx];
                    rest = &rest[idx + 1..];
                    if self.skipping {
                        self.skipping = false;
                        continue;
                    }
                    if self.buf.len() + line.len() > self.max_line {
                        self.buf.clear();
                        events.push(Err(OVERSIZED_LINE.to_string()));
                        continue;
                    }
                    self.buf.extend_from_slice(line);
                    let line = std::mem::take(&mut self.buf);
                    let decoded = String::from_utf8_lossy(&line);
                    let trimmed = decoded.trim();
                    if !trimmed.is_empty() {
                        events.push(parse_line(trimmed));
                    }
                }
                None => {
                    if !self.skipping {
                        if self.buf.len() + rest.len() > self.max_line {
                            self.buf.clear();
                            self.skipping = true;
                            events.push(Err(OVERSIZED_LINE.to_string()));
                        } else {
                            self.buf.extend_from_slice(rest);
                        }
                    }
                    rest = &[];
                }
            }
        }
        events
    }

    pub fn flush(&mut self) -> Option<Result<SidecarEvent, String>> {
        let remaining = std::mem::take(&mut self.buf);
        if std::mem::take(&mut self.skipping) {
            return None;
        }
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

/// The engine's latest `profiles` and `status` reports, and why it is not running if it failed since. The engine starts with the app and can report before the
/// webview listens; the window reads these with `sidecar_snapshot` once it does, so nothing it needs is lost.
#[derive(Default)]
pub struct LastReports(Mutex<Vec<serde_json::Value>>);

impl LastReports {
    const KEPT: [&'static str; 2] = ["profiles", "status"];

    pub fn record(&self, ev: &SidecarEvent) {
        let Some(t) = ev.event_type() else { return };
        let failed = |e: &serde_json::Value| {
            e.get("error").and_then(|v| v.as_str()) == Some("engine_failed")
        };
        if !Self::KEPT.contains(&t) && !failed(&ev.0) {
            return;
        }
        if let Ok(mut kept) = self.0.lock() {
            // Any report from the engine means it is running again.
            kept.retain(|e| e.get("t").and_then(|v| v.as_str()) != Some(t) && !failed(e));
            kept.push(ev.0.clone());
        }
    }

    pub fn list(&self) -> Vec<serde_json::Value> {
        self.0.lock().map(|k| k.clone()).unwrap_or_default()
    }

    /// The device whose agent uses the browser now.
    pub fn browser_device(&self) -> Option<String> {
        let device = |e: serde_json::Value| Some(e["agent"]["deviceId"].as_str()?.to_string());
        self.agent_connected()
            .then(|| self.list().into_iter().find_map(device))
            .flatten()
    }

    pub fn agent_connected(&self) -> bool {
        self.list().iter().any(|e| {
            e.get("t").and_then(|v| v.as_str()) == Some("status")
                && matches!(
                    e.get("state").and_then(|v| v.as_str()),
                    Some("agent" | "needs_you")
                )
        })
    }
}

#[derive(Default)]
struct Inner {
    child: Mutex<Option<CommandChild>>,
    /// Held from reading devices and settings until the engine has them, so that it never gets an older version last.
    telling: Mutex<()>,
    keepawake: KeepAwakeController,
    stopping: AtomicBool,
    /// True while the spawn loop runs.
    looping: AtomicBool,
    /// Set while the app itself is stopping the engine, so that exit is not reported as a failure.
    expected_exit: AtomicBool,
    last: LastReports,
}

impl Inner {
    fn telling(&self) -> MutexGuard<'_, ()> {
        self.telling.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, cmd: &serde_json::Value) -> Result<(), String> {
        let line = encode_json_line(cmd)?;
        let mut guard = self
            .child
            .lock()
            .map_err(|_| "sidecar lock poisoned".to_string())?;
        let child = guard
            .as_mut()
            .ok_or_else(|| "sidecar process is not running".to_string())?;
        child
            .write(line.as_bytes())
            .map_err(|e| format!("failed to write to sidecar stdin: {e}"))
    }

    fn is_running(&self) -> bool {
        self.child.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    /// Sends `quit`, waits up to `timeout` for the engine to exit, then kills it.
    /// With `stop_loop` the engine is not restarted afterwards.
    fn stop_child(&self, timeout: Duration, stop_loop: bool) {
        if stop_loop {
            self.stopping.store(true, Ordering::SeqCst);
        }
        if self.is_running() {
            self.expected_exit.store(true, Ordering::SeqCst);
        }
        let _ = self.write(&serde_json::json!({ "t": "quit" }));
        let deadline = Instant::now() + timeout;
        while self.is_running() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Ok(mut slot) = self.child.lock() {
            if let Some(child) = slot.take() {
                let _ = child.kill();
            }
        }
        if stop_loop {
            self.keepawake.set_active(false);
        }
    }
}

type Work = Box<dyn FnOnce() + Send>;

/// Does work away from the caller's thread, in the order in which it was given.
struct InOrder(mpsc::Sender<Work>);

impl Default for InOrder {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel::<Work>();
        std::thread::spawn(move || {
            for work in rx {
                // One that fails must not end the ones after it.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            }
        });
        Self(tx)
    }
}

impl InOrder {
    fn run(&self, work: impl FnOnce() + Send + 'static) {
        let _ = self.0.send(Box::new(work));
    }
}

#[derive(Default)]
pub struct SidecarManager {
    inner: Arc<Inner>,
    /// `settings` messages: these can wait for the secure store or for a change that is being saved.
    settings_work: InOrder,
}

impl SidecarManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn send(&self, cmd: serde_json::Value) -> Result<(), String> {
        self.inner.write(&cmd)
    }

    /// Sends what `commands` makes of the devices and settings as they are when it is this call's turn.
    pub fn send_latest(
        &self,
        commands: impl FnOnce() -> Vec<serde_json::Value>,
    ) -> Result<(), String> {
        let _telling = self.inner.telling();
        commands().iter().try_for_each(|cmd| self.inner.write(cmd))
    }

    /// (Re)sends `start` and `settings` built from the keychain and the saved settings.
    /// If the engine is not running, the spawn loop sends them when it starts.
    pub fn snapshot(&self) -> Vec<serde_json::Value> {
        self.inner.last.list()
    }

    pub fn start_session<R: Runtime>(&self, app: &AppHandle<R>) {
        let _ = self.send_latest(|| boot_commands(app));
    }

    /// Restarts the engine (e.g. after sign-out) so it drops its credentials.
    pub fn restart_engine(&self) {
        let inner = Arc::clone(&self.inner);
        std::thread::spawn(move || inner.stop_child(QUIT_TIMEOUT, false));
    }

    /// Asks the engine to quit, waits up to `timeout`, then kills it. Blocks.
    pub fn quit_and_wait(&self, timeout: Duration) {
        self.inner.stop_child(timeout, true);
    }

    pub fn agent_connected(&self) -> bool {
        self.inner.last.agent_connected()
    }

    pub fn browser_device(&self) -> Option<String> {
        self.inner.last.browser_device()
    }

    /// Starts the engine again after `quit_and_wait`, when the app keeps running after all. Blocks briefly.
    pub fn resume<R: Runtime>(&self, app: AppHandle<R>) {
        let deadline = Instant::now() + QUIT_TIMEOUT;
        while self.inner.looping.load(Ordering::SeqCst) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.inner.stopping.store(false, Ordering::SeqCst);
        self.inner.expected_exit.store(false, Ordering::SeqCst);
        self.spawn_loop(app);
    }

    pub fn spawn_loop<R: Runtime>(&self, app: AppHandle<R>) {
        let inner = Arc::clone(&self.inner);
        inner.looping.store(true, Ordering::SeqCst);

        tauri::async_runtime::spawn(async move {
            let mut attempt: u32 = 0;

            loop {
                if inner.stopping.load(Ordering::SeqCst) {
                    break;
                }

                let spec = build_spawn_spec();
                let spawned = app
                    .shell()
                    .sidecar(&spec.program)
                    .map_err(|e| format!("failed to locate sidecar: {e}"))
                    .and_then(|cmd| {
                        cmd.args(&spec.args)
                            .spawn()
                            .map_err(|e| format!("failed to spawn sidecar: {e}"))
                    });
                let (mut rx, mut child) = match spawned {
                    Ok(pair) => pair,
                    Err(detail) => {
                        report(&app, &inner, &engine_failed(&detail));
                        tokio::time::sleep(restart_backoff(attempt)).await;
                        attempt = attempt.saturating_add(1);
                        continue;
                    }
                };

                // Bootstrap from the keychain and the saved settings when signed in.
                {
                    // A change made meanwhile waits until this engine can be told.
                    let _telling = inner.telling();
                    for cmd in boot_commands(&app) {
                        if let Ok(line) = encode_json_line(&cmd) {
                            let _ = child.write(line.as_bytes());
                        }
                    }

                    if let Ok(mut slot) = inner.child.lock() {
                        *slot = Some(child);
                    }
                }

                let mut parser = JsonLineParser::new();
                let mut last_stderr = String::new();
                let mut exit = (None, None);

                while let Some(event) = rx.recv().await {
                    match event {
                        CommandEvent::Stdout(bytes) => {
                            for parsed in parser.push_bytes(&bytes) {
                                match parsed {
                                    Ok(ev) => {
                                        if ev.should_reset_backoff() {
                                            attempt = 0;
                                        }
                                        handle_event(&app, &inner, &ev);
                                    }
                                    Err(warning) => eprintln!("unstuck-desktop: {warning}"),
                                }
                            }
                        }
                        CommandEvent::Stderr(bytes) => remember_stderr(&mut last_stderr, &bytes),
                        CommandEvent::Terminated(payload) => {
                            exit = (payload.code, payload.signal);
                            if let Some(Ok(ev)) = parser.flush() {
                                handle_event(&app, &inner, &ev);
                            }
                            break;
                        }
                        _ => {}
                    }
                }

                if let Ok(mut slot) = inner.child.lock() {
                    *slot = None;
                }
                inner.keepawake.set_active(false);
                cu_link::sessions_lost(&app);
                report(
                    &app,
                    &inner,
                    &SidecarEvent(serde_json::json!({ "t": "status", "state": "offline" })),
                );
                if !inner.expected_exit.swap(false, Ordering::SeqCst) {
                    let detail = exit_detail(exit.0, exit.1, &last_stderr);
                    report(&app, &inner, &engine_failed(&detail));
                }

                if inner.stopping.load(Ordering::SeqCst) {
                    break;
                }

                tokio::time::sleep(restart_backoff(attempt)).await;
                attempt = attempt.saturating_add(1);
            }
            inner.looping.store(false, Ordering::SeqCst);
        });
    }
}

/// Sends the windows an event about the engine process itself, and keeps it for windows that open later.
fn report<R: Runtime>(app: &AppHandle<R>, inner: &Inner, ev: &SidecarEvent) {
    record(app, inner, ev);
    if let Some(prompts) = app.try_state::<AuxiliaryPromptState>() {
        keep_prompt(&prompts, ev);
    }
    let _ = app.emit(SIDECAR_EVENT_NAME, &ev.0);
}

fn record<R: Runtime>(app: &AppHandle<R>, inner: &Inner, ev: &SidecarEvent) {
    let before = inner.last.browser_device();
    inner.last.record(ev);
    if inner.last.browser_device() != before {
        let _ = app.emit(DEVICES_CHANGED, ());
    }
}

/// Keeps the open prompt for the window that shows it. An approval ends with its engine too.
fn keep_prompt(prompts: &AuxiliaryPromptState, ev: &SidecarEvent) {
    match ev.event_type() {
        Some("approve_request") => prompts.set(APPROVE_WINDOW_LABEL, Some(ev.0.clone())),
        Some("approval_closed") => prompts.clear(APPROVE_WINDOW_LABEL),
        Some("status") if ev.0["state"] == "offline" => prompts.clear(APPROVE_WINDOW_LABEL),
        Some("needs_you") => prompts.set(NEEDS_YOU_WINDOW_LABEL, Some(ev.0.clone())),
        _ => {}
    }
}

/// Side effects Rust applies itself before forwarding an event to the webview: sleep
/// prevention, prompts for the approve / needs-you windows (so their content comes from
/// the engine, not from another window) and always-allowed pairs.
fn handle_event<R: Runtime>(app: &AppHandle<R>, inner: &Inner, ev: &SidecarEvent) {
    // These hold what other devices send. No window gets them.
    if ev.is_computer_use() {
        return cu_link::sidecar_said(app, &ev.0);
    }
    record(app, inner, ev);
    if let Some(active) = ev.should_keep_awake() {
        inner.keepawake.set_active(active);
    }
    if let Some(prompts) = app.try_state::<AuxiliaryPromptState>() {
        keep_prompt(&prompts, ev);
    }
    if let (Some(pair), Some(settings)) =
        (ev.always_allowed_pair(), app.try_state::<SettingsStore>())
    {
        // The device may have been removed since the person answered.
        if !is_for_a_removed_device(app, &pair) {
            settings.allow(pair);
        }
    }
    if let (Some((id, at)), Some(devices)) = (ev.device_used(), app.try_state::<DevicesState>()) {
        devices.mark_used(id, at);
        let _ = app.emit(DEVICES_CHANGED, ());
    }
    let _ = app.emit(SIDECAR_EVENT_NAME, &ev.0);
}

fn is_for_a_removed_device<R: Runtime>(app: &AppHandle<R>, pair: &AllowedKey) -> bool {
    pair.device_id()
        .is_some_and(|id| app.state::<DevicesState>().is_gone(id))
}

/// `start` then `settings`, or nothing when not signed in.
fn boot_commands<R: Runtime>(app: &AppHandle<R>) -> Vec<serde_json::Value> {
    let Some(secrets_state) = app.try_state::<SecretsState>() else {
        return vec![];
    };
    let Ok(Some(secrets)) = secrets_state.load_start_secrets() else {
        return vec![];
    };
    let Ok(app_data) = app.path().app_data_dir() else {
        return vec![];
    };
    let settings = app
        .try_state::<SettingsStore>()
        .map(|s| s.get())
        .unwrap_or_default();
    let devices = app
        .try_state::<DevicesState>()
        .map(|d| d.for_engine())
        .unwrap_or_default();
    let profiles_dir = app_data.join("profiles");
    let downloads_dir = agent_downloads_dir(&app_data);

    vec![
        build_start_command(
            &secrets,
            &profiles_dir.to_string_lossy(),
            &downloads_dir.to_string_lossy(),
            &settings,
            devices,
        ),
        settings.to_command(),
    ]
}

/// Runs on the main thread, which is what keeps messages in order.
#[tauri::command]
pub fn sidecar_send<R: Runtime>(
    app: AppHandle<R>,
    window: tauri::Window<R>,
    state: State<'_, SidecarManager>,
    cmd: serde_json::Value,
) -> Result<(), String> {
    let t = cmd
        .get("t")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing message type".to_string())?;
    if !allowed_for_window(window.label(), t) {
        return Err(format!("message '{t}' is not allowed from this window"));
    }
    if t == "settings" {
        let next = HostSettings::from_command(&cmd)?;
        state
            .settings_work
            .run(move || apply_window_settings(&app, next));
        return Ok(());
    }
    state.send(cmd)
}

/// An engine that is not running gets the settings when it starts.
fn apply_window_settings<R: Runtime>(app: &AppHandle<R>, mut next: HostSettings) {
    // The window has its own copy, which can still hold pairs of a device that was removed.
    next.allowed_keys
        .retain(|pair| !is_for_a_removed_device(app, pair));
    let settings = app.state::<SettingsStore>();
    settings.set_from_window(next);
    let _ = app
        .state::<SidecarManager>()
        .send_latest(|| vec![settings.get().to_command()]);
}

/// Where pages an agent downloads are saved: the app's own folder, never the user's Downloads, so a remote agent
/// can't drop files where the person opens them.
pub fn agent_downloads_dir(app_data: &std::path::Path) -> std::path::PathBuf {
    app_data.join("downloads")
}

/// The engine's latest profiles and status, for a window that started listening after they were sent.
#[tauri::command]
pub fn sidecar_snapshot(sidecar: tauri::State<'_, SidecarManager>) -> Vec<serde_json::Value> {
    sidecar.snapshot()
}

#[cfg(test)]
mod tests {
    #[test]
    fn last_reports_keep_the_latest_profiles_and_status_only() {
        let last = LastReports::default();
        let ev = |v: serde_json::Value| SidecarEvent(v);
        last.record(&ev(
            serde_json::json!({ "t": "status", "state": "offline" }),
        ));
        last.record(&ev(serde_json::json!({ "t": "profiles", "profiles": [] })));
        last.record(&ev(
            serde_json::json!({ "t": "activity", "at": 1, "text": "x" }),
        ));
        last.record(&ev(serde_json::json!({ "t": "status", "state": "ready" })));
        let kept = last.list();
        assert_eq!(kept.len(), 2);
        assert!(kept.contains(&serde_json::json!({ "t": "status", "state": "ready" })));
        assert!(kept.contains(&serde_json::json!({ "t": "profiles", "profiles": [] })));
    }

    #[test]
    fn no_window_gets_or_sends_a_computer_use_line() {
        let last = LastReports::default();
        for t in ["cu_open", "cu_in", "cu_close", "cu_later"] {
            let ev = SidecarEvent(serde_json::json!({ "t": t, "sessionId": "s", "m": {} }));
            assert!(ev.is_computer_use());
            last.record(&ev);
        }
        assert!(last.list().is_empty());
        for t in ["status", "needs_you", "device_used"] {
            assert!(!SidecarEvent(serde_json::json!({ "t": t })).is_computer_use());
        }
        for label in [
            "main",
            "approve",
            "needs-you",
            "viewer",
            "cu-approve",
            "cu-needs-you",
        ] {
            for t in ["cu_out", "cu_end", "cu_open", "cu_in", "cu_close"] {
                assert!(!allowed_for_window(label, t), "{t} from {label}");
            }
        }
    }

    #[test]
    fn engine_failure_is_kept_for_late_windows_until_the_engine_reports() {
        let last = LastReports::default();
        last.record(&SidecarEvent(
            serde_json::json!({ "t": "status", "state": "offline" }),
        ));
        last.record(&engine_failed("no such file"));
        last.record(&engine_failed("exit code 1"));
        // Other errors (a lost relay connection, a profile problem) are not kept.
        last.record(&SidecarEvent(
            serde_json::json!({ "t": "error", "error": "profile_error" }),
        ));
        let failed =
            serde_json::json!({ "t": "error", "error": "engine_failed", "detail": "exit code 1" });
        assert_eq!(last.list().len(), 2);
        // After the status, so replaying the list in order leaves the failure showing.
        assert_eq!(last.list().last(), Some(&failed));

        last.record(&SidecarEvent(
            serde_json::json!({ "t": "profiles", "profiles": [] }),
        ));
        assert!(!last.list().contains(&failed));
    }

    #[test]
    fn exit_detail_names_the_code_or_signal_and_the_last_stderr_line() {
        assert_eq!(exit_detail(Some(1), None, ""), "exit code 1");
        assert_eq!(exit_detail(None, Some(9), ""), "killed by signal 9");
        assert_eq!(exit_detail(None, None, ""), "stopped unexpectedly");
        assert_eq!(
            exit_detail(Some(134), None, "Library not loaded"),
            "exit code 134: Library not loaded"
        );
    }

    #[test]
    fn last_stderr_line_is_trimmed_and_capped() {
        let mut last = String::new();
        remember_stderr(&mut last, b"first\n");
        remember_stderr(&mut last, b"  \n");
        assert_eq!(last, "first");
        remember_stderr(&mut last, b"second\r\nthird\r\n");
        assert_eq!(last, "third");
        remember_stderr(&mut last, "\u{e9}".repeat(1000).as_bytes());
        assert_eq!(last.chars().count(), MAX_STDERR_CHARS);
    }

    #[test]
    fn stopping_with_no_engine_running_does_not_hide_a_later_crash() {
        let inner = Inner::default();
        inner.stop_child(Duration::ZERO, false);
        assert!(!inner.expected_exit.load(Ordering::SeqCst));
    }

    #[test]
    fn agent_downloads_stay_in_the_app_folder() {
        let app_data = std::path::Path::new("/data/sh.unstuck.desktop");
        assert_eq!(
            super::agent_downloads_dir(app_data),
            app_data.join("downloads")
        );
    }

    use super::*;
    use crate::test_app::{until, TestApp};
    use tauri::Listener;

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
        assert!(
            !spec.program.contains('/') && !spec.program.contains('\\'),
            "sidecar program must be a bare filename alongside the main binary"
        );
        assert_eq!(spec.args, vec!["desktop-host"]);

        let joined_args = spec.args.join(" ");
        assert!(!joined_args.contains(&secrets.desktop_token));
        assert!(!joined_args.contains(&secrets.relay_url));
        assert!(!joined_args.contains("super_secret_private_key_material"));
        assert!(!joined_args.contains("session_secret_xyz"));

        // Secrets are only serialized into the stdin `start` command.
        let settings = HostSettings {
            allow_private: true,
            ask_every_connect: false,
            allowed_keys: vec![AllowedKey {
                key_id: "key_1".into(),
                profile_id: "prof_1".into(),
            }],
            only_keyed: false,
        };
        let start_cmd = build_start_command(
            &secrets,
            "/tmp/profiles",
            "/tmp/downloads",
            &settings,
            vec![],
        );
        assert_eq!(start_cmd["allowPrivate"], true);
        assert_eq!(start_cmd["askEveryConnect"], false);
        assert_eq!(
            start_cmd["allowedKeys"],
            serde_json::json!([{ "keyId": "key_1", "profileId": "prof_1" }])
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

    #[test]
    fn sidecar_send_whitelists_message_types_per_window() {
        for t in [
            "settings",
            "stop_agent",
            "open_agent_browser",
            "profile_list",
            "profile_create",
            "profile_rename",
            "profile_wipe",
            "profile_delete",
            "profile_sites",
            "profile_clear_site",
        ] {
            assert!(allowed_for_window("main", t), "{t}");
            assert!(!allowed_for_window("approve", t), "{t}");
            assert!(!allowed_for_window("needs-you", t), "{t}");
        }
        assert!(allowed_for_window("approve", "approve"));
        assert!(!allowed_for_window("main", "approve"));
        assert!(allowed_for_window("needs-you", "needs_you_answer"));
        assert!(!allowed_for_window("main", "needs_you_answer"));
        for label in ["main", "approve", "needs-you", "viewer", "other"] {
            assert!(!allowed_for_window(label, "start"));
            assert!(!allowed_for_window(label, "quit"));
        }
        assert!(!allowed_for_window("viewer", "approve"));
    }

    #[test]
    fn json_line_parser_drops_oversized_lines() {
        let mut parser = JsonLineParser::with_max_line(32);
        let long = format!("{{\"t\":\"activity\",\"text\":\"{}\"}}", "x".repeat(64));
        // Oversized line split over several chunks: one warning, then recovery.
        let mut out = parser.push(&long[..20]);
        out.extend(parser.push(&long[20..]));
        assert_eq!(out.len(), 1);
        assert!(out[0].is_err());
        assert!(parser.push(&long[..5]).is_empty());
        let out = parser.push("\n{\"t\":\"status\",\"state\":\"ready\"}\n");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].as_ref().unwrap().status_state(), Some("ready"));

        // Oversized line that arrives with its newline in one chunk.
        let out = parser.push(&format!("{long}\n{{\"t\":\"x\"}}\n"));
        assert_eq!(out.len(), 2);
        assert!(out[0].is_err());
        assert_eq!(out[1].as_ref().unwrap().event_type(), Some("x"));

        // A partial oversized line at exit is not flushed.
        let _ = parser.push(&long);
        assert!(parser.flush().is_none());
        assert_eq!(MAX_LINE_BYTES, 1024 * 1024);
    }

    #[test]
    fn always_allowed_pair_reads_key_and_profile_ids() {
        let ev = SidecarEvent(
            serde_json::json!({ "t": "always_allowed", "keyId": "k", "keyHint": "ab12", "keyName": "Claude", "profileId": "p", "profileName": "Work" }),
        );
        assert_eq!(
            ev.always_allowed_pair(),
            Some(AllowedKey {
                key_id: "k".into(),
                profile_id: "p".into()
            })
        );
        let old = SidecarEvent(serde_json::json!({ "t": "always_allowed", "keyHint": "ab12" }));
        assert_eq!(old.always_allowed_pair(), None);
        let other =
            SidecarEvent(serde_json::json!({ "t": "status", "keyId": "k", "profileId": "p" }));
        assert_eq!(other.always_allowed_pair(), None);
    }

    #[test]
    fn knows_when_an_agent_is_connected() {
        let last = LastReports::default();
        assert!(!last.agent_connected());
        for (state, connected) in [
            ("ready", false),
            ("agent", true),
            ("needs_you", true),
            ("offline", false),
        ] {
            last.record(&SidecarEvent(
                serde_json::json!({ "t": "status", "state": state }),
            ));
            assert_eq!(last.agent_connected(), connected, "{state}");
        }
    }

    #[test]
    fn knows_whose_agent_uses_the_browser() {
        let last = LastReports::default();
        let say = |state: &str, agent: serde_json::Value| {
            last.record(&SidecarEvent(
                serde_json::json!({ "t": "status", "state": state, "agent": agent }),
            ));
            last.browser_device()
        };
        let keyed = serde_json::json!({ "keyName": "x", "keyed": true, "deviceId": "ab2c3d4e" });
        assert_eq!(say("agent", keyed.clone()).as_deref(), Some("ab2c3d4e"));
        assert_eq!(say("needs_you", keyed).as_deref(), Some("ab2c3d4e"));
        let unkeyed = serde_json::json!({ "keyName": "x", "keyed": false });
        assert_eq!(say("agent", unkeyed), None);
        assert_eq!(say("ready", serde_json::Value::Null), None);
    }

    #[test]
    fn the_start_message_carries_devices_and_only_keyed() {
        let secrets = StoredSidecarSecrets {
            relay_url: "wss://relay".into(),
            desktop_token: "t".into(),
            private_key_jwk: serde_json::json!({}),
            mode: "cloud".into(),
            user_session_token: None,
        };
        let devices =
            vec![serde_json::json!({ "id": "ab2c3d4e", "name": "A", "kind": "agent", "key": "k" })];
        let start = |only_keyed| {
            let settings = HostSettings {
                only_keyed,
                ..HostSettings::default()
            };
            build_start_command(&secrets, "/p", "/d", &settings, devices.clone())
        };
        assert_eq!(start(true)["devices"], serde_json::json!(devices));
        assert_eq!(start(true)["onlyKeyed"], true);
        assert_eq!(start(false)["onlyKeyed"], false);
    }

    #[test]
    fn device_used_reads_the_id_and_the_time() {
        let used = |v| {
            SidecarEvent(v)
                .device_used()
                .map(|(id, at)| (id.to_string(), at))
        };
        assert_eq!(
            used(serde_json::json!({ "t": "device_used", "id": "ab2c3d4e", "at": 5 })),
            Some(("ab2c3d4e".to_string(), 5))
        );
        assert_eq!(
            used(serde_json::json!({ "t": "device_used", "id": "ab2c3d4e" })),
            None
        );
        assert_eq!(
            used(serde_json::json!({ "t": "status", "id": "ab2c3d4e", "at": 5 })),
            None
        );
    }

    #[test]
    fn windows_cannot_send_the_device_list() {
        for window in [
            MAIN_WINDOW_LABEL,
            APPROVE_WINDOW_LABEL,
            NEEDS_YOU_WINDOW_LABEL,
        ] {
            assert!(!allowed_for_window(window, "devices"));
        }
    }
    #[test]
    fn work_in_order_leaves_the_caller_and_keeps_its_order() {
        let in_order = InOrder::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        // The first one is slow: the caller goes on, and the others wait for it.
        let first = tx.clone();
        in_order.run(move || {
            wait.recv().unwrap();
            first.send((0, std::thread::current().id())).unwrap();
        });
        in_order.run(|| panic!("one that fails does not end the others"));
        for i in 1..50 {
            let tx = tx.clone();
            in_order.run(move || tx.send((i, std::thread::current().id())).unwrap());
        }
        assert!(rx.try_recv().is_err());
        go.send(()).unwrap();
        for i in 0..50 {
            let (n, thread) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(n, i);
            assert_ne!(thread, std::thread::current().id());
        }
    }

    #[test]
    fn an_approval_is_kept_until_the_engine_closes_it_or_is_gone() {
        let prompts = AuxiliaryPromptState::default();
        let say = |v| keep_prompt(&prompts, &SidecarEvent(v));
        let ask = || say(serde_json::json!({ "t": "approve_request", "sessionId": "s1" }));
        let kept = || prompts.get(APPROVE_WINDOW_LABEL).is_some();

        ask();
        say(serde_json::json!({ "t": "status", "state": "ready" }));
        assert!(kept());
        say(serde_json::json!({ "t": "approval_closed", "sessionId": "s1" }));
        assert!(!kept());
        ask();
        say(serde_json::json!({ "t": "status", "state": "offline" }));
        assert!(!kept());
        say(serde_json::json!({ "t": "needs_you", "site": "x.com", "kind": "2fa" }));
        assert!(prompts.get(NEEDS_YOU_WINDOW_LABEL).is_some());
    }

    fn pair(device: &str) -> serde_json::Value {
        serde_json::json!({ "keyId": device, "profileId": "p" })
    }

    #[test]
    fn an_answer_for_a_removed_device_is_not_kept() {
        let app = TestApp::new("allowed");
        let inner = Inner::default();
        let allowed = |key: &str| {
            let mut ev = pair(key);
            ev["t"] = "always_allowed".into();
            handle_event(&app, &inner, &SidecarEvent(ev));
        };
        let kept = || app.state::<SettingsStore>().get().allowed_keys;
        allowed("device:abcdefgh");
        assert!(kept().is_empty());
        allowed("key-1");
        assert_eq!(kept().len(), 1);
        // The window's own copy can still have the removed one.
        let cmd = serde_json::json!({ "t": "settings", "allowPrivate": true, "askEveryConnect": false,
            "allowedKeys": [pair("device:abcdefgh"), pair("key-2")] });
        apply_window_settings(&app, HostSettings::from_command(&cmd).unwrap());
        let ids: Vec<_> = kept().into_iter().map(|k| k.key_id).collect();
        assert_eq!(ids, ["key-2"]);
        assert!(app.state::<SettingsStore>().get().allow_private);
    }

    #[test]
    fn a_question_is_kept_for_its_window_until_the_engine_is_gone() {
        let app = TestApp::new("question");
        let inner = Inner::default();
        let (tell, told) = std::sync::mpsc::channel();
        app.listen_any(SIDECAR_EVENT_NAME, move |ev| {
            tell.send(ev.payload().to_string()).unwrap();
        });
        let ask = serde_json::json!({ "t": "approve_request", "id": "1" });
        handle_event(&app, &inner, &SidecarEvent(ask.clone()));
        let shown = || {
            app.state::<AuxiliaryPromptState>()
                .get(APPROVE_WINDOW_LABEL)
        };
        assert_eq!(shown(), Some(ask.clone()));
        // What other devices send to computer use is for no window.
        let secret = serde_json::json!({ "t": "cu_close", "sessionId": "s" });
        handle_event(&app, &inner, &SidecarEvent(secret));
        let offline = serde_json::json!({ "t": "status", "state": "offline" });
        report(&app, &inner, &SidecarEvent(offline.clone()));
        assert_eq!(shown(), None);
        assert_eq!(
            told.try_iter().collect::<Vec<_>>(),
            [ask.to_string(), offline.to_string()]
        );
    }

    #[test]
    fn the_list_of_devices_is_told_when_the_browser_changes_hands() {
        let app = TestApp::new("hands");
        let inner = Inner::default();
        let (tell, told) = std::sync::mpsc::channel();
        app.listen_any(DEVICES_CHANGED, move |_| tell.send(()).unwrap());
        let mut status = serde_json::json!({ "t": "status", "state": "agent", "agent": { "deviceId": "abcdefgh" } });
        let mut told_after = |state: &str| {
            status["state"] = state.into();
            record(&app, &inner, &SidecarEvent(status.clone()));
            told.try_iter().count()
        };
        assert_eq!(told_after("agent"), 1);
        assert_eq!(told_after("needs_you"), 0);
        assert_eq!(told_after("ready"), 1);
    }

    #[test]
    fn a_window_sends_the_engine_only_what_it_may() {
        let app = TestApp::new("sidecar");
        let (main, viewer) = (app.window("main"), app.window("viewer"));
        let send = |window: &tauri::Window<_>, cmd: serde_json::Value| {
            sidecar_send(app.clone(), window.clone(), app.state(), cmd)
        };
        let stop = || serde_json::json!({ "t": "stop_agent" });
        let error = send(&viewer, stop()).unwrap_err();
        assert_eq!(
            error,
            "message 'stop_agent' is not allowed from this window"
        );
        assert!(send(&main, serde_json::json!({ "t": "start" })).is_err());
        assert!(send(&main, serde_json::json!({})).is_err());
        assert!(send(&main, serde_json::json!({ "t": "settings" })).is_err());
        assert_eq!(
            send(&main, stop()),
            Err("sidecar process is not running".into())
        );
        // These are kept for the engine's start.
        let settings = serde_json::json!({ "t": "settings", "allowPrivate": true,
            "askEveryConnect": true, "allowedKeys": [] });
        send(&main, settings).unwrap();
        until("they are kept", || {
            app.state::<SettingsStore>().get().allow_private
        });
        assert!(sidecar_snapshot(app.state()).is_empty());
    }

    #[test]
    fn the_engine_gets_its_folders_and_the_switches_only_when_signed_in() {
        assert!(boot_commands(&*TestApp::new("signed-out")).is_empty());
        let app = TestApp::with_secrets("signed-in", crate::secrets::tests::signed_in());
        app.state::<SettingsStore>().set_only_keyed(true).unwrap();
        let commands = boot_commands(&app);
        let types: Vec<_> = commands.iter().map(|c| c["t"].clone()).collect();
        assert_eq!(types, ["start", "settings"]);
        let start = &commands[0];
        assert_eq!(start["relayUrl"], "wss://relay.example.com");
        assert_eq!(start["onlyKeyed"], true);
        let folder = |name: &str| app.data_dir.join(name).to_string_lossy().into_owned();
        assert_eq!(start["profilesDir"], folder("profiles"));
        assert_eq!(start["downloadsDir"], folder("downloads"));
    }
}
