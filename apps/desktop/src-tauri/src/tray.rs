use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, State, Wry};

use crate::computer_use::ComputerUseManager;
use crate::sidecar::SidecarManager;
use crate::windows;

pub const TRAY_ID: &str = "unstuck-tray";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayState {
    Ready,
    Agent,
    NeedsYou,
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIconColor {
    Green,
    Amber,
    Grey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMenuAction {
    OpenUnstuck,
    StopAgent,
    OpenAgentBrowser,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenuItemSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub enabled: bool,
    pub action: TrayMenuAction,
}

impl TrayState {
    pub fn from_status_str(status: &str) -> Option<Self> {
        match status {
            "ready" => Some(Self::Ready),
            "agent" => Some(Self::Agent),
            "needs_you" => Some(Self::NeedsYou),
            "offline" => Some(Self::Offline),
            _ => None,
        }
    }

    pub fn icon_color(self) -> TrayIconColor {
        match self {
            Self::Ready | Self::Agent => TrayIconColor::Green,
            Self::NeedsYou => TrayIconColor::Amber,
            Self::Offline => TrayIconColor::Grey,
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Ready => "Unstuck — Ready",
            Self::Agent => "Unstuck — Agent connected",
            Self::NeedsYou => "Unstuck — Needs you",
            Self::Offline => "Unstuck — Offline",
        }
    }

    pub fn menu_items(self) -> Vec<TrayMenuItemSpec> {
        let has_agent = matches!(self, Self::Agent | Self::NeedsYou);
        vec![
            TrayMenuItemSpec {
                id: "open_unstuck",
                label: "Open Unstuck",
                enabled: true,
                action: TrayMenuAction::OpenUnstuck,
            },
            TrayMenuItemSpec {
                id: "stop_agent",
                label: "Stop agent",
                enabled: has_agent,
                action: TrayMenuAction::StopAgent,
            },
            TrayMenuItemSpec {
                id: "open_agent_browser",
                label: "Open the Agent browser",
                enabled: true,
                action: TrayMenuAction::OpenAgentBrowser,
            },
            TrayMenuItemSpec {
                id: "quit",
                label: "Quit",
                enabled: true,
                action: TrayMenuAction::Quit,
            },
        ]
    }
}

pub fn menu_action_from_id(id: &str) -> Option<TrayMenuAction> {
    match id {
        "open_unstuck" => Some(TrayMenuAction::OpenUnstuck),
        "stop_agent" => Some(TrayMenuAction::StopAgent),
        "open_agent_browser" => Some(TrayMenuAction::OpenAgentBrowser),
        "quit" => Some(TrayMenuAction::Quit),
        _ => None,
    }
}

pub struct TrayManager {
    state: Mutex<TrayState>,
}

impl Default for TrayManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TrayManager {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(TrayState::Offline),
        }
    }

    pub fn current_state(&self) -> TrayState {
        self.state.lock().map(|g| *g).unwrap_or(TrayState::Offline)
    }

    pub fn set_state(&self, next: TrayState) {
        if let Ok(mut guard) = self.state.lock() {
            *guard = next;
        }
    }
}

pub fn dispatch_menu_action(app: &AppHandle, action: TrayMenuAction) {
    match action {
        TrayMenuAction::OpenUnstuck => {
            windows::show_main_window(app);
        }
        TrayMenuAction::StopAgent => {
            let sidecar = app.state::<SidecarManager>();
            let _ = sidecar.send(serde_json::json!({ "t": "stop_agent" }));
        }
        TrayMenuAction::OpenAgentBrowser => {
            let sidecar = app.state::<SidecarManager>();
            let _ = sidecar.send(serde_json::json!({ "t": "open_agent_browser" }));
        }
        TrayMenuAction::Quit => {
            // Let both engines end cleanly (one has to close Chrome), then exit (kill after the timeout).
            let app = app.clone();
            std::thread::spawn(move || {
                // Computer use first: its agent must leave the mouse and keyboard alone.
                app.state::<ComputerUseManager>()
                    .stop(Duration::from_secs(5));
                app.state::<SidecarManager>()
                    .quit_and_wait(crate::sidecar::QUIT_TIMEOUT);
                app.exit(0);
            });
        }
    }
}

pub fn build_tray_menu(app: &AppHandle, state: TrayState) -> tauri::Result<Menu<Wry>> {
    let mut builder = MenuBuilder::new(app);
    for spec in state.menu_items() {
        let item = MenuItemBuilder::with_id(spec.id, spec.label)
            .enabled(spec.enabled)
            .build(app)?;
        builder = builder.item(&item);
    }
    builder.build()
}

pub fn init_tray(app: &AppHandle, initial: TrayState) -> tauri::Result<()> {
    let menu = build_tray_menu(app, initial)?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(initial.tooltip())
        .menu(&menu)
        .on_menu_event(|app, event| {
            if let Some(action) = menu_action_from_id(event.id.as_ref()) {
                dispatch_menu_action(app, action);
            }
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    let _tray = builder.build(app)?;
    Ok(())
}

pub fn sync_tray(app: &AppHandle, state: TrayState) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(state.tooltip()));
        if let Ok(menu) = build_tray_menu(app, state) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

#[tauri::command]
pub fn tray_set_status(
    app: AppHandle,
    state: State<'_, TrayManager>,
    status: String,
) -> Result<(), String> {
    let parsed = TrayState::from_status_str(&status)
        .ok_or_else(|| format!("invalid tray status: {status}"))?;
    state.set_state(parsed);
    sync_tray(&app, parsed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_states_map_to_expected_colors_and_tooltips() {
        assert_eq!(TrayState::Ready.icon_color(), TrayIconColor::Green);
        assert_eq!(TrayState::Agent.icon_color(), TrayIconColor::Green);
        assert_eq!(TrayState::NeedsYou.icon_color(), TrayIconColor::Amber);
        assert_eq!(TrayState::Offline.icon_color(), TrayIconColor::Grey);

        assert_eq!(TrayState::Ready.tooltip(), "Unstuck — Ready");
        assert_eq!(TrayState::Agent.tooltip(), "Unstuck — Agent connected");
        assert_eq!(TrayState::NeedsYou.tooltip(), "Unstuck — Needs you");
        assert_eq!(TrayState::Offline.tooltip(), "Unstuck — Offline");
    }

    #[test]
    fn tray_menu_items_match_spec_and_enable_stop_only_with_agent() {
        let ready_items = TrayState::Ready.menu_items();
        let labels: Vec<&str> = ready_items.iter().map(|i| i.label).collect();
        assert_eq!(
            labels,
            vec![
                "Open Unstuck",
                "Stop agent",
                "Open the Agent browser",
                "Quit"
            ]
        );
        assert!(!ready_items[1].enabled);

        let agent_items = TrayState::Agent.menu_items();
        assert!(agent_items[1].enabled);

        let needs_you_items = TrayState::NeedsYou.menu_items();
        assert!(needs_you_items[1].enabled);

        let offline_items = TrayState::Offline.menu_items();
        assert!(!offline_items[1].enabled);
    }

    #[test]
    fn tray_manager_and_parsers_round_trip() {
        let mgr = TrayManager::new();
        assert_eq!(mgr.current_state(), TrayState::Offline);

        let parsed = TrayState::from_status_str("needs_you").expect("valid status");
        mgr.set_state(parsed);
        assert_eq!(mgr.current_state(), TrayState::NeedsYou);
        assert_eq!(TrayState::from_status_str("bogus"), None);

        assert_eq!(
            menu_action_from_id("open_unstuck"),
            Some(TrayMenuAction::OpenUnstuck)
        );
        assert_eq!(
            menu_action_from_id("stop_agent"),
            Some(TrayMenuAction::StopAgent)
        );
        assert_eq!(
            menu_action_from_id("open_agent_browser"),
            Some(TrayMenuAction::OpenAgentBrowser)
        );
        assert_eq!(menu_action_from_id("quit"), Some(TrayMenuAction::Quit));
        assert_eq!(menu_action_from_id("unknown"), None);
    }
}
