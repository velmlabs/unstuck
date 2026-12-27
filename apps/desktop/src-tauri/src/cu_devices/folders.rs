//! The commands with which a person chooses the folders of a phone. Rust opens the windows of the system for that, so no
//! page can send a path. A folder is looked at without the lock of `CuSwitch`, since that can take seconds, and a window
//! can stay open for hours; what is saved is decided once more with it.

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

use tauri::{State, Window};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
#[cfg(any(windows, target_os = "macos"))]
use tauri_plugin_dialog::{FileDialogBuilder, MessageDialogBuilder};
use tokio::sync::oneshot;

use super::*;
use crate::cu_copy::CopyError;
use crate::cu_settings::{forget_copied, MEDIA_CONSENT_VERSION};
use crate::cu_storage::{
    check_not_media, check_not_shared, cloud_sign, default_shared, identity, make_default,
    may_share,
};
use crate::windows::MAIN_WINDOW_LABEL;

const BUSY: &str = "Wait until the agent is done.";
const COPYING: &str = "Wait until the files are copied.";
const NO_MEDIA_CONSENT: &str = "Agree first to what is sent to your AI model.";
const TOO_MANY: &str = "A phone can have at most 20 media folders. Remove one first.";
const NOT_LISTED: &str = "This folder is not in the list any more.";
const CHANGED: &str = "This folder has changed meanwhile. Choose it again.";
const NOT_MADE: &str = "The shared folder is not there yet. It is made when files are copied.";
const NOT_FORGOTTEN: &str =
    "The notes about the last copy could not be deleted, so nothing was saved. Try it once more.";
const NOT_OPENED: &str = "The folder could not be opened.";
const SWITCHED_OFF: &str = "Switch this phone on first.";
const NOT_SHARED: &str = "Turn the shared folder on first.";
const ONLY_MAIN: &str = "this is not allowed from this window";

const CHOOSE_SHARED: &str = "Choose where the shared folder is kept";
const CHOOSE_MEDIA: &str = "Choose a folder with photos and videos";
const USE: &str = "Use this folder";
const CANCEL: &str = "Cancel";

const MOST_MEDIA_FOLDERS: usize = 20;

type Answer<T> = Box<dyn FnOnce(T) + Send>;

/// The windows of the system. They return at once and give the answer later, from any thread.
trait Dialogs: Sync {
    /// The answer is `None` when the person closed the window.
    fn pick(&self, title: &str, answer: Answer<Option<PathBuf>>);
    /// Whether the person wants to use the folder.
    fn ask(&self, question: String, answer: Answer<bool>);
}

struct System<'a, R: Runtime>(&'a Window<R>);

/// Not on Linux, as in the plugin itself.
#[cfg(any(windows, target_os = "macos"))]
impl<R: Runtime> System<'_, R> {
    fn over_window(&self, dialog: FileDialogBuilder<R>) -> FileDialogBuilder<R> {
        dialog.set_parent(self.0)
    }

    fn question_over_window(&self, dialog: MessageDialogBuilder<R>) -> MessageDialogBuilder<R> {
        dialog.parent(self.0)
    }
}

/// The plugin opens them on the main thread, which goes on meanwhile.
impl<R: Runtime> Dialogs for System<'_, R> {
    fn pick(&self, title: &str, answer: Answer<Option<PathBuf>>) {
        let dialog = self.0.dialog().file().set_title(title);
        #[cfg(any(windows, target_os = "macos"))]
        let dialog = self.over_window(dialog);
        dialog.pick_folder(move |folder| answer(folder.and_then(|folder| folder.into_path().ok())));
    }

    fn ask(&self, question: String, answer: Answer<bool>) {
        let buttons = MessageDialogButtons::OkCancelCustom(USE.into(), CANCEL.into());
        let dialog = self.0.dialog().message(question).buttons(buttons);
        #[cfg(any(windows, target_os = "macos"))]
        let dialog = self.question_over_window(dialog);
        dialog.show(answer);
    }
}

/// `None` when a window went away without an answer.
async fn answer_of<T: Send + 'static>(open: impl FnOnce(Answer<T>)) -> Option<T> {
    let (tx, answer) = oneshot::channel();
    open(Box::new(move |said| drop(tx.send(said))));
    answer.await.ok()
}

/// Whether the person is choosing a folder just now. A second click opens no second window.
#[derive(Default)]
pub struct Choosing(AtomicBool);

struct OnlyOne<'a>(State<'a, Choosing>);

impl<'a> OnlyOne<'a> {
    fn begin<R: Runtime>(app: &'a AppHandle<R>) -> Option<Self> {
        let choosing = app.state::<Choosing>();
        let is_free = !choosing.0.swap(true, SeqCst);
        is_free.then(|| Self(choosing))
    }
}

impl Drop for OnlyOne<'_> {
    fn drop(&mut self) {
        self.0 .0.store(false, SeqCst);
    }
}

async fn without_lock<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let done = tauri::async_runtime::spawn_blocking(work).await;
    done.map_err(|e| e.to_string())?
}

fn check_idle<R: Runtime>(app: &AppHandle<R>, id: &str) -> Result<(), String> {
    let engines = app.state::<CuEngines>();
    // First, since a goal has copies of its own.
    if engines.engine(id).goal_under_way() {
        return Err(BUSY.into());
    }
    if engines.is_copying(id) {
        return Err(COPYING.into());
    }
    Ok(())
}

/// The list, if the folders of this phone may be changed now. This computer has none.
fn may_change<R: Runtime>(app: &AppHandle<R>, id: &str) -> Result<Phones, String> {
    let list = Phones::load(&data_dir(app)?)?;
    list.get(id).ok_or(NO_DEVICE)?;
    check_idle(app, id)?;
    Ok(list)
}

fn shared_text(cloud: Cloud) -> String {
    format!("This folder {} {}. Files that come from the phone are uploaded there too, and appear on your other devices. Files that are only in the cloud may be downloaded first.", is_in(cloud), cloud.name)
}

fn media_text(cloud: Cloud) -> String {
    format!("This folder {} {}. Photos and videos that are only in the cloud may be downloaded when the agent looks through them.", is_in(cloud), cloud.name)
}

fn is_in(cloud: Cloud) -> &'static str {
    if cloud.maybe {
        "may be in"
    } else {
        "is in"
    }
}

/// True without a question when no cloud service keeps the folder.
async fn wants(dialogs: &dyn Dialogs, cloud: Option<Cloud>, text: fn(Cloud) -> String) -> bool {
    let Some(cloud) = cloud else {
        return true;
    };
    answer_of(|answer| dialogs.ask(text(cloud), answer)).await == Some(true)
}

/// What the person changes about the shared folder.
#[derive(Clone)]
enum Change {
    TurnOn,
    /// The folder that is to hold the one on the phone. Only from the window of the system.
    Folder(PathBuf),
    OnPhone(String),
}

impl Change {
    fn apply(&self, list: &Phones, id: &str, places: &Places) -> Result<Shared, String> {
        let phone = list.get(id).ok_or(NO_DEVICE)?;
        let offered = || default_shared(&places.home, &phone.settings.name);
        let mut shared = phone.storage.shared.clone().unwrap_or_else(offered);
        match self {
            Self::TurnOn => shared.on = true,
            Self::Folder(folder) => shared.parent = folder.clone(),
            Self::OnPhone(name) => shared.on_phone = name.clone(),
        }
        Ok(shared)
    }

    /// The settings after this change, checked, and what the person has to know of them. With `make`, the folder that is
    /// offered first is made when sharing is turned on.
    fn look(
        &self,
        list: &Phones,
        id: &str,
        places: &Places,
        make: bool,
    ) -> Result<(Shared, Seen), String> {
        let shared = self.apply(list, id, places)?;
        if make && matches!(self, Self::TurnOn) {
            make_default(&shared, places)?;
        }
        let folders = list.folders();
        let shared = may_share(&shared, places, &shared_of_others(&folders, id))?;
        check_not_media(&shared, &media_of_all(&folders))?;
        let here = shared.here();
        let mut cloud = cloud_sign(&here, places)?;
        if matches!(self, Self::OnPhone(_)) {
            let before = list.get(id).and_then(|phone| phone.storage.shared.as_ref());
            let before = before.map(|before| cloud_sign(&before.here(), places));
            // Another name in the same service is nothing new.
            cloud = cloud.filter(|_| before != Some(Ok(cloud)));
        }
        let here = identity(&here)?;
        Ok((shared, Seen { here, cloud }))
    }
}

/// What a shared folder was when the person was asked. It is saved only while it is still that.
#[derive(Debug, PartialEq)]
struct Seen {
    here: Vec<String>,
    /// The service that the person has to be told about.
    cloud: Option<Cloud>,
}

/// False when the person did not want it after all.
async fn change_shared<R: Runtime>(
    app: &AppHandle<R>,
    id: &str,
    dialogs: &dyn Dialogs,
    change: Change,
) -> Result<bool, String> {
    let phone = id.to_string();
    let list = alone_in_background(app.clone(), move |app| may_change(app, &phone)).await?;
    let (places, first, phone) = (places(app)?, change.clone(), id.to_string());
    let look = move || first.look(&list, &phone, &places, false);
    let (_, seen) = without_lock(look).await?;
    // The others have theirs since before they opened a window.
    let mut _only = None;
    if seen.cloud.is_some() && matches!(change, Change::OnPhone(_)) {
        _only = OnlyOne::begin(app);
        if _only.is_none() {
            return Ok(false);
        }
    }
    if !wants(dialogs, seen.cloud, shared_text).await {
        return Ok(false);
    }
    let phone = id.to_string();
    let save = move |app: &AppHandle<R>| save_change(app, &phone, &change, &seen);
    alone_in_background(app.clone(), save).await?;
    Ok(true)
}

fn save_change<R: Runtime>(
    app: &AppHandle<R>,
    id: &str,
    change: &Change,
    seen: &Seen,
) -> Result<(), String> {
    let mut list = may_change(app, id)?;
    let (shared, now) = change.look(&list, id, &places(app)?, true)?;
    if now != *seen {
        return Err(CHANGED.into());
    }
    let stored = &mut list.get_mut(id)?.storage.shared;
    let folders = |shared: &Shared| (shared.here(), shared.on_phone.clone());
    if stored.as_ref().map(folders) != Some(folders(&shared)) {
        // Before it is saved: with notes about another folder the next copy could replace newer files with older ones.
        forget_copied(&engine_dir(&data_dir(app)?, id)).map_err(|_| NOT_FORGOTTEN)?;
    }
    *stored = Some(shared);
    save_shared(app, &list, id)
}

/// What the last copy did was about the folder from before.
fn save_shared<R: Runtime>(app: &AppHandle<R>, list: &Phones, id: &str) -> Result<(), String> {
    list.save(&data_dir(app)?)?;
    let name = &list.get(id).ok_or(NO_DEVICE)?.settings.name;
    app.state::<CuEngines>().forget_files(app, id, name);
    Ok(())
}

async fn share<R: Runtime>(
    app: &AppHandle<R>,
    id: String,
    on: bool,
    dialogs: &dyn Dialogs,
) -> Result<bool, String> {
    if on {
        let Some(_only) = OnlyOne::begin(app) else {
            return Ok(false);
        };
        return change_shared(app, &id, dialogs, Change::TurnOn).await;
    }
    // Looks at no folder, so that it always works.
    alone_in_background(app.clone(), move |app| {
        let mut list = may_change(app, &id)?;
        if let Some(shared) = &mut list.get_mut(&id)?.storage.shared {
            shared.on = false;
        }
        save_shared(app, &list, &id)
    })
    .await?;
    Ok(true)
}

async fn choose_shared<R: Runtime>(
    app: &AppHandle<R>,
    id: String,
    dialogs: &dyn Dialogs,
) -> Result<bool, String> {
    let Some(_only) = OnlyOne::begin(app) else {
        return Ok(false);
    };
    let phone = id.clone();
    alone_in_background(app.clone(), move |app| may_change(app, &phone).map(drop)).await?;
    let picked = answer_of(|answer| dialogs.pick(CHOOSE_SHARED, answer)).await;
    let Some(folder) = picked.flatten() else {
        return Ok(false);
    };
    change_shared(app, &id, dialogs, Change::Folder(folder)).await
}

/// Changes the media folders, whether or not the engine can be started with them: then it is off, and its page says
/// why. It must not go on with a folder that was taken away. `change` says whether there is anything to save.
fn change_media<R: Runtime>(
    app: &AppHandle<R>,
    id: &str,
    change: impl FnOnce(&mut Phones) -> Result<bool, String>,
) -> Result<(), String> {
    let mut list = may_change(app, id)?;
    if !change(&mut list)? {
        return Ok(());
    }
    let is_on = list.get(id).ok_or(NO_DEVICE)?.settings.enabled;
    let engine = app.state::<CuEngines>().engine(id);
    if is_on && !engine.begin_restart() {
        return Err(BUSY.into());
    }
    list.save(&data_dir(app)?).inspect_err(|_| engine.go_on())?;
    if is_on {
        start_phones(app, Some(id));
    }
    Ok(())
}

fn may_add_media(list: &Phones, id: &str) -> Result<(), String> {
    if list.media_consent_version < MEDIA_CONSENT_VERSION {
        return Err(NO_MEDIA_CONSENT.into());
    }
    if list.get(id).ok_or(NO_DEVICE)?.storage.media.len() >= MOST_MEDIA_FOLDERS {
        return Err(TOO_MANY.into());
    }
    Ok(())
}

async fn add_media<R: Runtime>(
    app: &AppHandle<R>,
    id: String,
    dialogs: &dyn Dialogs,
) -> Result<bool, String> {
    let Some(_only) = OnlyOne::begin(app) else {
        return Ok(false);
    };
    let phone = id.clone();
    let may_add = move |app: &AppHandle<R>| {
        let list = may_change(app, &phone)?;
        may_add_media(&list, &phone)?;
        Ok(list)
    };
    let list = alone_in_background(app.clone(), may_add).await?;
    let picked = answer_of(|answer| dialogs.pick(CHOOSE_MEDIA, answer)).await;
    let Some(folder) = picked.flatten() else {
        return Ok(false);
    };
    let (places, picked) = (places(app)?, folder.clone());
    let seen = without_lock(move || look_at_media(&list, &picked, &places)).await?;
    if !wants(dialogs, seen.1, media_text).await {
        return Ok(false);
    }
    let save = move |app: &AppHandle<R>| save_media(app, &id, &folder, &seen);
    alone_in_background(app.clone(), save).await?;
    Ok(true)
}

/// The real path, and the service that keeps it.
fn look_at_media(
    list: &Phones,
    folder: &Path,
    places: &Places,
) -> Result<(PathBuf, Option<Cloud>), String> {
    let folder = check_there(folder, places)?;
    // Those of all phones: no id is empty.
    check_not_shared(&folder, &shared_of_others(&list.folders(), ""))?;
    let cloud = cloud_sign(&folder, places)?;
    Ok((folder, cloud))
}

/// `seen` is what `picked` was when the person was asked.
fn save_media<R: Runtime>(
    app: &AppHandle<R>,
    id: &str,
    picked: &Path,
    seen: &(PathBuf, Option<Cloud>),
) -> Result<(), String> {
    change_media(app, id, |list| {
        may_add_media(list, id)?;
        let now = look_at_media(list, picked, &places(app)?)?;
        if now != *seen {
            return Err(CHANGED.into());
        }
        let media = &mut list.get_mut(id)?.storage.media;
        let is_new = !media.contains(&now.0);
        if is_new {
            media.push(now.0);
        }
        Ok(is_new)
    })
}

/// `folder` is what the page shows at `index`, only to compare: the list may have changed meanwhile.
fn remove_media<R: Runtime>(
    app: &AppHandle<R>,
    id: &str,
    index: usize,
    folder: &str,
) -> Result<(), String> {
    change_media(app, id, |list| {
        let media = &mut list.get_mut(id)?.storage.media;
        let is_it = |at: &PathBuf| at.to_string_lossy() == folder;
        if !media.get(index).is_some_and(is_it) {
            return Err(NOT_LISTED.into());
        }
        media.remove(index);
        Ok(true)
    })
}

/// `open` gets the folder that is stored, with links followed, and only while it may be shared.
fn open_shared<R: Runtime>(
    app: &AppHandle<R>,
    id: &str,
    open: impl FnOnce(&Path) -> bool,
) -> Result<(), String> {
    let list = Phones::load(&data_dir(app)?)?;
    let shared = list.get(id).ok_or(NO_DEVICE)?.storage.shared.as_ref();
    // That another phone has it too does not matter for a look.
    let here = may_share(shared.ok_or(NOT_SHARED)?, &places(app)?, &[])?.here();
    if !here.is_dir() {
        return Err(NOT_MADE.into());
    }
    // With a separator at its end it can only be a folder. Windows could take `Unstuck` for an `Unstuck.exe` beside it.
    open(&here.join("")).then_some(()).ok_or(NOT_OPENED.into())
}

/// Both ways return whether it worked. A Mac could start a folder that is laid out like a program, which files from a
/// phone could do, even when the Finder is asked to open it. So it only shows the folder, selected in the one around it.
fn show_folder(
    is_mac: bool,
    folder: &Path,
    open: impl FnOnce(&Path) -> bool,
    reveal: impl FnOnce(&Path) -> bool,
) -> bool {
    if is_mac {
        reveal(folder)
    } else {
        open(folder)
    }
}

fn copy_now<R: Runtime>(app: &AppHandle<R>, id: &str) -> Result<(), String> {
    let list = Phones::load(&data_dir(app)?)?;
    let phone = list.get(id).ok_or(NO_DEVICE)?;
    if !phone.settings.enabled {
        return Err(SWITCHED_OFF.into());
    }
    if !phone.storage.shared.as_ref().is_some_and(|s| s.on) {
        return Err(NOT_SHARED.into());
    }
    let copied = app.state::<CuEngines>().copy_now(id);
    copied.map_err(|e| match e {
        CopyError::Failed(why) => why,
        CopyError::Because(why) => why.text().into(),
        CopyError::Busy | CopyError::Cancelled => {
            check_idle(app, id).err().unwrap_or(COPYING.into())
        }
    })
}

/// Whether the engine was started again, since other media folders can be used now than those it has read.
async fn check_again<R: Runtime>(app: &AppHandle<R>, id: String) -> Result<bool, String> {
    // Only so that a folder that does not answer is known by then, as before a goal.
    let (at, phone) = (places(app)?, id.clone());
    let _ = without_lock(move || media_changed(&at, &phone)).await;
    alone_in_background(app.clone(), move |app| {
        let list = may_change(app, &id)?;
        let is_on = list.get(&id).ok_or(NO_DEVICE)?.settings.enabled;
        if !is_on || !media_changed(&places(app)?, &id)? {
            return Ok(false);
        }
        if !app.state::<CuEngines>().engine(&id).begin_restart() {
            return Err(BUSY.into());
        }
        start_phones(app, Some(&id));
        Ok(true)
    })
    .await
}

fn has_media_consent(data_dir: &Path) -> Result<bool, String> {
    Ok(Phones::load(data_dir)?.media_consent_version >= MEDIA_CONSENT_VERSION)
}

fn give_media_consent(data_dir: &Path) -> Result<(), String> {
    let list = Phones::load(data_dir)?;
    Phones {
        media_consent_version: MEDIA_CONSENT_VERSION,
        ..list
    }
    .save(data_dir)
}

/// The capabilities say the same. This also holds when one of them is changed by mistake.
fn only_main<R: Runtime>(window: &Window<R>) -> Result<&AppHandle<R>, String> {
    if window.label() == MAIN_WINDOW_LABEL {
        return Ok(window.app_handle());
    }
    Err(ONLY_MAIN.into())
}

/// Turns the shared folder on or off. False when the person did not want it after all.
#[tauri::command]
pub async fn cu_storage_share<R: Runtime>(
    window: Window<R>,
    device: String,
    on: bool,
) -> Result<bool, String> {
    share(only_main(&window)?, device, on, &System(&window)).await
}

/// False when the person closed the window of the system, or one is open already.
#[tauri::command]
pub async fn cu_storage_choose_shared<R: Runtime>(
    window: Window<R>,
    device: String,
) -> Result<bool, String> {
    choose_shared(only_main(&window)?, device, &System(&window)).await
}

/// The name of the shared folder on the phone, which is also its last part here. False when that leads into a cloud
/// service and the person did not want it.
#[tauri::command]
pub async fn cu_storage_phone_folder<R: Runtime>(
    window: Window<R>,
    device: String,
    name: String,
) -> Result<bool, String> {
    let (app, change) = (only_main(&window)?, Change::OnPhone(name));
    change_shared(app, &device, &System(&window), change).await
}

/// False as in `cu_storage_choose_shared`.
#[tauri::command]
pub async fn cu_storage_add_media<R: Runtime>(
    window: Window<R>,
    device: String,
) -> Result<bool, String> {
    add_media(only_main(&window)?, device, &System(&window)).await
}

#[tauri::command]
pub async fn cu_storage_remove_media<R: Runtime>(
    window: Window<R>,
    device: String,
    index: usize,
    folder: String,
) -> Result<(), String> {
    let app = only_main(&window)?.clone();
    alone_in_background(app, move |app| remove_media(app, &device, index, &folder)).await
}

#[tauri::command]
pub async fn cu_storage_open_shared<R: Runtime>(
    window: Window<R>,
    device: String,
) -> Result<(), String> {
    let app = only_main(&window)?.clone();
    let show = |folder: &Path| {
        let open = |at: &Path| tauri_plugin_opener::open_path(at, None::<&str>).is_ok();
        let reveal = |at: &Path| tauri_plugin_opener::reveal_item_in_dir(at).is_ok();
        show_folder(cfg!(target_os = "macos"), folder, open, reveal)
    };
    without_lock(move || open_shared(&app, &device, show)).await
}

/// How it goes is told by `files` events.
#[tauri::command]
pub async fn cu_storage_copy_now<R: Runtime>(
    window: Window<R>,
    device: String,
) -> Result<(), String> {
    let app = only_main(&window)?.clone();
    alone_in_background(app, move |app| copy_now(app, &device)).await
}

/// Looks at missing media folders again. True when the engine is started again with others.
#[tauri::command]
pub async fn cu_storage_check_again<R: Runtime>(
    window: Window<R>,
    device: String,
) -> Result<bool, String> {
    check_again(only_main(&window)?, device).await
}

/// Whether the person has agreed that small versions of photos and videos go to the AI model.
#[tauri::command]
pub async fn cu_storage_media_consent<R: Runtime>(window: Window<R>) -> Result<bool, String> {
    let app = only_main(&window)?.clone();
    alone_in_background(app, |app| has_media_consent(&data_dir(app)?)).await
}

#[tauri::command]
pub async fn cu_storage_give_media_consent<R: Runtime>(window: Window<R>) -> Result<(), String> {
    let app = only_main(&window)?.clone();
    alone_in_background(app, |app| give_media_consent(&data_dir(app)?)).await
}

#[cfg(test)]
mod tests;
