use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::Value;
use tauri::{
    AppHandle, Emitter, Manager, Runtime, State, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

use crate::computer_use::CU_EVENT_NAME;

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const APPROVE_WINDOW_LABEL: &str = "approve";
pub const NEEDS_YOU_WINDOW_LABEL: &str = "needs-you";
pub const CU_APPROVE_WINDOW_LABEL: &str = "cu-approve";
pub const CU_NEEDS_YOU_WINDOW_LABEL: &str = "cu-needs-you";
/// Whether the main window can be seen, for its page. WebView2 does not tell the page that its window was hidden.
const SEEN_EVENT_NAME: &str = "window-seen";
pub const VIEWER_WINDOW_LABEL: &str = "viewer";
pub const VIEWER_ALLOWED_HOST: &str = "view.unstuck.sh";

#[derive(Default)]
pub struct AuxiliaryPromptState {
    /// For each window what it shows, and behind that what waits for it.
    inner: Mutex<HashMap<String, Vec<Value>>>,
    /// The windows that were told to close and are still there, and whether to open each again once it is gone.
    closing: Mutex<HashMap<String, bool>>,
}

impl AuxiliaryPromptState {
    fn prompts(&self) -> MutexGuard<'_, HashMap<String, Vec<Value>>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set(&self, label: &str, prompt: Option<Value>) {
        if is_auxiliary(label) {
            self.prompts()
                .insert(label.into(), prompt.into_iter().collect());
        }
    }

    pub fn get(&self, label: &str) -> Option<Value> {
        self.prompts().get(label)?.first().cloned()
    }

    /// Puts a question of computer use in line. A device has one at a time, so a later one takes the place of its own.
    pub fn ask(&self, label: &str, question: Value) {
        if !is_auxiliary(label) {
            return;
        }
        let mut prompts = self.prompts();
        let line = prompts.entry(label.into()).or_default();
        match line.iter_mut().find(|q| q["device"] == question["device"]) {
            Some(own) => *own = question,
            None => line.push(question),
        }
    }

    /// Puts the question of a device before the others. Returns it when another one was first.
    pub fn put_first(&self, label: &str, device: &str) -> Option<Value> {
        let mut prompts = self.prompts();
        let line = prompts.get_mut(label)?;
        let at = line.iter().position(|q| q["device"] == device)?;
        line[..=at].rotate_right(1);
        (at > 0).then(|| line[0].clone())
    }

    /// That question is over, whether it was shown or still waiting. Ids count only together with their device.
    pub fn over(&self, device: &Value, id: &Value) {
        for line in self.prompts().values_mut() {
            line.retain(|q| q["device"] != *device || q["id"] != *id);
        }
    }

    pub fn clear(&self, label: &str) {
        self.set(label, None);
    }

    /// A question that its engine closes itself (`approval_closed`, or `closed` for computer use) stays until then:
    /// the person can open the window again, and the next question may have arrived before the window of the last one
    /// was closed.
    fn window_closed(&self, label: &str) {
        if label == NEEDS_YOU_WINDOW_LABEL {
            self.clear(label);
        }
    }

    fn closing_windows(&self) -> MutexGuard<'_, HashMap<String, bool>> {
        self.closing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn closing(&self, label: &str) {
        self.closing_windows()
            .entry(label.to_string())
            .or_insert(false);
    }

    /// Whether the window is still closing. It is then opened again once it is gone.
    fn open_after_closing(&self, label: &str) -> bool {
        self.closing_windows()
            .get_mut(label)
            .map(|open| *open = true)
            .is_some()
    }

    /// The window is gone. Returns whether to open it again: only while there is something to show.
    fn closed(&self, label: &str) -> bool {
        self.closing_windows().remove(label) == Some(true) && self.get(label).is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuxiliaryWindowSpec {
    pub label: &'static str,
    pub title: &'static str,
    pub url_path: &'static str,
    pub width: f64,
    pub height: f64,
    pub always_on_top: bool,
    pub resizable: bool,
    pub decorations: bool,
}

pub fn approve_window_spec() -> AuxiliaryWindowSpec {
    AuxiliaryWindowSpec {
        label: APPROVE_WINDOW_LABEL,
        title: "Approve agent connection — Unstuck",
        url_path: "index.html?window=approve",
        width: 440.0,
        // A long name takes several lines: the buttons must stay in view.
        height: 300.0,
        always_on_top: true,
        resizable: false,
        decorations: true,
    }
}

pub fn needs_you_window_spec() -> AuxiliaryWindowSpec {
    AuxiliaryWindowSpec {
        label: NEEDS_YOU_WINDOW_LABEL,
        title: "Your agent needs you — Unstuck",
        url_path: "index.html?window=needs-you",
        width: 420.0,
        height: 150.0,
        always_on_top: true,
        resizable: false,
        decorations: true,
    }
}

pub fn cu_approve_window_spec() -> AuxiliaryWindowSpec {
    AuxiliaryWindowSpec {
        label: CU_APPROVE_WINDOW_LABEL,
        title: "Approve computer use — Unstuck",
        url_path: "index.html?window=cu-approve",
        width: 560.0,
        height: 620.0,
        always_on_top: true,
        resizable: true,
        decorations: true,
    }
}

pub fn cu_needs_you_window_spec() -> AuxiliaryWindowSpec {
    AuxiliaryWindowSpec {
        label: CU_NEEDS_YOU_WINDOW_LABEL,
        title: "Computer use needs you — Unstuck",
        url_path: "index.html?window=cu-needs-you",
        width: 440.0,
        height: 300.0,
        always_on_top: true,
        resizable: false,
        decorations: true,
    }
}

/// Computes a top-right screen position (with 20px margin) for the always-on-top
/// "Needs you" banner next to Chrome, clamping to non-negative coordinates.
pub fn needs_you_banner_position(screen_width: f64, window_width: f64, margin: f64) -> (f64, f64) {
    let x = (screen_width - window_width - margin).max(0.0);
    let y = margin.max(0.0);
    (x, y)
}

fn can_be_seen(visible: bool, minimised: bool) -> bool {
    visible && !minimised
}

/// Minimising and restoring have no event of their own: they come as a new size or as the focus.
pub fn may_change_seen(label: &str, event: &WindowEvent) -> bool {
    label == MAIN_WINDOW_LABEL
        && matches!(event, WindowEvent::Resized(_) | WindowEvent::Focused(true))
}

/// Tells the main window's page whether it can be seen. `visible` is given where the window was just shown or hidden,
/// which it may not say itself yet.
pub fn tell_main_window_seen<R: Runtime>(app: &AppHandle<R>, visible: Option<bool>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let visible = visible.unwrap_or_else(|| window.is_visible().unwrap_or(true));
        let seen = can_be_seen(visible, window.is_minimized().unwrap_or(false));
        let _ = app.emit_to(MAIN_WINDOW_LABEL, SEEN_EVENT_NAME, seen);
    }
}

/// The present value, for a page that has just loaded.
#[tauri::command]
pub fn window_seen<R: Runtime>(window: tauri::Window<R>) -> bool {
    can_be_seen(
        window.is_visible().unwrap_or(true),
        window.is_minimized().unwrap_or(false),
    )
}

pub fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.show();
        let _ = window.set_focus();
        tell_main_window_seen(app, Some(true));
    }
}

/// Unstuck goes on in the tray.
pub fn hide_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.hide();
        tell_main_window_seen(app, Some(false));
    }
}

pub fn open_auxiliary_window<R: Runtime>(
    app: &AppHandle<R>,
    spec: &AuxiliaryWindowSpec,
) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(spec.label) {
        if app
            .state::<AuxiliaryPromptState>()
            .open_after_closing(spec.label)
        {
            return Ok(());
        }
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }

    let mut builder =
        WebviewWindowBuilder::new(app, spec.label, WebviewUrl::App(spec.url_path.into()))
            .title(spec.title)
            .inner_size(spec.width, spec.height)
            .always_on_top(spec.always_on_top)
            .resizable(spec.resizable)
            .decorations(spec.decorations);

    if spec.label == NEEDS_YOU_WINDOW_LABEL {
        let screen_width = app
            .primary_monitor()
            .ok()
            .flatten()
            .map(|m| m.size().width as f64 / m.scale_factor())
            .unwrap_or(1440.0);
        let (x, y) = needs_you_banner_position(screen_width, spec.width, 20.0);
        builder = builder.position(x, y);
    }

    builder
        .build()
        .map_err(|e| format!("failed to open {} window: {e}", spec.label))?;
    Ok(())
}

pub fn close_auxiliary_window<R: Runtime>(app: &AppHandle<R>, label: &str) {
    if label == MAIN_WINDOW_LABEL {
        return;
    }
    if let Some(window) = app.get_webview_window(label) {
        // Only asks for it: the window is there until `window_gone`.
        if window.close().is_ok() {
            window_closing(app, label);
        }
    }
}

pub fn window_closing<R: Runtime>(app: &AppHandle<R>, label: &str) {
    if is_auxiliary(label) {
        app.state::<AuxiliaryPromptState>().closing(label);
    }
}

/// Opens the window again when something new to show arrived while it was closing.
pub fn window_gone<R: Runtime>(app: &AppHandle<R>, label: &str) {
    let spec = match label {
        APPROVE_WINDOW_LABEL => approve_window_spec(),
        NEEDS_YOU_WINDOW_LABEL => needs_you_window_spec(),
        CU_APPROVE_WINDOW_LABEL => cu_approve_window_spec(),
        CU_NEEDS_YOU_WINDOW_LABEL => cu_needs_you_window_spec(),
        _ => return,
    };
    if !app.state::<AuxiliaryPromptState>().closed(label) {
        return;
    }
    let app = app.clone();
    // Not from inside the event loop, where building a window can hang on Windows.
    tauri::async_runtime::spawn(async move {
        if let Err(e) = open_auxiliary_window(&app, &spec) {
            eprintln!("unstuck-desktop: {e}");
        }
    });
}

/// Shows the approve window. Its content comes from the engine's `approve_request`
/// event (stored by Rust), never from another window.
#[tauri::command]
pub fn window_open_approve<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    open_auxiliary_window(&app, &approve_window_spec())
}

#[tauri::command]
pub fn window_open_needs_you<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    open_auxiliary_window(&app, &needs_you_window_spec())
}

/// Shows the question that computer use asks before it acts. Its content comes from its engine, as above.
/// With a device, it shows the question of that one, before others that came first.
#[tauri::command]
pub fn window_open_cu_approve<R: Runtime>(
    app: AppHandle<R>,
    device: Option<String>,
) -> Result<(), String> {
    open_question_window(&app, &cu_approve_window_spec(), device)
}

#[tauri::command]
pub fn window_open_cu_needs_you<R: Runtime>(
    app: AppHandle<R>,
    device: Option<String>,
) -> Result<(), String> {
    open_question_window(&app, &cu_needs_you_window_spec(), device)
}

fn open_question_window<R: Runtime>(
    app: &AppHandle<R>,
    spec: &AuxiliaryWindowSpec,
    device: Option<String>,
) -> Result<(), String> {
    let prompts = app.state::<AuxiliaryPromptState>();
    if let Some(question) = device.and_then(|device| prompts.put_first(spec.label, &device)) {
        // An open window reads its question again when it hears of one.
        let _ = app.emit_to(spec.label, CU_EVENT_NAME, question);
    }
    open_auxiliary_window(app, spec)
}

/// The windows that show one prompt.
fn is_auxiliary(label: &str) -> bool {
    matches!(
        label,
        APPROVE_WINDOW_LABEL
            | NEEDS_YOU_WINDOW_LABEL
            | CU_APPROVE_WINDOW_LABEL
            | CU_NEEDS_YOU_WINDOW_LABEL
    )
}

/// A window may read only its own prompt.
pub fn prompt_label_allowed(caller: &str, label: &str) -> bool {
    is_auxiliary(label) && caller == label
}

#[tauri::command]
pub fn window_get_prompt<R: Runtime>(
    window: tauri::Window<R>,
    state: State<'_, AuxiliaryPromptState>,
    label: String,
) -> Result<Option<Value>, String> {
    if !prompt_label_allowed(window.label(), &label) {
        return Err(format!("unsupported auxiliary window label: {label}"));
    }
    Ok(state.get(&label))
}

/// Validates that a viewer URL is strictly `https://view.unstuck.sh` (default HTTPS port,
/// no userinfo). Rejects every other scheme, host, port, or malformed URL.
pub fn validate_viewer_url(raw_url: &str) -> Result<Url, String> {
    let parsed = Url::parse(raw_url).map_err(|e| format!("invalid viewer URL: {e}"))?;
    if parsed.scheme() != "https" {
        return Err(format!(
            "viewer URL must use https scheme: {}",
            parsed.scheme()
        ));
    }
    if parsed.host_str() != Some(VIEWER_ALLOWED_HOST) {
        return Err(format!(
            "viewer URL host is not allowed: {:?}",
            parsed.host_str()
        ));
    }
    if parsed.port().is_some() {
        return Err("viewer URL must use the default HTTPS port".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("viewer URL must not contain credentials".to_string());
    }
    Ok(parsed)
}

#[tauri::command]
pub fn window_open_viewer<R: Runtime>(app: AppHandle<R>, url: String) -> Result<(), String> {
    let parsed = validate_viewer_url(&url)?;
    if let Some(existing) = app.get_webview_window(VIEWER_WINDOW_LABEL) {
        existing.navigate(parsed).map_err(|e| e.to_string())?;
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }
    WebviewWindowBuilder::new(&app, VIEWER_WINDOW_LABEL, WebviewUrl::External(parsed))
        .title("Unstuck Viewer")
        .inner_size(1100.0, 760.0)
        .resizable(true)
        .on_navigation(|nav_url| validate_viewer_url(nav_url.as_str()).is_ok())
        .build()
        .map_err(|e| format!("failed to open viewer window: {e}"))?;
    Ok(())
}

#[tauri::command]
pub fn window_close_auxiliary<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AuxiliaryPromptState>,
    label: String,
) -> Result<(), String> {
    if !is_auxiliary(&label) {
        return Err(format!("unsupported auxiliary window label: {label}"));
    }
    state.window_closed(&label);
    close_auxiliary_window(&app, &label);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_app::{until, TestApp};
    use tauri::Listener;

    #[test]
    fn a_window_is_seen_when_it_is_shown_and_not_minimised() {
        assert!(can_be_seen(true, false));
        assert!(!can_be_seen(true, true));
        assert!(!can_be_seen(false, false));
        assert!(!can_be_seen(false, true));
    }

    #[test]
    fn only_the_main_window_is_looked_at_again_when_it_may_have_been_minimised_or_restored() {
        let resized = WindowEvent::Resized(tauri::PhysicalSize::new(0, 0));
        for ev in [&resized, &WindowEvent::Focused(true)] {
            assert!(may_change_seen(MAIN_WINDOW_LABEL, ev));
            assert!(!may_change_seen(VIEWER_WINDOW_LABEL, ev));
        }
        assert!(!may_change_seen(
            MAIN_WINDOW_LABEL,
            &WindowEvent::Focused(false)
        ));
        assert!(!may_change_seen(MAIN_WINDOW_LABEL, &WindowEvent::Destroyed));
    }

    #[test]
    fn approve_and_needs_you_specs_are_always_on_top() {
        let approve = approve_window_spec();
        assert_eq!(approve.label, APPROVE_WINDOW_LABEL);
        assert_eq!(approve.url_path, "index.html?window=approve");
        assert!(approve.always_on_top);
        assert!(!approve.resizable);

        let needs_you = needs_you_window_spec();
        assert_eq!(needs_you.label, NEEDS_YOU_WINDOW_LABEL);
        assert_eq!(needs_you.url_path, "index.html?window=needs-you");
        assert!(needs_you.always_on_top);
        assert!(!needs_you.resizable);
    }

    #[test]
    fn windows_read_only_their_own_prompt() {
        assert!(prompt_label_allowed("approve", "approve"));
        assert!(prompt_label_allowed("needs-you", "needs-you"));
        assert!(!prompt_label_allowed("main", "approve"));
        assert!(!prompt_label_allowed("needs-you", "approve"));
        assert!(!prompt_label_allowed("viewer", "viewer"));
        assert!(!prompt_label_allowed("main", "main"));
    }

    #[test]
    fn computer_use_specs_are_always_on_top() {
        let approve = cu_approve_window_spec();
        assert_eq!(approve.label, "cu-approve");
        assert_eq!(approve.url_path, "index.html?window=cu-approve");
        assert_eq!((approve.width, approve.height), (560.0, 620.0));
        assert!(approve.always_on_top);
        assert!(approve.resizable);

        let needs_you = cu_needs_you_window_spec();
        assert_eq!(needs_you.label, "cu-needs-you");
        assert_eq!(needs_you.url_path, "index.html?window=cu-needs-you");
        assert_eq!((needs_you.width, needs_you.height), (440.0, 300.0));
        assert!(needs_you.always_on_top);
    }

    #[test]
    fn computer_use_windows_read_only_their_own_prompt() {
        let labels = [
            "main",
            "approve",
            "needs-you",
            "viewer",
            "cu-approve",
            "cu-needs-you",
        ];
        for own in ["cu-approve", "cu-needs-you"] {
            for other in labels {
                assert_eq!(prompt_label_allowed(other, own), other == own, "{other}");
                assert_eq!(prompt_label_allowed(own, other), other == own, "{other}");
            }
        }
    }

    #[test]
    fn only_auxiliary_windows_can_be_closed() {
        for label in ["approve", "needs-you", "cu-approve", "cu-needs-you"] {
            assert!(is_auxiliary(label), "{label}");
        }
        for label in ["main", "viewer", "other"] {
            assert!(!is_auxiliary(label), "{label}");
        }
    }

    #[test]
    fn closing_a_window_keeps_a_question_that_its_engine_has_not_closed() {
        let state = AuxiliaryPromptState::default();
        for label in ["approve", "needs-you", "cu-approve", "cu-needs-you"] {
            state.set(label, Some(serde_json::json!({ "from": label })));
        }
        for label in ["approve", "needs-you", "cu-approve", "cu-needs-you"] {
            assert_eq!(state.get(label).unwrap()["from"], label);
            state.window_closed(label);
        }
        assert!(state.get("approve").is_some());
        assert_eq!(state.get("needs-you"), None);
        assert!(state.get("cu-approve").is_some());
        assert!(state.get("cu-needs-you").is_some());
    }

    #[test]
    fn questions_of_several_devices_wait_in_line() {
        let state = AuxiliaryPromptState::default();
        let question = |device: &str, id: &str| serde_json::json!({ "device": device, "id": id });
        let over = |device: &str, id: &str| state.over(&device.into(), &id.into());
        let label = CU_APPROVE_WINDOW_LABEL;
        state.ask(label, question("here", "1"));
        // Two engines can use the same id.
        state.ask(label, question("phone-1", "1"));
        state.ask(label, question("phone-2", "1"));
        assert_eq!(state.get(label), Some(question("here", "1")));

        assert_eq!(state.put_first(label, "here"), None);
        assert_eq!(state.put_first(label, "phone-9"), None);
        assert_eq!(state.put_first("other", "here"), None);
        assert_eq!(
            state.put_first(label, "phone-2"),
            Some(question("phone-2", "1"))
        );
        assert_eq!(state.get(label), Some(question("phone-2", "1")));
        assert_eq!(
            state.put_first(label, "phone-1"),
            Some(question("phone-1", "1"))
        );
        // The others keep their order.
        over("phone-1", "1");
        assert_eq!(state.get(label), Some(question("phone-2", "1")));
        assert!(state.put_first(label, "here").is_some());
        state.ask(label, question("phone-1", "1"));

        over("phone-9", "1");
        over("here", "2");
        assert_eq!(state.get(label), Some(question("here", "1")));
        // One that waits can be over first.
        over("phone-1", "1");
        assert_eq!(state.get(label), Some(question("here", "1")));
        // The next one of the same device does not lose its place.
        state.ask(label, question("here", "2"));
        assert_eq!(state.get(label), Some(question("here", "2")));
        over("here", "2");
        assert_eq!(state.get(label), Some(question("phone-2", "1")));

        // The other window has a line of its own.
        assert_eq!(state.get(CU_NEEDS_YOU_WINDOW_LABEL), None);
        state.ask(CU_NEEDS_YOU_WINDOW_LABEL, question("here", "3"));
        over("phone-2", "1");
        assert_eq!(state.get(label), None);
        assert_eq!(
            state.get(CU_NEEDS_YOU_WINDOW_LABEL),
            Some(question("here", "3"))
        );
    }

    #[test]
    fn needs_you_banner_position_places_top_right_and_clamps() {
        assert_eq!(
            needs_you_banner_position(1440.0, 420.0, 20.0),
            (1000.0, 20.0)
        );
        assert_eq!(needs_you_banner_position(300.0, 420.0, 20.0), (0.0, 20.0));
    }

    #[test]
    fn auxiliary_prompt_state_stores_and_clears_prompts() {
        let state = AuxiliaryPromptState::default();
        assert_eq!(state.get(APPROVE_WINDOW_LABEL), None);
        assert_eq!(state.get(NEEDS_YOU_WINDOW_LABEL), None);

        let approve_payload = serde_json::json!({
            "sessionId": "s1",
            "keyName": "Claude",
            "keyHint": "ab12",
            "profileName": "Work"
        });
        state.set(APPROVE_WINDOW_LABEL, Some(approve_payload.clone()));
        assert_eq!(state.get(APPROVE_WINDOW_LABEL), Some(approve_payload));

        let needs_you_payload = serde_json::json!({ "site": "bank.example", "kind": "2fa" });
        state.set(NEEDS_YOU_WINDOW_LABEL, Some(needs_you_payload.clone()));
        assert_eq!(state.get(NEEDS_YOU_WINDOW_LABEL), Some(needs_you_payload));

        state.clear(APPROVE_WINDOW_LABEL);
        assert_eq!(state.get(APPROVE_WINDOW_LABEL), None);
        assert!(state.get(NEEDS_YOU_WINDOW_LABEL).is_some());
    }

    #[test]
    fn validate_viewer_url_allows_only_https_view_unstuck_sh() {
        let ok = validate_viewer_url("https://view.unstuck.sh/s/sess_123#x=dev.blob");
        assert!(ok.is_ok());
        assert_eq!(
            ok.unwrap().as_str(),
            "https://view.unstuck.sh/s/sess_123#x=dev.blob"
        );

        let rejected = [
            "http://view.unstuck.sh/s/sess_123",
            "https://evil.example/s/sess_123",
            "https://view.unstuck.sh.evil.example/s/sess_123",
            "https://view.unstuck.sh:8443/s/sess_123",
            "https://user@view.unstuck.sh/s/sess_123",
            "https://user:pass@view.unstuck.sh/s/sess_123",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "not a valid url",
        ];
        for bad in rejected {
            assert!(
                validate_viewer_url(bad).is_err(),
                "expected viewer URL to be rejected: {bad}"
            );
        }
    }

    #[test]
    fn a_window_that_is_still_closing_opens_again_for_a_new_request() {
        let state = AuxiliaryPromptState::default();
        let request = || Some(serde_json::json!({ "sessionId": "s" }));
        state.set("approve", request());
        // Open, or not there at all: nothing to wait for.
        assert!(!state.open_after_closing("approve"));

        state.closing("approve");
        assert!(state.open_after_closing("approve"));
        assert!(!state.open_after_closing("cu-approve"));
        // The second close, by the main window, does not take that back.
        state.closing("approve");
        assert!(state.closed("approve"));
        assert!(!state.open_after_closing("approve"));

        // Closed by the person, or over before the window was gone: it stays closed.
        state.closing("approve");
        assert!(!state.closed("approve"));
        state.closing("approve");
        assert!(state.open_after_closing("approve"));
        state.clear("approve");
        assert!(!state.closed("approve"));
    }

    fn prompt(id: &str, device: &str) -> Value {
        serde_json::json!({ "id": id, "device": device })
    }

    #[test]
    fn a_window_reads_only_its_own_question() {
        let app = TestApp::new("prompt");
        let prompts = || app.state::<AuxiliaryPromptState>();
        prompts().set(APPROVE_WINDOW_LABEL, Some(prompt("1", "here")));
        let read = |window: &tauri::Window<_>, label: &str| {
            window_get_prompt(window.clone(), prompts(), label.into())
        };
        let (approve, main) = (app.window(APPROVE_WINDOW_LABEL), app.window("main"));
        assert_eq!(
            read(&approve, APPROVE_WINDOW_LABEL),
            Ok(Some(prompt("1", "here")))
        );
        assert!(read(&approve, CU_APPROVE_WINDOW_LABEL).is_err());
        assert!(read(&main, APPROVE_WINDOW_LABEL).is_err());
        assert!(read(&main, "main").is_err());
    }

    #[test]
    fn a_question_that_comes_while_its_window_closes_opens_it_again() {
        let app = TestApp::new("again");
        let prompts = app.state::<AuxiliaryPromptState>();
        let label = CU_NEEDS_YOU_WINDOW_LABEL;
        let there = || app.get_webview_window(label).is_some();
        prompts.ask(label, prompt("1", "here"));
        // It is closing, and gone before the next question is over.
        window_closing(&app, label);
        assert!(prompts.open_after_closing(label));
        window_gone(&app, label);
        until("the window is open", there);
        // Nobody asked for this one, and one without a question stays away.
        window_gone(&app, APPROVE_WINDOW_LABEL);
        window_closing(&app, CU_APPROVE_WINDOW_LABEL);
        prompts.open_after_closing(CU_APPROVE_WINDOW_LABEL);
        window_gone(&app, CU_APPROVE_WINDOW_LABEL);
        assert!(app.get_webview_window(APPROVE_WINDOW_LABEL).is_none());
        assert!(app.get_webview_window(CU_APPROVE_WINDOW_LABEL).is_none());

        window_close_auxiliary(app.clone(), app.state(), label.into()).unwrap();
        // The window is there until it is gone, so opening it has to wait.
        window_open_cu_needs_you(app.clone(), None).unwrap();
        assert!(prompts.closed(label));
        assert!(!prompts.closed(label));
    }

    #[test]
    fn a_window_shows_the_question_of_the_device_that_the_person_chose() {
        let app = TestApp::new("first");
        let prompts = app.state::<AuxiliaryPromptState>();
        prompts.ask(CU_APPROVE_WINDOW_LABEL, prompt("1", "here"));
        prompts.ask(CU_APPROVE_WINDOW_LABEL, prompt("2", "phone"));
        let first = || prompts.get(CU_APPROVE_WINDOW_LABEL).unwrap()["id"].clone();
        window_open_cu_approve(app.clone(), None).unwrap();
        assert_eq!(first(), "1");
        window_open_cu_approve(app.clone(), Some("phone".into())).unwrap();
        assert_eq!(first(), "2");
        window_open_cu_approve(app.clone(), Some("another".into())).unwrap();
        assert_eq!(first(), "2");
    }

    #[test]
    fn only_question_windows_can_be_closed_by_a_page() {
        let app = TestApp::new("close");
        let prompts = app.state::<AuxiliaryPromptState>();
        app.window(MAIN_WINDOW_LABEL);
        window_open_approve(app.clone()).unwrap();
        for label in [APPROVE_WINDOW_LABEL, NEEDS_YOU_WINDOW_LABEL] {
            prompts.set(label, Some(prompt("1", "here")));
        }
        let close = |label: &str| window_close_auxiliary(app.clone(), app.state(), label.into());
        for label in [MAIN_WINDOW_LABEL, VIEWER_WINDOW_LABEL, "x"] {
            assert!(close(label).is_err(), "{label}");
        }
        close(APPROVE_WINDOW_LABEL).unwrap();
        close(NEEDS_YOU_WINDOW_LABEL).unwrap();
        // Its engine says when that one is over.
        assert!(prompts.get(APPROVE_WINDOW_LABEL).is_some());
        assert!(prompts.get(NEEDS_YOU_WINDOW_LABEL).is_none());
        close_auxiliary_window(&app, MAIN_WINDOW_LABEL);
        assert!(!prompts.open_after_closing(MAIN_WINDOW_LABEL));
    }

    #[test]
    fn the_viewer_opens_only_its_own_address() {
        let app = TestApp::new("viewer");
        let open = |url: &str| window_open_viewer(app.clone(), url.into());
        let there = || app.get_webview_window(VIEWER_WINDOW_LABEL);
        assert!(open("https://example.com/").is_err());
        assert!(open("file:///etc/passwd").is_err());
        assert!(there().is_none());
        open("https://view.unstuck.sh/a").unwrap();
        open("https://view.unstuck.sh/b").unwrap();
        assert!(open("https://example.com/").is_err());
        assert_eq!(there().unwrap().url().unwrap().path(), "/b");
    }

    #[test]
    fn the_page_hears_when_the_main_window_is_shown_or_hidden() {
        let app = TestApp::new("seen");
        // Without the window there is nobody to tell.
        show_main_window(&app);
        let main = app.window(MAIN_WINDOW_LABEL);
        let (tell, told) = std::sync::mpsc::channel();
        app.listen_any(SEEN_EVENT_NAME, move |ev| {
            tell.send(ev.payload().to_string()).unwrap();
        });
        hide_main_window(&app);
        show_main_window(&app);
        assert_eq!(told.try_iter().collect::<Vec<_>>(), ["false", "true"]);
        assert!(window_seen(main));
    }
}
