use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

pub const MAIN_WINDOW_LABEL: &str = "main";
pub const APPROVE_WINDOW_LABEL: &str = "approve";
pub const NEEDS_YOU_WINDOW_LABEL: &str = "needs-you";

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
        height: 240.0,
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

/// Computes a top-right screen position (with 20px margin) for the always-on-top
/// "Needs you" banner next to Chrome, clamping to non-negative coordinates.
pub fn needs_you_banner_position(screen_width: f64, window_width: f64, margin: f64) -> (f64, f64) {
    let x = (screen_width - window_width - margin).max(0.0);
    let y = margin.max(0.0);
    (x, y)
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn open_auxiliary_window(app: &AppHandle, spec: &AuxiliaryWindowSpec) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(spec.label) {
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }

    WebviewWindowBuilder::new(app, spec.label, WebviewUrl::App(spec.url_path.into()))
        .title(spec.title)
        .inner_size(spec.width, spec.height)
        .always_on_top(spec.always_on_top)
        .resizable(spec.resizable)
        .decorations(spec.decorations)
        .build()
        .map_err(|e| format!("failed to open {} window: {e}", spec.label))?;
    Ok(())
}

pub fn close_auxiliary_window(app: &AppHandle, label: &str) {
    if label == MAIN_WINDOW_LABEL {
        return;
    }
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.close();
    }
}

#[tauri::command]
pub fn window_open_approve(app: AppHandle) -> Result<(), String> {
    open_auxiliary_window(&app, &approve_window_spec())
}

#[tauri::command]
pub fn window_open_needs_you(app: AppHandle) -> Result<(), String> {
    open_auxiliary_window(&app, &needs_you_window_spec())
}

#[tauri::command]
pub fn window_close_auxiliary(app: AppHandle, label: String) -> Result<(), String> {
    if label != APPROVE_WINDOW_LABEL && label != NEEDS_YOU_WINDOW_LABEL {
        return Err(format!("unsupported auxiliary window label: {label}"));
    }
    close_auxiliary_window(&app, &label);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn needs_you_banner_position_places_top_right_and_clamps() {
        assert_eq!(needs_you_banner_position(1440.0, 420.0, 20.0), (1000.0, 20.0));
        assert_eq!(needs_you_banner_position(300.0, 420.0, 20.0), (0.0, 20.0));
    }
}
