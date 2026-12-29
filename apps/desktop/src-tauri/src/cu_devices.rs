//! The devices that computer use can work on: this computer (`here`), whose settings are in `computer-use.json`, and
//! the Android phones and emulators that the person added, which are kept here. Each has its own engine, folder, apps
//! and limits; the models and their keys are shared. The serial of a phone never goes to a window again once the phone
//! was added.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, Runtime};

use crate::adb::{self, PhoneState};
use crate::computer_use::{tell, tell_again, ComputerUseManager, CuEngines, CuSpawn, Files, HERE};
use crate::cu_copy::{sides::Both, Job};
use crate::cu_hidden;
use crate::cu_link;
use crate::cu_settings::{
    self, alone_in_background, change_in_app, data_dir, engine_dir, engine_media, find_file,
    installed_program, keep_aside, no_goal, not_restarted, or_put_back, restart_in_background,
    runs_dir, text, write_copy_settings, write_engine_settings, CuSettings, CuSwitch, Target,
    CONSENT_VERSION, MOST_MB, NO_PROGRAM,
};
use crate::cu_storage::{
    at_once, check_not_media, check_there, cloud_of, Checked, Cloud, Places, Shared, Storage,
};
use crate::devices::clean_name;
use crate::secrets::SecretsState;
use crate::settings::write_atomic;
use crate::sidecar::QUIT_TIMEOUT;

pub mod folders;

const PHONES_FILE: &str = "computer-use-phones.json";
pub const HERE_NAME: &str = "This computer";
/// The program that the engine puts on a phone, as `computer-use/android/driver/build.sh` calls it.
const DRIVER: &str = "driver.jar";
const DRIVER_VARIABLE: &str = "UNSTUCK_PLAN6_DRIVER";

const NO_DEVICE: &str = "There is no such device.";
const NO_DRIVER: &str = "Phones are not part of this build yet.";
const OTHER_DRIVER: &str = "A part of Unstuck is of another version, so phones cannot be used. Install the newest version of Unstuck again.";
const NO_ADB: &str =
    "Unstuck needs adb to reach a phone. Install the Android SDK Platform-Tools first.";
const NO_CONSENT: &str = "Agree first to what is sent to the model services.";
const NAME_TAKEN: &str = "Another device has this name. Choose another one.";
const NOT_STARTED: &str = "The agent of this phone was not started again.";
const NOT_READY: &str = "This phone is not connected, or it has not allowed this computer yet.";

/// What the person can change about a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceSettings {
    pub id: String,
    /// That of this computer is always `HERE_NAME`.
    pub name: String,
    /// The only apps the agent may use there.
    pub apps: Vec<String>,
    pub max_steps: u32,
    /// For each goal.
    pub max_dollars: f64,
    /// A phone's engine runs only while this is true.
    pub enabled: bool,
}

/// Not `Debug`, so that the serial is not printed.
#[derive(Clone, Serialize, Deserialize)]
struct Phone {
    #[serde(flatten)]
    settings: DeviceSettings,
    serial: String,
    /// Not in `DeviceSettings`, which a window sends: only Rust may name a folder.
    #[serde(default)]
    storage: Storage,
}

#[derive(Default, Serialize)]
struct Phones {
    /// The person agreed that text, pictures and sound of a phone go to the model services. Asked once for all phones.
    consent: bool,
    /// Which text about that it was. The first one was not counted, and an older app reads only `consent`.
    consent_version: u64,
    /// Which text about media folders the person agreed to. Asked once for all phones, before the first such folder.
    media_consent_version: u64,
    phones: Vec<Phone>,
    /// The file was there and nothing in it was left out.
    #[serde(skip)]
    complete: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Here,
    Phone,
}

/// What a window may know of a device.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Device {
    pub kind: Kind,
    #[serde(flatten)]
    pub settings: DeviceSettings,
    /// Only a phone has it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage: Option<StorageView>,
}

/// The folders of a phone, for the person. They go to the main window only.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StorageView {
    pub shared: Option<SharedView>,
    pub media: Vec<MediaView>,
}

/// The folders of each phone, by its id.
type Folders = Vec<(String, Storage)>;

/// The shared folder of a phone, checked for the copy.
fn shared_of(folders: &Folders, id: &str, places: &Places) -> Result<Checked, String> {
    let mine = folders.iter().find(|(phone, _)| phone == id);
    let (_, storage) = mine.ok_or(NO_DEVICE)?;
    let checked = storage.check_shared(places, &shared_of_others(folders, id))?;
    if let Some(shared) = &checked.shared {
        check_not_media(shared, &media_of_all(folders))?;
    }
    Ok(checked)
}

fn media_of_all(folders: &Folders) -> Vec<PathBuf> {
    let media = folders.iter().flat_map(|(_, storage)| &storage.media);
    media.cloned().collect()
}

fn shared_of_others(folders: &Folders, id: &str) -> Vec<Shared> {
    let others = folders.iter().filter(|(phone, _)| phone != id);
    let shared = others.filter_map(|(_, storage)| storage.shared.clone());
    shared.collect()
}

/// In the order of `folders`. A disk that does not answer can hold this up for some seconds.
fn look_at(folders: &Folders, places: &Places) -> Vec<StorageView> {
    at_once(folders, |(id, storage)| {
        StorageView::new(storage, places, || shared_of(folders, id, places).err())
    })
}

impl StorageView {
    fn new(
        storage: &Storage,
        places: &Places,
        shared_problem: impl FnOnce() -> Option<String>,
    ) -> Self {
        let text = |folder: &Path| folder.to_string_lossy().into_owned();
        Self {
            shared: storage.shared.as_ref().map(|shared| SharedView {
                on: shared.on,
                here: text(&shared.here()),
                on_phone: shared.on_phone.clone(),
                cloud: cloud_of(&shared.here(), places).into(),
                problem: shared_problem(),
            }),
            media: at_once(&storage.media, |folder| MediaView {
                folder: text(folder),
                cloud: cloud_of(folder, places).into(),
                problem: check_there(folder, places).err(),
            }),
        }
    }
}

/// The service that keeps a folder in step with its servers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CloudView {
    pub cloud: Option<String>,
    /// It is only likely.
    pub cloud_maybe: bool,
}

impl From<Option<Cloud>> for CloudView {
    fn from(cloud: Option<Cloud>) -> Self {
        Self {
            cloud: cloud.map(|cloud| cloud.name.into()),
            cloud_maybe: cloud.is_some_and(|cloud| cloud.maybe),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SharedView {
    pub on: bool,
    /// The folder that is the same as the one on the phone.
    pub here: String,
    pub on_phone: String,
    #[serde(flatten)]
    pub cloud: CloudView,
    /// Why it is not copied now, while it is on.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MediaView {
    pub folder: String,
    #[serde(flatten)]
    pub cloud: CloudView,
    /// Why the agent cannot choose from it now.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoundPhone {
    /// Only while it is needed, to add the phone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    pub model: String,
    pub state: PhoneState,
    pub added: bool,
}

/// The only answer with serials in it: the person has to choose one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoundPhones {
    /// Whether there is an `adb` on this computer.
    pub adb: bool,
    pub phones: Vec<FoundPhone>,
}

/// It becomes the name of a folder.
fn is_phone_id(id: &str) -> bool {
    id.strip_prefix("phone-").is_some_and(|hex| {
        hex.len() == 8 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn new_id() -> String {
    format!("phone-{:08x}", OsRng.next_u32())
}

impl Phones {
    /// An error only when the file is there but cannot be read, so that it is not written over. What cannot be
    /// understood is left out, and a copy of the file is kept aside.
    fn load(data_dir: &Path) -> Result<Self, String> {
        let path = data_dir.join(PHONES_FILE);
        let unreadable = |e: std::io::Error| format!("The list of phones could not be read: {e}");
        let raw = match std::fs::read(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            raw => raw.map_err(unreadable)?,
        };
        let read: Value = serde_json::from_slice(&raw).unwrap_or_default();
        let (consent, phones) = (read["consent"].as_bool(), read["phones"].as_array());
        let mut list = Self {
            consent: consent.unwrap_or_default(),
            consent_version: read["consent_version"].as_u64().unwrap_or_default(),
            media_consent_version: read["media_consent_version"].as_u64().unwrap_or_default(),
            phones: Vec::new(),
            complete: consent.is_some() && phones.is_some(),
        };
        for phone in phones.into_iter().flatten() {
            let read = Phone::deserialize(phone).or_else(|_| {
                // Only the folders may be damaged. Without them the phone still works.
                list.complete = false;
                let mut phone = phone.clone();
                phone.as_object_mut().and_then(|p| p.remove("storage"));
                Phone::deserialize(phone)
            });
            match read {
                Ok(phone)
                    if is_phone_id(&phone.settings.id)
                        && adb::is_serial(&phone.serial)
                        && list.get(&phone.settings.id).is_none()
                        && !list.has_serial(&phone.serial) =>
                {
                    list.phones.push(phone);
                }
                _ => list.complete = false,
            }
        }
        if !list.complete {
            keep_aside(&path, &raw).map_err(unreadable)?;
        }
        Ok(list)
    }

    fn save(&self, data_dir: &Path) -> Result<(), String> {
        let raw = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_atomic(&data_dir.join(PHONES_FILE), &raw)
            .map_err(|e| format!("The list of phones could not be saved: {e}"))
    }

    fn folders(&self) -> Folders {
        let phones = self.phones.iter();
        let folders = phones.map(|p| (p.settings.id.clone(), p.storage.clone()));
        folders.collect()
    }

    fn has_agreed(&self) -> bool {
        self.consent && self.consent_version >= CONSENT_VERSION
    }

    fn get(&self, id: &str) -> Option<&Phone> {
        self.phones.iter().find(|p| p.settings.id == id)
    }

    fn get_mut(&mut self, id: &str) -> Result<&mut Phone, String> {
        let phone = self.phones.iter_mut().find(|p| p.settings.id == id);
        phone.ok_or_else(|| NO_DEVICE.into())
    }

    fn has_serial(&self, serial: &str) -> bool {
        self.phones.iter().any(|p| p.serial == serial)
    }

    /// Two devices with one name would look the same in a question. `id` is that of the device that wants it.
    fn check_name_is_free(&self, name: &str, id: &str) -> Result<(), String> {
        let others = self.phones.iter().filter(|p| p.settings.id != id);
        let mut names = others.map(|p| p.settings.name.as_str()).chain([HERE_NAME]);
        if names.any(|other| other.to_lowercase() == name.to_lowercase()) {
            return Err(NAME_TAKEN.into());
        }
        Ok(())
    }
}

/// The settings of a phone with the models that all devices share.
fn with_models(phone: &DeviceSettings, data_dir: &Path) -> CuSettings {
    let phone = phone.clone();
    CuSettings {
        enabled: phone.enabled,
        apps: phone.apps,
        max_steps: phone.max_steps,
        max_dollars: phone.max_dollars,
        ..cu_settings::load(data_dir)
    }
}

pub(crate) fn places<R: Runtime>(app: &AppHandle<R>) -> Result<Places, String> {
    #[cfg(test)]
    if let Some(places) = app.try_state::<Places>() {
        return Ok(places.inner().clone());
    }
    Ok(Places {
        // Without one no folder is allowed, and phones without folders still work.
        home: app.path().home_dir().unwrap_or_default(),
        app_data: data_dir(app)?,
        state: cu_hidden::state_dir(app)?,
    })
}

/// Whether other media folders can be used now than those the engine of a phone has read, such as after a drive was
/// connected, or when one has become a link to keys. Then its engine has to be started again before a goal, with
/// `prepare_again`. Not for the main thread: a disk that does not answer can hold this up for some seconds.
pub(crate) fn media_changed(places: &Places, id: &str) -> Result<bool, String> {
    if id == HERE {
        return Ok(false);
    }
    let list = Phones::load(&places.app_data)?;
    let usable = list.get(id).ok_or(NO_DEVICE)?.storage.usable_media(places);
    let read = engine_media(&engine_dir(&places.app_data, id));
    Ok(read.as_ref() != Some(&usable.media))
}

/// What a phone needs on this computer.
#[cfg_attr(test, derive(Clone))]
struct Tools {
    program: PathBuf,
    /// A full path.
    driver: PathBuf,
    adb: PathBuf,
}

impl Tools {
    fn find<R: Runtime>(app: &AppHandle<R>) -> Result<Self, String> {
        #[cfg(test)]
        if let Some(tools) = app.try_state::<Self>() {
            return Ok(tools.inner().clone());
        }
        let parts = Parts::find(app);
        let program = parts.program.ok_or(NO_PROGRAM)?;
        let driver = parts.driver.ok_or(NO_DRIVER)?;
        check_driver(&driver, parts.driver_hash)?;
        Ok(Self {
            program,
            driver,
            adb: adb::find().ok_or(NO_ADB)?,
        })
    }
}

/// What is installed, before anything is checked.
#[cfg_attr(test, derive(Clone))]
struct Parts {
    program: Option<PathBuf>,
    driver: Option<PathBuf>,
    /// None when any driver will do.
    driver_hash: Option<&'static str>,
}

impl Parts {
    fn find<R: Runtime>(app: &AppHandle<R>) -> Self {
        #[cfg(test)]
        if let Some(parts) = app.try_state::<Self>() {
            return parts.inner().clone();
        }
        // A driver from elsewhere is for people who work on it.
        let is_own = std::env::var_os(DRIVER_VARIABLE).is_none();
        Self {
            program: installed_program(),
            driver: installed_driver(app),
            driver_hash: option_env!("UNSTUCK_DRIVER_SHA256").filter(|_| is_own),
        }
    }
}

/// What this build has the programs for.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Support {
    computer: bool,
    phones: bool,
}

impl Support {
    fn new(program: Option<PathBuf>, driver: Option<PathBuf>) -> Self {
        Self {
            computer: program.is_some(),
            phones: program.is_some() && driver.is_some(),
        }
    }

    fn find<R: Runtime>(app: &AppHandle<R>) -> Self {
        Self::new(installed_program(), installed_driver(app))
    }
}

/// Not always the folder of the app's own program: on a Mac and on Linux the installers put it elsewhere.
fn driver_folder<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    app.path().resource_dir().map_err(|e| e.to_string())
}

fn installed_driver<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    find_driver(&driver_folder(app).ok()?, std::env::var_os(DRIVER_VARIABLE))
}

/// `expected`: the SHA-256 of the one that this app was built with, from build.rs.
fn check_driver(driver: &Path, expected: Option<&str>) -> Result<(), String> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let is_own =
        std::fs::read(driver).is_ok_and(|jar| format!("{:x}", Sha256::digest(jar)) == expected);
    is_own.then_some(()).ok_or_else(|| OTHER_DRIVER.into())
}

fn find_driver(folder: &Path, named: Option<OsString>) -> Option<PathBuf> {
    let driver = std::path::absolute(find_file(folder, DRIVER, named)?).ok()?;
    Some(plain_path(driver))
}

/// Without the `\\?\` that Windows can put before a path, which adb may not be able to read.
fn plain_path(path: PathBuf) -> PathBuf {
    path.to_str()
        .and_then(|p| p.strip_prefix(r"\\?\"))
        .map(|p| match p.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}").into(),
            None => p.into(),
        })
        .unwrap_or(path)
}

/// Writes the settings file of a phone's engine and says how to start it.
fn phone_spawn(
    phone: &Phone,
    places: &Places,
    tools: Tools,
    path: Option<OsString>,
    keys: impl FnOnce() -> Vec<(String, String)>,
) -> Result<CuSpawn, String> {
    let data_dir = &places.app_data;
    let file = write_engine_settings(
        &with_models(&phone.settings, data_dir),
        &engine_dir(data_dir, &phone.settings.id),
        &Target::Phone {
            serial: &phone.serial,
            driver: &tools.driver,
        },
        &phone.storage.usable_media(places),
    )?;
    Ok(CuSpawn {
        runs: Some(runs_dir(&engine_dir(data_dir, &phone.settings.id))),
        ..spawn(phone, &file, "host", tools, path, keys(), &places.state)?
    })
}

/// Writes `copy.toml` and says how to copy the shared folder. `None` when nothing is shared. The error can hold a path, so
/// it is for the person only.
fn copy_job(
    phones: &Phones,
    id: &str,
    places: &Places,
    tools: Tools,
    path: Option<OsString>,
) -> Result<Option<Job>, String> {
    let phone = phones.get(id).ok_or(NO_DEVICE)?;
    let checked = shared_of(&phones.folders(), id, places)?;
    let written = write_copy_settings(
        &with_models(&phone.settings, &places.app_data),
        &engine_dir(&places.app_data, id),
        &Target::Phone {
            serial: &phone.serial,
            driver: &tools.driver,
        },
        &checked,
    )?;
    let Some(((file, record), shared)) = written.zip(checked.shared.as_ref()) else {
        return Ok(None);
    };
    let sides = Both {
        adb: tools.adb.clone(),
        here: shared.here(),
        serial: phone.serial.clone(),
        on_phone: shared.on_phone.clone(),
        most: u64::from(MOST_MB) * 1_000_000,
    };
    Ok(Some(Job {
        // It asks no model, so it gets no keys.
        spawn: spawn(phone, &file, "files", tools, path, vec![], &places.state)?,
        sides: Arc::new(sides),
        record,
    }))
}

fn spawn(
    phone: &Phone,
    file: &Path,
    command: &str,
    tools: Tools,
    path: Option<OsString>,
    env: Vec<(String, String)>,
    state: &Path,
) -> Result<CuSpawn, String> {
    // The engine calls `adb` by its name.
    let folder = tools.adb.parent().map(PathBuf::from);
    let path = path.unwrap_or_default();
    let path = std::env::join_paths(folder.into_iter().chain(std::env::split_paths(&path)))
        .map_err(|_| "The folder of adb has a name that cannot be used.")?;
    Ok(CuSpawn {
        program: tools.program,
        args: vec!["--config".into(), text(file)?.into(), command.into()],
        env,
        path: Some(path),
        serial: Some(phone.serial.clone()),
        blocked: Vec::new,
        log: None,
        runs: None,
        state: state.into(),
    })
}

/// All devices, this computer first. `views` is from `look_at`.
fn list(here: CuSettings, phones: Phones, views: Vec<StorageView>) -> Vec<Device> {
    let here = Device {
        kind: Kind::Here,
        settings: DeviceSettings {
            id: HERE.into(),
            name: HERE_NAME.into(),
            apps: here.apps,
            max_steps: here.max_steps,
            max_dollars: here.max_dollars,
            enabled: here.enabled,
        },
        storage: None,
    };
    let phones = phones.phones.into_iter().zip(views);
    let phones = phones.map(|(phone, storage)| Device {
        kind: Kind::Phone,
        settings: phone.settings,
        storage: Some(storage),
    });
    std::iter::once(here).chain(phones).collect()
}

fn found(data_dir: &Path, adb: Option<&Path>) -> Result<FoundPhones, String> {
    let list = Phones::load(data_dir)?;
    let phones = adb.map(adb::list).unwrap_or_default().into_iter();
    Ok(FoundPhones {
        adb: adb.is_some(),
        phones: phones
            .map(|phone| {
                let added = list.has_serial(&phone.serial);
                FoundPhone {
                    serial: (!added).then_some(phone.serial),
                    model: phone.model,
                    state: phone.state,
                    added,
                }
            })
            .collect(),
    })
}

/// Something else than `Ready` only when adb says so.
fn answers(data_dir: &Path, id: &str, adb: Option<&Path>) -> Result<PhoneState, String> {
    let list = Phones::load(data_dir)?;
    let phone = list.get(id).ok_or(NO_DEVICE)?;
    let Some(adb) = adb else {
        return Ok(PhoneState::Ready);
    };
    if adb::is_there(adb, &phone.serial, &|| true) != Some(false) {
        return Ok(PhoneState::Ready);
    }
    let listed = adb::list(adb)
        .into_iter()
        .find(|p| p.serial == phone.serial);
    Ok(listed.map_or(PhoneState::Offline, |p| p.state))
}

fn agree(data_dir: &Path) -> Result<(), String> {
    let list = Phones::load(data_dir)?;
    Phones {
        consent: true,
        consent_version: CONSENT_VERSION,
        ..list
    }
    .save(data_dir)
}

/// A goal starts only after the person agreed to what is sent now from that kind of device.
pub(crate) fn may_send(data_dir: &Path, device: &str, cmd: &Value) -> Result<(), String> {
    let kind = if device == HERE {
        Kind::Here
    } else {
        Kind::Phone
    };
    if cmd["t"] != "goal" || has_agreed(data_dir, kind)? {
        return Ok(());
    }
    Err(NO_CONSENT.into())
}

fn has_agreed(data_dir: &Path, kind: Kind) -> Result<bool, String> {
    match kind {
        Kind::Here => Ok(cu_settings::has_agreed(data_dir)),
        Kind::Phone => Ok(Phones::load(data_dir)?.has_agreed()),
    }
}

/// Adds a phone, switched on and without apps. When its engine cannot be prepared, nothing is added.
fn add(
    data_dir: &Path,
    serial: &str,
    name: &str,
    prepare: impl FnOnce(&Phone) -> Result<CuSpawn, String>,
    start: impl FnOnce(&Phone, CuSpawn),
) -> Result<String, String> {
    if !adb::is_serial(serial) {
        return Err("This phone has a serial number that cannot be used.".into());
    }
    let name = clean_name(name)?;
    let mut list = Phones::load(data_dir)?;
    if !list.has_agreed() {
        return Err(NO_CONSENT.into());
    }
    if list.has_serial(serial) {
        return Err("This phone is in the list already.".into());
    }
    let id = std::iter::repeat_with(new_id)
        .find(|id| list.get(id).is_none())
        .expect("there are more ids than phones");
    list.check_name_is_free(&name, &id)?;
    let CuSettings {
        apps,
        max_steps,
        max_dollars,
        ..
    } = CuSettings::default();
    let phone = Phone {
        settings: DeviceSettings {
            id: id.clone(),
            name,
            apps,
            max_steps,
            max_dollars,
            enabled: true,
        },
        serial: serial.into(),
        storage: Storage::default(),
    };
    list.phones.push(phone.clone());
    let prepared = prepare(&phone).and_then(|spawn| list.save(data_dir).map(|()| spawn));
    match prepared {
        Ok(spawn) => start(&phone, spawn),
        Err(e) => {
            let _ = std::fs::remove_dir_all(engine_dir(data_dir, &id));
            return Err(e);
        }
    }
    Ok(id)
}

/// Like `change` in cu_settings.rs, for a phone. Blocks.
fn change_phone(
    data_dir: &Path,
    next: DeviceSettings,
    manager: &ComputerUseManager,
    prepare: impl FnOnce(&Phone) -> Result<CuSpawn, String>,
    start: impl FnOnce(&Phone, CuSpawn),
    stop: impl FnOnce(),
) -> Result<(), String> {
    let mut list = Phones::load(data_dir)?;
    let before = list.get_mut(&next.id)?.settings.name.clone();
    let checked = clean_name(&next.name).and_then(|name| {
        if name != before {
            list.check_name_is_free(&name, &next.id)?;
        }
        let next = DeviceSettings {
            name,
            ..next.clone()
        };
        with_models(&next, data_dir).check().map(|()| next)
    });
    let phone = list.get_mut(&next.id)?;
    if !next.enabled {
        match &checked {
            Ok(next) => phone.settings = next.clone(),
            Err(_) => phone.settings.enabled = false,
        }
        let saved = list.save(data_dir);
        // After saving, since it can take seconds, but also when saving failed.
        stop();
        return saved.and(checked.map(|_| ()));
    }
    no_goal(manager.goal_under_way())?;
    phone.settings = checked?;
    let phone = phone.clone();
    let spawn = or_put_back(&engine_dir(data_dir, &next.id), || {
        let spawn = prepare(&phone)?;
        no_goal(!manager.begin_restart())?;
        list.save(data_dir).inspect_err(|_| manager.go_on())?;
        Ok(spawn)
    })?;
    start(&phone, spawn);
    Ok(())
}

/// Forgets a phone and deletes its folder, whatever its engine is doing. When that fails the phone stays in the list,
/// switched off, so that it can be tried again. Blocks.
fn remove(data_dir: &Path, id: &str, stop: impl FnOnce()) -> Result<(), String> {
    let mut list = Phones::load(data_dir)?;
    list.get_mut(id)?.settings.enabled = false;
    let saved = list.save(data_dir);
    stop();
    saved?;
    match std::fs::remove_dir_all(engine_dir(data_dir, id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("Not everything could be deleted: {e}"));
        }
        _ => {}
    }
    list.phones.retain(|p| p.settings.id != id);
    list.save(data_dir)
}

/// The ids of all devices, or `None` when phones may be missing in the list.
pub(crate) fn all_ids(data_dir: &Path) -> Option<Vec<String>> {
    let aside = data_dir.join(PHONES_FILE).with_extension("broken.json");
    let list = Phones::load(data_dir).ok().filter(|_| !aside.exists())?;
    let phones = list.phones.into_iter().map(|p| p.settings.id);
    Some(std::iter::once(HERE.to_string()).chain(phones).collect())
}

/// Only devices in the list get as far as a path.
pub(crate) fn check_known(data_dir: &Path, id: &str) -> Result<(), String> {
    if id == HERE || Phones::load(data_dir)?.get(id).is_some() {
        return Ok(());
    }
    Err(NO_DEVICE.into())
}

/// Starts the engines (again) of all phones that are switched on, or only that of `only`. `say` gets why one was not.
fn restart_phones(
    data_dir: &Path,
    engines: &CuEngines,
    only: Option<&str>,
    prepare: impl Fn(&Phone) -> Result<CuSpawn, String>,
    start: impl Fn(&Phone, CuSpawn),
    say: impl Fn(&Phone, &str),
) -> Result<(), String> {
    let phones = Phones::load(data_dir)?.phones.into_iter();
    let wanted = |p: &Phone| p.settings.enabled && only.is_none_or(|id| id == p.settings.id);
    for phone in phones.filter(wanted) {
        let manager = engines.engine(&phone.settings.id);
        let prepared = or_put_back(&engine_dir(data_dir, &phone.settings.id), || {
            let spawn = prepare(&phone)?;
            // It may have got a goal while the others were started.
            no_goal(!manager.begin_restart())?;
            Ok(spawn)
        });
        match prepared {
            Ok(spawn) => start(&phone, spawn),
            Err(e) => say(&phone, &not_restarted(&manager, e)),
        }
    }
    Ok(())
}

/// Deletes the folders of phones that are in no list any more, such as after a crash.
pub(crate) fn tidy(data_dir: &Path) {
    let aside = data_dir.join(PHONES_FILE).with_extension("broken.json");
    // The folders may belong to phones that were lost with a damaged list.
    let list = match Phones::load(data_dir) {
        Ok(list) if list.complete && !aside.exists() => list,
        _ => return,
    };
    let folders = std::fs::read_dir(engine_dir(data_dir, HERE)).into_iter();
    for folder in folders.flatten().flatten() {
        let is_dir = folder.file_type().is_ok_and(|t| t.is_dir());
        let name = folder.file_name();
        let left = |id: &str| is_phone_id(id) && list.get(id).is_none();
        if is_dir && name.to_str().is_some_and(left) {
            if let Err(e) = std::fs::remove_dir_all(folder.path()) {
                eprintln!("unstuck-desktop: the folder of a phone could not be deleted: {e}");
            }
        }
    }
}

/// `phone_spawn` with what this computer has.
fn prepare_in_app<R: Runtime>(app: &AppHandle<R>, phone: &Phone) -> Result<CuSpawn, String> {
    phone_spawn(
        phone,
        &places(app)?,
        Tools::find(app)?,
        std::env::var_os("PATH"),
        || app.state::<SecretsState>().model_key_env(),
    )
}

fn start_in_app<R: Runtime>(app: &AppHandle<R>, phone: &Phone, spawn: CuSpawn) {
    let DeviceSettings { id, name, .. } = &phone.settings;
    app.state::<CuEngines>().start(app, id, name, spawn);
}

/// Starts the engine of a phone (again) if it is switched on and this build has it.
pub(crate) fn start_phone_if_on<R: Runtime>(app: &AppHandle<R>, id: &str) -> Result<(), String> {
    if !Support::find(app).phones {
        return Ok(());
    }
    let data_dir = data_dir(app)?;
    let mut list = Phones::load(&data_dir)?;
    let phone = list.get_mut(id)?;
    if phone.settings.enabled {
        let spawn = prepare_in_app(app, phone)?;
        start_in_app(app, phone, spawn);
    }
    Ok(())
}

/// Starts the engines (again) of all phones that are switched on, or only that of `only`. One that cannot be started
/// says why on its page.
pub(crate) fn start_phones<R: Runtime>(app: &AppHandle<R>, only: Option<&str>) {
    let engines = app.state::<CuEngines>();
    let started = data_dir(app).and_then(|data_dir| {
        restart_phones(
            &data_dir,
            &engines,
            only,
            |phone| prepare_in_app(app, phone),
            |phone, spawn| start_in_app(app, phone, spawn),
            |phone, why| {
                let DeviceSettings { id, name, .. } = &phone.settings;
                engines.not_started(app, id, name, why);
            },
        )
    });
    if let Err(e) = started {
        eprintln!("unstuck-desktop: the phones were not started: {e}");
    }
}

/// `prepare_in_app` for a phone in the list, after `media_changed`.
pub(crate) fn prepare_again<R: Runtime>(app: &AppHandle<R>, id: &str) -> Result<CuSpawn, String> {
    let mut list = Phones::load(&data_dir(app)?)?;
    prepare_in_app(app, list.get_mut(id)?)
}

/// `copy_job` with what this computer has.
pub(crate) fn prepare_copy<R: Runtime>(
    app: &AppHandle<R>,
    id: &str,
) -> Result<Option<Job>, String> {
    let places = places(app)?;
    let list = Phones::load(&places.app_data)?;
    let shared = list.get(id).ok_or(NO_DEVICE)?.storage.shared.as_ref();
    if !shared.is_some_and(|shared| shared.on) {
        return Ok(None);
    }
    let path = std::env::var_os("PATH");
    copy_job(&list, id, &places, Tools::find(app)?, path)
}

/// Before a goal: starts the engine of a phone again when other media folders can be used now than those it has read.
/// `start` says whether it did. Whether that happened. A goal must not go to an engine that can still use a folder that
/// was refused meanwhile, so it is an error when it was not started.
fn start_again(
    places: &Places,
    id: &str,
    prepare: impl FnOnce() -> Result<CuSpawn, String>,
    start: impl FnOnce(CuSpawn) -> bool,
) -> Result<bool, String> {
    if !media_changed(places, id)? {
        return Ok(false);
    }
    or_put_back(&engine_dir(&places.app_data, id), || {
        let started = start(prepare()?);
        started.then_some(true).ok_or_else(|| NOT_STARTED.into())
    })
}

/// The folders of a phone, for its engine.
struct FilesOf<R: Runtime> {
    app: AppHandle<R>,
    id: String,
    name: String,
}

pub(crate) fn files_of<R: Runtime>(app: &AppHandle<R>, id: &str, name: &str) -> Arc<dyn Files> {
    Arc::new(FilesOf {
        app: app.clone(),
        id: id.into(),
        name: name.into(),
    })
}

impl<R: Runtime> Files for FilesOf<R> {
    fn start_again(&self, wanted: &dyn Fn() -> bool) -> Result<bool, String> {
        let Self { app, id, name } = self;
        if !wanted() {
            return Ok(false);
        }
        // Without the lock only so that a folder that does not answer is known by then, and does not hold up others. What
        // this says does not count: a change that is under way may have written settings that it puts back.
        let _ = places(app).and_then(|places| media_changed(&places, id));
        app.state::<CuSwitch>().alone(|| {
            // It may have waited long for that.
            if !wanted() {
                return Ok(false);
            }
            let engines = app.state::<CuEngines>();
            let start = |spawn| engines.start_wanted(app, id, name, spawn, wanted);
            start_again(&places(app)?, id, || prepare_again(app, id), start)
        })
    }

    fn copy(&self, wanted: &dyn Fn() -> bool) -> Result<Option<Job>, String> {
        if !wanted() {
            return Ok(None);
        }
        // As in `start_again`.
        let _ = places(&self.app).and_then(|places| {
            let folders = Phones::load(&places.app_data)?.folders();
            shared_of(&folders, &self.id, &places)
        });
        // Alone, so that nothing is written into the folder of a phone that is being removed.
        self.app.state::<CuSwitch>().alone(|| {
            if !wanted() {
                return Ok(None);
            }
            prepare_copy(&self.app, &self.id)
        })
    }

    fn is_shared(&self) -> bool {
        let phones = data_dir(&self.app).and_then(|dir| Phones::load(&dir));
        phones.is_ok_and(|phones| {
            let shared = phones.get(&self.id).and_then(|p| p.storage.shared.as_ref());
            shared.is_some_and(|shared| shared.on)
        })
    }

    fn tell(&self, ev: &Value) {
        tell(&self.app, &self.id, &self.name, ev);
    }

    fn ended_early(&self) {
        tell_again(&self.app, &self.id);
        if self
            .app
            .state::<CuEngines>()
            .engine(&self.id)
            .take_restart()
        {
            restart_in_background(self.app.clone(), self.id.clone());
        }
    }
}

/// `look` works without the lock, since it can take long: a change of a device does not wait for it. What changed
/// meanwhile is read again.
async fn list_in_app<R: Runtime>(
    app: AppHandle<R>,
    look: impl Fn(&Folders, &Places) -> Vec<StorageView> + Clone + Send + 'static,
) -> Result<Vec<Device>, String> {
    let read = || {
        alone_in_background(app.clone(), |app| {
            let data_dir = data_dir(app)?;
            Ok((cu_settings::load(&data_dir), Phones::load(&data_dir)?))
        })
    };
    let mut folders = read().await?.1.folders();
    loop {
        let (places, look) = (places(&app)?, look.clone());
        let looking = tauri::async_runtime::spawn_blocking(move || {
            let views = look(&folders, &places);
            (folders, views)
        });
        let (seen, views) = looking.await.map_err(|e| e.to_string())?;
        let (here, phones) = read().await?;
        folders = phones.folders();
        if folders == seen {
            return Ok(list(here, phones, views));
        }
    }
}

// All commands here are for the main window only (capabilities/main.json).

#[tauri::command]
pub async fn cu_devices<R: Runtime>(app: AppHandle<R>) -> Result<Vec<Device>, String> {
    list_in_app(app, look_at).await
}

#[tauri::command]
pub async fn cu_support<R: Runtime>(app: AppHandle<R>) -> Support {
    Support::find(&app)
}

/// Not `alone`, since adb can take seconds: a change of a device does not wait for it.
#[tauri::command]
pub async fn cu_find_phones<R: Runtime>(app: AppHandle<R>) -> Result<FoundPhones, String> {
    tauri::async_runtime::spawn_blocking(move || found(&data_dir(&app)?, adb::find().as_deref()))
        .await
        .map_err(|e| e.to_string())?
}

/// Not `alone` either.
#[tauri::command]
pub async fn cu_phone_answers<R: Runtime>(
    app: AppHandle<R>,
    device: String,
) -> Result<PhoneState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        answers(&data_dir(&app)?, &device, adb::find().as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Whether the person has agreed to what is sent now to the model services from this computer, or from phones.
#[tauri::command]
pub async fn cu_consent<R: Runtime>(app: AppHandle<R>, kind: Kind) -> Result<bool, String> {
    alone_in_background(app, move |app| has_agreed(&data_dir(app)?, kind)).await
}

/// The person has read that and agreed. No phone can be added before, and no goal starts.
#[tauri::command]
pub async fn cu_give_consent<R: Runtime>(app: AppHandle<R>, kind: Kind) -> Result<(), String> {
    alone_in_background(app, move |app| {
        let data_dir = data_dir(app)?;
        if kind == Kind::Phone {
            return agree(&data_dir);
        }
        cu_settings::agree(&data_dir)?;
        if cu_settings::load(&data_dir).enabled {
            cu_link::agreed(app);
        }
        Ok(())
    })
    .await
}

/// Returns the id of the new device. Its engine is started.
#[tauri::command]
pub async fn cu_add_phone<R: Runtime>(
    app: AppHandle<R>,
    serial: String,
    name: String,
) -> Result<String, String> {
    // Not `alone` either.
    let phones =
        tauri::async_runtime::spawn_blocking(|| Ok(adb::list(&adb::find().ok_or(NO_ADB)?)))
            .await
            .map_err(|e| e.to_string())?;
    // Only what the person can have chosen from: adb would connect to any address.
    let is_chosen = |p: &adb::Phone| p.serial == serial && p.state == PhoneState::Ready;
    if !phones
        .map_err(|e: &str| e.to_string())?
        .iter()
        .any(is_chosen)
    {
        return Err(NOT_READY.into());
    }
    alone_in_background(app, move |app| {
        let data_dir = data_dir(app)?;
        add(
            &data_dir,
            &serial,
            &name,
            |phone| prepare_in_app(app, phone),
            |phone, spawn| start_in_app(app, phone, spawn),
        )
    })
    .await
}

/// Changes the apps, the limits, the name (of a phone) or whether it is on. Its engine is started again.
#[tauri::command]
pub async fn cu_change_device<R: Runtime>(
    app: AppHandle<R>,
    device: DeviceSettings,
) -> Result<(), String> {
    alone_in_background(app, move |app| {
        let data_dir = data_dir(app)?;
        if device.id == HERE {
            return change_in_app(app, &with_models(&device, &data_dir));
        }
        check_known(&data_dir, &device.id)?;
        let engine = app.state::<CuEngines>().engine(&device.id);
        change_phone(
            &data_dir,
            device,
            &engine,
            |phone| prepare_in_app(app, phone),
            |phone, spawn| start_in_app(app, phone, spawn),
            || engine.stop(QUIT_TIMEOUT),
        )
    })
    .await
}

/// Also ends a goal that is under way there, and deletes the logs and pictures of that phone.
#[tauri::command]
pub async fn cu_remove_device<R: Runtime>(app: AppHandle<R>, id: String) -> Result<(), String> {
    alone_in_background(app, move |app| {
        remove(&data_dir(app)?, &id, || {
            app.state::<CuEngines>().remove(&id);
        })
    })
    .await
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::cu_settings::{GOAL_UNDER_WAY, STILL_OLD};
    use serde_json::json;
    use std::cell::{Cell, RefCell};
    use std::sync::mpsc::{channel, Receiver};
    use std::time::Duration;
    use tauri::async_runtime::block_on;

    #[cfg(target_os = "linux")]
    use crate::cu_copy::{Copies, CopyError};
    use crate::cu_storage::tests::Hanging;
    use crate::test_app::TestApp;
    #[cfg(unix)]
    use crate::{computer_use::CU_EVENT_NAME, test_app::stand_in};
    #[cfg(unix)]
    use tauri::Listener;

    const FAKE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake-plan6.mjs");
    const PATIENCE: Duration = Duration::from_secs(20);

    /// Puts a phone in the list, behind those that are there. The person has agreed.
    pub fn save_phone(data_dir: &Path, id: &str, enabled: bool) {
        let mut list = Phones::load(data_dir).unwrap();
        list.phones.push(Phone {
            settings: DeviceSettings {
                id: id.into(),
                name: format!("Phone {id}"),
                apps: vec!["Notes".into()],
                max_steps: 10,
                max_dollars: 1.0,
                enabled,
            },
            serial: format!("serial-{id}"),
            storage: Storage::default(),
        });
        list.consent = true;
        list.consent_version = CONSENT_VERSION;
        list.save(data_dir).unwrap();
    }

    /// What the person chose for a phone that is in the list.
    pub fn save_storage(data_dir: &Path, id: &str, storage: Storage) {
        let mut list = Phones::load(data_dir).unwrap();
        list.get_mut(id).unwrap().storage = storage;
        list.save(data_dir).unwrap();
    }

    /// A folder of its own that goes away with the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("phones {name} é {}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// A folder in which the person has agreed to what is sent.
        fn agreed(name: &str) -> Self {
            let folder = Self::new(name);
            agree(&folder.0).unwrap();
            folder
        }

        fn tools(&self) -> Tools {
            Tools {
                program: "plan6".into(),
                driver: self.0.join(DRIVER),
                adb: self.0.join("sdk").join("adb"),
            }
        }

        fn prepare(&self, phone: &Phone) -> Result<CuSpawn, String> {
            phone_spawn(
                phone,
                &self.places(),
                self.tools(),
                Some("/usr/bin".into()),
                || vec![("CLOUDFLARE_API_TOKEN".into(), "sk-secret".into())],
            )
        }

        /// The home folder is beside it, since nothing in the app's folder may be shared.
        fn places(&self) -> Places {
            let name = self.0.file_name().unwrap().to_str().unwrap();
            Places {
                home: self.0.with_file_name(format!("home of {name}")),
                app_data: self.0.clone(),
                state: self.0.join("computer-use-state"),
            }
        }

        /// Makes the folder in the home folder, and gives its real path.
        fn home(&self, path: &str) -> PathBuf {
            let folder = self.places().home.join(path);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::canonicalize(folder).unwrap()
        }

        fn list(&self) -> Result<Vec<Device>, String> {
            let phones = Phones::load(&self.0)?;
            let views = look_at(&phones.folders(), &self.places());
            Ok(list(cu_settings::load(&self.0), phones, views))
        }

        fn add(&self, serial: &str, name: &str) -> Result<String, String> {
            add(&self.0, serial, name, |p| self.prepare(p), |_, _| {})
        }

        fn of(&self, id: &str) -> PathBuf {
            self.0.join("computer-use").join(id)
        }

        fn settings(&self, id: &str) -> DeviceSettings {
            let all = self.list().unwrap();
            all.into_iter()
                .find(|d| d.settings.id == id)
                .unwrap()
                .settings
        }

        fn toml(&self, id: &str) -> toml::Table {
            let file = self.of(id).join("plan6.toml");
            std::fs::read_to_string(file).unwrap().parse().unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.places().home);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn all_devices_are_known_unless_the_list_was_damaged() {
        let folder = Folder::agreed("all");
        assert_eq!(all_ids(&folder.0), Some(vec!["here".into()]));
        let id = folder.add("SERIAL1", "A").unwrap();
        assert_eq!(all_ids(&folder.0), Some(vec!["here".into(), id]));
        std::fs::write(folder.0.join(PHONES_FILE), "[").unwrap();
        assert_eq!(all_ids(&folder.0), None);
        // Nor later: phones may have been lost with it.
        assert_eq!(all_ids(&folder.0), None);
    }

    #[test]
    fn old_settings_are_those_of_this_computer() {
        let folder = Folder::new("old");
        let old = json!({
            "enabled": true, "apps": ["TextEdit"], "max_steps": 7, "max_dollars": 1.5,
            "planner": { "api": "openai", "url": "https://a.example", "model": "m", "key_env": "A_API_KEY",
                "price_in": 1.0, "price_out": 2.0 },
            "quick": { "url": "https://b.example", "model": "q", "key_env": "B_API_KEY", "price_in": 1.0 },
        })
        .to_string();
        let file = folder.0.join("computer-use.json");
        std::fs::write(&file, &old).unwrap();
        assert_eq!(
            serde_json::to_value(folder.list().unwrap()).unwrap(),
            json!([{ "id": "here", "kind": "here", "name": "This computer", "apps": ["TextEdit"], "max_steps": 7,
                "max_dollars": 1.5, "enabled": true }])
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), old);
        // What comes back from the page has everything, and leaves the models alone.
        assert_eq!(
            with_models(&folder.settings("here"), &folder.0),
            cu_settings::load(&folder.0)
        );
    }

    #[test]
    fn phones_survive_a_restart_and_show_no_serial() {
        let folder = Folder::agreed("restart");
        let usb = folder.add("R58M123", " My \u{7}phone ").unwrap();
        let wifi = folder.add("192.168.1.5:5555", "Pixel 7").unwrap();
        assert!(is_phone_id(&usb) && is_phone_id(&wifi) && usb != wifi);
        let shown = serde_json::to_value(folder.list().unwrap()).unwrap();
        assert_eq!(shown[0]["id"], "here");
        assert_eq!(
            shown[1],
            json!({ "id": usb, "kind": "phone", "name": "My phone", "apps": [], "max_steps": 60,
                "max_dollars": 0.25, "enabled": true, "storage": { "shared": null, "media": [] } })
        );
        assert_eq!(shown[2]["name"], "Pixel 7");
        let shown = shown.to_string();
        assert!(
            !shown.contains("R58M123") && !shown.contains("192.168"),
            "{shown}"
        );
    }

    #[test]
    fn a_phone_is_added_only_after_the_person_agreed_to_what_is_sent() {
        let folder = Folder::new("consent");
        assert_eq!(folder.add("A", "Phone"), Err(NO_CONSENT.into()));
        assert!(!Phones::load(&folder.0).unwrap().consent);
        assert!(!folder.of("").exists());
        agree(&folder.0).unwrap();
        assert!(Phones::load(&folder.0).unwrap().consent);
        let id = folder.add("A", "Phone").unwrap();
        // Once is enough, also after the last phone was removed.
        remove(&folder.0, &id, || {}).unwrap();
        folder.add("A", "Phone").unwrap();
        // This computer has a question of its own.
        assert!(!folder.settings("here").enabled);
    }

    #[test]
    fn who_agreed_to_an_older_text_is_asked_before_the_next_goal_and_keeps_the_phones() {
        let folder = Folder::agreed("older text");
        let id = folder.add("A", "Phone").unwrap();
        let file = folder.0.join(PHONES_FILE);
        let read = || -> Value { serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap() };
        // As the app wrote it before there was a version.
        let before = json!({ "consent": true, "phones": read()["phones"] });
        std::fs::write(&file, before.to_string()).unwrap();
        let goal = json!({ "t": "goal", "goal": "x" });
        assert_eq!(may_send(&folder.0, &id, &goal), Err(NO_CONSENT.into()));
        assert_eq!(folder.add("B", "Second"), Err(NO_CONSENT.into()));
        // Everything else goes on.
        for t in ["stop_agent", "watch", "needs_you_answer", "apps"] {
            assert_eq!(may_send(&folder.0, &id, &json!({ "t": t })), Ok(()), "{t}");
        }
        assert_eq!(folder.settings(&id).name, "Phone");
        assert!(Phones::load(&folder.0).unwrap().complete);
        // A change is no yes, and an older app that reads the file later still finds its own.
        let mut settings = folder.settings(&id);
        settings.enabled = false;
        change_phone(
            &folder.0,
            settings,
            &ComputerUseManager::new(),
            |p| folder.prepare(p),
            |_, _| {},
            || {},
        )
        .unwrap();
        assert_eq!(read()["consent"], true);
        assert!(may_send(&folder.0, &id, &goal).is_err());

        agree(&folder.0).unwrap();
        assert_eq!(may_send(&folder.0, &id, &goal), Ok(()));
        assert_eq!(read()["consent"], true);
        assert!(!folder.settings(&id).enabled);
        folder.add("B", "Second").unwrap();
        // Phones and this computer have a text each.
        assert_eq!(may_send(&folder.0, HERE, &goal), Err(NO_CONSENT.into()));
        cu_settings::agree(&folder.0).unwrap();
        assert_eq!(may_send(&folder.0, HERE, &goal), Ok(()));
    }

    #[test]
    fn a_wrong_serial_or_one_that_is_there_already_is_refused() {
        let folder = Folder::agreed("serials");
        for serial in ["", "-s", "a b", "a\n", "a\u{1b}"] {
            assert!(folder.add(serial, "Phone").is_err(), "{serial:?}");
        }
        assert!(folder.add("A", " \n ").is_err());
        folder.add("A", "Phone").unwrap();
        let error = folder.add("A", "Again").unwrap_err();
        assert!(error.contains("already"), "{error}");
        assert_eq!(folder.list().unwrap().len(), 2);
    }

    #[test]
    fn nothing_is_added_when_the_engine_cannot_be_prepared() {
        let folder = Folder::agreed("unprepared");
        let started = Cell::new(false);
        let added = add(
            &folder.0,
            "A",
            "Phone",
            |phone| folder.prepare(phone).and(Err(NO_DRIVER.into())),
            |_, _| started.set(true),
        );
        assert_eq!(added, Err(NO_DRIVER.into()));
        assert!(!started.get());
        assert_eq!(folder.list().unwrap().len(), 1);
        assert_eq!(std::fs::read_dir(folder.of("")).unwrap().count(), 0);
    }

    #[test]
    fn a_bad_entry_loses_neither_the_others_nor_the_consent() {
        let folder = Folder::agreed("bad entry");
        let id = folder.add("A", "Phone").unwrap();
        let file = folder.0.join(PHONES_FILE);
        let good: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let first = &good["phones"][0];
        let with = |field: &str, value: Value| {
            let mut phone = first.clone();
            phone["id"] = json!("phone-01234567");
            phone["serial"] = json!("B");
            phone[field] = value;
            phone
        };
        let aside = |name: &str| std::fs::read(folder.0.join(name)).ok();
        for bad in [
            json!("text"),
            with("id", json!("../../elsewhere")),
            with("id", json!("here")),
            with("id", json!("phone-0123456G")),
            with("id", json!(id)),
            with("serial", json!("-s")),
            with("serial", json!("A")),
            with("max_steps", json!("many")),
        ] {
            let _ = std::fs::remove_file(folder.0.join("computer-use-phones.broken.json"));
            let raw = json!({ "consent": true, "phones": [bad, first] }).to_string();
            std::fs::write(&file, &raw).unwrap();
            let read = Phones::load(&folder.0).unwrap();
            assert!(!read.complete, "{bad}");
            // The one that is there twice is the first of the two.
            assert_eq!(read.phones.len(), 1, "{bad}");
            assert!(read.consent);
            Phones::load(&folder.0).unwrap();
            assert_eq!(aside("computer-use-phones.broken.json"), Some(raw.into()));
            assert_eq!(aside("computer-use-phones.broken-2.json"), None, "once");
        }
        let _ = std::fs::remove_file(folder.0.join("computer-use-phones.broken.json"));
        std::fs::write(&file, good.to_string()).unwrap();
        assert!(Phones::load(&folder.0).unwrap().complete);
        assert_eq!(aside("computer-use-phones.broken.json"), None);

        for raw in ["[1", "[]", r#"{"consent":"yes"}"#] {
            std::fs::write(&file, raw).unwrap();
            let read = Phones::load(&folder.0).unwrap();
            assert!(read.phones.is_empty() && !read.consent && !read.complete);
        }
        assert_eq!(aside("computer-use-phones.broken.json"), Some("[1".into()));

        // What cannot be read is not written over.
        let _ = std::fs::remove_file(&file);
        std::fs::create_dir(&file).unwrap();
        assert!(agree(&folder.0).is_err());
    }

    #[test]
    fn folders_of_no_phone_are_deleted_only_when_the_list_was_read_in_full() {
        let folder = Folder::agreed("tidy");
        let id = folder.add("A", "Phone").unwrap();
        let orphan = folder.of("phone-01234567");
        let others = ["runs", "phone-of-mine"].map(|name| folder.of(name));
        std::fs::create_dir_all(orphan.join("runs")).unwrap();
        others.iter().for_each(|o| std::fs::create_dir(o).unwrap());
        let file = folder.0.join(PHONES_FILE);
        let good = std::fs::read_to_string(&file).unwrap();

        let mut bad: Value = serde_json::from_str(&good).unwrap();
        bad["phones"][0]["max_steps"] = json!("many");
        let bad = bad.to_string();
        for damaged in [Some(bad.as_str()), Some("[1"), None] {
            match damaged {
                Some(raw) => std::fs::write(&file, raw).unwrap(),
                None => std::fs::remove_file(&file).unwrap(),
            }
            tidy(&folder.0);
            assert!(orphan.exists() && folder.of(&id).exists(), "{damaged:?}");
        }
        // Written anew after the damage: the folders may belong to what was lost.
        std::fs::write(&file, &good).unwrap();
        tidy(&folder.0);
        assert!(orphan.exists());

        for name in [
            "computer-use-phones.broken.json",
            "computer-use-phones.broken-2.json",
        ] {
            std::fs::remove_file(folder.0.join(name)).unwrap();
        }
        tidy(&folder.0);
        assert!(!orphan.exists());
        assert!(folder.of(&id).join("plan6.toml").exists());
        assert!(others.iter().all(|o| o.exists()));
    }

    /// It knows the phone again, and must go on hiding what was refused there.
    #[test]
    fn what_the_engines_hide_outlives_a_phone_and_the_logs() {
        let folder = Folder::agreed("outlives");
        let id = folder.add("A", "Phone").unwrap();
        let state = folder.prepare(&folder.phone(&id)).unwrap().state;
        std::fs::create_dir_all(&state).unwrap();
        for name in ["key", "a.marks"] {
            std::fs::write(state.join(name), name).unwrap();
        }
        remove(&folder.0, &id, || {}).unwrap();
        tidy(&folder.0);
        // More than any clean-up deletes.
        let _ = std::fs::remove_dir_all(engine_dir(&folder.0, HERE));
        for name in ["key", "a.marks"] {
            assert_eq!(std::fs::read_to_string(state.join(name)).unwrap(), name);
        }
        let again = folder.add("A", "Phone").unwrap();
        assert_ne!(again, id);
        assert_eq!(folder.prepare(&folder.phone(&again)).unwrap().state, state);
    }

    #[test]
    fn the_engine_of_a_phone_gets_its_own_file_folder_apps_and_adb() {
        let folder = Folder::agreed("toml");
        let mut shared = CuSettings {
            apps: vec!["TextEdit".into()],
            ..CuSettings::default()
        };
        shared.planner.model = "shared".into();
        std::fs::write(
            folder.0.join("computer-use.json"),
            serde_json::to_string(&shared).unwrap(),
        )
        .unwrap();
        let a = folder.add("emulator-5554", "A").unwrap();
        let b = folder.add("192.168.1.5:5555", "B").unwrap();
        let mut next = folder.settings(&a);
        next.apps = vec!["com.android.settings".into()];
        next.max_steps = 9;
        let started = RefCell::new(None);
        change_phone(
            &folder.0,
            next.clone(),
            &ComputerUseManager::new(),
            |p| folder.prepare(p),
            |_, spawn| {
                started.replace(Some(spawn));
            },
            || panic!("the start stops the engine from before"),
        )
        .unwrap();
        assert_eq!(folder.settings(&a), next);

        let toml = folder.toml(&a);
        assert_eq!(
            toml["driver"].as_str(),
            Some(folder.0.join("driver.jar").to_str().unwrap())
        );
        let phone = json!({ "connect": "adb", "serial": "emulator-5554" });
        assert_eq!(serde_json::to_value(&toml["phone"]).unwrap(), phone);
        assert!(!toml.contains_key("desktop"));
        assert_eq!(
            toml["runs"].as_str(),
            Some(folder.of(&a).join("runs").to_str().unwrap())
        );
        assert_eq!(toml["planner"]["model"].as_str(), Some("shared"));
        let rules =
            json!({ "apps": ["com.android.settings"], "max_steps": 9, "max_dollars": 0.25 });
        assert_eq!(serde_json::to_value(&toml["rules"]).unwrap(), rules);
        let other = folder.toml(&b);
        assert_eq!(other["phone"]["serial"].as_str(), Some("192.168.1.5:5555"));
        assert_ne!(other["runs"], toml["runs"]);
        assert_ne!(other["rules"]["apps"], toml["rules"]["apps"]);

        let spawn = started.into_inner().expect("started");
        assert_eq!(spawn.program, Path::new("plan6"));
        let file = folder.of(&a).join("plan6.toml");
        assert_eq!(spawn.args, ["--config", file.to_str().unwrap(), "host"]);
        assert_eq!(spawn.env[0].1, "sk-secret");
        assert_eq!(spawn.serial.as_deref(), Some("emulator-5554"));
        assert_eq!(spawn.state, folder.0.join("computer-use-state"));
        assert_eq!(spawn.runs, Some(folder.of(&a).join("runs")));
        let path: Vec<_> = std::env::split_paths(&spawn.path.unwrap()).collect();
        assert_eq!(path, [folder.0.join("sdk"), "/usr/bin".into()]);
    }

    #[test]
    fn the_file_of_an_older_version_is_written_anew_before_the_engine_starts() {
        let folder = Folder::agreed("older");
        let id = folder.add("emulator-5554", "Phone").unwrap();
        let older = "[memory]\noff = true\n[rules]\napps = [\"Chat\"]\n";
        std::fs::write(folder.of(&id).join("plan6.toml"), older).unwrap();
        let phone = Phones::load(&folder.0).unwrap();
        folder.prepare(phone.get(&id).unwrap()).unwrap();
        let mut read = folder.toml(&id);
        crate::cu_settings::tests::nothing_is_kept(&mut read);
        // The text for phones names the notifications.
        assert_eq!(read["rules"].get("notifications"), None);
    }

    #[test]
    fn the_settings_of_a_phone_have_the_fields_of_the_example() {
        let folder = Folder::agreed("example");
        let id = folder.add("emulator-5554", "Phone").unwrap();
        let mut ours = folder.toml(&id);
        let mut example: toml::Table =
            include_str!("../../../../computer-use/plan6.android.example.toml")
                .parse()
                .unwrap();
        ours.remove("runs");
        for t in [&mut example, &mut ours] {
            t.remove("driver").unwrap();
            let rules = t["rules"].as_table_mut().unwrap();
            rules.remove("apps");
            rules.remove("links");
        }
        crate::cu_settings::tests::nothing_is_kept(&mut ours);
        assert_eq!(ours, example);
    }

    #[test]
    fn the_driver_is_in_the_resources_or_where_the_environment_says() {
        let folder = Folder::new("driver");
        assert_eq!(find_driver(&folder.0, None), None);
        let resource = folder.0.join("driver.jar");
        std::fs::write(&resource, "").unwrap();
        assert_eq!(find_driver(&folder.0, None), Some(resource));
        assert_eq!(
            find_driver(&folder.0, Some(folder.0.join("no").into())),
            None
        );
        // The tests run in the folder of Cargo.toml.
        let named = find_driver(&folder.0, Some("Cargo.toml".into())).unwrap();
        assert!(named.is_absolute() && named.ends_with("Cargo.toml"));
    }

    /// Such as after an update that was broken off. The engine itself does not always notice.
    #[test]
    fn only_the_driver_that_the_app_was_built_with_is_used() {
        let folder = Folder::new("own driver");
        let driver = folder.0.join("driver.jar");
        std::fs::write(&driver, "abc").unwrap();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(check_driver(&driver, Some(abc)), Ok(()));
        assert_eq!(check_driver(&driver, None), Ok(()), "built without one");
        std::fs::write(&driver, "abd").unwrap();
        assert_eq!(check_driver(&driver, Some(abc)), Err(OTHER_DRIVER.into()));
        std::fs::remove_file(&driver).unwrap();
        assert_eq!(check_driver(&driver, Some(abc)), Err(OTHER_DRIVER.into()));
        assert!(!OTHER_DRIVER.to_lowercase().contains("delete"));
    }

    #[test]
    fn a_phone_gets_no_engine_with_a_driver_of_another_version() {
        let app = TestApp::new("other-driver");
        let driver = app.data_dir.join(DRIVER);
        std::fs::write(&driver, "abd").unwrap();
        app.manage(Parts {
            program: Some(app.data_dir.join("plan6")),
            driver: Some(driver),
            driver_hash: Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        });
        assert_eq!(Tools::find(&app).err(), Some(OTHER_DRIVER.into()));
    }

    #[test]
    fn phones_need_the_engine_and_the_driver() {
        let file = || Some(PathBuf::from("there"));
        for (program, driver, computer, phones) in [
            (file(), file(), true, true),
            (file(), None, true, false),
            (None, file(), false, false),
            (None, None, false, false),
        ] {
            assert_eq!(
                serde_json::to_value(Support::new(program, driver)).unwrap(),
                json!({ "computer": computer, "phones": phones })
            );
        }
    }

    // On Windows both are the same folder, and on a Mac there is none outside of an installed app.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_folder_of_the_driver_is_not_that_of_the_program() {
        let app = tauri::test::mock_app();
        let name = &app.package_info().name;
        let folder = driver_folder(app.handle()).unwrap();
        assert_eq!(folder, Path::new("/usr/lib").join(name));
    }

    #[test]
    fn the_path_of_the_driver_is_one_that_adb_can_read() {
        for (path, plain) in [
            (r"\\?\C:\Unstuck\driver.jar", r"C:\Unstuck\driver.jar"),
            (r"\\?\UNC\pc\apps\driver.jar", r"\\pc\apps\driver.jar"),
            (r"C:\Unstuck\driver.jar", r"C:\Unstuck\driver.jar"),
            ("/usr/lib/Unstuck/driver.jar", "/usr/lib/Unstuck/driver.jar"),
        ] {
            assert_eq!(plain_path(path.into()), Path::new(plain));
        }
    }

    fn change(
        folder: &Folder,
        next: &DeviceSettings,
        goal_under_way: bool,
    ) -> (Result<(), String>, bool, bool) {
        let (started, stopped) = (Cell::new(false), Cell::new(false));
        let manager = ComputerUseManager::new();
        if goal_under_way {
            manager.record(&json!({ "t": "status", "state": "agent" }));
        }
        let changed = change_phone(
            &folder.0,
            next.clone(),
            &manager,
            |p| folder.prepare(p),
            |_, _| started.set(true),
            || {
                assert!(!folder.settings(&next.id).enabled, "saved first");
                stopped.set(true);
            },
        );
        (changed, started.get(), stopped.get())
    }

    #[test]
    fn a_phone_is_changed_and_switched_off_like_this_computer() {
        let folder = Folder::agreed("change");
        let id = folder.add("A", "Phone").unwrap();
        let first = folder.settings(&id);
        let busy = Err(GOAL_UNDER_WAY.to_string());

        let renamed = DeviceSettings {
            name: "Mine".into(),
            ..first.clone()
        };
        assert_eq!(change(&folder, &renamed, true), (busy, false, false));
        assert_eq!(folder.settings(&id), first);
        assert_eq!(change(&folder, &renamed, false), (Ok(()), true, false));
        assert_eq!(folder.settings(&id), renamed);

        let everything = DeviceSettings {
            apps: vec!["*".into()],
            ..renamed.clone()
        };
        let (refused, started, _) = change(&folder, &everything, false);
        assert!(refused.is_err() && !started);
        assert_eq!(folder.settings(&id), renamed);

        // Off always works, also during a goal and with settings that are not kept.
        let off = |from: &DeviceSettings| DeviceSettings {
            enabled: false,
            ..from.clone()
        };
        let (refused, started, stopped) = change(&folder, &off(&everything), true);
        assert!(refused.is_err() && !started && stopped);
        assert_eq!(folder.settings(&id), off(&renamed));
        assert_eq!(change(&folder, &renamed, false), (Ok(()), true, false));
        assert_eq!(change(&folder, &off(&renamed), true), (Ok(()), false, true));
        assert_eq!(folder.settings(&id), off(&renamed));

        for unknown in ["phone-00000000", "here", "../x", ""] {
            let next = DeviceSettings {
                id: unknown.into(),
                ..renamed.clone()
            };
            let changed = change_phone(
                &folder.0,
                next,
                &ComputerUseManager::new(),
                |_| panic!(),
                |_, _| panic!(),
                || panic!(),
            );
            assert_eq!(changed, Err(NO_DEVICE.into()), "{unknown}");
            assert_eq!(
                remove(&folder.0, unknown, || panic!()),
                Err(NO_DEVICE.into())
            );
            assert_eq!(check_known(&folder.0, unknown).is_ok(), unknown == "here");
        }
        assert_eq!(check_known(&folder.0, &id), Ok(()));
    }

    #[test]
    fn each_device_has_a_name_of_its_own() {
        let folder = Folder::agreed("names");
        let taken = Err(NAME_TAKEN.to_string());
        let a = folder.add("A", "Pixel 7").unwrap();
        assert_eq!(folder.add("B", " pixel 7 "), taken);
        assert_eq!(folder.add("B", "this COMPUTER"), taken);
        let b = folder.add("B", "Pixel 7 2").unwrap();

        let named = |id: &str, name: &str| DeviceSettings {
            name: name.into(),
            ..folder.settings(id)
        };
        let set = |next: &DeviceSettings| change(&folder, next, false).0;
        assert_eq!(set(&named(&b, "PIXEL 7")).map(|_| String::new()), taken);
        assert_eq!(set(&named(&a, "PIXEL 7")), Ok(()), "its own");

        // Two phones from before can share a name: everything else about them can still be changed.
        let mut list = Phones::load(&folder.0).unwrap();
        list.get_mut(&b).unwrap().settings.name = "Pixel 7".into();
        list.save(&folder.0).unwrap();
        let steps = DeviceSettings {
            max_steps: 5,
            ..folder.settings(&b)
        };
        assert_eq!(set(&steps), Ok(()));
        assert_eq!(folder.settings(&b), steps);
    }

    #[test]
    fn a_folder_that_cannot_be_deleted_keeps_the_phone_in_the_list() {
        let folder = Folder::agreed("stuck");
        let id = folder.add("A", "Phone").unwrap();
        // A file where the folder should be.
        std::fs::remove_dir_all(folder.of(&id)).unwrap();
        std::fs::write(folder.of(&id), "").unwrap();
        let stopped = Cell::new(false);
        assert!(remove(&folder.0, &id, || stopped.set(true)).is_err());
        assert!(stopped.get());
        assert!(!folder.settings(&id).enabled);

        std::fs::remove_file(folder.of(&id)).unwrap();
        assert_eq!(remove(&folder.0, &id, || {}), Ok(()));
        assert_eq!(folder.list().unwrap().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_phone_is_only_said_to_be_gone_when_adb_says_so() {
        let folder = Folder::agreed("answers");
        let id = folder.add("SERIAL1", "Phone").unwrap();
        let adb = folder.0.join("adb");
        let asked = |text: &str| {
            crate::test_app::script(&adb, text);
            answers(&folder.0, &id, Some(&adb))
        };
        assert_eq!(
            asked("[ \"$*\" = '-s SERIAL1 get-state' ] && echo device"),
            Ok(PhoneState::Ready)
        );
        assert_eq!(asked("echo offline"), Ok(PhoneState::Offline));
        // What `get-state` says of such a phone is no answer, so the list has to tell them apart.
        for (listed, state) in [
            ("SERIAL1 unauthorized usb:1-1", PhoneState::Unauthorized),
            ("SERIAL2 unauthorized usb:1-2", PhoneState::Offline),
            ("SERIAL1 authorizing", PhoneState::Offline),
            ("", PhoneState::Offline),
        ] {
            let text = format!(
                "[ \"$1\" = devices ] && printf 'List of devices attached\\n{listed}\\n' && exit\necho 'error: x' >&2; exit 1"
            );
            assert_eq!(asked(&text), Ok(state), "{listed}");
        }
        // Nobody can tell.
        assert_eq!(answers(&folder.0, &id, None), Ok(PhoneState::Ready));
        for unknown in [HERE, "phone-0000000b"] {
            assert_eq!(
                answers(&folder.0, unknown, Some(&adb)),
                Err(NO_DEVICE.into())
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn found_phones_say_whether_they_were_added() {
        use std::os::unix::fs::PermissionsExt;
        let folder = Folder::agreed("found");
        let nothing = json!({ "adb": false, "phones": [] });
        let look = |adb| serde_json::to_value(found(&folder.0, adb).unwrap()).unwrap();
        assert_eq!(look(None), nothing);

        folder.add("A", "Phone").unwrap();
        let adb = folder.0.join("adb");
        let text = "#!/bin/sh\necho List of devices attached\necho A device model:Pixel_7\necho B unauthorized\n";
        std::fs::write(&adb, text).unwrap();
        std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            look(Some(&adb)),
            json!({ "adb": true, "phones": [
                { "model": "Pixel 7", "state": "ready", "added": true },
                { "serial": "B", "model": "Phone", "state": "unauthorized", "added": false },
            ] })
        );
    }

    pub fn has_node() -> bool {
        let found = std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_ok();
        if !found {
            eprintln!("skipped: `node` is not on the path, and the stand-in for plan6 needs it");
        }
        found
    }

    fn wait_for(events: &Receiver<Value>, t: &str) {
        while events.recv_timeout(PATIENCE).expect(t)["t"] != t {}
    }

    #[test]
    fn removing_a_phone_during_a_goal_stops_its_engine_and_deletes_its_folder() {
        if !has_node() {
            return;
        }
        let folder = Folder::agreed("remove");
        let engines = CuEngines::default();
        let (tx, events) = channel();
        let id = add(
            &folder.0,
            "A",
            "Phone",
            |phone| folder.prepare(phone),
            |phone, mut spawn| {
                spawn.program = "node".into();
                spawn.args.insert(0, FAKE.into());
                spawn.path = None;
                engines.start_with(
                    &phone.settings.id,
                    spawn,
                    |_| Duration::ZERO,
                    move |ev| {
                        let _ = tx.send(ev.clone());
                    },
                );
            },
        )
        .unwrap();
        let kept = folder.add("B", "Other").unwrap();
        wait_for(&events, "status");
        engines
            .send(&id, json!({ "t": "goal", "goal": "x" }))
            .unwrap();
        wait_for(&events, "approve_request");
        std::fs::create_dir_all(folder.of(&id).join("runs")).unwrap();

        let engine: std::sync::Arc<ComputerUseManager> = engines.engine(&id);
        assert!(engine.is_running() && engine.goal_under_way());
        assert_eq!(remove(&folder.0, &id, || engines.remove(&id)), Ok(()));
        // The question is closed, so its window goes too.
        wait_for(&events, "closed");
        assert!(!engine.is_running());
        assert!(!folder.of(&id).exists());
        assert!(folder.of(&kept).join("plan6.toml").exists());
        let left: Vec<_> = folder.list().unwrap();
        assert_eq!(left[1].settings.id, kept);
        assert_eq!(left.len(), 2);
    }

    #[test]
    fn a_shared_restart_stops_what_it_cannot_start_and_leaves_a_goal_alone() {
        if !has_node() {
            return;
        }
        let folder = Folder::agreed("restart all");
        let engines = CuEngines::default();
        let (tx, events) = channel();
        let start = |phone: &Phone, mut spawn: CuSpawn| {
            spawn.program = "node".into();
            spawn.args.insert(0, FAKE.into());
            spawn.path = None;
            let (id, tx) = (phone.settings.id.clone(), tx.clone());
            engines.start_with(
                &phone.settings.id,
                spawn,
                |_| Duration::ZERO,
                move |ev| {
                    let _ = tx.send((id.clone(), ev.clone()));
                },
            );
        };
        let ids = ["fails", "works", "restarts"].map(|name| {
            let id = add(&folder.0, name, name, |p| folder.prepare(p), start).unwrap();
            events.recv_timeout(PATIENCE).expect("ready");
            id
        });
        let said = RefCell::new(vec![]);
        restart_phones(
            &folder.0,
            &engines,
            None,
            |phone| match phone.serial.as_str() {
                "fails" => Err("why".into()),
                "works" => {
                    // While the keys are read. The engine has not said anything about it yet.
                    let goal = json!({ "t": "goal", "goal": "x" });
                    engines.send(&phone.settings.id, goal).unwrap();
                    folder.prepare(phone)
                }
                _ => folder.prepare(phone),
            },
            |phone, spawn| {
                assert_eq!(phone.serial, "restarts");
                start(phone, spawn);
            },
            |phone, why| {
                let running = engines.engine(&phone.settings.id).is_running();
                said.borrow_mut()
                    .push((phone.serial.clone(), why.to_string(), running));
            },
        )
        .unwrap();
        assert_eq!(
            said.into_inner(),
            [
                ("fails".to_string(), "why".to_string(), false),
                ("works".to_string(), STILL_OLD.to_string(), true),
            ]
        );
        assert!(engines.engine(&ids[1]).goal_under_way());
        let wait = |id: &str, t: &str| loop {
            let (from, ev) = events.recv_timeout(PATIENCE).expect(t);
            if from == id && ev["t"] == t {
                return ev;
            }
        };
        let works = engines.engine(&ids[1]);
        let id = wait(&ids[1], "approve_request")["id"].clone();
        assert!(!works.take_restart());
        works
            .send(json!({ "t": "approve", "id": id, "decision": "deny" }))
            .unwrap();
        wait(&ids[1], "result");
        assert!(works.take_restart());
        restart_phones(
            &folder.0,
            &engines,
            Some(&ids[1]),
            |phone| folder.prepare(phone),
            |phone, spawn| {
                assert_eq!(phone.serial, "works");
                start(phone, spawn);
            },
            |_, why| panic!("{why}"),
        )
        .unwrap();
        while wait(&ids[1], "status")["state"] != "offline" {}
        while wait(&ids[1], "status")["state"] != "ready" {}
        assert!(!works.take_restart() && works.is_running());
        engines.stop_all(PATIENCE);
    }

    /// A phone with a shared folder and a media folder, both with odd names. Returns its id and the two folders.
    fn with_folders(folder: &Folder) -> (String, PathBuf, PathBuf) {
        let id = folder.add("SERIAL1", "Phone").unwrap();
        let (parent, media) = (folder.home("Unstuck/日本 \"7\""), folder.home("it's\\it"));
        let storage = Storage {
            shared: Some(Shared {
                on: true,
                parent: parent.clone(),
                on_phone: "DCIM/Camera".into(),
            }),
            media: vec![media.clone()],
        };
        save_storage(&folder.0, &id, storage);
        (id, parent, media)
    }

    impl Folder {
        fn phone(&self, id: &str) -> Phone {
            Phones::load(&self.0).unwrap().get(id).unwrap().clone()
        }

        /// As before a copy.
        fn write_copy(&self, id: &str) -> Result<Option<PathBuf>, String> {
            let phones = Phones::load(&self.0).unwrap();
            let path = Some("/usr/bin".into());
            let job = copy_job(&phones, id, &self.places(), self.tools(), path)?;
            Ok(job.map(|job| {
                let spawn = job.spawn;
                let file = self.of(id).join("copy.toml");
                assert_eq!(spawn.args, ["--config", file.to_str().unwrap(), "files"]);
                // It asks no model.
                assert!(spawn.env.is_empty());
                assert_eq!(spawn.serial.as_deref(), Some("SERIAL1"));
                assert_eq!(spawn.state, self.0.join("computer-use-state"));
                let path: Vec<_> = std::env::split_paths(&spawn.path.unwrap()).collect();
                assert_eq!(path, [self.0.join("sdk"), "/usr/bin".into()]);
                file
            }))
        }

        fn prepare_again(&self, id: &str) {
            self.prepare(&self.phone(id)).unwrap();
        }
    }

    fn gone(folder: &Path) -> String {
        let folder = folder.display();
        format!("The folder {folder} is not there. Is its drive connected?")
    }

    #[test]
    fn phones_from_before_there_was_storage_share_nothing() {
        let folder = Folder::agreed("no storage");
        let id = folder.add("A", "Phone").unwrap();
        let file = folder.0.join(PHONES_FILE);
        // As version 0.1.10 wrote it.
        let old = json!({ "consent": true, "consent_version": 2, "phones": [{
            "id": id, "name": "Phone", "apps": [], "max_steps": 60, "max_dollars": 0.25, "enabled": true,
            "serial": "A" }] });
        std::fs::write(&file, old.to_string()).unwrap();
        assert!(Phones::load(&folder.0).unwrap().complete);
        let devices = folder.list().unwrap();
        let nothing = StorageView {
            shared: None,
            media: vec![],
        };
        assert_eq!(devices[1].storage, Some(nothing));
        assert_eq!(devices[0].storage, None, "not for this computer");
        assert_eq!(folder.write_copy(&id), Ok(None));
        assert!(!folder.of(&id).join("copy.toml").exists());
    }

    #[test]
    fn the_page_shows_the_folders_and_the_cloud_services_that_keep_them() {
        let folder = Folder::agreed("view");
        let (id, parent, media) = with_folders(&folder);
        let in_cloud = folder.home("OneDrive - Acme/Photos");
        let shown = || serde_json::to_value(folder.list().unwrap()).unwrap()[1]["storage"].clone();
        let here = parent.join("DCIM").join("Camera");
        let plain =
            json!({ "folder": media, "cloud": null, "cloud_maybe": false, "problem": null });
        let shared = |here: &Path, cloud: Value, on: bool| json!({ "on": on, "here": here, "on_phone": "DCIM/Camera", "cloud": cloud, "cloud_maybe": false, "problem": null });
        assert_eq!(
            shown(),
            json!({ "shared": shared(&here, Value::Null, true), "media": [plain] })
        );

        let mut storage = folder.phone(&id).storage;
        storage.media.push(in_cloud.clone());
        let share = storage.shared.as_mut().unwrap();
        (share.parent, share.on) = (folder.home("Dropbox"), false);
        let here = share.here();
        save_storage(&folder.0, &id, storage);
        assert_eq!(
            shown(),
            json!({ "shared": shared(&here, json!("Dropbox"), false),
                "media": [plain, { "folder": in_cloud, "cloud": "OneDrive", "cloud_maybe": false, "problem": null }] })
        );
    }

    #[test]
    fn the_page_knows_when_a_cloud_service_is_only_likely() {
        let name = "iCloud Drive";
        for maybe in [false, true] {
            let view = CloudView::from(Some(Cloud { name, maybe }));
            assert_eq!(
                serde_json::to_value(view).unwrap(),
                json!({ "cloud": name, "cloud_maybe": maybe })
            );
        }
    }

    #[test]
    fn a_window_cannot_change_the_folders() {
        let app = TestApp::new("no-paths");
        save_phone(&app.data_dir, PHONE, false);
        let storage = Storage {
            shared: None,
            media: vec!["/pictures".into()],
        };
        save_storage(&app.data_dir, PHONE, storage.clone());
        let mut device =
            serde_json::to_value(&block_on(cu_devices(app.clone())).unwrap()[1]).unwrap();
        assert_eq!(device["storage"]["media"][0]["folder"], "/pictures");
        device["name"] = json!("Renamed");
        for sent in [
            json!({ "shared": null, "media": ["/evil"] }),
            json!({ "shared": { "on": true, "parent": "/evil", "on_phone": "x" }, "media": [] }),
            Value::Null,
        ] {
            device["storage"] = sent;
            let device = serde_json::from_value(device.clone()).unwrap();
            block_on(cu_change_device(app.clone(), device)).unwrap();
            let list = Phones::load(&app.data_dir).unwrap();
            let kept = list.get(PHONE).unwrap();
            assert_eq!(kept.settings.name, "Renamed");
            assert_eq!(kept.storage, storage);
        }
    }

    #[test]
    fn the_engine_gets_media_folders_only_when_there_are_some() {
        let folder = Folder::agreed("media");
        let (id, _, media) = with_folders(&folder);
        folder.prepare(&folder.phone(&id)).unwrap();
        // The shared folder is not for this program.
        let files = json!({ "from": [media], "newest": 100, "folders": [] });
        assert_eq!(
            serde_json::to_value(&folder.toml(&id)["files"]).unwrap(),
            files
        );

        let mut storage = folder.phone(&id).storage;
        storage.media.clear();
        save_storage(&folder.0, &id, storage);
        folder.prepare(&folder.phone(&id)).unwrap();
        assert!(!folder.toml(&id).contains_key("files"));
    }

    #[test]
    fn the_copy_has_a_settings_file_of_its_own() {
        let folder = Folder::agreed("copy");
        let (id, parent, _) = with_folders(&folder);
        folder.prepare(&folder.phone(&id)).unwrap();
        let file = folder.of(&id).join("copy.toml");
        assert_eq!(folder.write_copy(&id), Ok(Some(file.clone())));
        let text = std::fs::read_to_string(file).unwrap();
        let mut copy: toml::Table = text.parse().unwrap();
        let files = json!({ "folder": parent, "folders": ["DCIM/Camera"], "max_mb": 500 });
        assert_eq!(serde_json::to_value(&copy["files"]).unwrap(), files);
        // The engine holds a lock in its own `runs` for as long as it runs.
        let runs = folder.of(&id).join("copy");
        assert_eq!(copy["runs"].as_str(), runs.to_str());
        // The rest is the same.
        let mut engine = folder.toml(&id);
        for t in [&mut copy, &mut engine] {
            t.remove("runs").unwrap();
            t.remove("files").unwrap();
        }
        assert_eq!(copy, engine);

        let mut storage = folder.phone(&id).storage;
        storage.shared.as_mut().unwrap().on = false;
        save_storage(&folder.0, &id, storage);
        assert_eq!(folder.write_copy(&id), Ok(None));
    }

    #[test]
    fn what_was_copied_is_forgotten_with_another_phone_or_folder() {
        let folder = Folder::agreed("other copy");
        let (id, ..) = with_folders(&folder);
        let notes = folder.of(&id).join("copy").join("files-phone-SERIAL1.json");
        let note = || {
            std::fs::create_dir_all(notes.parent().unwrap()).unwrap();
            std::fs::write(&notes, r#"{ "known": {} }"#).unwrap();
        };
        // Nobody knows what they are about.
        note();
        folder.write_copy(&id).unwrap();
        assert!(!notes.exists());
        note();
        folder.write_copy(&id).unwrap();
        assert!(notes.exists(), "the same once more");

        let mut list = Phones::load(&folder.0).unwrap();
        list.get_mut(&id).unwrap().serial = "SERIAL2".into();
        let write = |list: &Phones| copy_job(list, &id, &folder.places(), folder.tools(), None);
        write(&list).unwrap();
        assert!(!notes.exists(), "another phone");

        std::fs::create_dir(&notes).unwrap();
        let shared = &mut list.get_mut(&id).unwrap().storage.shared;
        shared.as_mut().unwrap().on_phone = "DCIM".into();
        let refused = write(&list).err().unwrap();
        assert!(
            refused.ends_with("so nothing was copied. Try it once more."),
            "{refused}"
        );
        let copy = std::fs::read_to_string(folder.of(&id).join("copy.toml")).unwrap();
        assert!(copy.contains("DCIM/Camera"), "nothing was written");
    }

    /// Set where the engine was built before the tests: without it they would only seem to have run.
    const ENGINE_NEEDED: &str = "UNSTUCK_TEST_ENGINE_NEEDED";

    /// The program from `computer-use`, if it was built there.
    pub fn real_engine() -> Option<PathBuf> {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../computer-use/target");
        let is_needed = std::env::var_os(ENGINE_NEEDED).is_some_and(|value| !value.is_empty());
        engine_in(&target, is_needed)
    }

    /// Built for this computer, with or without its name in the path. The last one, as another can be of an older version.
    fn engine_in(target: &Path, is_needed: bool) -> Option<PathBuf> {
        use std::env::consts::{ARCH, EXE_SUFFIX, OS};
        let system = if OS == "macos" { "darwin" } else { OS };
        let entries = std::fs::read_dir(target).into_iter().flatten().flatten();
        let own = entries.map(|entry| entry.path()).filter(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with(ARCH) && name.contains(system)
        });
        let folders = own.chain([target.to_path_buf()]);
        let programs = folders.flat_map(|folder| {
            ["release", "debug"].map(|kind| folder.join(kind).join(format!("plan6{EXE_SUFFIX}")))
        });
        let built = |program: &PathBuf| program.metadata().ok()?.modified().ok();
        let found = programs
            .filter(|program| built(program).is_some())
            .max_by_key(built);
        assert!(found.is_some() || !is_needed, "the engine is not built");
        if found.is_none() {
            eprintln!("skipped: the engine is not built in computer-use/target");
        }
        found
    }

    #[test]
    fn the_engine_is_found_where_it_was_built_last() {
        let folder = Folder::agreed("built");
        let name = format!("plan6{}", std::env::consts::EXE_SUFFIX);
        let system = match std::env::consts::OS {
            "macos" => "apple-darwin",
            "windows" => "pc-windows-msvc",
            _ => "unknown-linux-gnu",
        };
        let target = folder.0.join("target");
        // Each is a minute newer, however coarse the clock of the file system is.
        let built = std::cell::Cell::new(std::time::SystemTime::UNIX_EPOCH);
        let build = |kind: &str| {
            built.set(built.get() + std::time::Duration::from_secs(60));
            let program = target.join(kind).join(&name);
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            let mut file = std::fs::File::create(&program).unwrap();
            std::io::Write::write_all(&mut file, kind.as_bytes()).unwrap();
            file.set_modified(built.get()).unwrap();
            program
        };
        let missing = std::panic::catch_unwind(|| engine_in(&target, true));
        assert!(missing.is_err(), "it is needed");
        assert_eq!(engine_in(&target, false), None);
        // This computer cannot start that one.
        build("sparc64-unknown-netbsd/release");
        assert_eq!(engine_in(&target, false), None);
        let own = format!("{}-{system}/release", std::env::consts::ARCH);
        for kind in ["debug", &own, "release", &own] {
            let program = build(kind);
            assert_eq!(engine_in(&target, true), Some(program), "{kind}");
        }
    }

    #[test]
    fn the_real_engine_reads_both_files() {
        let Some(program) = real_engine() else {
            return;
        };
        let folder = Folder::agreed("real engine");
        let (id, ..) = with_folders(&folder);
        folder.prepare(&folder.phone(&id)).unwrap();
        let engine = folder.of(&id).join("plan6.toml");
        let copy = folder
            .write_copy(&id)
            .unwrap()
            .expect("something is shared");
        let read = |file: &Path| crate::test_app::reads(&program, &folder.0, file);
        for file in [&engine, &copy] {
            let read = read(file);
            assert!(read.status.success(), "{read:?}");
        }
        // It would have said so.
        let wrong = std::fs::read_to_string(&engine).unwrap();
        std::fs::write(&engine, wrong.replace("newest = 100", "newest = 0")).unwrap();
        assert!(!read(&engine).status.success());
    }

    /// An `adb` whose phone is a folder of this computer. The shell has to be that of Linux.
    #[cfg(target_os = "linux")]
    pub fn adb_of(phone: &Path) -> String {
        let shell = "[ \"$3\" = get-state ] && { echo device; exit; }
            cmd=$(printf %s \"$5\" | sed \"s#/sdcard#$phone#g\")
            case \"$cmd\" in
                *find*) out=$(sh -c \"$cmd\"); code=$?
                    [ -z \"$out\" ] || printf '%s\\n' \"$out\" | sed \"s#$phone#/sdcard#g\"
                    exit $code;;
                *content*) echo listed;;
                *) exec sh -c \"$cmd\";;
            esac";
        format!("phone='{}'\n{shell}", phone.display())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_real_engine_copies_both_ways() {
        let Some(program) = real_engine() else {
            return;
        };
        let folder = Folder::agreed("real copy");
        let (id, parent, _) = with_folders(&folder);
        let (sdk, phone) = (folder.0.join("sdk"), folder.home("phone"));
        std::fs::create_dir(&sdk).unwrap();
        crate::test_app::script(&sdk.join("adb"), &adb_of(&phone));
        let here = parent.join("DCIM/Camera");
        let there = phone.join("DCIM/Camera");
        for (folder, name) in [(&here, "from here.txt"), (&there, "from there.txt")] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join(name), name).unwrap();
        }
        std::fs::write(there.join("we:ird"), "x").unwrap();
        let copy = || {
            let tools = Tools {
                program: program.clone(),
                ..folder.tools()
            };
            let phones = Phones::load(&folder.0).unwrap();
            let path = std::env::var_os("PATH");
            let job = copy_job(&phones, &id, &folder.places(), tools, path).unwrap();
            Arc::new(Copies::default()).run(&id, job.unwrap())
        };
        let copied = copy().unwrap();
        assert_eq!((copied.to_phone, copied.from_phone), (1, 1), "{copied:?}");
        assert!(copied.skipped[0].contains("we:ird"), "{copied:?}");
        assert!(here.join("from there.txt").exists() && there.join("from here.txt").exists());

        // Unplugged.
        crate::test_app::script(
            &sdk.join("adb"),
            "echo \"adb: device '$2' not found\" >&2; exit 1",
        );
        let unplugged = CopyError::Failed("plan6: adb: device '(hidden)' not found".into());
        assert_eq!(copy(), Err(unplugged));
    }

    #[test]
    fn nothing_is_written_with_a_folder_that_is_gone() {
        let folder = Folder::agreed("gone");
        let (id, parent, media) = with_folders(&folder);
        let there = folder.home("there");
        let mut storage = folder.phone(&id).storage;
        storage.media.push(there.clone());
        save_storage(&folder.0, &id, storage);
        std::fs::remove_dir(&media).unwrap();
        // One is left out, and the rest goes on: the engine, the copy and other changes.
        folder.prepare_again(&id);
        let from = |id: &str| serde_json::to_value(&folder.toml(id)["files"]["from"]).unwrap();
        assert_eq!(from(&id), json!([there]));
        assert!(folder.write_copy(&id).unwrap().is_some());
        let next = DeviceSettings {
            name: "Renamed".into(),
            apps: vec!["Notes".into()],
            ..folder.settings(&id)
        };
        assert_eq!(change(&folder, &next, false), (Ok(()), true, false));
        assert_eq!(folder.settings(&id), next);
        let problems = || {
            let shown = folder.list().unwrap()[1].storage.clone().unwrap();
            let media = shown.media.into_iter().map(|m| m.problem);
            (shown.shared.unwrap().problem, media.collect::<Vec<_>>())
        };
        assert_eq!(problems(), (None, vec![Some(gone(&media)), None]));

        let copy = folder.of(&id).join("copy.toml");
        std::fs::remove_file(&copy).unwrap();
        std::fs::remove_dir(&parent).unwrap();
        assert_eq!(folder.write_copy(&id), Err(gone(&parent)));
        assert!(!copy.exists());
        folder.prepare_again(&id);
        assert_eq!(problems().0, Some(gone(&parent)));
        // Nobody needs it while it is off.
        let mut storage = folder.phone(&id).storage;
        storage.shared.as_mut().unwrap().on = false;
        save_storage(&folder.0, &id, storage);
        assert_eq!(problems().0, None);
        assert!(!media.exists() && !parent.exists());
    }

    #[test]
    fn a_folder_of_two_phones_is_not_copied_and_both_say_so() {
        let folder = Folder::agreed("two");
        let (id, ..) = with_folders(&folder);
        let other = folder.add("B", "Other").unwrap();
        save_storage(&folder.0, &other, folder.phone(&id).storage);
        let error = folder.write_copy(&id).unwrap_err();
        assert!(error.starts_with("Another phone already uses"), "{error}");
        for device in &folder.list().unwrap()[1..] {
            let shared = device.storage.clone().unwrap().shared.unwrap();
            assert_eq!(shared.problem, Some(error.clone()));
        }
    }

    #[test]
    fn the_engine_is_started_again_when_other_media_folders_can_be_used() {
        let folder = Folder::agreed("media changed");
        let (id, parent, media) = with_folders(&folder);
        let changed = || media_changed(&folder.places(), &id).unwrap();
        assert!(changed(), "it was started without");
        folder.prepare_again(&id);
        assert!(!changed());
        // Its drive goes and comes back.
        std::fs::remove_dir(&media).unwrap();
        assert!(changed());
        folder.prepare_again(&id);
        assert!(!changed());
        std::fs::create_dir(&media).unwrap();
        assert!(changed());
        folder.prepare_again(&id);
        // The shared folder is not for the engine.
        std::fs::remove_dir(&parent).unwrap();
        assert!(!changed());
        #[cfg(unix)]
        {
            std::fs::remove_dir(&media).unwrap();
            std::os::unix::fs::symlink(folder.home(".ssh"), &media).unwrap();
            assert!(changed());
            folder.prepare_again(&id);
            assert!(!folder.toml(&id).contains_key("files"));
            assert!(!changed());
        }
        // Nobody knows what the engine has read then.
        std::fs::write(folder.of(&id).join("plan6.toml"), "[").unwrap();
        assert!(changed());

        assert_eq!(media_changed(&folder.places(), HERE), Ok(false));
        let unknown = media_changed(&folder.places(), "phone-00000000");
        assert_eq!(unknown, Err(NO_DEVICE.into()));
    }

    #[test]
    fn the_file_says_what_the_engine_has_read_when_it_is_not_started_again() {
        let folder = Folder::agreed("put back");
        let (id, ..) = with_folders(&folder);
        let file = folder.of(&id).join("plan6.toml");
        let before = std::fs::read(&file).unwrap();
        let change = |manager: &ComputerUseManager, meanwhile: &dyn Fn()| {
            let changed = change_phone(
                &folder.0,
                folder.settings(&id),
                manager,
                |phone| {
                    let spawn = folder.prepare(phone);
                    assert_ne!(std::fs::read(&file).unwrap(), before);
                    meanwhile();
                    spawn
                },
                |_, _| panic!("started"),
                || panic!("stopped"),
            );
            changed.unwrap_err()
        };
        let manager = ComputerUseManager::new();
        let goal = || manager.record(&json!({ "t": "status", "state": "agent" }));
        // The media folder is new for the engine, which gets a goal while the keys are read.
        assert_eq!(change(&manager, &goal), GOAL_UNDER_WAY);
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert!(media_changed(&folder.places(), &id).unwrap());
    }

    #[test]
    fn the_engine_starts_again_for_a_goal_only_with_other_media_folders() {
        let folder = Folder::agreed("again");
        let (id, _, media) = with_folders(&folder);
        let file = folder.of(&id).join("plan6.toml");
        let read = || std::fs::read_to_string(&file).unwrap();
        let before = read();
        let prepare = || folder.prepare(&folder.phone(&id));
        let places = folder.places();
        // Refused, or it cannot be started: the file still says what the engine has read.
        let refused = start_again(&places, &id, prepare, |_| {
            assert_ne!(read(), before);
            false
        });
        assert_eq!(refused, Err(NOT_STARTED.into()));
        assert_eq!(read(), before);
        let fails = || prepare().and(Err("why".to_string()));
        let failed = start_again(&places, &id, fails, |_| panic!("started"));
        assert_eq!(failed, Err("why".into()));
        assert_eq!(read(), before);

        assert_eq!(start_again(&places, &id, prepare, |_| true), Ok(true));
        assert!(read().contains("it's"));
        let nothing = || panic!("nothing has changed");
        assert_eq!(start_again(&places, &id, nothing, |_| true), Ok(false));
        // A disk that does not answer counts as gone.
        let _hanging = Hanging::new(&media);
        assert_eq!(start_again(&places, &id, prepare, |_| true), Ok(true));
        assert!(!folder.toml(&id).contains_key("files"));
        let shown = folder.list().unwrap()[1].storage.clone().unwrap();
        let problem = shown.media[0].problem.clone().unwrap();
        assert!(
            problem.starts_with("This folder does not answer."),
            "{problem}"
        );
        let unknown = start_again(&places, "phone-00000000", prepare, |_| true);
        assert_eq!(unknown, Err(NO_DEVICE.into()));
    }

    #[test]
    fn a_shared_restart_that_is_refused_leaves_the_file_as_the_engine_has_read_it() {
        let folder = Folder::agreed("restart back");
        let (id, ..) = with_folders(&folder);
        let file = folder.of(&id).join("plan6.toml");
        let before = std::fs::read(&file).unwrap();
        let engines = CuEngines::default();
        let said = RefCell::new(vec![]);
        restart_phones(
            &folder.0,
            &engines,
            None,
            |phone| {
                // While the keys are read.
                let at_work = json!({ "t": "status", "state": "agent" });
                engines.engine(&id).record(&at_work);
                folder.prepare(phone)
            },
            |_, _| panic!("started"),
            |_, why| said.borrow_mut().push(why.to_string()),
        )
        .unwrap();
        assert_eq!(said.into_inner(), [STILL_OLD]);
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert!(media_changed(&folder.places(), &id).unwrap());
    }

    #[test]
    fn the_app_looks_at_the_folders_only_for_a_goal_that_is_still_wanted() {
        let app = TestApp::new("files");
        let files = files_of(&app, PHONE, "Phone");
        let (wanted, not_wanted) = (|| true, || false);
        // It is not even in the list.
        assert_eq!(files.start_again(&not_wanted), Ok(false));
        assert!(files.copy(&not_wanted).unwrap().is_none());
        assert_eq!(files.start_again(&wanted), Err(NO_DEVICE.into()));
        assert_eq!(files.copy(&wanted).err(), Some(NO_DEVICE.into()));
        save_phone(&app.data_dir, PHONE, true);
        assert!(files.copy(&wanted).unwrap().is_none(), "nothing is shared");
        assert!(!files.is_shared());
        let shared = Shared {
            on: true,
            parent: app.data_dir.clone(),
            on_phone: "Unstuck".into(),
        };
        let mut storage = Storage {
            shared: Some(shared),
            ..Storage::default()
        };
        save_storage(&app.data_dir, PHONE, storage.clone());
        assert!(files.is_shared());
        storage.shared.as_mut().unwrap().on = false;
        save_storage(&app.data_dir, PHONE, storage);
        assert!(!files.is_shared());
        if block_on(cu_support(app.clone())).computer {
            eprintln!("skipped: this computer has an engine");
            return;
        }
        // Nobody knows what its engine has read.
        assert_eq!(files.start_again(&wanted), Err(NO_PROGRAM.into()));
        assert!(!engine_dir(&app.data_dir, PHONE).join("plan6.toml").exists());
    }

    /// The page of a phone whose engine is a program that the test writes. The first one runs already, and nobody knows
    /// what folders it has read, so the first goal starts it again.
    #[cfg(unix)]
    pub struct Page {
        pub app: TestApp,
        said: Receiver<Value>,
    }

    /// `files_of`, with less patience.
    #[cfg(unix)]
    struct Impatient {
        files: Arc<dyn Files>,
        /// What happens at the moment when a goal ends.
        at_result: Box<dyn Fn() + Send + Sync>,
    }

    #[cfg(unix)]
    impl Files for Impatient {
        fn start_again(&self, wanted: &dyn Fn() -> bool) -> Result<bool, String> {
            self.files.start_again(wanted)
        }

        fn copy(&self, wanted: &dyn Fn() -> bool) -> Result<Option<Job>, String> {
            self.files.copy(wanted)
        }

        fn is_shared(&self) -> bool {
            self.files.is_shared()
        }

        fn tell(&self, ev: &Value) {
            if ev["t"] == "result" {
                (self.at_result)();
            }
            self.files.tell(ev);
        }

        fn ended_early(&self) {
            self.files.ended_early();
        }

        fn ready_within(&self) -> Duration {
            Duration::from_millis(50)
        }
    }

    #[cfg(unix)]
    impl Page {
        /// Says that it runs, and nothing about its phone.
        const SILENT: &str = r#"echo '{"t":"up"}'
            while read -r line; do case "$line" in *quit*) exit;; esac; done"#;

        pub fn new(name: &str, engine: &str) -> Self {
            let app = TestApp::new(name);
            let program = app.data_dir.join("plan6");
            crate::test_app::script(&program, engine);
            app.manage(Tools {
                program,
                driver: app.data_dir.join(DRIVER),
                adb: app.data_dir.join("adb"),
            });
            save_phone(&app.data_dir, PHONE, true);
            let (tx, said) = channel();
            app.listen_any(CU_EVENT_NAME, move |e| {
                let _ = tx.send(serde_json::from_str(e.payload()).unwrap());
            });
            let page = Self { app, said };
            let engines = page.app.state::<CuEngines>();
            engines.start(&page.app, PHONE, "Phone", stand_in());
            while page.next("status")["state"] != "ready" {}
            page
        }

        fn with_files(&self, at_result: impl Fn() + Send + Sync + 'static) {
            let files = Impatient {
                files: files_of(&self.app, PHONE, "Phone"),
                at_result: Box::new(at_result),
            };
            let engines = self.app.state::<CuEngines>();
            engines.with_files(PHONE, Arc::new(files));
        }

        pub fn next(&self, t: &str) -> Value {
            loop {
                let ev = self.said.recv_timeout(Duration::from_secs(20)).expect(t);
                if ev["t"] == t {
                    return ev;
                }
            }
        }

        pub fn send(&self, cmd: Value) {
            self.app.state::<CuEngines>().send(PHONE, cmd).unwrap();
        }

        pub fn goal(&self, goal: &str) {
            self.send(json!({ "t": "goal", "goal": goal }));
        }

        /// The goal has ended, and the page knows that nothing is under way.
        fn is_free(&self) -> Value {
            let result = self.next("result");
            assert_eq!(result["ok"], false);
            let status = self.next("status");
            assert_eq!(
                (&status["state"], &status["goal"]),
                (&json!("offline"), &Value::Null)
            );
            let engines = self.app.state::<CuEngines>();
            // Also one that opens now.
            assert_eq!(engines.snapshot(&self.app.state())[0], status);
            result
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_page_is_free_after_a_goal_that_ends_while_the_engine_starts_again() {
        if !has_node() {
            return;
        }
        let page = Page::new("page stop", Page::SILENT);
        page.goal("x");
        page.next("up");
        page.send(json!({ "t": "stop_agent" }));
        assert_eq!(page.is_free()["cancelled"], true);

        let page = Page::new("page settings", "echo 'bad settings' >&2; exit 2");
        page.goal("x");
        page.is_free();

        let page = Page::new("page time", Page::SILENT);
        page.with_files(|| {});
        page.goal("x");
        assert_eq!(page.is_free()["cancelled"], false);

        // Stop takes the goal, then the engine starts, and only then the windows are told that nothing is under way.
        let page = Page::new("page race", Page::SILENT);
        let media = page.app.data_dir.join("media");
        let storage = Storage {
            shared: None,
            media: vec![media.clone()],
        };
        save_storage(&page.app.data_dir, PHONE, storage);
        let app = (*page.app).clone();
        let program = page.app.data_dir.join("plan6");
        let (tx, started) = channel();
        page.with_files(move || {
            let mut silent = stand_in();
            silent.program = program.clone();
            let engines = app.state::<CuEngines>();
            let _ = tx.send(engines.start_wanted(&app, PHONE, "Phone", silent, || true));
        });
        let slow = Hanging::slow(&media);
        page.goal("x");
        crate::test_app::until("the goal waits for the folder", || slow.is_asked());
        page.send(json!({ "t": "stop_agent" }));
        assert_eq!(started.try_recv(), Ok(true));
        assert_eq!(page.is_free()["cancelled"], true);
    }

    #[cfg(unix)]
    #[test]
    fn the_engine_starts_again_once_and_then_gets_the_goal() {
        if !has_node() {
            return;
        }
        let fake = &stand_in().args[0];
        let engine = format!(
            "echo started >> \"$(dirname \"$0\")/starts\"\nPLAN6_FAKE_MS=10 exec node '{fake}' \"$@\""
        );
        let page = Page::new("page again", &engine);
        for _ in 0..2 {
            page.goal("models");
            while page.next("status")["state"] != "agent" {}
            page.next("result");
            while page.next("status")["state"] != "ready" {}
        }
        let starts = std::fs::read_to_string(page.app.data_dir.join("starts")).unwrap();
        assert_eq!(starts, "started\n");
        assert!(engine_dir(&page.app.data_dir, PHONE)
            .join("plan6.toml")
            .exists());
    }

    /// A folder can take seconds to answer. A change of another phone does not wait for that. But what the settings of
    /// the engine say counts only once no change is under way: one that is refused puts them back.
    #[test]
    fn folders_are_looked_at_before_the_lock_and_decided_about_inside() {
        let app = TestApp::new("no lock");
        save_phone(&app.data_dir, PHONE, true);
        let media = app.data_dir.join("media");
        let shared = Shared {
            on: true,
            parent: app.data_dir.join("shared"),
            on_phone: "Unstuck".into(),
        };
        let storage = Storage {
            shared: Some(shared.clone()),
            media: vec![media.clone()],
        };
        save_storage(&app.data_dir, PHONE, storage);
        let dir = engine_dir(&app.data_dir, PHONE);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plan6.toml");
        let places = places(&app).unwrap();
        // The engine that runs has read other folders than those that can be used now.
        let read = "[files]\nfolders = []\nfrom = ['/old']\n";
        std::fs::write(&file, read).unwrap();
        assert_eq!(media_changed(&places, PHONE), Ok(true));

        let ask = |work: fn(&dyn Files) -> Result<bool, String>| {
            let files = files_of(&app, PHONE, "Phone");
            let (tx, answer) = channel();
            std::thread::spawn(move || tx.send(work(&*files)));
            answer
        };
        let asked = |slow: Hanging| {
            crate::test_app::until("a look without the lock", || slow.is_asked());
        };
        let still_waits = |answer: &Receiver<_>| {
            let answer = answer.recv_timeout(Duration::from_millis(300));
            assert!(answer.is_err(), "decided during a change: {answer:?}");
        };
        let restarted = app.state::<CuSwitch>().alone(|| {
            // A change has written its settings, with which nothing would have to be done.
            std::fs::write(&file, "").unwrap();
            assert_eq!(media_changed(&places, PHONE), Ok(false));
            let slow = Hanging::slow(&media);
            let answer = ask(|files| files.start_again(&|| true));
            asked(slow);
            still_waits(&answer);
            // It is refused, since a goal is under way.
            std::fs::write(&file, read).unwrap();
            answer
        });
        // So it tries to start the engine again, which this computer does not have.
        let restarted = restarted.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(restarted.is_err(), "{restarted:?}");

        let copied = app.state::<CuSwitch>().alone(|| {
            let slow = Hanging::slow(&shared.here());
            let answer = ask(|files| files.copy(&|| true).map(|copy| copy.is_some()));
            asked(slow);
            still_waits(&answer);
            answer
        });
        let copied = copied.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(copied.is_err(), "{copied:?}");
    }

    #[test]
    fn a_damaged_storage_is_lost_alone() {
        let folder = Folder::agreed("damaged storage");
        let (id, ..) = with_folders(&folder);
        let before = folder.settings(&id);
        let file = folder.0.join(PHONES_FILE);
        let good: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        for damaged in [
            Value::Null,
            json!("text"),
            json!({ "media": null }),
            json!({ "media": [1] }),
            json!({ "shared": { "on": "yes" } }),
        ] {
            let mut raw = good.clone();
            raw["phones"][0]["storage"] = damaged.clone();
            std::fs::write(&file, raw.to_string()).unwrap();
            let read = Phones::load(&folder.0).unwrap();
            assert!(!read.complete, "{damaged}");
            assert_eq!(read.phones.len(), 1, "{damaged}");
            assert_eq!(read.phones[0].settings, before);
            assert_eq!(read.phones[0].storage, Storage::default());
        }
        let aside = folder.0.join("computer-use-phones.broken.json");
        assert!(aside.exists());
    }

    /// A disk in the network can take long to say that it is not there.
    #[test]
    fn a_change_does_not_wait_for_the_folders_of_the_list() {
        let app = TestApp::new("slow");
        save_phone(&app.data_dir, PHONE, false);
        let (tx, listed) = channel();
        let (handle, inner) = (app.clone(), app.clone());
        std::thread::spawn(move || {
            let look = move |folders: &Folders, places: &Places| {
                let mut list = Phones::load(&places.app_data).unwrap();
                let next = DeviceSettings {
                    name: "Renamed".into(),
                    ..list.get_mut(PHONE).unwrap().settings.clone()
                };
                let first = folders[0].1.media.is_empty();
                block_on(cu_change_device(inner.clone(), next)).unwrap();
                if first {
                    let storage = Storage {
                        shared: None,
                        media: vec!["/pictures".into()],
                    };
                    save_storage(&places.app_data, PHONE, storage);
                }
                look_at(folders, places)
            };
            let _ = tx.send(block_on(list_in_app(handle, look)));
        });
        let devices = listed.recv_timeout(PATIENCE).expect("no deadlock").unwrap();
        // What changed meanwhile is shown, also other folders.
        assert_eq!(devices[1].settings.name, "Renamed");
        let media = &devices[1].storage.as_ref().unwrap().media;
        assert_eq!(media[0].folder, "/pictures");
    }

    /// Windows has none of these in names.
    #[cfg(unix)]
    #[test]
    fn odd_names_of_folders_arrive_as_they_are() {
        for name in [
            "line\nbreak\r\n[rules]\napps = [\"*\"]",
            "a \"quote\" and \\n \\",
        ] {
            let folder = Folder::agreed("odd names");
            let id = folder.add("SERIAL1", "Phone").unwrap();
            let odd = folder.home(name);
            // One folder cannot be both.
            let media = folder.home(&format!("media {name}"));
            let storage = Storage {
                shared: Some(Shared {
                    on: true,
                    parent: odd.clone(),
                    on_phone: "Unstuck".into(),
                }),
                media: vec![media.clone()],
            };
            save_storage(&folder.0, &id, storage.clone());
            assert_eq!(folder.phone(&id).storage, storage);
            folder.prepare_again(&id);
            let copy = folder.write_copy(&id).unwrap().unwrap();
            let engine = folder.toml(&id);
            assert_eq!(engine["files"]["from"][0].as_str(), media.to_str());
            assert_eq!(
                engine["rules"]["apps"][0].as_str(),
                Some("(no app ticked yet)")
            );
            let text = std::fs::read_to_string(&copy).unwrap();
            let read: toml::Table = text.parse().unwrap();
            assert_eq!(read["files"]["folder"].as_str(), odd.to_str());
            assert!(!media_changed(&folder.places(), &id).unwrap());
            let shown = folder.list().unwrap()[1].storage.clone().unwrap();
            assert_eq!(shown.media[0].folder, media.to_str().unwrap());
            assert_eq!(shown.media[0].problem, None);
            let Some(program) = real_engine() else {
                continue;
            };
            for file in [folder.of(&id).join("plan6.toml"), copy] {
                let read = crate::test_app::reads(&program, &folder.0, &file);
                assert!(read.status.success(), "{read:?}");
            }
        }
    }

    #[test]
    fn removing_a_phone_leaves_its_shared_folder() {
        let folder = Folder::agreed("leaves");
        let (id, parent, media) = with_folders(&folder);
        let copied = folder.of(&id).join("copy/files-phone-SERIAL1.json");
        let photos = [parent.join("DCIM/Camera/a.jpg"), media.join("b.jpg")];
        for file in photos.iter().chain([&copied]) {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "x").unwrap();
        }
        remove(&folder.0, &id, || {}).unwrap();
        assert!(!folder.of(&id).exists());
        assert!(photos.iter().all(|photo| photo.exists()));
    }

    #[test]
    fn only_the_main_window_may_use_the_device_commands() {
        let commands = [
            "devices",
            "support",
            "find-phones",
            "consent",
            "give-consent",
            "add-phone",
            "change-device",
            "remove-device",
            "snapshot",
            "storage-share",
            "storage-choose-shared",
            "storage-phone-folder",
            "storage-add-media",
            "storage-remove-media",
            "storage-open-shared",
            "storage-copy-now",
            "storage-check-again",
            "storage-media-consent",
            "storage-give-media-consent",
        ];
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        for file in std::fs::read_dir(folder).unwrap() {
            let raw = std::fs::read_to_string(file.unwrap().path()).unwrap();
            // Only Rust opens the windows of the system, so no page can bring in a path.
            assert!(!raw.contains("dialog:"), "{raw}");
            let capability: Value = serde_json::from_str(&raw).unwrap();
            let main = capability["windows"] == json!(["main"]);
            let permissions = capability["permissions"].as_array().unwrap();
            for command in commands {
                let allowed = permissions.contains(&json!(format!("allow-cu-{command}")));
                assert_eq!(allowed, main, "{command} in {}", capability["identifier"]);
            }
        }
    }

    pub const PHONE: &str = "phone-0000000a";

    #[test]
    fn the_app_lists_changes_and_removes_a_phone() {
        let app = TestApp::new("phones");
        save_phone(&app.data_dir, PHONE, true);
        let folder = engine_dir(&app.data_dir, PHONE);
        std::fs::create_dir_all(folder.join("runs")).unwrap();
        let all = || block_on(cu_devices(app.clone())).unwrap();
        let ids: Vec<_> = all().into_iter().map(|d| d.settings.id).collect();
        assert_eq!(ids, [HERE, PHONE]);

        let off = DeviceSettings {
            name: " Old phone ".into(),
            enabled: false,
            ..all()[1].settings.clone()
        };
        let change = |device: DeviceSettings| block_on(cu_change_device(app.clone(), device));
        change(off.clone()).unwrap();
        assert_eq!(all()[1].settings.name, "Old phone");
        assert!(!all()[1].settings.enabled);
        let unknown = DeviceSettings {
            id: "phone-0000000b".into(),
            ..off.clone()
        };
        assert_eq!(change(unknown), Err(NO_DEVICE.into()));

        let remove = |id: &str| block_on(cu_remove_device(app.clone(), id.into()));
        assert_eq!(remove("phone-0000000b"), Err(NO_DEVICE.into()));
        assert_eq!(remove(HERE), Err(NO_DEVICE.into()));
        assert!(folder.exists());
        remove(PHONE).unwrap();
        assert!(!folder.exists());
        assert_eq!(all().len(), 1);
    }

    #[test]
    fn a_change_of_this_computer_keeps_its_models_and_its_name() {
        let app = TestApp::new("here");
        let mut here = block_on(cu_devices(app.clone())).unwrap()[0]
            .settings
            .clone();
        let before = cu_settings::load(&app.data_dir);
        here.name = "Another name".into();
        here.apps = vec!["Notes".into()];
        block_on(cu_change_device(app.clone(), here)).unwrap();
        let after = cu_settings::load(&app.data_dir);
        assert_eq!(after.apps, ["Notes"]);
        assert_eq!(after.planner, before.planner);
        assert_eq!(
            block_on(cu_devices(app.clone())).unwrap()[0].settings.name,
            HERE_NAME
        );
    }

    #[test]
    fn a_phone_is_not_switched_on_without_a_program() {
        let app = TestApp::new("phone-on");
        let support = block_on(cu_support(app.clone()));
        if support.computer {
            eprintln!("skipped: this computer has an engine");
            return;
        }
        assert!(!support.phones);
        save_phone(&app.data_dir, PHONE, false);
        let on = DeviceSettings {
            enabled: true,
            ..block_on(cu_devices(app.clone())).unwrap()[1]
                .settings
                .clone()
        };
        let changed = block_on(cu_change_device(app.clone(), on));
        assert_eq!(changed, Err(NO_PROGRAM.into()));
        assert!(
            !block_on(cu_devices(app.clone())).unwrap()[1]
                .settings
                .enabled
        );
        assert_eq!(start_phone_if_on(&app, PHONE), Ok(()));
    }

    #[test]
    fn a_copy_and_a_new_start_are_only_for_phones_in_the_list() {
        let app = TestApp::new("prepare");
        save_phone(&app.data_dir, PHONE, true);
        let error = |e: &str| Some(e.to_string());
        for unknown in [HERE, "phone-0000000b"] {
            assert_eq!(prepare_copy(&app, unknown).err(), error(NO_DEVICE));
            assert_eq!(prepare_again(&app, unknown).err(), error(NO_DEVICE));
        }
        // Nothing is shared.
        assert!(prepare_copy(&app, PHONE).unwrap().is_none());
        if block_on(cu_support(app.clone())).computer {
            eprintln!("skipped: this computer has an engine");
            return;
        }
        let storage = Storage {
            shared: Some(Shared {
                on: true,
                parent: "/pictures".into(),
                on_phone: "Unstuck".into(),
            }),
            media: vec![],
        };
        save_storage(&app.data_dir, PHONE, storage);
        assert_eq!(prepare_copy(&app, PHONE).err(), error(NO_PROGRAM));
        assert_eq!(prepare_again(&app, PHONE).err(), error(NO_PROGRAM));
    }

    #[test]
    fn a_list_that_cannot_be_read_is_an_error_and_stays_as_it_is() {
        let app = TestApp::new("unreadable");
        let list = app.data_dir.join(PHONES_FILE);
        std::fs::create_dir_all(list.join("x")).unwrap();
        let errors = [
            block_on(cu_devices(app.clone())).map(|_| ()),
            block_on(cu_find_phones(app.clone())).map(|_| ()),
            block_on(cu_phone_answers(app.clone(), PHONE.into())).map(|_| ()),
            block_on(cu_consent(app.clone(), Kind::Phone)).map(|_| ()),
            block_on(cu_give_consent(app.clone(), Kind::Phone)),
            block_on(cu_remove_device(app.clone(), PHONE.into())),
        ];
        for error in errors {
            let error = error.unwrap_err();
            assert!(
                error.starts_with("The list of phones could not be read"),
                "{error}"
            );
        }
        start_phones(&app, None);
        assert!(list.join("x").exists());
        assert!(app.state::<CuEngines>().snapshot(&app.state()).is_empty());
    }

    #[test]
    fn agreeing_for_one_kind_of_device_is_not_agreeing_for_the_other() {
        let app = TestApp::new("consent");
        let agreed = |kind| block_on(cu_consent(app.clone(), kind)).unwrap();
        assert!(!agreed(Kind::Here) && !agreed(Kind::Phone));
        block_on(cu_give_consent(app.clone(), Kind::Phone)).unwrap();
        assert!(!agreed(Kind::Here) && agreed(Kind::Phone));
        block_on(cu_give_consent(app.clone(), Kind::Here)).unwrap();
        assert!(agreed(Kind::Here));
        // It switches nothing on.
        assert!(!cu_settings::load(&app.data_dir).enabled);
    }
}
