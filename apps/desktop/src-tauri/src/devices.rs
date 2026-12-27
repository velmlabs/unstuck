//! The devices that may control this computer: made here, kept here, and told only to the engine on this computer. Each
//! key is an entry of its own in the secure store (see `secrets.rs`); names and dates are in `devices.json`. A device
//! counts only when it is in that file and its key is in the store, so either one missing means that it is out.
//!
//! They belong to the computer, not to an account: signing in or out leaves them alone.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, Runtime};

use crate::crypto::b64url;
use crate::cu_link;
use crate::secrets::{SecretBackend, SecretsStore, SystemBackend};
use crate::settings::{write_atomic, SettingsStore};
use crate::sidecar::SidecarManager;

pub const DEVICES_FILE: &str = "devices.json";
/// Next to it: the removed devices, each with the devices of computer use that keep nothing of it any more.
const REMOVED_FILE: &str = "devices-removed.json";
/// Tells the main window to read the list again, also when a device has connected or left. Carries nothing.
pub const DEVICES_CHANGED: &str = "devices-changed";

const MAX_DEVICES: usize = 32;
const MAX_NAME_CHARS: usize = 64;
const ID_CHARS: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
const WORDS_LABEL: &[u8] = b"unstuck-device-words-v1";
/// The 2,048 words of `protocol/src/device-words.ts`.
const WORDS: &str = include_str!("../../../../protocol/words/english.txt");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Phone,
    Agent,
}

/// What a window may know of a device. Without `kind` and `words` its key could not be read: it is not accepted now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    pub kind: Option<DeviceKind>,
    pub words: Option<String>,
    pub created_at: u64,
    pub last_used_at: Option<u64>,
    /// It has a connection to this computer now.
    pub connected: bool,
}

/// The only answer that holds a key, and the only time that a window gets one. No `Debug`, so it cannot be printed.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewAgent {
    pub device: DeviceView,
    pub line: String,
}

/// As in `protocol/src/device-keys.ts`. Also keeps anything else out of the names of entries in the secure store.
pub fn is_device_id(id: &str) -> bool {
    id.len() == 8 && id.bytes().all(|c| ID_CHARS.contains(&c))
}

fn new_id() -> String {
    let mut bytes = [0u8; 8];
    OsRng.fill_bytes(&mut bytes);
    bytes
        .iter()
        .map(|b| char::from(ID_CHARS[usize::from(b % 32)]))
        .collect()
}

/// Four words for a key: the first 44 bits of a labelled SHA-256, 11 bits a word.
pub fn device_words(key: &[u8; 32]) -> String {
    let digest = Sha256::new()
        .chain_update(WORDS_LABEL)
        .chain_update(key)
        .finalize();
    let bits = digest[..6]
        .iter()
        .fold(0u64, |n, byte| n << 8 | u64::from(*byte));
    let words: Vec<&str> = WORDS.lines().collect();
    [37, 26, 15, 4]
        .map(|shift| words[(bits >> shift) as usize % 2048])
        .join("-")
}

/// What an agent is configured with.
fn key_line(id: &str, key: &[u8; 32]) -> String {
    format!("udk_{id}_{}", b64url(key))
}

pub(crate) fn clean_name(name: &str) -> Result<String, String> {
    let printable: String = name.chars().filter(|c| !c.is_control()).collect();
    let cut: String = printable.trim().chars().take(MAX_NAME_CHARS).collect();
    match cut.trim_end() {
        "" => Err("Give this device a name.".into()),
        name => Ok(name.into()),
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// A device in `devices.json`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    id: String,
    name: String,
    created_at: u64,
    last_used_at: Option<u64>,
}

struct Entry {
    record: Record,
    /// `None` when the secure store refused to give it: the device is not used, but not forgotten either.
    key: Option<(DeviceKind, [u8; 32])>,
}

impl Entry {
    fn view(&self) -> DeviceView {
        let key = self.key.as_ref();
        let Record {
            id,
            name,
            created_at,
            last_used_at,
        } = self.record.clone();
        DeviceView {
            id,
            name,
            kind: key.map(|(kind, _)| *kind),
            words: key.map(|(_, key)| device_words(key)),
            created_at,
            last_used_at,
            connected: false,
        }
    }
}

#[derive(Default)]
struct State {
    path: Option<PathBuf>,
    /// Read when first needed, since the secure store may ask the person.
    entries: Option<Vec<Entry>>,
    /// Removed in this run: never taken from the file again, which may not have been written.
    removed: HashSet<String>,
    /// The engine got an empty list because this one could not be read.
    engine_got_none: bool,
    /// What is in `REMOVED_FILE`, once it was read.
    leaving: Option<Leaving>,
}

type Leaving = BTreeMap<String, BTreeSet<String>>;

impl State {
    fn leaving(&mut self) -> &mut Leaving {
        let path = self.path.as_ref().map(|p| p.with_file_name(REMOVED_FILE));
        self.leaving.get_or_insert_with(|| {
            let raw = path.and_then(|path| std::fs::read(path).ok());
            // Without it the list of devices still says who is gone.
            raw.and_then(|raw| serde_json::from_slice(&raw).ok())
                .unwrap_or_default()
        })
    }

    /// Changes it, and saves it when that made a difference.
    fn change_leaving(&mut self, change: impl FnOnce(&mut Leaving)) {
        let before = self.leaving().clone();
        change(self.leaving());
        let after = self.leaving();
        if *after == before {
            return;
        }
        let raw = serde_json::to_string(after).unwrap_or_default();
        let Some(path) = &self.path else { return };
        if let Err(e) = write_atomic(&path.with_file_name(REMOVED_FILE), &raw) {
            eprintln!("unstuck-desktop: the removed devices could not be saved: {e}");
        }
    }
}

/// Drops the removed devices that nobody keeps anything of any more. `None` when nobody knows who `all` are.
fn drop_forgotten(leaving: &mut Leaving, all: Option<&[String]>) {
    if let Some(all) = all {
        leaving.retain(|_, done| all.iter().any(|device| !done.contains(device)));
    }
}

pub struct DeviceStore<B: SecretBackend = SystemBackend> {
    secrets: SecretsStore<B>,
    /// Held during a whole change, so that changes do not overlap. Never held while something is sent to the engine.
    state: Mutex<State>,
}

pub type DevicesState = DeviceStore<SystemBackend>;

impl Default for DevicesState {
    fn default() -> Self {
        Self::new(SecretsStore::default())
    }
}

impl<B: SecretBackend> DeviceStore<B> {
    pub fn new(secrets: SecretsStore<B>) -> Self {
        Self {
            secrets,
            state: Mutex::default(),
        }
    }

    /// Where the names and dates are kept. Reads nothing yet.
    pub fn load_from(&self, path: PathBuf) {
        *self.lock() = State {
            path: Some(path),
            ..State::default()
        };
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open<'a>(&self, state: &'a mut State) -> Result<(&'a Path, &'a mut Vec<Entry>), String> {
        let path = state
            .path
            .as_deref()
            .ok_or("The app's data folder could not be found.")?;
        let entries = match &mut state.entries {
            Some(entries) => entries,
            unread => unread.insert(self.load(path, &state.removed)?),
        };
        Ok((path, entries))
    }

    /// Like `open`, but asks again for keys that were refused before. Also says whether a device can now be used.
    fn open_again<'a>(
        &self,
        state: &'a mut State,
    ) -> Result<(&'a Path, &'a mut Vec<Entry>, bool), String> {
        let first = state.entries.is_none();
        let engine_got_none = state.engine_got_none;
        let (path, entries) = self.open(state)?;
        let more = (!first && self.read_keys(entries))
            || (engine_got_none && entries.iter().any(|e| e.key.is_some()));
        Ok((path, entries, more))
    }

    /// An error only when the file is there but cannot be read, so that it is not written over.
    fn load(&self, path: &Path, removed: &HashSet<String>) -> Result<Vec<Entry>, String> {
        let unreadable = |e: std::io::Error| format!("The list of devices could not be read: {e}");
        let raw = match std::fs::read(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            raw => raw.map_err(unreadable)?,
        };
        let Ok(records) = serde_json::from_slice::<Vec<Record>>(&raw) else {
            eprintln!("unstuck-desktop: the list of devices is damaged; it is kept aside");
            std::fs::rename(path, path.with_extension("broken.json")).map_err(unreadable)?;
            return Ok(Vec::new());
        };

        let mut entries: Vec<Entry> = Vec::new();
        for record in records {
            if is_device_id(&record.id)
                && !removed.contains(&record.id)
                && entries.iter().all(|e| e.record.id != record.id)
            {
                entries.push(Entry { record, key: None });
            }
        }
        self.read_keys(&mut entries);
        entries.truncate(MAX_DEVICES);
        Ok(entries)
    }

    /// Reads the keys that are still missing and drops the devices that have none. Returns whether it got any.
    fn read_keys(&self, entries: &mut Vec<Entry>) -> bool {
        let mut got_any = false;
        let mut i = 0;
        while let Some(entry) = entries.get(i) {
            if entry.key.is_none() {
                match self.secrets.device_key(&entry.record.id) {
                    Ok(Some((kind, key))) if !entries.iter().any(|e| has_key(e, &key)) => {
                        entries[i].key = Some((kind, key));
                        got_any = true;
                    }
                    Ok(_) => {
                        entries.remove(i);
                        continue;
                    }
                    Err(e) => {
                        eprintln!("unstuck-desktop: the key of a device could not be read: {e}");
                        // A store that refuses the first key is locked: asking for each one would ask the person each time.
                        if !got_any {
                            break;
                        }
                    }
                }
            }
            i += 1;
        }
        got_any
    }

    /// Works on the devices; `other` when they cannot be read.
    fn read<T>(&self, other: T, work: impl FnOnce(&[Entry]) -> T) -> T {
        match self.open(&mut self.lock()) {
            Ok((_, entries)) => work(entries),
            Err(e) => {
                eprintln!("unstuck-desktop: {e}");
                other
            }
        }
    }

    /// The key is returned only here.
    pub fn add(
        &self,
        name: &str,
        kind: DeviceKind,
        now: u64,
    ) -> Result<(DeviceView, [u8; 32]), String> {
        let name = clean_name(name)?;
        let mut state = self.lock();
        let (path, entries, _) = self.open_again(&mut state)?;
        if entries.len() >= MAX_DEVICES {
            return Err(format!(
                "You can have at most {MAX_DEVICES} devices. Remove one first."
            ));
        }
        let id = std::iter::repeat_with(new_id)
            .find(|id| entries.iter().all(|e| e.record.id != *id))
            .expect("there are more ids than devices");
        let mut key = [0u8; 32];
        OsRng.fill_bytes(&mut key);

        let entry = Entry {
            record: Record {
                id: id.clone(),
                name,
                created_at: now,
                last_used_at: None,
            },
            key: Some((kind, key)),
        };
        let view = entry.view();
        entries.push(entry);
        let saved = self
            .secrets
            .set_device_key(&id, kind, &key)
            .and_then(|()| save(path, entries));
        if let Err(e) = saved {
            entries.pop();
            let _ = self.secrets.delete_device_key(&id);
            return Err(format!("The device could not be saved: {e}"));
        }
        Ok((view, key))
    }

    /// All devices, and whether one can now be used that the engine was not told about.
    pub fn list(&self) -> Result<(Vec<DeviceView>, bool), String> {
        let mut state = self.lock();
        let (_, entries, more) = self.open_again(&mut state)?;
        Ok((entries.iter().map(Entry::view).collect(), more))
    }

    /// `tell` runs once the device is off the list and before its key is deleted: the secure store can wait for the
    /// person, and an open connection must not. The device is out also when this returns an error, which says what is
    /// left of it.
    pub fn remove(&self, id: &str, tell: impl FnOnce()) -> Result<(), String> {
        if !is_device_id(id) {
            return Err("There is no such device.".into());
        }
        let mut state = self.lock();
        state.removed.insert(id.into());
        // First, so that what was allowed to it goes also when the list is lost.
        state.change_leaving(|leaving| drop(leaving.insert(id.into(), BTreeSet::new())));
        let saved = self.open(&mut state).and_then(|(path, entries)| {
            entries.retain(|e| e.record.id != id);
            save(path, entries)
        });
        drop(state);
        tell();
        match (self.secrets.delete_device_key(id), saved) {
            (Ok(()), Ok(())) => Ok(()),
            // Without its key it is dropped when the file is read again.
            (Ok(()), Err(e)) => {
                eprintln!("unstuck-desktop: the list of devices could not be saved: {e}");
                Ok(())
            }
            // Without its record nothing reads the key again.
            (Err(e), Ok(())) => Err(format!(
                "The device can no longer control this computer, but its key could not be deleted from the secure store: {e}"
            )),
            (Err(e), Err(_)) => Err(format!(
                "The device is cut off now, but that could not be saved: after a restart of Unstuck it may be back. {e}"
            )),
        }
    }

    /// `at` comes from the engine.
    pub fn mark_used(&self, id: &str, at: u64) {
        let at = at.min(now_ms());
        let mut state = self.lock();
        let Ok((path, entries)) = self.open(&mut state) else {
            return;
        };
        let Some(entry) = entries.iter_mut().find(|e| e.record.id == id) else {
            return;
        };
        if entry.record.last_used_at >= Some(at) {
            return;
        }
        entry.record.last_used_at = Some(at);
        if let Err(e) = save(path, entries) {
            eprintln!("unstuck-desktop: the last use of a device could not be saved: {e}");
        }
    }

    /// `HostDevice[]` of `engine/src/desktop/app-protocol.ts`. Holds the keys: for the engine only.
    pub fn for_engine(&self) -> Vec<serde_json::Value> {
        let mut state = self.lock();
        let opened = self.open(&mut state).map(|(_, entries)| {
            let host_device = |e: &Entry| {
                let (kind, key) = e.key.as_ref()?;
                let Record { id, name, .. } = &e.record;
                Some(
                    serde_json::json!({ "id": id, "name": name, "kind": kind, "key": b64url(key) }),
                )
            };
            entries.iter().filter_map(host_device).collect()
        });
        state.engine_got_none = opened.is_err();
        opened.unwrap_or_else(|e: String| {
            eprintln!("unstuck-desktop: {e}");
            Vec::new()
        })
    }

    /// What the person has called this device.
    pub fn name(&self, id: &str) -> Option<String> {
        self.read(None, |entries| {
            let entry = entries.iter().find(|e| e.record.id == id)?;
            Some(entry.record.name.clone())
        })
    }

    /// Whether this device was removed, or a list that nothing happened to does not have it. For what can't be brought
    /// back: after a damaged file, or without one, nobody knows who was in it.
    pub fn is_forgotten(&self, id: &str) -> bool {
        let mut state = self.lock();
        let whole = |path: &PathBuf| path.exists() && !path.with_extension("broken.json").exists();
        let removed = state.removed.contains(id) || state.leaving().contains_key(id);
        let is_whole = state.path.as_ref().is_some_and(whole);
        drop(state);
        // Reading it can be what shows that it is damaged, so that is looked for once more.
        removed || (is_whole && self.is_gone(id) && self.lock().path.as_ref().is_some_and(whole))
    }

    /// The removed devices that the engine of `device` may still keep something of. `all` are the ids of all devices that
    /// computer use works on, if they are known.
    pub fn to_forget(&self, device: &str, all: Option<&[String]>) -> Vec<String> {
        let mut state = self.lock();
        state.change_leaving(|leaving| drop_forgotten(leaving, all));
        let leaving = state.leaving().iter();
        let left = leaving.filter(|(_, done)| !done.contains(device));
        left.map(|(id, _)| id.clone()).collect()
    }

    /// The engine of `device` keeps nothing of the removed `id` any more.
    pub fn forgot(&self, id: &str, device: &str, all: Option<&[String]>) {
        self.lock().change_leaving(|leaving| {
            if let Some(done) = leaving.get_mut(id) {
                done.insert(device.into());
            }
            drop_forgotten(leaving, all);
        });
    }

    /// Whether this device is certainly not in the list. `false` when that cannot be told.
    pub fn is_gone(&self, id: &str) -> bool {
        self.read(false, |entries| entries.iter().all(|e| e.record.id != id))
    }
}

fn has_key(entry: &Entry, key: &[u8; 32]) -> bool {
    entry.key.as_ref().is_some_and(|(_, k)| k == key)
}

fn save(path: &Path, entries: &[Entry]) -> Result<(), String> {
    let records: Vec<&Record> = entries.iter().map(|e| &e.record).collect();
    let raw = serde_json::to_string_pretty(&records).map_err(|e| e.to_string())?;
    write_atomic(path, &raw).map_err(|e| e.to_string())
}

/// `tell` passes the devices to the engine.
fn list_devices<B: SecretBackend>(
    devices: &DeviceStore<B>,
    tell: impl FnOnce(),
) -> Result<Vec<DeviceView>, String> {
    let (list, more) = devices.list()?;
    if more {
        tell();
    }
    Ok(list)
}

fn with_connected(mut list: Vec<DeviceView>, is: impl Fn(&str) -> bool) -> Vec<DeviceView> {
    for device in &mut list {
        device.connected = is(&device.id);
    }
    list
}

fn new_agent<B: SecretBackend>(
    devices: &DeviceStore<B>,
    name: &str,
    now: u64,
) -> Result<NewAgent, String> {
    let (device, key) = devices.add(name, DeviceKind::Agent, now)?;
    let line = key_line(&device.id, &key);
    Ok(NewAgent { device, line })
}

/// The whole list and the switch, for a running engine.
fn devices_command<B: SecretBackend>(
    devices: &DeviceStore<B>,
    settings: &SettingsStore,
) -> serde_json::Value {
    serde_json::json!({
        "t": "devices",
        "devices": devices.for_engine(),
        "onlyKeyed": settings.get().only_keyed,
    })
}

/// The list goes first: the engine drops grants for devices that it does not know. The settings follow each time, since
/// they bring back the grants of a device whose key could not be read before.
fn engine_commands<B: SecretBackend>(
    devices: &DeviceStore<B>,
    settings: &SettingsStore,
) -> Vec<serde_json::Value> {
    vec![
        devices_command(devices, settings),
        settings.get().to_command(),
    ]
}

/// `tell` passes the new state to the engine, also when something of the device could not be deleted.
fn remove_device<B: SecretBackend>(
    devices: &DeviceStore<B>,
    settings: &SettingsStore,
    id: &str,
    tell: impl FnOnce(),
) -> Result<(), String> {
    devices.remove(id, || {
        settings.forget_device(id);
        tell();
    })
}

/// An engine that is not running gets the list when it starts.
fn tell_engine<R: Runtime>(app: &AppHandle<R>) {
    let _ = app.state::<SidecarManager>().send_latest(|| {
        engine_commands(&app.state::<DevicesState>(), &app.state::<SettingsStore>())
    });
}

/// The secure store can wait for the person, so this works away from the main thread.
async fn in_background<R: Runtime, T: Send + 'static>(
    app: AppHandle<R>,
    work: impl FnOnce(&AppHandle<R>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || work(&app))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn devices_list<R: Runtime>(app: AppHandle<R>) -> Result<Vec<DeviceView>, String> {
    in_background(app, |app| {
        let list = list_devices(&app.state::<DevicesState>(), || tell_engine(app))?;
        let browser = app.state::<SidecarManager>().browser_device();
        let computer = cu_link::connected(app);
        Ok(with_connected(list, |id| {
            browser.as_deref() == Some(id) || computer.contains(id)
        }))
    })
    .await
}

#[tauri::command]
pub async fn devices_add_agent<R: Runtime>(
    app: AppHandle<R>,
    name: String,
) -> Result<NewAgent, String> {
    in_background(app, move |app| {
        let new = new_agent(&app.state::<DevicesState>(), &name, now_ms());
        // Also after an error: keys that were refused before may have been read on the way.
        tell_engine(app);
        new
    })
    .await
}

#[tauri::command]
pub async fn devices_remove<R: Runtime>(app: AppHandle<R>, id: String) -> Result<(), String> {
    in_background(app, move |app| {
        let devices = app.state::<DevicesState>();
        let settings = app.state::<SettingsStore>();
        remove_device(&devices, &settings, &id, || {
            cu_link::device_removed(app, &id);
            tell_engine(app);
        })
    })
    .await
}

/// Nothing changes when it cannot be saved.
#[tauri::command]
pub async fn devices_set_only_keyed<R: Runtime>(app: AppHandle<R>, on: bool) -> Result<(), String> {
    in_background(app, move |app| {
        app.state::<SettingsStore>().set_only_keyed(on)?;
        tell_engine(app);
        Ok(())
    })
    .await
}

/// The switch as it is enforced.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnlyKeyed {
    on: bool,
    after_damage: bool,
}

#[tauri::command]
pub async fn devices_only_keyed<R: Runtime>(app: AppHandle<R>) -> Result<OnlyKeyed, String> {
    in_background(app, |app| {
        let settings = app.state::<SettingsStore>();
        Ok(OnlyKeyed {
            on: settings.get().only_keyed,
            after_damage: settings.turned_on_by_damage(),
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::tests::InMemoryBackend;
    use crate::secrets::{KEY_DESKTOP_TOKEN, KEY_MODE, MODE_CLOUD, SERVICE_NAME};
    use crate::settings::AllowedKey;
    use crate::test_app::TestApp;
    use serde_json::json;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use tauri::async_runtime::block_on;

    /// A secure store that several `SecretsStore`s share, as the app's do, and that can refuse.
    #[derive(Default)]
    struct Fake {
        inner: InMemoryBackend,
        no_get: AtomicBool,
        no_set: AtomicBool,
        no_delete: AtomicBool,
        gets: AtomicUsize,
        /// Held by a test: deleting waits for it, as for a store that waits for the person.
        deleting: Mutex<()>,
    }

    fn unless(refused: &AtomicBool) -> Result<(), String> {
        if refused.load(Ordering::SeqCst) {
            return Err("refused".into());
        }
        Ok(())
    }

    impl SecretBackend for Arc<Fake> {
        fn get(&self, service: &str, key: &str) -> Result<Option<String>, String> {
            self.gets.fetch_add(1, Ordering::SeqCst);
            unless(&self.no_get)?;
            self.inner.get(service, key)
        }
        fn set(&self, service: &str, key: &str, value: &str) -> Result<(), String> {
            unless(&self.no_set)?;
            self.inner.set(service, key, value)
        }
        fn delete(&self, service: &str, key: &str) -> Result<(), String> {
            let _waits = self.deleting.lock();
            unless(&self.no_delete)?;
            self.inner.delete(service, key)
        }
    }

    /// The app's data folder and its secure store; both outlive a "restart".
    struct Computer {
        dir: PathBuf,
        backend: Arc<Fake>,
    }

    impl Computer {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("unstuck-devices-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self {
                dir,
                backend: Arc::default(),
            }
        }

        fn secrets(&self) -> SecretsStore<Arc<Fake>> {
            SecretsStore::new(SERVICE_NAME, self.backend.clone())
        }

        /// The app, started (again).
        fn start(&self) -> DeviceStore<Arc<Fake>> {
            let store = DeviceStore::new(self.secrets());
            store.load_from(self.file());
            store
        }

        fn file(&self) -> PathBuf {
            self.dir.join(DEVICES_FILE)
        }

        fn stored(&self) -> String {
            std::fs::read_to_string(self.file()).unwrap()
        }
    }

    impl Drop for Computer {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn listed<B: SecretBackend>(store: &DeviceStore<B>) -> Vec<DeviceView> {
        store.list().unwrap().0
    }

    fn ids<B: SecretBackend>(store: &DeviceStore<B>) -> Vec<String> {
        listed(store).into_iter().map(|d| d.id).collect()
    }

    fn grant(key_id: &str) -> AllowedKey {
        AllowedKey {
            key_id: key_id.into(),
            profile_id: "p".into(),
        }
    }

    #[test]
    fn words_and_lines_match_the_protocol_vectors() {
        let vectors: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../protocol/test/fixtures/device-key-vectors.json"
        ))
        .unwrap();
        let key = |v: &serde_json::Value| -> [u8; 32] {
            let key = crate::crypto::b64url_decode(v["key"].as_str().unwrap()).unwrap();
            key.try_into().unwrap()
        };
        let words = vectors["words"].as_array().unwrap();
        assert!(!words.is_empty());
        for v in words {
            assert_eq!(device_words(&key(v)), v["words"].as_str().unwrap());
        }
        let lines = vectors["lines"].as_array().unwrap();
        assert!(!lines.is_empty());
        for v in lines {
            assert_eq!(
                key_line(v["id"].as_str().unwrap(), &key(v)),
                v["line"].as_str().unwrap()
            );
        }
    }

    #[test]
    fn a_device_is_kept_across_a_restart_and_told_to_the_engine() {
        let computer = Computer::new("restart");
        let store = computer.start();
        let (phone, _) = store.add("My phone", DeviceKind::Phone, 1).unwrap();
        let (agent, key) = store.add("Posting agent", DeviceKind::Agent, 2).unwrap();
        assert_eq!(agent.words, Some(device_words(&key)));
        assert_eq!((agent.created_at, agent.last_used_at), (2, None));

        let again = computer.start();
        assert!(listed(&again) == [phone.clone(), agent.clone()]);
        let told = again.for_engine();
        assert_eq!(told.len(), 2);
        assert_eq!(
            told[1],
            json!({ "id": agent.id, "name": "Posting agent", "kind": "agent", "key": b64url(&key) })
        );
        assert_eq!(told[0]["kind"], "phone");
        // The file holds nothing of the key.
        assert!(!computer.stored().contains(&b64url(&key)));
        assert!(!computer.stored().contains(&device_words(&key)));
    }

    #[test]
    fn thirty_two_devices_fit_one_entry_each() {
        let computer = Computer::new("limit");
        let store = computer.start();
        for i in 0..32 {
            let (device, _) = store.add(&"n".repeat(64), DeviceKind::Agent, i).unwrap();
            assert!(is_device_id(&device.id), "{}", device.id);
        }
        assert_eq!(
            store.add("One more", DeviceKind::Agent, 33).unwrap_err(),
            "You can have at most 32 devices. Remove one first."
        );
        let entries = computer.backend.inner.raw_keys();
        assert_eq!(entries.len(), 32);
        for entry in entries {
            let value = computer.backend.inner.get(SERVICE_NAME, &entry).unwrap();
            assert!(value.unwrap().len() < 1280);
        }
        let mut all = ids(&store);
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 32);
        assert_eq!(listed(&computer.start()).len(), 32);
    }

    #[test]
    fn signing_out_and_in_keeps_the_devices() {
        let computer = Computer::new("sign-out");
        let store = computer.start();
        store.add("Agent", DeviceKind::Agent, 1).unwrap();
        let before = listed(&store);

        let secrets = computer.secrets();
        secrets.set(KEY_DESKTOP_TOKEN, "old account").unwrap();
        secrets.clear_all().unwrap();
        assert_eq!(secrets.get(KEY_DESKTOP_TOKEN).unwrap(), None);
        assert_eq!(computer.backend.inner.raw_keys().len(), 1);
        assert!(listed(&computer.start()) == before);
        secrets
            .replace_all(&[(KEY_DESKTOP_TOKEN, "new account"), (KEY_MODE, MODE_CLOUD)])
            .unwrap();
        assert!(listed(&computer.start()) == before);
        assert!(listed(&store) == before);
    }

    #[test]
    fn an_entry_without_its_key_is_dropped_and_the_rest_kept() {
        let computer = Computer::new("no-key");
        let store = computer.start();
        let mut added = Vec::new();
        for name in ["a", "b", "c", "d"] {
            added.push(store.add(name, DeviceKind::Agent, 1).unwrap().0.id);
        }
        let entry = |id: &str| format!("device-key.{id}");
        let backend = &computer.backend.inner;
        backend.delete(SERVICE_NAME, &entry(&added[0])).unwrap();
        backend.raw_set(SERVICE_NAME, &entry(&added[1]), "agent.dG9vIHNob3J0");
        // The key of another device: only the first one keeps it.
        let third = backend.get(SERVICE_NAME, &entry(&added[2])).unwrap();
        backend.raw_set(SERVICE_NAME, &entry(&added[3]), &third.unwrap());

        let again = computer.start();
        assert_eq!(ids(&again), [added[2].clone()]);
        assert_eq!(again.for_engine().len(), 1);
        assert!(again.is_gone(&added[0]));
        assert!(!again.is_gone(&added[2]));
    }

    #[test]
    fn a_refused_read_loses_no_device_and_is_not_repeated() {
        let computer = Computer::new("refused");
        let store = computer.start();
        let first = store.add("a", DeviceKind::Agent, 1).unwrap().0.id;
        let second = store.add("b", DeviceKind::Agent, 1).unwrap().0.id;

        computer.backend.no_get.store(true, Ordering::SeqCst);
        computer.backend.gets.store(0, Ordering::SeqCst);
        let refused = computer.start();
        assert!(refused.for_engine().is_empty());
        assert_eq!(computer.backend.gets.load(Ordering::SeqCst), 1);
        // Their "always allow" pairs stay as well.
        assert!(!refused.is_gone(&first));
        // Saving keeps the ones that could not be read.
        let third = refused.add("c", DeviceKind::Agent, 2).unwrap().0.id;
        assert_eq!(refused.for_engine().len(), 1);
        assert_eq!(refused.for_engine()[0]["id"], third);

        computer.backend.no_get.store(false, Ordering::SeqCst);
        assert_eq!(ids(&computer.start()), [first, second, third]);
    }

    #[test]
    fn a_device_has_the_name_that_the_person_gave_it() {
        let computer = Computer::new("name");
        let store = computer.start();
        let id = store
            .add("Posting agent", DeviceKind::Agent, 1)
            .unwrap()
            .0
            .id;
        assert_eq!(store.name(&id).as_deref(), Some("Posting agent"));
        assert_eq!(store.name("zz2c3d4e"), None);
        store.remove(&id, || {}).unwrap();
        assert_eq!(store.name(&id), None);
    }

    #[test]
    fn the_list_says_which_devices_are_connected() {
        let computer = Computer::new("connected");
        let store = computer.start();
        let first = store.add("a", DeviceKind::Agent, 1).unwrap().0.id;
        store.add("b", DeviceKind::Agent, 1).unwrap();
        let list = with_connected(listed(&store), |id| id == first);
        assert_eq!(serde_json::json!(list)[0]["connected"], true);
        assert_eq!(serde_json::json!(list)[1]["connected"], false);
    }

    #[test]
    fn a_device_that_cannot_be_read_is_shown_as_such_and_can_be_removed() {
        let computer = Computer::new("shown");
        let store = computer.start();
        let first = store.add("a", DeviceKind::Agent, 1).unwrap().0;
        let second = store.add("b", DeviceKind::Agent, 1).unwrap().0;

        computer.backend.no_get.store(true, Ordering::SeqCst);
        let refused = computer.start();
        let unreadable = |device: &DeviceView| DeviceView {
            kind: None,
            words: None,
            ..device.clone()
        };
        assert_eq!(listed(&refused), [unreadable(&first), unreadable(&second)]);
        assert_eq!(serde_json::json!(listed(&refused))[0]["words"], json!(null));

        refused.remove(&first.id, || {}).unwrap();
        assert_eq!(listed(&refused), [unreadable(&second)]);
        computer.backend.no_get.store(false, Ordering::SeqCst);
        assert_eq!(listed(&computer.start()), [second]);
    }

    #[test]
    fn a_refused_key_is_asked_for_again_and_then_told_to_the_engine() {
        let computer = Computer::new("again");
        let store = computer.start();
        let first = store.add("a", DeviceKind::Agent, 1).unwrap().0;
        let second = store.add("b", DeviceKind::Agent, 1).unwrap().0;
        let gone = store.add("c", DeviceKind::Agent, 1).unwrap().0;

        computer.backend.no_get.store(true, Ordering::SeqCst);
        let refused = computer.start();
        assert!(refused.for_engine().is_empty());
        let told = std::cell::Cell::new(0);
        let list = || list_devices(&refused, || told.set(told.get() + 1)).unwrap();
        // Still locked: one question for each look at the list, and nothing to tell.
        computer.backend.gets.store(0, Ordering::SeqCst);
        assert_eq!(list().len(), 3);
        assert_eq!(computer.backend.gets.load(Ordering::SeqCst), 1);
        assert_eq!(told.get(), 0);

        computer.backend.no_get.store(false, Ordering::SeqCst);
        let entry = format!("device-key.{}", gone.id);
        let inner = &computer.backend.inner;
        inner.delete(SERVICE_NAME, &entry).unwrap();
        assert_eq!(list(), [first, second]);
        assert_eq!(told.get(), 1);
        assert_eq!(refused.for_engine().len(), 2);
        assert!(refused.is_gone(&gone.id));

        // All known: the store is left alone.
        computer.backend.gets.store(0, Ordering::SeqCst);
        assert_eq!(list().len(), 2);
        assert_eq!(told.get(), 1);
        assert_eq!(computer.backend.gets.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn adding_also_asks_again_for_refused_keys() {
        let computer = Computer::new("add-again");
        let old = computer.start().add("a", DeviceKind::Agent, 1).unwrap().0;
        computer.backend.no_get.store(true, Ordering::SeqCst);
        let store = computer.start();
        assert!(store.for_engine().is_empty());
        computer.backend.no_get.store(false, Ordering::SeqCst);
        store.add("b", DeviceKind::Agent, 2).unwrap();
        let told = store.for_engine();
        assert_eq!(told.len(), 2);
        assert_eq!(told[0]["id"], old.id);
    }

    #[test]
    fn only_a_list_that_can_be_trusted_says_who_is_forgotten() {
        let computer = Computer::new("forgotten");
        let file = computer.dir.join(DEVICES_FILE);
        // Without a file nobody knows who was in it.
        assert!(!computer.start().is_forgotten("aaaaaaaa"));
        let store = computer.start();
        let id = store.add("Agent", DeviceKind::Agent, 1).unwrap().0.id;
        assert!(!store.is_forgotten(&id));
        assert!(store.is_forgotten("aaaaaaaa"));
        assert!(store.is_forgotten("anything else"));
        // Its key can't be read now. It is still in the list.
        computer.backend.no_get.store(true, Ordering::SeqCst);
        assert!(!computer.start().is_forgotten(&id));
        computer.backend.no_get.store(false, Ordering::SeqCst);

        std::fs::write(&file, "[{").unwrap();
        let broken = computer.start();
        assert!(!broken.is_forgotten(&id));
        assert!(!broken.is_forgotten("aaaaaaaa"));
        // Also after the next start, and with a new list.
        broken.add("Another agent", DeviceKind::Agent, 1).unwrap();
        assert!(!computer.start().is_forgotten(&id));
        // The person removed this one.
        broken.remove(&id, || {}).unwrap();
        assert!(broken.is_forgotten(&id));
    }

    #[test]
    fn a_removed_agent_is_known_until_each_device_has_forgotten_it() {
        let computer = Computer::new("leaving");
        let all = ["here", "phone-1"].map(String::from);
        let all = Some(all.as_slice());
        let store = computer.start();
        let id = store.add("Agent", DeviceKind::Agent, 1).unwrap().0.id;
        assert!(store.to_forget("here", all).is_empty());
        store.remove(&id, || {}).unwrap();
        // Also after a start with a list that is damaged.
        std::fs::write(computer.file(), "[{").unwrap();
        let store = computer.start();
        assert!(listed(&store).is_empty());
        assert!(store.is_forgotten(&id));
        assert!(!store.is_forgotten("aaaaaaaa"));
        assert_eq!(store.to_forget("here", all), [id.as_str()]);
        store.forgot(&id, "here", all);
        store.forgot("aaaaaaaa", "here", all);
        let store = computer.start();
        assert!(store.to_forget("here", all).is_empty());
        assert_eq!(store.to_forget("phone-1", all), [id.as_str()]);
        // Nobody knows which phones there are.
        assert_eq!(store.to_forget("phone-1", None), [id.as_str()]);
        store.forgot(&id, "phone-1", None);
        assert!(store.is_forgotten(&id));
        // That was the last one.
        assert!(store.to_forget("here", all).is_empty());
        assert!(!store.is_forgotten(&id));
        assert!(!computer.start().is_forgotten(&id));
    }

    #[test]
    fn a_phone_that_is_gone_keeps_nobody_waiting() {
        let computer = Computer::new("leaving-phone");
        let store = computer.start();
        let id = store.add("Agent", DeviceKind::Agent, 1).unwrap().0.id;
        store.remove(&id, || {}).unwrap();
        store.forgot(&id, "here", Some(&["here".into(), "phone-1".into()]));
        assert!(store.to_forget("here", Some(&["here".into()])).is_empty());
        let file = computer.dir.join(REMOVED_FILE);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        // It can be damaged as well. Then the list of devices still says who is gone.
        std::fs::write(&file, "[").unwrap();
        let store = computer.start();
        assert!(store.to_forget("here", None).is_empty());
        let id = store.add("Agent", DeviceKind::Agent, 1).unwrap().0.id;
        store.remove(&id, || {}).unwrap();
        assert_eq!(computer.start().to_forget("here", None), [id]);
    }

    #[test]
    fn a_broken_file_is_kept_aside_and_its_keys_are_not_used() {
        let computer = Computer::new("broken");
        let old = computer.start().add("a", DeviceKind::Agent, 1).unwrap().0;
        std::fs::write(computer.file(), b"[{\"id\": \xff").unwrap();

        let store = computer.start();
        assert!(listed(&store).is_empty());
        assert!(store.for_engine().is_empty());
        assert!(store.is_gone(&old.id));
        let aside = std::fs::read(computer.dir.join("devices.broken.json")).unwrap();
        assert_eq!(aside, b"[{\"id\": \xff");
        let new = store.add("b", DeviceKind::Agent, 2).unwrap().0.id;
        assert_eq!(ids(&computer.start()), [new]);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_written_over() {
        let computer = Computer::new("unreadable");
        std::fs::create_dir_all(computer.file()).unwrap();
        let store = computer.start();
        let error = store.list().unwrap_err();
        assert!(error.contains("could not be read"), "{error}");
        assert!(list_devices(&store, || {}).is_err());
        assert!(!store.is_gone("aaaaaaaa"));
        assert!(store.add("a", DeviceKind::Agent, 1).is_err());
        assert!(computer.file().is_dir());
        assert!(computer.backend.inner.raw_keys().is_empty());
    }

    #[test]
    fn entries_with_a_bad_or_repeated_id_are_not_used() {
        let computer = Computer::new("ids");
        let store = computer.start();
        let id = store.add("a", DeviceKind::Agent, 1).unwrap().0.id;
        let mut stored: Vec<serde_json::Value> = serde_json::from_str(&computer.stored()).unwrap();
        stored.push(stored[0].clone());
        stored.push(json!({ "id": "../../ab", "name": "x", "createdAt": 1 }));
        std::fs::write(computer.file(), json!(stored).to_string()).unwrap();
        assert_eq!(ids(&computer.start()), [id]);

        assert!(is_device_id("ab2c3d4e"));
        for bad in [
            "",
            "ab2c3d4",
            "ab2c3d4ef",
            "ab2c3d41",
            "AB2C3D4E",
            "../../ab",
        ] {
            assert!(!is_device_id(bad), "{bad}");
            assert!(store.remove(bad, || {}).is_err());
        }
    }

    #[test]
    fn names_are_trimmed_and_limited() {
        let computer = Computer::new("names");
        let store = computer.start();
        let name = |given: &str| store.add(given, DeviceKind::Agent, 1).map(|(d, _)| d.name);
        assert_eq!(name("").unwrap_err(), "Give this device a name.");
        assert_eq!(name(" \n\u{7} ").unwrap_err(), "Give this device a name.");
        assert_eq!(name("  Posting\u{0} ag\nent\t").unwrap(), "Posting agent");
        assert_eq!(name(&"é".repeat(65)).unwrap(), "é".repeat(64));
        assert_eq!(
            name(&format!("{} b", "a".repeat(63))).unwrap(),
            "a".repeat(63)
        );
    }

    #[test]
    fn removing_a_device_drops_its_always_allow_pairs() {
        let computer = Computer::new("remove");
        let store = computer.start();
        let gone = store.add("a", DeviceKind::Agent, 1).unwrap().0.id;
        let kept = store.add("b", DeviceKind::Agent, 1).unwrap().0.id;
        let settings = SettingsStore::default();
        for key_id in [
            format!("device:{gone}"),
            format!("device:{kept}"),
            gone.clone(),
        ] {
            settings.allow(grant(&key_id));
        }
        settings.set_only_keyed(true).unwrap();

        let told = RefCell::new(Vec::new());
        remove_device(&store, &settings, &gone, || {
            *told.borrow_mut() = engine_commands(&store, &settings);
        })
        .unwrap();

        assert_eq!(ids(&store), [kept.as_str()]);
        assert_eq!(ids(&computer.start()), [kept.as_str()]);
        assert_eq!(
            computer.backend.inner.raw_keys(),
            [format!("device-key.{kept}")]
        );
        assert_eq!(
            settings.get().allowed_keys,
            [grant(&format!("device:{kept}")), grant(&gone)]
        );
        // First the list, then the grants.
        let told = told.into_inner();
        assert_eq!(told.len(), 2);
        assert_eq!(told[0]["t"], "devices");
        assert_eq!(told[0]["devices"].as_array().unwrap().len(), 1);
        assert_eq!(told[0]["onlyKeyed"], true);
        assert_eq!(told[1], settings.get().to_command());

        // A second click changes nothing.
        remove_device(&store, &settings, &gone, || {}).unwrap();
        assert_eq!(ids(&store), [kept]);
    }

    #[test]
    fn a_removed_device_is_out_before_the_secure_store_answers() {
        let computer = Computer::new("slow-delete");
        let store = computer.start();
        let id = store.add("a", DeviceKind::Agent, 1).unwrap().0.id;
        let settings = SettingsStore::default();
        settings.allow(grant(&format!("device:{id}")));
        let (tell, told) = std::sync::mpsc::channel();

        std::thread::scope(|s| {
            let store_waits = computer.backend.deleting.lock().unwrap();
            let removing = s.spawn(|| {
                remove_device(&store, &settings, &id, || {
                    tell.send(engine_commands(&store, &settings)).unwrap();
                })
            });
            let told = told
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("the engine is told while the store waits");
            assert_eq!(told[0]["devices"], json!([]));
            assert_eq!(told[1]["allowedKeys"], json!([]));
            // Not back after a restart now, and the list still answers.
            assert!(listed(&computer.start()).is_empty());
            assert!(listed(&store).is_empty());
            assert_eq!(computer.backend.inner.raw_keys().len(), 1);

            drop(store_waits);
            removing.join().unwrap().unwrap();
        });
        assert!(computer.backend.inner.raw_keys().is_empty());
    }

    #[test]
    fn a_device_removed_while_the_file_cannot_be_read_does_not_come_back() {
        let computer = Computer::new("removed-unread");
        let first = computer.start();
        let gone = first.add("a", DeviceKind::Agent, 1).unwrap().0.id;
        let kept = first.add("b", DeviceKind::Agent, 1).unwrap().0.id;
        let settings = SettingsStore::default();
        for no_delete in [false, true] {
            let saved = computer.stored();
            std::fs::remove_file(computer.file()).unwrap();
            std::fs::create_dir_all(computer.file()).unwrap();
            computer
                .backend
                .no_delete
                .store(no_delete, Ordering::SeqCst);
            let id = if no_delete { &kept } else { &gone };
            let store = computer.start();
            let mut told = Vec::new();
            let removed = remove_device(&store, &settings, id, || {
                // It can be read again just before the engine is told.
                std::fs::remove_dir(computer.file()).unwrap();
                std::fs::write(computer.file(), &saved).unwrap();
                told = engine_commands(&store, &settings);
            });
            // Only a key that is still there can bring it back, after a restart.
            assert_eq!(removed.is_err(), no_delete);
            assert!(!told[0]["devices"].to_string().contains(id.as_str()));
            assert!(!json!(store.for_engine()).to_string().contains(id.as_str()));
            assert!(!ids(&store).contains(id));
            assert!(store.is_gone(id));
        }
        assert_eq!(ids(&computer.start()), [kept]);
    }

    #[test]
    fn grants_come_back_with_keys_that_can_be_read_again() {
        let computer = Computer::new("late-grants");
        let id = computer
            .start()
            .add("a", DeviceKind::Agent, 1)
            .unwrap()
            .0
            .id;
        let settings = SettingsStore::default();
        settings.allow(grant(&format!("device:{id}")));
        computer.backend.no_get.store(true, Ordering::SeqCst);
        let store = computer.start();
        // The engine drops the grant now: it does not know the device.
        assert!(store.for_engine().is_empty());

        computer.backend.no_get.store(false, Ordering::SeqCst);
        let mut told = Vec::new();
        list_devices(&store, || told = engine_commands(&store, &settings)).unwrap();
        let kinds: Vec<_> = told.iter().map(|c| c["t"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["devices", "settings"]);
        assert_eq!(told[0]["devices"][0]["id"], json!(id));
        assert_eq!(
            told[1]["allowedKeys"][0]["keyId"],
            json!(format!("device:{id}"))
        );
    }

    #[test]
    fn a_device_whose_key_cannot_be_deleted_is_out_all_the_same() {
        let computer = Computer::new("undeletable");
        let store = computer.start();
        let id = store.add("a", DeviceKind::Agent, 1).unwrap().0.id;
        let settings = SettingsStore::default();
        settings.allow(grant(&format!("device:{id}")));
        computer.backend.no_delete.store(true, Ordering::SeqCst);

        let told = RefCell::new(Vec::new());
        let error = remove_device(&store, &settings, &id, || {
            *told.borrow_mut() = engine_commands(&store, &settings);
        })
        .unwrap_err();
        assert!(error.contains("could not be deleted"), "{error}");
        assert_eq!(told.borrow()[0]["devices"], json!([]));
        assert!(settings.get().allowed_keys.is_empty());
        assert!(listed(&store).is_empty());
        // The key is still there after a restart, but nothing uses it.
        let again = computer.start();
        assert!(listed(&again).is_empty() && again.for_engine().is_empty());
        assert_eq!(computer.backend.inner.raw_keys().len(), 1);
    }

    #[test]
    fn a_removal_that_cannot_be_written_down_says_so_only_when_it_matters() {
        let computer = Computer::new("unsaved-removal");
        let store = computer.start();
        let first = store.add("a", DeviceKind::Agent, 1).unwrap().0.id;
        let second = store.add("b", DeviceKind::Agent, 1).unwrap().0.id;
        let saved = computer.stored();
        std::fs::remove_file(computer.file()).unwrap();
        std::fs::create_dir_all(computer.file().join("in the way")).unwrap();

        // Without its key the first one cannot come back.
        store.remove(&first, || {}).unwrap();
        computer.backend.no_delete.store(true, Ordering::SeqCst);
        let error = store.remove(&second, || {}).unwrap_err();
        assert!(error.contains("restart"), "{error}");
        assert!(listed(&store).is_empty());

        std::fs::remove_dir_all(computer.file()).unwrap();
        std::fs::write(computer.file(), saved).unwrap();
        assert_eq!(ids(&computer.start()), [second]);
    }

    #[test]
    fn a_failed_save_leaves_no_half_device() {
        let computer = Computer::new("failed-save");
        let store = computer.start();
        computer.backend.no_set.store(true, Ordering::SeqCst);
        assert!(store.add("a", DeviceKind::Agent, 1).is_err());
        assert!(listed(&store).is_empty());
        assert!(listed(&computer.start()).is_empty());

        // The key is saved, the name is not.
        computer.backend.no_set.store(false, Ordering::SeqCst);
        std::fs::create_dir_all(computer.file().join("in the way")).unwrap();
        assert!(store.add("a", DeviceKind::Agent, 1).is_err());
        assert!(listed(&store).is_empty());
        assert_eq!(computer.backend.inner.set_count(), 1);
        assert!(computer.backend.inner.raw_keys().is_empty());
    }

    #[test]
    fn nothing_is_added_before_the_folder_is_known() {
        let computer = Computer::new("no-folder");
        let store = DeviceStore::new(computer.secrets());
        assert!(store.list().is_err());
        assert!(store.add("a", DeviceKind::Agent, 1).is_err());
        assert!(computer.backend.inner.raw_keys().is_empty());
        store.load_from(computer.file());
        store.add("a", DeviceKind::Agent, 1).unwrap();
    }

    #[test]
    fn the_last_use_never_goes_back_or_into_the_future() {
        let computer = Computer::new("used");
        let store = computer.start();
        let id = store.add("a", DeviceKind::Agent, 1).unwrap().0.id;
        let used = |store: &DeviceStore<_>| listed(store)[0].last_used_at;

        store.mark_used(&id, 1000);
        assert_eq!(used(&computer.start()), Some(1000));
        // Nothing new: the file is left alone.
        std::fs::remove_file(computer.file()).unwrap();
        store.mark_used(&id, 1000);
        store.mark_used(&id, 999);
        store.mark_used("aaaaaaaa", 2000);
        assert_eq!(used(&store), Some(1000));
        assert!(!computer.file().exists());

        store.mark_used(&id, u64::MAX);
        assert!(used(&store).unwrap() <= now_ms());
        assert_eq!(used(&computer.start()), used(&store));
    }

    #[test]
    fn overlapping_changes_all_count() {
        let computer = Computer::new("overlap");
        let store = computer.start();
        let old = store.add("old", DeviceKind::Agent, 1).unwrap().0.id;
        let gone = store.add("gone", DeviceKind::Agent, 1).unwrap().0.id;
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| store.add("new", DeviceKind::Agent, 1).unwrap());
            }
            s.spawn(|| store.remove(&gone, || {}).unwrap());
            s.spawn(|| store.mark_used(&old, 5));
        });
        assert_eq!(listed(&store).len(), 9);
        let again = listed(&computer.start());
        assert!(again == listed(&store));
        assert_eq!(again[0].last_used_at, Some(5));
    }

    #[test]
    fn only_the_main_window_may_use_the_commands() {
        let commands = [
            "devices-list",
            "devices-add-agent",
            "devices-remove",
            "devices-set-only-keyed",
            "devices-only-keyed",
        ];
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        let mut seen = 0;
        for file in std::fs::read_dir(folder).unwrap() {
            let raw = std::fs::read_to_string(file.unwrap().path()).unwrap();
            let capability: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let main = capability["windows"] == json!(["main"]);
            let permissions = capability["permissions"].as_array().unwrap();
            for command in commands {
                let allowed = permissions.contains(&json!(format!("allow-{command}")));
                assert_eq!(allowed, main, "{command} in {}", capability["identifier"]);
            }
            seen += usize::from(main);
        }
        assert_eq!(seen, 1);
    }

    #[test]
    fn no_view_or_event_serialises_the_key() {
        let computer = Computer::new("views");
        let store = computer.start();
        let new = new_agent(&store, "Agent", 7).unwrap();
        let secret = store.for_engine()[0]["key"].as_str().unwrap().to_string();
        assert_eq!(new.line, format!("udk_{}_{secret}", new.device.id));

        // The answer to adding carries it once, in the line.
        let answer = serde_json::to_value(&new).unwrap();
        assert_eq!(answer.as_object().unwrap().len(), 2);
        assert_eq!(answer.to_string().matches(&secret).count(), 1);
        assert_eq!(
            answer["device"],
            json!({
                "id": new.device.id, "name": "Agent", "kind": "agent", "words": new.device.words,
                "createdAt": 7, "lastUsedAt": null, "connected": false,
            })
        );
        let list = serde_json::to_string(&listed(&store)).unwrap();
        assert!(!list.contains(&secret));
        assert_eq!(json!(DEVICES_CHANGED), "devices-changed");
    }

    #[test]
    fn devices_that_the_engine_never_got_are_told_once_they_can_be_read() {
        let computer = Computer::new("late");
        let id = computer
            .start()
            .add("a", DeviceKind::Agent, 1)
            .unwrap()
            .0
            .id;
        let saved = computer.stored();
        std::fs::remove_file(computer.file()).unwrap();
        std::fs::create_dir_all(computer.file()).unwrap();
        // Read first by the list itself, or by another question in between.
        for other_first in [false, true] {
            let store = computer.start();
            assert!(store.for_engine().is_empty());
            std::fs::remove_dir(computer.file()).unwrap();
            std::fs::write(computer.file(), &saved).unwrap();
            if other_first {
                assert!(!store.is_gone(&id));
            }

            let told = std::cell::Cell::new(0);
            let list = || {
                list_devices(&store, || {
                    told.set(told.get() + 1);
                    assert_eq!(store.for_engine().len(), 1);
                })
            };
            assert_eq!(list().unwrap().len(), 1);
            assert_eq!(told.get(), 1);
            list().unwrap();
            assert_eq!(told.get(), 1);

            std::fs::remove_file(computer.file()).unwrap();
            std::fs::create_dir_all(computer.file()).unwrap();
        }
    }

    #[test]
    fn the_switch_for_device_keys_is_saved_and_says_when_damage_set_it() {
        let app = TestApp::new("keyed");
        let keyed = || {
            let is = block_on(devices_only_keyed(app.clone())).unwrap();
            (is.on, is.after_damage)
        };
        let settings = app.state::<SettingsStore>();
        let file = app.data_dir.join(crate::settings::SETTINGS_FILE);
        assert_eq!(keyed(), (false, false));
        block_on(devices_set_only_keyed(app.clone(), true)).unwrap();
        settings.load_from(file.clone());
        assert_eq!(keyed(), (true, false));
        std::fs::write(&file, "{").unwrap();
        settings.load_from(file);
        assert_eq!(keyed(), (true, true));
        block_on(devices_set_only_keyed(app.clone(), false)).unwrap();
        assert_eq!(keyed(), (false, false));
    }

    #[test]
    fn the_app_says_when_the_list_cannot_be_read_and_adds_no_nameless_agent() {
        let app = TestApp::new("list");
        assert!(block_on(devices_list(app.clone())).unwrap().is_empty());
        assert!(block_on(devices_add_agent(app.clone(), "  ".into())).is_err());
        assert!(block_on(devices_list(app.clone())).unwrap().is_empty());
        let file = app.data_dir.join(DEVICES_FILE);
        std::fs::create_dir_all(file.join("x")).unwrap();
        app.state::<DevicesState>().load_from(file.clone());
        let error = block_on(devices_list(app.clone())).unwrap_err();
        assert!(
            error.starts_with("The list of devices could not be read"),
            "{error}"
        );
        assert!(file.join("x").exists());
    }
}
