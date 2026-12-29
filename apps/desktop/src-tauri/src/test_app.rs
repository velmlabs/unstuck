//! The app without windows, with a data folder of its own that goes away with the test.

use std::ops::Deref;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
use tauri::{App, AppHandle, Manager, Window};

use crate::cloud::HttpClient;
use crate::computer_use::{CuEngines, CuSpawn};
use crate::cu_devices::folders::Choosing;
use crate::cu_link::CuRemote;
use crate::cu_settings::CuSwitch;
use crate::devices::{DevicesState, DEVICES_FILE};
use crate::secrets::tests::with_own_relay;
use crate::secrets::SecretsState;
use crate::settings::{SettingsStore, SETTINGS_FILE};
use crate::sidecar::SidecarManager;
use crate::windows::AuxiliaryPromptState;

pub struct TestApp {
    app: App<MockRuntime>,
    pub data_dir: PathBuf,
}

impl TestApp {
    pub fn new(name: &str) -> Self {
        Self::with_secrets(name, with_own_relay())
    }

    /// Nothing in here may ask `secrets` for what it does not hold yet: it would look in this computer's own store.
    pub fn with_secrets(name: &str, secrets: SecretsState) -> Self {
        let mut context = mock_context(noop_assets());
        context.config_mut().identifier = format!("unstuck-test-{name}-{}", std::process::id());
        let app = mock_builder()
            .manage(secrets)
            .manage(SettingsStore::default())
            .manage(DevicesState::default())
            .manage(HttpClient::default())
            .manage(SidecarManager::default())
            .manage(CuEngines::default())
            .manage(CuSwitch::default())
            .manage(Choosing::default())
            .manage(CuRemote::default())
            .manage(AuxiliaryPromptState::default())
            .build(context)
            .unwrap();
        let data_dir = app.path().app_data_dir().unwrap();
        let _ = std::fs::remove_dir_all(&data_dir);
        std::fs::create_dir_all(&data_dir).unwrap();
        app.state::<SettingsStore>()
            .load_from(data_dir.join(SETTINGS_FILE));
        app.state::<DevicesState>()
            .load_from(data_dir.join(DEVICES_FILE));
        Self { app, data_dir }
    }

    pub fn window(&self, label: &str) -> Window<MockRuntime> {
        let window = tauri::WebviewWindowBuilder::new(&self.app, label, Default::default());
        window.build().unwrap().as_ref().window()
    }
}

impl Deref for TestApp {
    type Target = AppHandle<MockRuntime>;

    fn deref(&self) -> &Self::Target {
        self.app.handle()
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        self.state::<CuEngines>().stop_all(Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&self.data_dir);
        // On Windows another one.
        if let Ok(local) = self.path().app_local_data_dir() {
            let _ = std::fs::remove_dir_all(local);
        }
    }
}

/// For what an engine of a test keeps, so that none uses the folder of the person who runs the tests.
pub fn state() -> PathBuf {
    std::env::temp_dir().join(format!("unstuck-test-state-{}", std::process::id()))
}

/// The engine from `computer-use`, only to read a settings file. `dir` is of the test.
pub fn reads(
    program: &std::path::Path,
    dir: &std::path::Path,
    file: &std::path::Path,
) -> std::process::Output {
    let mut plan6 = std::process::Command::new(program);
    plan6.arg("--config").arg(file).arg("unfinished");
    plan6.env("PLAN6_STATE", dir.join("state"));
    plan6.current_dir(dir).output().unwrap()
}

/// The stand-in for the engine of computer use.
pub fn stand_in() -> CuSpawn {
    let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake-plan6.mjs");
    CuSpawn {
        program: "node".into(),
        args: vec![fake.into(), "host".into()],
        env: vec![("PLAN6_FAKE_MS".into(), "10".into())],
        path: None,
        serial: None,
        blocked: Vec::new,
        log: None,
        runs: None,
        state: state(),
    }
}

/// A program for a test. Another one writes it: while this one has it open for that, a program that another test starts
/// just then gets it too, and it could not be run ("text file busy").
#[cfg(unix)]
pub fn script(file: &std::path::Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    let mut write = std::process::Command::new("/bin/sh");
    write.args(["-c", "printf '#!/bin/sh\\n%s\\n' \"$1\" > \"$0\""]);
    assert!(write.arg(file).arg(text).status().unwrap().success());
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

pub fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
