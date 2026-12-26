//! Updates: looks for a signed new version when the app starts and every few hours, downloads it in the background,
//! and installs it when the person restarts or quits. Never restarts by itself, and never while an agent is connected or
//! works on this computer.

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::computer_use::{self, CuEngines};
use crate::cu_settings;
use crate::sidecar::{SidecarManager, QUIT_TIMEOUT};

pub const UPDATE_EVENT_NAME: &str = "update";

const FIRST_CHECK_AFTER: Duration = Duration::from_secs(10);
const CHECK_EVERY: Duration = Duration::from_secs(4 * 60 * 60);
/// A stalled connection must not block every later check.
const NETWORK_TIMEOUT: Duration = Duration::from_secs(60);

/// Set only when compiling the old version that the release check updates (scripts/release/desktop-update-check.mjs):
/// it installs as soon as the update is ready, because nobody is there to click.
const RELEASE_CHECK_BUILD: bool = option_env!("UNSTUCK_UPDATE_CHECK_BUILD").is_some();

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UpdateState {
    /// This build has no update key (built from source).
    Off,
    Idle,
    Checking,
    Latest,
    Downloading {
        version: String,
    },
    Ready {
        version: String,
    },
    Installing {
        version: String,
    },
    CheckFailed {
        detail: String,
    },
    InstallFailed {
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdateStatus {
    pub current: String,
    #[serde(flatten)]
    pub state: UpdateState,
}

/// What is known about updates. `P` is the downloaded, verified package.
pub struct Updates<P> {
    state: UpdateState,
    package: Option<(String, P)>,
    checking: bool,
}

impl<P> Default for Updates<P> {
    fn default() -> Self {
        Self {
            state: UpdateState::Off,
            package: None,
            checking: false,
        }
    }
}

impl<P> Updates<P> {
    pub fn state(&self) -> UpdateState {
        self.state.clone()
    }

    pub fn enable(&mut self) {
        self.state = UpdateState::Idle;
    }

    /// False when a check should not start now. A version that is already ready stays on offer meanwhile.
    pub fn begin_check(&mut self) -> bool {
        if self.checking || self.is_installing() || self.state == UpdateState::Off {
            return false;
        }
        self.checking = true;
        self.show(UpdateState::Checking);
        true
    }

    /// The version on offer, if it is newer than this one. True when it has to be downloaded.
    pub fn found(&mut self, version: Option<&str>) -> bool {
        match version {
            // Also withdraws a downloaded version that is no longer on offer.
            None => {
                self.package = None;
                self.end_check(UpdateState::Latest);
                false
            }
            Some(v) if self.package.as_ref().is_some_and(|(have, _)| have == v) => {
                self.checking = false;
                false
            }
            Some(v) => {
                self.show(UpdateState::Downloading { version: v.into() });
                true
            }
        }
    }

    pub fn downloaded(&mut self, version: String, package: P) {
        if self.is_installing() {
            self.checking = false;
            return;
        }
        self.package = Some((version.clone(), package));
        self.checking = false;
        self.state = UpdateState::Ready { version };
    }

    pub fn check_failed(&mut self, detail: String) {
        self.end_check(UpdateState::CheckFailed { detail });
    }

    /// Hands out the package once, so nothing installs twice.
    pub fn take(&mut self, agent_at_work: bool) -> Result<P, String> {
        if agent_at_work {
            return Err(
                "An agent is connected or at work. Stop it or wait until it finishes.".into(),
            );
        }
        let (version, package) = self.package.take().ok_or("No update is ready.")?;
        self.state = UpdateState::Installing { version };
        Ok(package)
    }

    pub fn install_failed(&mut self, detail: String) {
        self.state = UpdateState::InstallFailed { detail };
    }

    fn is_installing(&self) -> bool {
        matches!(self.state, UpdateState::Installing { .. })
    }

    fn end_check(&mut self, state: UpdateState) {
        self.checking = false;
        self.show(state);
    }

    /// Progress of a check never hides a version that is ready, or an install that has started.
    fn show(&mut self, state: UpdateState) {
        if self.package.is_none() && !self.is_installing() {
            self.state = state;
        }
    }
}

#[derive(Default)]
pub struct UpdateManager(Mutex<Updates<(Update, Vec<u8>)>>);

impl UpdateManager {
    /// Changes the state and tells the windows.
    fn change<T>(
        &self,
        app: &AppHandle,
        f: impl FnOnce(&mut Updates<(Update, Vec<u8>)>) -> T,
    ) -> T {
        let result = f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()));
        let _ = app.emit(UPDATE_EVENT_NAME, self.status(app));
        result
    }

    fn status(&self, app: &AppHandle) -> UpdateStatus {
        UpdateStatus {
            current: app.package_info().version.to_string(),
            state: self.0.lock().unwrap_or_else(|e| e.into_inner()).state(),
        }
    }
}

/// Starts looking for updates. Only called when the build has an update key.
pub fn start(app: &AppHandle) {
    app.state::<UpdateManager>().change(app, |u| u.enable());
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK_AFTER).await;
        loop {
            check(&app).await;
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

async fn check(app: &AppHandle) {
    let updates = app.state::<UpdateManager>();
    if !updates.change(app, |u| u.begin_check()) {
        return;
    }
    if let Err(e) = check_and_download(app, &updates).await {
        eprintln!("unstuck-desktop: update check failed: {e}");
        updates.change(app, |u| u.check_failed(e.to_string()));
    } else if RELEASE_CHECK_BUILD {
        if let Err(e) = install_and_restart(app) {
            eprintln!("unstuck-desktop: {e}");
        }
    }
}

async fn check_and_download(
    app: &AppHandle,
    updates: &UpdateManager,
) -> tauri_plugin_updater::Result<()> {
    let update = app
        .updater_builder()
        .configure_client(|c| {
            c.connect_timeout(NETWORK_TIMEOUT)
                .read_timeout(NETWORK_TIMEOUT)
        })
        .build()?
        .check()
        .await?;
    let version = update.as_ref().map(|u| u.version.as_str());
    if !updates.change(app, |u| u.found(version)) {
        return Ok(());
    }
    if let Some(update) = update {
        // Also checks the signature.
        let bytes = update.download(|_, _| {}, || {}).await?;
        updates.change(app, |u| {
            u.downloaded(update.version.clone(), (update, bytes))
        });
    }
    Ok(())
}

/// Whether an agent uses the browser, this computer or a phone.
fn agent_at_work(browser: &SidecarManager, computer: &CuEngines) -> bool {
    browser.agent_connected() || computer.goal_under_way()
}

/// Installs the ready version and opens it. The work happens on its own thread: it stops both engines first (Windows
/// can't replace a running program) and brings them back if the install fails.
fn install_and_restart(app: &AppHandle) -> Result<(), String> {
    let agent = agent_at_work(&app.state::<SidecarManager>(), &app.state::<CuEngines>());
    let (update, bytes) = app
        .state::<UpdateManager>()
        .change(app, |u| u.take(agent))?;
    let app = app.clone();
    std::thread::spawn(move || {
        computer_use::stop_all(&app, QUIT_TIMEOUT);
        let sidecar = app.state::<SidecarManager>();
        sidecar.quit_and_wait(QUIT_TIMEOUT);
        // On Windows a successful install ends this process; the installer opens the new version.
        match update.install(bytes) {
            Ok(()) => app.restart(),
            Err(e) => {
                eprintln!("unstuck-desktop: update install failed: {e}");
                app.state::<UpdateManager>()
                    .change(&app, |u| u.install_failed(e.to_string()));
                sidecar.resume(app.clone());
                app.state::<CuEngines>().reopen();
                cu_settings::start_in_background(app.clone());
            }
        }
    });
    Ok(())
}

/// Installs a ready version while the app quits, without opening it again. Call after both engines have stopped.
pub fn install_on_quit(app: &AppHandle) {
    let taken = app.state::<UpdateManager>().change(app, |u| u.take(false));
    if let Ok((update, bytes)) = taken {
        if let Err(e) = update.restart_after_install(false).install(bytes) {
            eprintln!("unstuck-desktop: update install failed: {e}");
        }
    }
}

#[tauri::command]
pub fn update_status(app: AppHandle, updates: State<'_, UpdateManager>) -> UpdateStatus {
    updates.status(&app)
}

/// Returns at once; progress arrives as `update` events.
#[tauri::command]
pub fn update_check(app: AppHandle) {
    tauri::async_runtime::spawn(async move { check(&app).await });
}

#[tauri::command]
pub fn update_install(app: AppHandle) -> Result<(), String> {
    install_and_restart(&app)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled() -> Updates<&'static str> {
        let mut u = Updates::default();
        u.enable();
        u
    }

    fn ready(version: &str) -> Updates<&'static str> {
        let mut u = enabled();
        assert!(u.begin_check());
        assert!(u.found(Some(version)));
        u.downloaded(version.into(), "package");
        u
    }

    #[test]
    fn a_build_without_an_update_key_never_checks() {
        let mut u = Updates::<()>::default();
        assert!(!u.begin_check());
        assert_eq!(u.state(), UpdateState::Off);
    }

    #[test]
    fn a_new_version_is_downloaded_and_then_ready() {
        let mut u = enabled();
        assert!(u.begin_check());
        assert_eq!(u.state(), UpdateState::Checking);
        assert!(!u.begin_check(), "one check at a time");
        assert!(u.found(Some("0.2.0")));
        assert_eq!(
            u.state(),
            UpdateState::Downloading {
                version: "0.2.0".into()
            }
        );
        u.downloaded("0.2.0".into(), "package");
        assert_eq!(
            u.state(),
            UpdateState::Ready {
                version: "0.2.0".into()
            }
        );
        assert_eq!(u.take(false), Ok("package"));
        assert!(u.take(false).is_err(), "installs only once");
        assert!(!u.begin_check(), "no check while installing");
    }

    #[test]
    fn nothing_new_is_latest_and_a_failed_check_can_be_tried_again() {
        let mut u = enabled();
        assert!(u.begin_check());
        assert!(!u.found(None));
        assert_eq!(u.state(), UpdateState::Latest);
        assert!(u.begin_check());
        u.check_failed("offline".into());
        assert_eq!(
            u.state(),
            UpdateState::CheckFailed {
                detail: "offline".into()
            }
        );
        assert!(u.begin_check());
        assert!(u.take(false).is_err());
    }

    #[test]
    fn a_ready_version_survives_later_checks_until_a_newer_one_or_none_is_on_offer() {
        let mut u = ready("0.2.0");
        let offered = u.state();
        assert!(u.begin_check());
        assert_eq!(u.state(), offered);
        assert!(!u.found(Some("0.2.0")), "not downloaded twice");
        assert!(u.begin_check());
        u.check_failed("offline".into());
        assert_eq!(u.state(), offered);

        assert!(u.begin_check());
        assert!(u.found(Some("0.3.0")));
        assert_eq!(u.state(), offered);
        u.downloaded("0.3.0".into(), "newer");
        assert_eq!(
            u.state(),
            UpdateState::Ready {
                version: "0.3.0".into()
            }
        );

        assert!(u.begin_check());
        assert!(!u.found(None));
        assert_eq!(u.state(), UpdateState::Latest);
        assert!(
            u.take(false).is_err(),
            "a withdrawn version is not installed"
        );
    }

    #[test]
    fn it_waits_for_a_connected_agent() {
        let mut u = ready("0.2.0");
        assert!(u.take(true).unwrap_err().contains("agent"));
        assert_eq!(u.take(false), Ok("package"));
    }

    #[test]
    fn it_waits_for_a_goal_of_computer_use() {
        let browser = SidecarManager::new();
        let computer = CuEngines::default();
        let phone = computer.engine("phone-1");
        let mut u = ready("0.2.0");
        phone.record(&serde_json::json!({ "t": "status", "state": "agent" }));
        assert!(u.take(agent_at_work(&browser, &computer)).is_err());
        phone.record(&serde_json::json!({ "t": "result", "ok": true }));
        assert_eq!(u.take(agent_at_work(&browser, &computer)), Ok("package"));
    }

    #[test]
    fn a_failed_install_is_shown_and_can_be_downloaded_again() {
        let mut u = ready("0.2.0");
        assert!(u.begin_check());
        assert!(u.found(Some("0.3.0")));
        u.take(false).unwrap();
        u.downloaded("0.3.0".into(), "late");
        assert!(matches!(u.state(), UpdateState::Installing { .. }));
        u.install_failed("read-only".into());
        assert_eq!(
            u.state(),
            UpdateState::InstallFailed {
                detail: "read-only".into()
            }
        );
        assert!(u.begin_check());
        assert!(u.found(Some("0.2.0")));
    }

    #[test]
    fn the_window_gets_flat_json() {
        let status = UpdateStatus {
            current: "0.1.6".into(),
            state: UpdateState::Ready {
                version: "0.2.0".into(),
            },
        };
        assert_eq!(
            serde_json::to_value(status).unwrap(),
            serde_json::json!({ "current": "0.1.6", "state": "ready", "version": "0.2.0" })
        );
    }
}
