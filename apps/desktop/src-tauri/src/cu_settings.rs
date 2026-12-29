//! Settings of computer use on this computer, the models that all devices share, and the switch that starts and stops
//! the engine here. The app keeps them in a file of its own and writes the engine's settings file (`plan6.toml`) from
//! it. Model keys are in neither: these files hold only the names of the environment variables that carry them (see
//! `secrets.rs`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime};

use crate::computer_use::{ComputerUseManager, CuEngines, CuSpawn, HERE};
use crate::cu_blocked;
use crate::cu_copy::record::{self, Record};
use crate::cu_devices;
use crate::cu_hidden;
use crate::cu_link;
use crate::cu_permits;
use crate::cu_storage::Checked;
use crate::secrets::{is_model_key_name, SecretsState, MODEL_KEY_NAME_RULE};
use crate::settings::write_atomic;
use crate::sidecar::QUIT_TIMEOUT;

const SETTINGS_FILE: &str = "computer-use.json";
/// In the folder of each engine.
const ENGINE_FILE: &str = "plan6.toml";
/// Counts the texts on the page that say what is sent to the model services, for this computer and for phones. Make it
/// one more when something new is sent: everybody is then asked once more before the next goal.
pub(crate) const CONSENT_VERSION: u64 = 2;
/// The same for the text about media folders, `MEDIA_TEXT` on the page: small and larger versions of photos and videos in
/// them, their names and dates, what the chosen ones show, and the path of a folder without any. Who agreed to an older
/// one is asked again before the next folder is added.
pub(crate) const MEDIA_CONSENT_VERSION: u64 = 1;
const PROGRAM: &str = if cfg!(windows) { "plan6.exe" } else { "plan6" };
const PROGRAM_VARIABLE: &str = "UNSTUCK_PLAN6_BIN";
/// Seconds that the mouse and keyboard have to be left alone before the agent goes on.
const QUIET: u32 = 5;
/// So many of the newest photos and videos in the media folders are looked through.
const NEWEST: u32 = 100;
/// Larger files are not copied.
pub(crate) const MOST_MB: u32 = 500;
/// This app, as a person or the system may call it (its program is `unstuck-desktop`). In here the agent could answer
/// its own questions.
const OWN_NAMES: [&str; 3] = ["Unstuck", "Unstuck Desktop", "unstuck-desktop"];

/// Stands in the engine's settings while no app is ticked: the engine refuses an empty list, but has to run to say
/// which apps there are. It compares whole names, so this allows nothing.
const NO_APP_PLACEHOLDER: &str = "(no app ticked yet)";

pub(crate) const GOAL_UNDER_WAY: &str = "Stop the current task first.";
pub(crate) const STILL_OLD: &str = "A task is under way here, so this device goes on with the models and keys from before. It starts again with the new ones after the task.";
const NOT_FORGOTTEN: &str =
    "The notes about the last copy could not be deleted, so nothing was copied. Try it once more.";
pub(crate) const NO_PROGRAM: &str = "Computer use is not part of this build yet.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Api {
    Openai,
    Anthropic,
}

/// A model service, in the words of `plan6.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRef {
    /// Only for the planner: the quick model has one interface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<Api>,
    /// `{NAME}` in it stands for the environment variable NAME.
    pub url: String,
    pub model: String,
    /// The name of the environment variable that carries the key, never the key.
    pub key_env: String,
    /// Dollars per million tokens, for the spending limit.
    pub price_in: f64,
    /// Only for the planner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_out: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CuSettings {
    pub enabled: bool,
    /// The only apps the agent may use.
    pub apps: Vec<String>,
    pub max_steps: u32,
    /// For each goal.
    pub max_dollars: f64,
    pub planner: ModelRef,
    pub quick: ModelRef,
}

impl Default for CuSettings {
    /// The same as in `computer-use/plan6.*.example.toml`, but off and without apps.
    fn default() -> Self {
        Self {
            enabled: false,
            apps: Vec::new(),
            max_steps: 60,
            max_dollars: 0.25,
            planner: ModelRef {
                api: Some(Api::Openai),
                url: "https://api.cloudflare.com/client/v4/accounts/{CLOUDFLARE_ACCOUNT_ID}/ai/v1"
                    .into(),
                model: "@cf/deepseek-ai/deepseek-v4.1-flash-1214".into(),
                key_env: "CLOUDFLARE_API_TOKEN".into(),
                price_in: 0.30,
                price_out: Some(1.20),
            },
            quick: ModelRef {
                api: None,
                url: "https://api.typesafe.ai".into(),
                model: "jev-1.16.0".into(),
                key_env: "TYPESAFE_API_KEY".into(),
                price_in: 0.042,
                price_out: None,
            },
        }
    }
}

impl CuSettings {
    pub(crate) fn check(&self) -> Result<(), String> {
        for app in &self.apps {
            // `*` stands for all apps, this one too.
            let mut refused = OWN_NAMES.iter().chain(&["*", NO_APP_PLACEHOLDER]);
            if refused.any(|name| name.eq_ignore_ascii_case(app)) {
                return Err(format!("The agent may not use \"{app}\"."));
            }
        }
        if self.max_steps == 0 {
            return Err("The limit for steps must be at least 1.".into());
        }
        if !self.max_dollars.is_finite() || self.max_dollars <= 0.0 {
            return Err("The limit for dollars must be more than 0.".into());
        }
        if self.planner.api.is_none() || self.planner.price_out.is_none() {
            return Err("The planner needs an interface and a price for its answers.".into());
        }
        for model in [&self.planner, &self.quick] {
            // Does not repeat what was given: it could be a key in the wrong field.
            if !is_model_key_name(&model.key_env) {
                return Err(MODEL_KEY_NAME_RULE.into());
            }
        }
        Ok(())
    }
}

/// The settings kept in `data_dir`; the defaults when there are none or they cannot be read.
pub(crate) fn load(data_dir: &Path) -> CuSettings {
    std::fs::read_to_string(data_dir.join(SETTINGS_FILE))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save(settings: &CuSettings, data_dir: &Path) -> Result<(), String> {
    save_agreed(settings, consent_version(data_dir), data_dir)
}

fn save_agreed(settings: &CuSettings, consent_version: u64, data_dir: &Path) -> Result<(), String> {
    let kept = Kept {
        settings,
        consent_version,
    };
    let raw = serde_json::to_string_pretty(&kept).map_err(|e| e.to_string())?;
    let file = data_dir.join(SETTINGS_FILE);
    if let Ok(old) = std::fs::read(&file) {
        if serde_json::from_slice::<CuSettings>(&old).is_err() {
            keep_aside(&file, &old).map_err(unsaved)?;
        }
    }
    write(&file, &raw)
}

/// Keeps a copy of a file that could not be understood in full, once, before it is written over.
pub(crate) fn keep_aside(file: &Path, raw: &[u8]) -> std::io::Result<()> {
    for n in 1.. {
        let aside = file.with_extension(match n {
            1 => "broken.json".to_string(),
            n => format!("broken-{n}.json"),
        });
        match std::fs::read(&aside) {
            Ok(kept) if kept == raw => break,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("unstuck-desktop: a settings file is damaged; it is kept aside");
                return std::fs::write(aside, raw);
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The settings as they are in the file.
#[derive(Serialize)]
struct Kept<'a> {
    #[serde(flatten)]
    settings: &'a CuSettings,
    consent_version: u64,
}

/// Which text about what is sent the person agreed to last. The first one was not counted.
fn consent_version(data_dir: &Path) -> u64 {
    std::fs::read(data_dir.join(SETTINGS_FILE))
        .ok()
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
        .and_then(|kept| kept["consent_version"].as_u64())
        .unwrap_or_default()
}

/// Whether the person has agreed to what is sent now when the agent works on this computer.
pub(crate) fn has_agreed(data_dir: &Path) -> bool {
    consent_version(data_dir) >= CONSENT_VERSION
}

/// Whether computer use is off for others for no other reason than that.
pub(crate) fn waits_for_consent(data_dir: &Path) -> bool {
    load(data_dir).enabled && !has_agreed(data_dir)
}

pub(crate) fn agree(data_dir: &Path) -> Result<(), String> {
    save_agreed(&load(data_dir), CONSENT_VERSION, data_dir)
}

fn write(file: &Path, text: &str) -> Result<(), String> {
    write_atomic(file, text).map_err(unsaved)
}

fn unsaved(e: std::io::Error) -> String {
    format!("The settings could not be saved: {e}")
}

/// The folder of a device's engine. `device` has to be from the list of devices, not from a window.
pub(crate) fn engine_dir(data_dir: &Path, device: &str) -> PathBuf {
    let here = data_dir.join("computer-use");
    if device == HERE {
        here
    } else {
        here.join(device)
    }
}

/// Where the engine keeps its logs and pictures of the screen.
pub(crate) fn runs_dir(engine_dir: &Path) -> PathBuf {
    engine_dir.join("runs")
}

pub(crate) fn text(path: &Path) -> Result<&str, String> {
    path.to_str()
        .ok_or_else(|| "The app's folder has a name that cannot be used.".into())
}

/// What the engine reads. It refuses fields that it does not know.
#[derive(Serialize)]
struct EngineSettings<'a> {
    runs: &'a str,
    /// The program that runs on the phone.
    #[serde(skip_serializing_if = "Option::is_none")]
    driver: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    phone: Option<EnginePhone<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    desktop: Option<EngineDesktop>,
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<EngineFiles<'a>>,
    planner: &'a ModelRef,
    decider: ModelRef,
    memory: Off,
    keep: Off,
    rules: EngineRules<'a>,
}

/// `memory`: the engine would keep notes about what worked in an app, in the folder with the logs, and pay the planner to
/// write them. Without memory it uses no lessons either. `keep`: it would keep pictures and recordings of the screen, and
/// what was in posts, when a goal asks for that. The page does not say so, and has no place to see or delete them.
#[derive(Serialize)]
struct Off {
    off: bool,
}

#[derive(Serialize)]
struct EnginePhone<'a> {
    connect: &'static str,
    serial: &'a str,
}

#[derive(Serialize)]
struct EngineDesktop {
    connect: &'static str,
    quiet: u32,
}

/// Either what the agent may choose from, or what is copied.
#[derive(Default, Serialize)]
struct EngineFiles<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<&'a str>,
    /// In `folder` and on the phone. Written also when it is empty: the engine has a folder of its own for this.
    folders: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_mb: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    from: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    newest: Option<u32>,
}

#[derive(Serialize)]
struct EngineRules<'a> {
    apps: &'a [String],
    max_steps: u32,
    max_dollars: f64,
    /// The engine reads those of the ticked apps unless this is `false`.
    #[serde(skip_serializing_if = "Option::is_none")]
    notifications: Option<bool>,
}

/// Writes the engine's settings file and returns where it is. `platform` is a name as in `std::env::consts::OS`; the
/// settings are the same for each one that has a desktop the engine can use.
pub fn write_plan6_toml(
    settings: &CuSettings,
    data_dir: &Path,
    platform: &str,
) -> Result<PathBuf, String> {
    if !matches!(platform, "macos" | "windows" | "linux") {
        return Err(format!("Computer use does not work on {platform}."));
    }
    let (folder, nothing) = (engine_dir(data_dir, HERE), Checked::default());
    write_engine_settings(settings, &folder, &Target::Here, &nothing)
}

/// What an engine works on.
pub(crate) enum Target<'a> {
    Here,
    /// `driver` is a full path.
    Phone {
        serial: &'a str,
        driver: &'a Path,
    },
}

/// Writes `copy.toml`, for the program that copies the shared folder, and returns where it is, with what is remembered of
/// that folder. `None` when nothing is shared.
pub(crate) fn write_copy_settings(
    settings: &CuSettings,
    engine_dir: &Path,
    target: &Target,
    storage: &Checked,
) -> Result<Option<(PathBuf, Record)>, String> {
    let Some(shared) = storage.shared.as_ref().filter(|shared| shared.on) else {
        return Ok(None);
    };
    let files = EngineFiles {
        folder: Some(text(&shared.parent)?),
        folders: vec![&shared.on_phone],
        max_mb: Some(MOST_MB),
        ..EngineFiles::default()
    };
    let file = engine_dir.join("copy.toml");
    let text = engine_settings(settings, &copy_runs(engine_dir), target, Some(files))?;
    // Also when the settings were changed in another way than by the page.
    let is_same = is_same_copy(&file, &text);
    let record = Record::begin(&copy_runs(engine_dir), is_same).map_err(|_| NOT_FORGOTTEN)?;
    write(&file, &text)?;
    Ok(Some((file, record)))
}

/// The engine holds a lock in its own `runs` for as long as it runs. What was copied is noted in here, so it also stays
/// when the logs are deleted.
fn copy_runs(engine_dir: &Path) -> PathBuf {
    engine_dir.join("copy")
}

/// Before other folders are shared, or the same ones after a time without copies.
pub(crate) fn forget_copied(engine_dir: &Path) -> std::io::Result<()> {
    record::forget(&copy_runs(engine_dir))
}

/// Whether `file` was written for the same phone and the same folders as `text`.
fn is_same_copy(file: &Path, text: &str) -> bool {
    let read = |text: &str| text.parse::<toml::Table>().ok();
    let before = std::fs::read_to_string(file).ok();
    let (before, now) = (before.and_then(|text| read(&text)), read(text));
    let is_same = |(before, now): (toml::Table, toml::Table)| {
        ["phone", "files"]
            .iter()
            .all(|part| before.get(*part) == now.get(*part))
    };
    before.zip(now).is_some_and(is_same)
}

/// The media folders in the `plan6.toml` of a device. `None` when it cannot be read.
pub(crate) fn engine_media(engine_dir: &Path) -> Option<Vec<PathBuf>> {
    let raw = std::fs::read_to_string(engine_dir.join(ENGINE_FILE)).ok()?;
    let read: toml::Table = raw.parse().ok()?;
    let Some(files) = read.get("files") else {
        return Some(Vec::new());
    };
    let from = files.get("from")?.as_array()?.iter();
    from.map(|folder| folder.as_str().map(PathBuf::from))
        .collect()
}

/// For `work` that writes `plan6.toml` for an engine that then may not be started again. When it fails, the file is put
/// back, so that it says what the engine that goes on has read.
pub(crate) fn or_put_back<T>(
    engine_dir: &Path,
    work: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let file = engine_dir.join(ENGINE_FILE);
    let before = std::fs::read(&file).ok();
    work().inspect_err(|_| {
        let _ = match before {
            Some(before) => write_atomic(&file, before),
            None => std::fs::remove_file(&file),
        };
    })
}

/// Writes `plan6.toml` in the folder of a device and returns where it is.
pub(crate) fn write_engine_settings(
    settings: &CuSettings,
    engine_dir: &Path,
    target: &Target,
    storage: &Checked,
) -> Result<PathBuf, String> {
    let from = storage.media.iter().map(|folder| text(folder));
    let from = from.collect::<Result<Vec<_>, _>>()?;
    let files = (!from.is_empty()).then(|| EngineFiles {
        from,
        newest: Some(NEWEST),
        ..EngineFiles::default()
    });
    let file = engine_dir.join(ENGINE_FILE);
    let text = engine_settings(settings, &runs_dir(engine_dir), target, files)?;
    write(&file, &text)?;
    Ok(file)
}

fn engine_settings(
    settings: &CuSettings,
    runs: &Path,
    target: &Target,
    files: Option<EngineFiles>,
) -> Result<String, String> {
    settings.check()?;
    let none = [NO_APP_PLACEHOLDER.to_string()];
    let apps = if settings.apps.is_empty() {
        &none[..]
    } else {
        &settings.apps
    };
    let (driver, phone, desktop) = match target {
        Target::Here => (
            None,
            None,
            Some(EngineDesktop {
                connect: "here",
                quiet: QUIET,
            }),
        ),
        Target::Phone { serial, driver } => (
            Some(text(driver)?),
            Some(EnginePhone {
                connect: "adb",
                serial,
            }),
            None,
        ),
    };
    toml::to_string(&EngineSettings {
        runs: text(runs)?,
        driver,
        phone,
        desktop,
        files,
        planner: &settings.planner,
        decider: ModelRef {
            api: None,
            price_out: None,
            ..settings.quick.clone()
        },
        memory: Off { off: true },
        keep: Off { off: true },
        rules: EngineRules {
            apps,
            max_steps: settings.max_steps,
            max_dollars: settings.max_dollars,
            // The text that the person agreed to says it for phones only.
            notifications: matches!(target, Target::Here).then_some(false),
        },
    })
    .map_err(|e| e.to_string())
}

/// The engine: the program that `UNSTUCK_PLAN6_BIN` names, or else the one in `resource_dir`, the folder of the app's
/// own program. `None` when it is not there.
pub fn cu_program(resource_dir: &Path) -> Option<PathBuf> {
    find_file(resource_dir, PROGRAM, std::env::var_os(PROGRAM_VARIABLE))
}

/// The file that the environment names, or else the one called `name` in `resource_dir`.
pub(crate) fn find_file(
    resource_dir: &Path,
    name: &str,
    named: Option<OsString>,
) -> Option<PathBuf> {
    let file = named
        .filter(|n| !n.is_empty())
        .map_or_else(|| resource_dir.join(name), PathBuf::from);
    file.is_file().then_some(file)
}

pub(crate) fn installed_program() -> Option<PathBuf> {
    cu_program(std::env::current_exe().ok()?.parent()?)
}

pub(crate) fn no_goal(under_way: bool) -> Result<(), String> {
    if under_way {
        return Err(GOAL_UNDER_WAY.into());
    }
    Ok(())
}

/// Takes over `next`: starts the engine (again) when it is on, stops it when it is off. When it cannot be switched on,
/// everything stays as it was. Switching off always works, but wrong settings that come with it are not kept. Blocks.
fn change(
    next: &CuSettings,
    (data_dir, state): (&Path, PathBuf),
    program: Option<PathBuf>,
    manager: &ComputerUseManager,
    keys: impl FnOnce() -> Vec<(String, String)>,
    start: impl FnOnce(CuSpawn),
    stop: impl FnOnce(),
) -> Result<(), String> {
    if !next.enabled {
        let checked = next.check();
        let saved = if checked.is_ok() {
            save(next, data_dir)
        } else {
            // It still has to be off after a restart.
            let stored = CuSettings {
                enabled: false,
                ..load(data_dir)
            };
            save(&stored, data_dir)
        };
        // After saving, since it can take seconds, but also when saving failed.
        stop();
        return saved.and(checked);
    }
    no_goal(manager.goal_under_way())?;
    let program = program.ok_or(NO_PROGRAM)?;
    let file = write_plan6_toml(next, data_dir, std::env::consts::OS)?;
    let runs = runs_dir(&engine_dir(data_dir, HERE));
    let spawn = CuSpawn {
        program,
        args: vec!["--config".into(), text(&file)?.into(), "host".into()],
        env: keys(),
        path: None,
        serial: None,
        blocked: cu_blocked::here,
        log: Some(runs.clone()),
        runs: Some(runs),
        state,
    };
    // Reading the keys can take a while.
    no_goal(!manager.begin_restart())?;
    // The text about what is sent is beside the switch.
    let consent = if load(data_dir).enabled {
        consent_version(data_dir)
    } else {
        CONSENT_VERSION
    };
    save_agreed(next, consent, data_dir).inspect_err(|_| manager.go_on())?;
    start(spawn);
    Ok(())
}

/// Takes over `next` with `change`. When that changed the models, which all devices share, `restart_phones` follows:
/// the engines read them when they start.
fn change_shared(
    next: &CuSettings,
    data_dir: &Path,
    phone_at_work: bool,
    change: impl Fn(&CuSettings) -> Result<(), String>,
    restart_phones: impl FnOnce(),
) -> Result<(), String> {
    let before = load(data_dir);
    let same_models = |s: &CuSettings| s.planner == before.planner && s.quick == before.quick;
    if phone_at_work && !same_models(next) {
        if !next.enabled {
            change(&CuSettings {
                enabled: false,
                ..before.clone()
            })?;
        }
        return Err(GOAL_UNDER_WAY.into());
    }
    let changed = change(next);
    if !same_models(&load(data_dir)) {
        restart_phones();
    }
    changed
}

/// What to say when an engine could not be started again after a change that is for all devices. It must not go on with
/// the service and key from before, except with a goal under way, which goes on to its result. The restart then follows
/// (`restart_in_background`). Blocks.
pub(crate) fn not_restarted(manager: &ComputerUseManager, error: String) -> String {
    if manager.restart_later() {
        return STILL_OLD.into();
    }
    manager.stop(QUIT_TIMEOUT);
    error
}

/// Deletes all in the folder `runs`. What the person allowed for good stays, with the record of its uses, as long as
/// there is something in it. Follows no link, and goes on after an error.
fn delete_all_but_permits(runs: &Path) -> std::io::Result<()> {
    if !std::fs::symlink_metadata(runs)?.is_dir() {
        // For a link this deletes only the link.
        return std::fs::remove_dir_all(runs);
    }
    let mut result = Ok(());
    let mut keeps = false;
    let none_left = cu_permits::none_left(runs);
    for entry in std::fs::read_dir(runs)? {
        let deleted = entry.and_then(|entry| {
            let kind = entry.file_type()?;
            let is_kept = |name| entry.file_name() == name;
            if kind.is_file() && !none_left && cu_permits::FILES.into_iter().any(is_kept) {
                keeps = true;
                Ok(())
            } else if kind.is_dir() {
                std::fs::remove_dir_all(entry.path())
            } else {
                // On Windows a link to a folder is deleted like a folder. That deletes only the link.
                std::fs::remove_file(entry.path()).or_else(|e| match kind.is_symlink() {
                    true => std::fs::remove_dir(entry.path()),
                    false => Err(e),
                })
            }
        });
        result = result.and(deleted);
    }
    if result.is_ok() && !keeps {
        return std::fs::remove_dir(runs);
    }
    result
}

/// Deletes the engine's logs and pictures. Stops the engine, which has files open there. Blocks.
fn delete_runs(
    engine_dir: &Path,
    manager: &ComputerUseManager,
    tried: impl FnOnce(),
) -> Result<(), String> {
    no_goal(!manager.begin_restart())?;
    manager.stop(QUIT_TIMEOUT);
    let removed = delete_all_but_permits(&runs_dir(engine_dir));
    tried();
    match removed {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("Not everything could be deleted: {e}"))
        }
        _ => Ok(()),
    }
}

/// Lets one change at a time write the files and start or stop the engine.
#[derive(Default)]
pub struct CuSwitch(Mutex<()>);

impl CuSwitch {
    pub(crate) fn alone<T>(&self, work: impl FnOnce() -> T) -> T {
        let _alone = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        work()
    }
}

pub(crate) fn data_dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    app.path().app_data_dir().map_err(|e| e.to_string())
}

pub(crate) fn change_in_app<R: Runtime>(
    app: &AppHandle<R>,
    next: &CuSettings,
) -> Result<(), String> {
    let engines = app.state::<CuEngines>();
    let manager = engines.engine(HERE);
    let data_dir = data_dir(app)?;
    let state = cu_hidden::state_dir(app)?;
    change_shared(
        next,
        &data_dir,
        engines.phone_at_work(),
        |next| {
            change(
                next,
                (&data_dir, state.clone()),
                installed_program(),
                &manager,
                || app.state::<SecretsState>().model_key_env(),
                |spawn| {
                    cu_link::switched(app, has_agreed(&data_dir));
                    engines.start(app, HERE, cu_devices::HERE_NAME, spawn);
                },
                || {
                    cu_link::switched(app, false);
                    manager.stop(QUIT_TIMEOUT);
                },
            )
        },
        || cu_devices::start_phones(app, None),
    )
}

/// Starts the engine (again) if the person has switched it on and this build has it.
fn start_if_on<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let data_dir = data_dir(app)?;
    let settings = load(&data_dir);
    if !settings.enabled || installed_program().is_none() {
        return Ok(());
    }
    // Also when it does not start. For others this computer is off until the person has agreed.
    cu_link::switched(app, has_agreed(&data_dir));
    change_in_app(app, &settings)
        .map_err(|e| not_restarted(&app.state::<CuEngines>().engine(HERE), e))
}

/// For when the app starts, or goes on after all. Returns at once.
pub fn start_in_background<R: Runtime>(app: AppHandle<R>) {
    std::thread::spawn(move || {
        app.state::<CuSwitch>().alone(|| {
            if let Err(e) = start_if_on(&app) {
                eprintln!("unstuck-desktop: computer use was not started: {e}");
            }
            if let Ok(data_dir) = data_dir(&app) {
                cu_devices::tidy(&data_dir);
            }
            cu_devices::start_phones(&app, None);
        });
    });
}

/// For an engine whose restart waited for a goal that is over now.
pub(crate) fn restart_in_background<R: Runtime>(app: AppHandle<R>, device: String) {
    std::thread::spawn(move || {
        app.state::<CuSwitch>().alone(|| {
            if device != HERE {
                cu_devices::start_phones(&app, Some(&device));
            } else if let Err(why) = start_if_on(&app) {
                say_here(&app, &why);
            }
        });
    });
}

/// Says on the page of this computer why its engine did not start again.
fn say_here<R: Runtime>(app: &AppHandle<R>, why: &str) {
    let engines = app.state::<CuEngines>();
    engines.not_started(app, HERE, cu_devices::HERE_NAME, why);
}

/// The key is stored by then. That an engine goes on with the old one until its goal is over is not an error of that.
fn key_is_stored(started: Result<(), String>, say: impl FnOnce(&str)) -> Result<(), String> {
    match started {
        Err(why) if why == STILL_OLD => {
            say(&why);
            Ok(())
        }
        started => started,
    }
}

/// Runs work that can block for seconds away from the main thread, one at a time.
pub(crate) async fn alone_in_background<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&AppHandle<R>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<CuSwitch>().alone(|| work(&app)))
        .await
        .map_err(|e| e.to_string())?
}

/// Waits for a change that is under way, so that no screen starts from settings that are about to be old.
/// For the main window only, like the other commands here.
#[tauri::command]
pub async fn cu_get_settings<R: Runtime>(app: AppHandle<R>) -> Result<CuSettings, String> {
    alone_in_background(app, |app| Ok(load(&data_dir(app)?))).await
}

#[tauri::command]
pub async fn cu_set_settings<R: Runtime>(
    app: AppHandle<R>,
    next: CuSettings,
) -> Result<(), String> {
    alone_in_background(app, move |app| change_in_app(app, &next)).await
}

/// The engines get their keys when they start, so they are started again.
#[tauri::command]
pub async fn cu_set_model_key<R: Runtime>(
    app: AppHandle<R>,
    name: String,
    value: String,
) -> Result<(), String> {
    alone_in_background(app, move |app| {
        no_goal(app.state::<CuEngines>().goal_under_way())?;
        app.state::<SecretsState>().set_model_key(&name, &value)?;
        cu_devices::start_phones(app, None);
        key_is_stored(start_if_on(app), |why| say_here(app, why))
    })
    .await
}

/// Whether there is a key, never the key.
#[tauri::command]
pub async fn cu_has_model_key<R: Runtime>(app: AppHandle<R>, name: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<SecretsState>().has_model_key(&name))
        .await
        .map_err(|e| e.to_string())
}

/// The engine makes its folder when it starts, so it is started again. Without a device it is this computer.
#[tauri::command]
pub async fn cu_delete_runs<R: Runtime>(
    app: AppHandle<R>,
    device: Option<String>,
) -> Result<(), String> {
    alone_in_background(app, move |app| {
        let device = device.as_deref().unwrap_or(HERE);
        let data_dir = data_dir(app)?;
        cu_devices::check_known(&data_dir, device)?;
        let manager = app.state::<CuEngines>().engine(device);
        no_goal(manager.goal_under_way())?;
        // Also when something could not be deleted: the engine has been stopped.
        let deleted = delete_runs(&engine_dir(&data_dir, device), &manager, || {
            if device == HERE {
                cu_link::runs_deleted(app);
            }
        });
        let started = if device == HERE {
            start_if_on(app)
        } else {
            cu_devices::start_phone_if_on(app, device)
        };
        deleted.and(started)
    })
    .await
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::{Cell, RefCell};
    use tauri::async_runtime::block_on;

    use crate::cu_link::tests::has_node;
    use crate::cu_storage::{Shared, Storage};
    use crate::test_app::{stand_in, until, TestApp};

    /// A folder of its own that goes away with the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            // A space and a letter outside ASCII have to survive the settings file.
            let dir = std::env::temp_dir().join(format!("cu {name} é {}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn on(apps: &[&str]) -> CuSettings {
        CuSettings {
            enabled: true,
            apps: apps.iter().map(|a| a.to_string()).collect(),
            ..CuSettings::default()
        }
    }

    fn written(settings: &CuSettings, dir: &Path) -> toml::Table {
        let file = write_plan6_toml(settings, dir, "macos").unwrap();
        assert_eq!(file, dir.join("computer-use").join("plan6.toml"));
        std::fs::read_to_string(file).unwrap().parse().unwrap()
    }

    #[test]
    fn it_is_off_at_first_and_the_rest_is_as_in_the_example() {
        let d = CuSettings::default();
        assert!(!d.enabled);
        assert!(d.apps.is_empty());

        let mut example: toml::Table =
            include_str!("../../../../computer-use/plan6.mac.example.toml")
                .parse()
                .unwrap();
        let folder = Folder::new("defaults");
        let mut ours = written(&d, &folder.0);
        // The app says where the runs go and which apps are allowed, and `links` is empty anyway.
        ours.remove("runs");
        for t in [&mut example, &mut ours] {
            let rules = t["rules"].as_table_mut().unwrap();
            rules.remove("apps");
            rules.remove("links");
        }
        nothing_is_kept(&mut ours);
        // What the person agreed to for this computer says nothing of notifications.
        let rules = ours["rules"].as_table_mut().unwrap();
        assert_eq!(rules.remove("notifications"), Some(false.into()));
        assert_eq!(ours, example);
    }

    /// The engine keeps notes about earlier goals, and pictures and recordings of the screen, unless it is told not to.
    pub(crate) fn nothing_is_kept(ours: &mut toml::Table) {
        for part in ["memory", "keep"] {
            let part = ours.remove(part).expect("on without this");
            assert_eq!(part, toml::Value::Table(toml::toml! { off = true }));
        }
    }

    /// Each way to write settings of an engine, with the settings that it wrote.
    fn all_written(settings: &CuSettings, dir: &Path) -> Vec<(&'static str, String)> {
        let driver = dir.join("driver.jar");
        let phone = Target::Phone {
            serial: "SERIAL1",
            driver: &driver,
        };
        let shared = Shared {
            on: true,
            parent: dir.join("shared"),
            on_phone: "Unstuck".into(),
        };
        let with = |shared, media: &[PathBuf]| {
            Checked::from(Storage {
                shared,
                media: media.to_vec(),
            })
        };
        let (none, media) = (with(None, &[]), with(None, &[dir.join("photos")]));
        let shares = with(Some(shared), &[]);
        let of = |name: &str| dir.join(name);
        let (copy, _) = write_copy_settings(settings, &of("copy"), &phone, &shares)
            .unwrap()
            .unwrap();
        [
            (
                "here",
                write_plan6_toml(settings, dir, std::env::consts::OS).unwrap(),
            ),
            (
                "phone",
                write_engine_settings(settings, &of("a"), &phone, &none).unwrap(),
            ),
            (
                "media",
                write_engine_settings(settings, &of("b"), &phone, &media).unwrap(),
            ),
            ("copy", copy),
        ]
        .map(|(name, file)| (name, std::fs::read_to_string(file).unwrap()))
        .into()
    }

    #[test]
    fn no_engine_keeps_pictures_and_only_phones_have_their_notifications_read() {
        let folder = Folder::new("all files");
        for settings in [on(&["TextEdit"]), on(&[]), CuSettings::default()] {
            for (name, text) in all_written(&settings, &folder.0) {
                let mut read: toml::Table = text.parse().unwrap();
                nothing_is_kept(&mut read);
                let notifications = read["rules"].get("notifications");
                let off = toml::Value::Boolean(false);
                assert_eq!(notifications, (name == "here").then_some(&off), "{name}");
                assert!(!read.contains_key("music"), "{name}");
                assert!(!text.contains("for_others"), "{name}");
            }
        }
    }

    #[test]
    fn the_real_engine_reads_every_file() {
        let Some(program) = crate::cu_devices::tests::real_engine() else {
            return;
        };
        let folder = Folder::new("real");
        for (name, text) in all_written(&on(&["TextEdit"]), &folder.0) {
            let file = folder.0.join("read.toml");
            std::fs::write(&file, text).unwrap();
            let read = crate::test_app::reads(&program, &folder.0, &file);
            assert!(read.status.success(), "{name}: {read:?}");
        }
    }

    /// A stop or a full disk must not leave half of one, which the engine would refuse.
    #[test]
    fn a_settings_file_is_replaced_and_never_written_over() {
        let folder = Folder::new("replaced");
        let shared = crate::cu_storage::Shared {
            on: true,
            parent: folder.0.join("files"),
            on_phone: "Unstuck".into(),
        };
        let storage = Checked::from(crate::cu_storage::Storage {
            shared: Some(shared),
            ..Default::default()
        });
        let target = Target::Here;
        let write_all = |settings: &CuSettings| {
            save(settings, &folder.0).unwrap();
            write_engine_settings(settings, &folder.0, &target, &storage).unwrap();
            write_copy_settings(settings, &folder.0, &target, &storage).unwrap();
        };
        write_all(&on(&["Notes"]));
        let files = [SETTINGS_FILE, ENGINE_FILE, "copy.toml"].map(|name| folder.0.join(name));
        let before = files.each_ref().map(|file| {
            let old = file.with_extension("old");
            std::fs::hard_link(file, &old).unwrap();
            (std::fs::read(&old).unwrap(), old)
        });
        write_all(&on(&["TextEdit"]));
        let failed = or_put_back(&folder.0, || {
            write_engine_settings(&on(&["Mail"]), &folder.0, &target, &storage)?;
            Err::<(), _>("x".to_string())
        });
        assert!(failed.is_err());
        for (file, (text, old)) in files.iter().zip(before) {
            assert_eq!(std::fs::read(old).unwrap(), text, "{file:?}");
            let now = std::fs::read_to_string(file).unwrap();
            assert!(now.contains("TextEdit"), "{now}");
            assert!(!file.with_extension("new").exists());
        }
    }

    #[test]
    fn the_file_of_an_older_version_is_written_anew_at_the_start() {
        let folder = Folder::new("older");
        let file = engine_dir(&folder.0, HERE).join(ENGINE_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let older = "[memory]\noff = true\n[rules]\napps = [\"TextEdit\"]\n";
        std::fs::write(&file, older).unwrap();
        save(&on(&["TextEdit"]), &folder.0).unwrap();
        let manager = ComputerUseManager::new();
        let (result, started) = try_change(&load(&folder.0), &folder.0, Some("plan6"), &manager);
        assert_eq!(result, Ok(()));
        let started = started.unwrap();
        assert_eq!(started.args[1], file.to_str().unwrap());
        // This computer can say itself what is wrong with it, and where to read the rest.
        assert!(std::ptr::fn_addr_eq(
            started.blocked,
            cu_blocked::here as fn() -> Vec<&'static str>
        ));
        assert_eq!(started.log, Some(runs_dir(&engine_dir(&folder.0, HERE))));
        assert_eq!(started.runs, started.log);
        let mut read: toml::Table = std::fs::read_to_string(file).unwrap().parse().unwrap();
        nothing_is_kept(&mut read);
        assert_eq!(read["rules"]["notifications"].as_bool(), Some(false));
    }

    #[test]
    fn settings_are_kept_in_a_file() {
        let folder = Folder::new("round-trip");
        let dir = folder.0.join("not there yet");
        assert_eq!(load(&dir), CuSettings::default());
        let mut settings = on(&["TextEdit"]);
        settings.max_steps = 7;
        settings.max_dollars = 1.5;
        settings.planner.api = Some(Api::Anthropic);
        settings.quick.model = "other".into();
        save(&settings, &dir).unwrap();
        assert!(dir.join("computer-use.json").is_file());
        assert_eq!(load(&dir), settings);
        // Off, not a guess, when the file cannot be understood.
        std::fs::write(dir.join("computer-use.json"), r#"{"enabled":true"#).unwrap();
        assert_eq!(load(&dir), CuSettings::default());
    }

    #[test]
    fn the_engine_gets_a_full_path_and_exactly_the_ticked_apps() {
        let folder = Folder::new("toml");
        let apps = ["TextEdit", r#"A "quoted" \ name"#];
        let toml = written(&on(&apps), &folder.0);
        let runs = Path::new(toml["runs"].as_str().unwrap());
        assert!(runs.is_absolute());
        assert_eq!(runs, folder.0.join("computer-use").join("runs"));
        assert_eq!(toml["desktop"]["connect"].as_str(), Some("here"));
        assert_eq!(toml["desktop"]["quiet"].as_integer(), Some(5));
        let listed: Vec<_> = toml["rules"]["apps"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|a| a.as_str())
            .collect();
        assert_eq!(listed, apps);
        assert!(!listed.contains(&NO_APP_PLACEHOLDER));

        let none = written(&on(&[]), &folder.0);
        assert_eq!(
            none["rules"]["apps"],
            toml::Value::from(vec!["(no app ticked yet)"])
        );
    }

    #[test]
    fn without_a_ticked_app_the_app_itself_keeps_an_empty_list() {
        let folder = Folder::new("none");
        let manager = ComputerUseManager::new();
        let (result, started) = try_change(&on(&[]), &folder.0, Some("plan6"), &manager);
        assert_eq!(result, Ok(()));
        assert!(started.is_some());
        assert!(load(&folder.0).apps.is_empty());
        let kept = std::fs::read_to_string(folder.0.join(SETTINGS_FILE)).unwrap();
        assert!(!kept.contains(NO_APP_PLACEHOLDER));
    }

    #[test]
    fn the_quick_model_gets_only_the_fields_that_the_engine_knows() {
        let folder = Folder::new("quick");
        let mut settings = on(&["TextEdit"]);
        settings.quick.api = Some(Api::Openai);
        settings.quick.price_out = Some(1.0);
        let toml = written(&settings, &folder.0);
        let mut fields: Vec<_> = toml["decider"].as_table().unwrap().keys().collect();
        fields.sort();
        assert_eq!(fields, ["key_env", "model", "price_in", "url"]);
    }

    #[test]
    fn settings_that_would_do_harm_are_refused() {
        let folder = Folder::new("refused");
        let refused = |change: &dyn Fn(&mut CuSettings)| {
            let mut settings = on(&["TextEdit"]);
            change(&mut settings);
            write_plan6_toml(&settings, &folder.0, "macos").unwrap_err()
        };
        // It could answer its own questions there. `*` would include it.
        for own in [
            "Unstuck",
            "unstuck desktop",
            "UNSTUCK DESKTOP",
            "unstuck-desktop",
            "*",
            NO_APP_PLACEHOLDER,
            "(No App Ticked Yet)",
        ] {
            let error = refused(&|s| s.apps.push(own.into()));
            assert!(error.contains(own), "{error}");
        }
        for name in ["", "sk-live-123", "lower", "PATH"] {
            // Perhaps a key, put in the wrong field: it must not reach the file or a message.
            for error in [
                refused(&|s| s.planner.key_env = name.into()),
                refused(&|s| s.quick.key_env = name.into()),
            ] {
                assert!(name.is_empty() || !error.contains(name), "{error}");
            }
        }
        refused(&|s| s.planner.api = None);
        refused(&|s| s.planner.price_out = None);
        refused(&|s| s.max_steps = 0);
        for dollars in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            refused(&|s| s.max_dollars = dollars);
        }
        assert!(write_plan6_toml(&on(&["TextEdit"]), &folder.0, "android").is_err());
        assert!(!folder.0.join("computer-use").exists());
        // Another app that only starts like it is fine.
        write_plan6_toml(&on(&["Unstuck Notes"]), &folder.0, "windows").unwrap();
    }

    #[test]
    fn the_program_is_the_one_named_in_the_environment_or_the_one_beside_the_app() {
        let folder = Folder::new("program");
        let beside = folder.0.join(PROGRAM);
        let other = folder.0.join("other");
        let find = |named: Option<&Path>| find_file(&folder.0, PROGRAM, named.map(|p| p.into()));
        assert_eq!(cu_program(&folder.0.join("nowhere")), None);
        assert_eq!(find(None), None);
        std::fs::write(&beside, "").unwrap();
        assert_eq!(find(None), Some(beside.clone()));
        assert_eq!(find(Some(Path::new(""))), Some(beside));
        assert_eq!(find(Some(&other)), None);
        std::fs::write(&other, "").unwrap();
        assert_eq!(find(Some(&other)), Some(other.clone()));
        // A folder is not a program.
        assert_eq!(find(Some(&folder.0)), None);
    }

    /// Changes the settings and returns the answer and how the engine was started, if it was. When it is stopped
    /// instead, the file has to say already that it is off: a screen that opens meanwhile reads it.
    fn try_change(
        next: &CuSettings,
        dir: &Path,
        program: Option<&str>,
        manager: &ComputerUseManager,
    ) -> (Result<(), String>, Option<CuSpawn>) {
        let started = RefCell::new(None);
        let saved_when_stopped = RefCell::new(None);
        let keys = || vec![("CLOUDFLARE_API_TOKEN".to_string(), "sk-secret".to_string())];
        let result = change(
            next,
            (dir, dir.join("state")),
            program.map(PathBuf::from),
            manager,
            keys,
            |s| {
                started.replace(Some(s));
            },
            || {
                saved_when_stopped.replace(Some(load(dir)));
            },
        );
        let saved_when_stopped = saved_when_stopped.into_inner();
        assert_eq!(saved_when_stopped.is_some(), !next.enabled, "stopped");
        if let Some(saved) = saved_when_stopped {
            assert!(!saved.enabled, "stopped before it was saved as off");
            assert_eq!(saved, load(dir));
        }
        (result, started.into_inner())
    }

    #[test]
    fn switching_on_starts_the_engine_with_its_file_and_its_keys() {
        let folder = Folder::new("on");
        let manager = ComputerUseManager::new();
        let (result, started) = try_change(&on(&["TextEdit"]), &folder.0, Some("plan6"), &manager);
        assert_eq!(result, Ok(()));
        let started = started.expect("started");
        let file = folder.0.join("computer-use").join("plan6.toml");
        assert_eq!(started.program, Path::new("plan6"));
        assert_eq!(started.args, ["--config", file.to_str().unwrap(), "host"]);
        assert_eq!(started.env[0].1, "sk-secret");
        assert_eq!(started.state, folder.0.join("state"));
        assert_eq!(load(&folder.0), on(&["TextEdit"]));
        for name in ["computer-use/plan6.toml", "computer-use.json"] {
            let text = std::fs::read_to_string(folder.0.join(name)).unwrap();
            assert!(!text.contains("sk-secret"), "{name}");
        }

        // The same again starts it again: the engine may have given up on wrong settings.
        assert!(
            try_change(&on(&["TextEdit"]), &folder.0, Some("plan6"), &manager)
                .1
                .is_some()
        );
    }

    #[test]
    fn who_agreed_to_an_older_text_is_asked_once_more_and_keeps_the_settings() {
        let folder = Folder::new("consent");
        let dir = &folder.0;
        let file = dir.join(SETTINGS_FILE);
        let read = || -> serde_json::Value {
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap()
        };
        assert!(!has_agreed(dir), "never switched on");
        // As the app wrote it before there was a version.
        let mut settings = on(&["TextEdit"]);
        settings.max_steps = 7;
        std::fs::write(&file, serde_json::to_string(&settings).unwrap()).unwrap();
        assert!(!has_agreed(dir));
        // The engine starts again, or something else changes: that is no yes.
        let manager = ComputerUseManager::new();
        settings.max_steps = 8;
        try_change(&settings, dir, Some("plan6"), &manager)
            .0
            .unwrap();
        assert!(!has_agreed(dir));

        agree(dir).unwrap();
        assert!(has_agreed(dir));
        assert_eq!(load(dir), settings);
        // An older app needs these fields, and does not mind one more.
        let kept = read();
        for (name, value) in serde_json::to_value(&settings)
            .unwrap()
            .as_object()
            .unwrap()
        {
            assert_eq!(&kept[name], value, "{name}");
        }
        // Once: it stays with every later change.
        settings.enabled = false;
        try_change(&settings, dir, None, &manager).0.unwrap();
        settings.apps.push("Notes".into());
        save(&settings, dir).unwrap();
        assert!(has_agreed(dir));
        assert_eq!(load(dir), settings);

        // Who switches it on sees the text beside the switch.
        std::fs::write(&file, serde_json::to_string(&settings).unwrap()).unwrap();
        assert!(!has_agreed(dir));
        settings.enabled = true;
        try_change(&settings, dir, Some("plan6"), &manager)
            .0
            .unwrap();
        assert!(has_agreed(dir));
        // A version that this app does not know is newer, and what is no version is none.
        for (version, agreed) in [(json!(99), true), (json!("2"), false), (json!(1), false)] {
            let mut raw = read();
            raw["consent_version"] = version;
            std::fs::write(&file, raw.to_string()).unwrap();
            assert_eq!(has_agreed(dir), agreed);
        }
    }

    #[test]
    fn nothing_changes_when_it_cannot_be_switched_on() {
        let folder = Folder::new("cannot");
        let manager = ComputerUseManager::new();
        let (result, started) = try_change(&on(&["TextEdit"]), &folder.0, None, &manager);
        assert_eq!(
            result,
            Err("Computer use is not part of this build yet.".into())
        );
        assert!(started.is_none());
        let (result, started) = try_change(&on(&["Unstuck"]), &folder.0, Some("plan6"), &manager);
        assert!(result.is_err() && started.is_none());
        assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 0);
    }

    #[test]
    fn a_damaged_file_is_kept_aside_before_it_is_written_over() {
        let folder = Folder::new("damaged");
        let file = folder.0.join(SETTINGS_FILE);
        let aside = |name: &str| std::fs::read_to_string(folder.0.join(name)).ok();
        save(&on(&["Notes"]), &folder.0).unwrap();
        save(&on(&["TextEdit"]), &folder.0).unwrap();
        assert_eq!(aside("computer-use.broken.json"), None);

        std::fs::write(&file, "[1").unwrap();
        assert_eq!(load(&folder.0), CuSettings::default());
        save(&on(&[]), &folder.0).unwrap();
        assert_eq!(aside("computer-use.broken.json").as_deref(), Some("[1"));
        assert_eq!(load(&folder.0), on(&[]));
        // The same damage again needs no second copy; another one does not take the place of the first.
        for (damage, copies) in [("[1", 1), ("[2", 2)] {
            std::fs::write(&file, damage).unwrap();
            save(&on(&[]), &folder.0).unwrap();
            assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1 + copies);
        }
        assert_eq!(aside("computer-use.broken.json").as_deref(), Some("[1"));
        assert_eq!(aside("computer-use.broken-2.json").as_deref(), Some("[2"));
    }

    #[test]
    fn a_goal_that_came_meanwhile_is_not_ended_by_a_restart() {
        let folder = Folder::new("meanwhile");
        let manager = ComputerUseManager::new();
        let set = |keys: &dyn Fn()| {
            change(
                &on(&["TextEdit"]),
                (&folder.0, folder.0.join("state")),
                Some("plan6".into()),
                &manager,
                || {
                    keys();
                    vec![]
                },
                |_| panic!("started"),
                || panic!("stopped"),
            )
        };
        // The system may ask the person before it gives the keys, and that takes its time.
        let goal = || manager.record(&json!({ "t": "status", "state": "agent" }));
        assert_eq!(set(&goal), Err(GOAL_UNDER_WAY.into()));
        assert_eq!(load(&folder.0), CuSettings::default());
        assert_eq!(not_restarted(&manager, "why".into()), STILL_OLD);
        assert!(!manager.take_restart());
        manager.record(&json!({ "t": "result", "ok": true }));
        assert!(manager.take_restart());
        assert_eq!(not_restarted(&manager, "why".into()), "why");
        assert!(!manager.take_restart());
    }

    #[test]
    fn a_stored_key_is_no_error_when_an_engine_goes_on_with_the_old_one() {
        let store = |started: Result<(), &str>| {
            let said = RefCell::new(vec![]);
            let answer = key_is_stored(started.map_err(String::from), |why| {
                said.borrow_mut().push(why.to_string());
            });
            (answer, said.into_inner())
        };
        assert_eq!(store(Ok(())), (Ok(()), vec![]));
        assert_eq!(store(Err(STILL_OLD)), (Ok(()), vec![STILL_OLD.into()]));
        assert_eq!(store(Err("why")), (Err("why".into()), vec![]));
    }

    #[test]
    fn during_a_goal_it_can_only_be_switched_off() {
        let folder = Folder::new("goal");
        let manager = ComputerUseManager::new();
        manager.record(&json!({ "t": "status", "state": "agent" }));
        let (result, started) = try_change(&on(&["TextEdit"]), &folder.0, Some("plan6"), &manager);
        assert_eq!(result, Err("Stop the current task first.".into()));
        assert!(started.is_none());
        assert_eq!(load(&folder.0), CuSettings::default());

        save(&on(&["TextEdit"]), &folder.0).unwrap();
        let off = CuSettings {
            enabled: false,
            ..on(&["TextEdit"])
        };
        // Also when the engine is not there any more.
        let (result, started) = try_change(&off, &folder.0, None, &manager);
        assert_eq!(result, Ok(()));
        assert!(started.is_none());
        assert_eq!(load(&folder.0), off);
    }

    #[test]
    fn it_is_stopped_even_when_that_cannot_be_saved() {
        let folder = Folder::new("unsaved");
        // A file where the folder should be.
        let dir = folder.0.join("file");
        std::fs::write(&dir, "").unwrap();
        let manager = ComputerUseManager::new();
        let (result, _) = try_change(&CuSettings::default(), &dir, None, &manager);
        assert!(result.is_err());
    }

    #[test]
    fn settings_that_would_do_harm_are_not_kept_while_it_is_off() {
        let folder = Folder::new("off");
        let manager = ComputerUseManager::new();
        let mut pasted_key = CuSettings::default();
        pasted_key.planner.key_env = "sk-live-123".into();
        let own_app = CuSettings {
            apps: vec!["Unstuck".into()],
            ..CuSettings::default()
        };
        let no_steps = CuSettings {
            max_steps: 0,
            ..CuSettings::default()
        };
        // At first there is no file; then it is on, and has to stay off after a restart all the same.
        for stored in [None, Some(on(&["TextEdit"]))] {
            for next in [&pasted_key, &own_app, &no_steps] {
                if let Some(stored) = &stored {
                    save(stored, &folder.0).unwrap();
                }
                let (result, started) = try_change(next, &folder.0, Some("plan6"), &manager);
                assert_eq!(result, next.check());
                assert!(result.is_err() && started.is_none());
                let expected = CuSettings {
                    enabled: false,
                    ..stored.clone().unwrap_or_default()
                };
                assert_eq!(load(&folder.0), expected);
                let kept = std::fs::read_to_string(folder.0.join(SETTINGS_FILE)).unwrap();
                assert!(!kept.contains("sk-live-123"));
            }
        }
    }

    #[test]
    fn new_models_restart_the_phones_and_nothing_else_does() {
        let folder = Folder::new("shared");
        save(&on(&["TextEdit"]), &folder.0).unwrap();
        let restarted = Cell::new(false);
        let set = |next: &CuSettings, phone_at_work: bool| {
            restarted.set(false);
            let changed = change_shared(
                next,
                &folder.0,
                phone_at_work,
                |next| save(next, &folder.0),
                || restarted.set(true),
            );
            (changed, restarted.get())
        };
        assert_eq!(set(&on(&["Notes"]), true), (Ok(()), false));

        let mut other = on(&["Notes"]);
        other.quick.model = "other".into();
        assert_eq!(set(&other, false), (Ok(()), true));
        assert_eq!(set(&other, false), (Ok(()), false));
        other.planner.url = "https://example.com".into();
        assert_eq!(set(&other, true), (Err(GOAL_UNDER_WAY.into()), false));
        assert_ne!(load(&folder.0).planner, other.planner);

        // Switching off works all the same.
        other.enabled = false;
        assert_eq!(set(&other, true), (Err(GOAL_UNDER_WAY.into()), false));
        assert!(!load(&folder.0).enabled);
        assert_ne!(load(&folder.0).planner, other.planner);
    }

    #[test]
    fn only_the_runs_are_deleted_and_not_during_a_goal() {
        let folder = Folder::new("runs");
        let runs = folder.0.join("computer-use").join("runs");
        let manager = ComputerUseManager::new();
        let tried = Cell::new(0);
        written(&on(&["TextEdit"]), &folder.0);
        std::fs::create_dir_all(runs.join("deeper")).unwrap();
        std::fs::write(runs.join("1.jsonl"), "x").unwrap();

        manager.record(&json!({ "t": "status", "state": "needs_you", "goal": "x" }));
        assert_eq!(
            delete_runs(&folder.0.join("computer-use"), &manager, || {
                tried.set(tried.get() + 1)
            }),
            Err("Stop the current task first.".into())
        );
        assert!(runs.join("1.jsonl").exists());
        assert_eq!(tried.get(), 0);

        manager.record(&json!({ "t": "result", "ok": true }));
        assert_eq!(
            delete_runs(&folder.0.join("computer-use"), &manager, || {
                tried.set(tried.get() + 1)
            }),
            Ok(())
        );
        assert!(!runs.exists());
        assert!(folder.0.join("computer-use").join("plan6.toml").exists());
        // Nothing to delete is fine too.
        assert_eq!(
            delete_runs(&folder.0.join("computer-use"), &manager, || {
                tried.set(tried.get() + 1)
            }),
            Ok(())
        );
        assert_eq!(tried.get(), 2);
        // Something is left, and a part can be gone all the same.
        std::fs::write(&runs, "not a folder").unwrap();
        assert!(delete_runs(&folder.0.join("computer-use"), &manager, || {
            tried.set(tried.get() + 1)
        })
        .is_err());
        assert_eq!(tried.get(), 3);
    }

    #[test]
    fn what_is_always_allowed_stays_when_the_logs_are_deleted() {
        let folder = Folder::new("runs-permits");
        let engine = folder.0.join("computer-use");
        let runs = engine.join("runs");
        let manager = ComputerUseManager::new();
        std::fs::create_dir_all(runs.join("deeper")).unwrap();
        for file in ["1.jsonl", "paused", "permits.edit", "deeper/permits.json"] {
            std::fs::write(runs.join(file), "x").unwrap();
        }
        let list = r#"{ "permits": [{ "id": 1, "text": "x", "most": 1 }], "last": 1 }"#;
        std::fs::write(runs.join("permits.json"), list).unwrap();
        std::fs::write(runs.join("permitted.jsonl"), "x").unwrap();
        assert_eq!(delete_runs(&engine, &manager, || {}), Ok(()));
        let left = || -> std::collections::BTreeSet<String> {
            let left = std::fs::read_dir(&runs).unwrap();
            left.map(|f| f.unwrap().file_name().into_string().unwrap())
                .collect()
        };
        assert_eq!(
            left(),
            ["permits.json", "permitted.jsonl"].map(String::from).into()
        );
        let kept = std::fs::read_to_string(runs.join("permits.json")).unwrap();
        assert_eq!(kept, list);
        // Again, with nothing new. A list that can't be read may have something in it.
        for list in [list, "", "[", "{ \"permits\": 3 }"] {
            std::fs::write(runs.join("permits.json"), list).unwrap();
            assert_eq!(delete_runs(&engine, &manager, || {}), Ok(()));
            assert_eq!(left().len(), 2, "{list}");
        }
    }

    #[test]
    fn the_record_of_uses_goes_with_the_logs_when_nothing_is_allowed_any_more() {
        let folder = Folder::new("runs-uses");
        let engine = folder.0.join("computer-use");
        let runs = engine.join("runs");
        let manager = ComputerUseManager::new();
        for list in [
            Some(r#"{ "permits": [], "last": 4, "told": "", "lines": 0 }"#),
            Some("{}"),
            None,
        ] {
            std::fs::create_dir_all(&runs).unwrap();
            std::fs::write(runs.join("permitted.jsonl"), "x").unwrap();
            if let Some(list) = list {
                std::fs::write(runs.join("permits.json"), list).unwrap();
            }
            assert_eq!(delete_runs(&engine, &manager, || {}), Ok(()));
            assert!(!runs.exists(), "{list:?}");
        }
    }

    /// A junction is a link to a folder that needs no rights to make.
    #[cfg(windows)]
    #[test]
    fn deleting_the_logs_deletes_a_link_to_a_folder() {
        let folder = Folder::new("runs-junction");
        let engine = folder.0.join("computer-use");
        let runs = engine.join("runs");
        let mine = folder.0.join("mine");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::create_dir_all(&runs).unwrap();
        std::fs::write(mine.join("a"), "x").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([runs.join("1"), mine.clone()])
            .status();
        assert!(made.unwrap().success());
        let manager = ComputerUseManager::new();
        assert_eq!(delete_runs(&engine, &manager, || {}), Ok(()));
        assert!(!runs.exists() && mine.join("a").exists());
    }

    #[cfg(unix)]
    #[test]
    fn deleting_the_logs_follows_no_link() {
        use std::os::unix::fs::symlink;
        let folder = Folder::new("runs-links");
        let engine = folder.0.join("computer-use");
        let runs = engine.join("runs");
        let manager = ComputerUseManager::new();
        let mine = folder.0.join("mine");
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::write(mine.join("a"), "x").unwrap();
        std::fs::create_dir_all(&runs).unwrap();
        symlink(&mine, runs.join("1")).unwrap();
        symlink(mine.join("a"), runs.join("permits.json")).unwrap();
        assert_eq!(delete_runs(&engine, &manager, || {}), Ok(()));
        // What lies behind a link is not the engine's.
        assert!(!runs.exists() && mine.join("a").exists());

        symlink(&mine, &runs).unwrap();
        assert_eq!(delete_runs(&engine, &manager, || {}), Ok(()));
        assert!(!runs.exists() && mine.join("a").exists());
    }

    /// The program of a build that has one would be started here.
    fn has_no_program() -> bool {
        let none = installed_program().is_none();
        if !none {
            eprintln!("skipped: this computer has an engine");
        }
        none
    }

    #[test]
    fn the_settings_of_the_app_are_those_that_were_saved() {
        let app = TestApp::new("settings");
        let get = || block_on(cu_get_settings(app.clone()));
        assert_eq!(get(), Ok(CuSettings::default()));
        let off = CuSettings {
            enabled: false,
            ..on(&["Notes"])
        };
        block_on(cu_set_settings(app.clone(), off.clone())).unwrap();
        assert_eq!(get(), Ok(off));
        // A damaged file switches nothing on.
        std::fs::write(app.data_dir.join(SETTINGS_FILE), "{\"enabled\": tru").unwrap();
        assert_eq!(get(), Ok(CuSettings::default()));
    }

    #[test]
    fn what_cannot_be_used_does_not_switch_the_computer_on() {
        if !has_no_program() {
            return;
        }
        let app = TestApp::new("no-program");
        let set = |next: CuSettings| block_on(cu_set_settings(app.clone(), next));
        assert_eq!(set(on(&["Notes"])), Err(NO_PROGRAM.into()));
        assert!(!load(&app.data_dir).enabled);
        // It was on, and what comes with "off" is wrong: off it is.
        save(&on(&["Notes"]), &app.data_dir).unwrap();
        let wrong = CuSettings {
            enabled: false,
            max_steps: 0,
            ..on(&["Mail"])
        };
        assert!(set(wrong).is_err());
        let stored = load(&app.data_dir);
        assert!(!stored.enabled);
        assert_eq!(stored.apps, ["Notes"]);
    }

    #[test]
    fn a_key_that_cannot_be_stored_starts_nothing() {
        let app = TestApp::new("key");
        for (name, value) in [("not a name", "k"), ("OPENAI_API_KEY", "")] {
            let set = cu_set_model_key(app.clone(), name.into(), value.into());
            assert!(block_on(set).is_err(), "{name}");
        }
        assert!(app.state::<CuEngines>().snapshot(&app.state()).is_empty());
    }

    #[test]
    fn deleting_the_logs_keeps_the_permissions_and_is_only_for_known_devices() {
        let app = TestApp::new("delete");
        let runs = runs_dir(&engine_dir(&app.data_dir, HERE));
        std::fs::create_dir_all(runs.join("1")).unwrap();
        std::fs::write(runs.join("1/log.jsonl"), "x").unwrap();
        std::fs::write(runs.join("permits.json"), r#"{"permits":[{"id":1}]}"#).unwrap();
        let delete =
            |device: Option<&str>| block_on(cu_delete_runs(app.clone(), device.map(String::from)));
        for wrong in ["phone-00000000", "../here", ""] {
            assert!(delete(Some(wrong)).is_err(), "{wrong}");
        }
        assert!(runs.join("1/log.jsonl").exists());
        delete(None).unwrap();
        assert!(!runs.join("1").exists());
        assert!(runs.join("permits.json").exists());
        // With nothing there it is not an error.
        std::fs::remove_dir_all(&runs).unwrap();
        delete(Some(HERE)).unwrap();
    }

    #[test]
    fn during_a_goal_no_key_changes_and_no_log_is_deleted() {
        if !has_node() {
            return;
        }
        let app = TestApp::new("goal");
        let engines = app.state::<CuEngines>();
        engines.start(&app, HERE, cu_devices::HERE_NAME, stand_in());
        let engine = engines.engine(HERE);
        let ready = || engine.snapshot().iter().any(|ev| ev["state"] == "ready");
        until("the engine is ready", ready);
        let log = runs_dir(&engine_dir(&app.data_dir, HERE)).join("log.jsonl");
        write(&log, "x").unwrap();
        engine.send(json!({ "t": "goal", "goal": "ask" })).unwrap();
        let deleted = block_on(cu_delete_runs(app.clone(), None));
        assert_eq!(deleted, Err(GOAL_UNDER_WAY.into()));
        assert!(log.exists());
        let set = cu_set_model_key(app.clone(), "OPENAI_API_KEY".into(), "k".into());
        assert_eq!(block_on(set), Err(GOAL_UNDER_WAY.into()));
        assert!(engine.is_running());
    }

    #[test]
    fn the_start_of_the_app_tidies_up_and_says_why_a_phone_is_not_on() {
        if !has_no_program() {
            return;
        }
        let app = TestApp::new("start");
        save(&on(&["Notes"]), &app.data_dir).unwrap();
        let left = engine_dir(&app.data_dir, "phone-0000000b");
        std::fs::create_dir_all(&left).unwrap();
        cu_devices::tests::save_phone(&app.data_dir, "phone-0000000a", true);
        let said = || app.state::<CuEngines>().snapshot(&app.state());
        let why =
            |ev: &serde_json::Value| ev["device"] == "phone-0000000a" && ev["detail"] == NO_PROGRAM;
        start_in_background(app.clone());
        until("the phone says why", || said().iter().any(why));
        assert!(!left.exists());
        // This computer waits for a build with the program, and stays on.
        assert!(load(&app.data_dir).enabled);
        assert!(!said().iter().any(|ev| ev["device"] == HERE));
    }

    #[test]
    fn a_restart_after_a_goal_is_only_for_its_device() {
        if !has_no_program() {
            return;
        }
        let app = TestApp::new("restart");
        for id in ["phone-0000000a", "phone-0000000b"] {
            cu_devices::tests::save_phone(&app.data_dir, id, true);
        }
        let said = || app.state::<CuEngines>().snapshot(&app.state());
        restart_in_background(app.clone(), "phone-0000000b".into());
        until("the phone says why", || !said().is_empty());
        // Takes its turn after that.
        block_on(cu_get_settings(app.clone())).unwrap();
        assert!(said().iter().all(|ev| ev["device"] == "phone-0000000b"));
        say_here(&app, "why");
        let here = |ev: &serde_json::Value| ev["device"] == HERE && ev["detail"] == "why";
        assert!(said().iter().any(here));
    }
}
