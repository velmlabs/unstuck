//! Which folders of this computer may be shared with a phone. Whatever is in them can be read by every app on the phone
//! that may read its storage, so places where programs keep passwords and keys are refused, and so is what holds such
//! places. Not noticed: a protected folder that the system shows in a second place (a bind mount).

use std::any::Any;
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::net::Ipv6Addr;
use std::ops::Deref;
use std::panic::resume_unwind;
use std::path::{is_separator, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use icu_normalizer::ComposingNormalizerBorrowed;
use serde::{Deserialize, Serialize};

const HOLDS_MORE: &str = "This folder cannot be shared: it holds more than you may want to give away. Choose a folder inside it.";
const KEYS: &str = "This folder cannot be shared: programs keep passwords and keys there.";
const NO_PATH: &str = "This is not the full path of a folder. Choose the folder again.";
const NO_FOLDER: &str = "This folder cannot be opened. Choose another folder.";
const NO_ANSWER: &str = "This folder does not answer. Is its drive or network connected?";
const MOVED: &str = "The shared folder is a link to another place now. Choose the folder again.";
const NETWORK: &str = "This network path leads to a whole drive or back to this computer. Choose the folder where it really is.";
const TWICE: &str =
    "Another phone already uses this folder, or one inside or around it. Choose another folder.";
pub(crate) const IS_MEDIA: &str =
    "This folder is a media folder, or is inside or around one. Choose another folder.";
pub(crate) const IS_SHARED: &str =
    "This folder is a shared folder, or is inside or around one. Choose another folder.";
const PHONE_FOLDER: &str = "The folder on the phone can have plain letters, digits, spaces, - and _ in its name, and at most three levels, such as DCIM/Camera. It cannot be Android or a name that Windows keeps for itself.";
/// In the home folder, with a folder for each phone.
const OFFERED: &str = "Unstuck";
/// Of one name. The systems allow 255, and some of them count other units.
const MOST_BYTES: usize = 100;
/// So many levels below a chosen folder are searched for home folders, as in `Backup/C/Users/me`.
const LEVELS_TO_HOMES: usize = 3;
/// So many folders are listed in that search. What it does not reach is allowed.
const MOST_FOLDERS: usize = 2_000;
/// With more than this in it, a folder that a hidden link leads to counts as one that may hold keys.
const MOST_MEDIA: usize = 2_000;
/// For the looks at one folder.
const PATIENCE: Duration = Duration::from_secs(5);
/// Where a Mac really keeps `/Users` and the rest; the same folders can be reached through both.
const MAC_DATA: [&str; 4] = ["/", "system", "volumes", "data"];

/// What a phone gets of this computer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Storage {
    pub shared: Option<Shared>,
    /// Only read: the agent may choose photos and videos from here.
    pub media: Vec<PathBuf>,
}

/// A folder that is kept the same here and on the phone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shared {
    pub on: bool,
    /// The folder that holds `on_phone`.
    pub parent: PathBuf,
    pub on_phone: String,
}

impl Shared {
    pub fn here(&self) -> PathBuf {
        let mut here = self.parent.clone();
        here.extend(self.on_phone.split('/'));
        here
    }
}

/// Folders that were checked just now, as real paths. Only these are written for the engine.
#[derive(Debug, Default, PartialEq)]
pub struct Checked(Storage);

impl Deref for Checked {
    type Target = Storage;

    fn deref(&self) -> &Storage {
        &self.0
    }
}

#[cfg(test)]
impl From<Storage> for Checked {
    fn from(storage: Storage) -> Self {
        Self(storage)
    }
}

impl Storage {
    /// The shared folder, for the copy; nothing while it is off. `others` are those of the other phones. Not for the main
    /// thread.
    pub fn check_shared(&self, places: &Places, others: &[Shared]) -> Result<Checked, String> {
        let Some(mut shared) = self.shared.clone().filter(|shared| shared.on) else {
            return Ok(Checked::default());
        };
        check_phone_folder(&shared.on_phone)?;
        let places = places.clone();
        let look = in_time(
            &shared.here(),
            &format!("{shared:?}"),
            PATIENCE,
            move || {
                shared.parent = look_there(&shared.parent, &places)?;
                // The engine is told the parent and the name, so what is in between may lead nowhere else.
                let here = shared.here();
                if parts_here(&check_folder(&here, &places)?) != parts_here(&here) {
                    return Err(MOVED.to_string());
                }
                Ok(shared)
            },
        );
        let shared = look.ok_or(NO_ANSWER)??;
        check_not_shared_twice(&shared, others)?;
        Ok(Checked(Storage {
            shared: Some(shared),
            media: Vec::new(),
        }))
    }

    /// The media folders that can be used now. The others are left out, so that one drive that is not connected does not
    /// stop the agent: `check_there` says what is wrong with them. Not for the main thread.
    pub fn usable_media(&self, places: &Places) -> Checked {
        let media = at_once(&self.media, |folder| check_there(folder, places));
        Checked(Storage {
            shared: None,
            media: media.into_iter().flatten().collect(),
        })
    }
}

/// Makes the folder that is offered first, and no other one: a folder that the person chose may be on a drive that is
/// not connected. For the moment when sharing is turned on.
pub fn make_default(shared: &Shared, places: &Places) -> Result<(), String> {
    let (mine, at) = (shared.clone(), places.clone());
    let make = move || {
        if !is_in_offered(&mine, &at) {
            return Ok(());
        }
        check_folder(&mine.here(), &at)?;
        fs::create_dir_all(&mine.parent).map_err(|_| "The shared folder could not be made.".into())
    };
    in_time(&shared.here(), "make", PATIENCE, make).ok_or(NO_ANSWER)?
}

fn is_in_offered(shared: &Shared, places: &Places) -> bool {
    let real = |path: &Path| follow(path).ok().map(|(_, real)| real);
    let around = shared.parent.parent().and_then(real);
    around.is_some() && around == real(&places.home.join(OFFERED))
}

/// Whether the person may choose this, on or off, with its real path. The folder that is offered first may be missing:
/// it is made when sharing is turned on. Not for the main thread.
pub fn may_share(shared: &Shared, places: &Places, others: &[Shared]) -> Result<Shared, String> {
    let (mine, at) = (shared.clone(), places.clone());
    let is_new = move || {
        let is_new = !mine.parent.exists() && is_in_offered(&mine, &at);
        is_new.then(|| check_folder(&mine.here(), &at))
    };
    check_phone_folder(&shared.on_phone)?;
    if let Some(checked) = in_time(&shared.here(), "new", PATIENCE, is_new).ok_or(NO_ANSWER)? {
        checked?;
        check_not_shared_twice(shared, others)?;
        return Ok(shared.clone());
    }
    let storage = Storage {
        shared: Some(Shared {
            on: true,
            ..shared.clone()
        }),
        media: Vec::new(),
    };
    let checked = storage.check_shared(places, others)?.0.shared;
    checked
        .map(|checked| Shared {
            on: shared.on,
            ..checked
        })
        .ok_or_else(|| NO_FOLDER.into())
}

/// `check_folder` for one that has to be there, with a limit for a disk that does not answer.
pub fn check_there(folder: &Path, places: &Places) -> Result<PathBuf, String> {
    let (path, places) = (folder.to_path_buf(), places.clone());
    in_time(folder, "there", PATIENCE, move || {
        look_there(&path, &places)
    })
    .ok_or(NO_ANSWER)?
}

fn look_there(folder: &Path, places: &Places) -> Result<PathBuf, String> {
    match fs::metadata(folder) {
        Err(e) if e.kind() != ErrorKind::PermissionDenied => Err(format!(
            "The folder {} is not there. Is its drive connected?",
            folder.display()
        )),
        _ => check_folder(folder, places),
    }
}

/// A look at a folder that goes on.
struct Look {
    what: String,
    since: Instant,
    /// What it has seen, once it is over. Nothing after a panic.
    seen: Mutex<Option<Box<dyn Any + Send>>>,
}

impl Look {
    fn new(what: &str, since: Instant) -> Arc<Self> {
        Arc::new(Self {
            what: what.into(),
            since,
            seen: Mutex::default(),
        })
    }

    fn seen(&self) -> MutexGuard<'_, Option<Box<dyn Any + Send>>> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

type Looks = BTreeMap<PathBuf, Arc<Look>>;

static LOOKS: Mutex<Looks> = Mutex::new(BTreeMap::new());
static LOOK_ENDED: Condvar = Condvar::new();

fn looks() -> MutexGuard<'static, Looks> {
    LOOKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Looks at a folder in a thread of its own, since nothing ends a look at a disk that does not answer. There is one such
/// thread for each folder at most. Who asks for the same `what` meanwhile gets the same answer; others look after it.
/// `None` when a look takes longer than `limit`: then the folder does not answer.
pub(crate) fn in_time<T: Clone + Send + 'static>(
    folder: &Path,
    what: &str,
    limit: Duration,
    look: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    /// Also after a panic.
    struct Ends(PathBuf, Arc<Look>);
    impl Drop for Ends {
        fn drop(&mut self) {
            looks().remove(&self.0);
            LOOK_ENDED.notify_all();
        }
    }
    let wait = |look: &Arc<Look>, all: MutexGuard<'static, Looks>| {
        let left = (look.since + limit).saturating_duration_since(Instant::now());
        let goes_on = |all: &mut Looks| all.get(folder).is_some_and(|l| Arc::ptr_eq(l, look));
        let waited = LOOK_ENDED.wait_timeout_while(all, left, goes_on);
        let (all, waited) = waited.unwrap_or_else(PoisonError::into_inner);
        (!waited.timed_out()).then_some(all)
    };
    let answer = |look: &Look| look.seen().as_ref()?.downcast_ref::<T>().cloned();

    let mut all = looks();
    while let Some(other) = all.get(folder).cloned() {
        all = wait(&other, all)?;
        if other.what == what {
            return answer(&other);
        }
    }
    let mine = Look::new(what, Instant::now());
    all.insert(folder.into(), Arc::clone(&mine));
    drop(all);
    let ends = Ends(folder.into(), Arc::clone(&mine));
    let thread = thread::Builder::new().spawn(move || {
        let seen = look();
        *ends.1.seen() = Some(Box::new(seen));
    });
    thread.ok()?;
    drop(wait(&mine, looks())?);
    answer(&mine)
}

/// So that several folders that do not answer take no longer than one.
pub fn at_once<T: Sync, U: Send>(items: &[T], work: impl Fn(&T) -> U + Sync) -> Vec<U> {
    let work = &work;
    thread::scope(|scope| {
        let all = items.iter().map(|item| scope.spawn(move || work(item)));
        let all: Vec<_> = all.collect();
        let done = all.into_iter().map(|thread| thread.join());
        done.map(|done| done.unwrap_or_else(|panic| resume_unwind(panic)))
            .collect()
    })
}

/// Folders of this computer that the rules are about.
#[derive(Clone)]
pub struct Places {
    pub home: PathBuf,
    pub app_data: PathBuf,
    /// Where the engines keep what they hide.
    pub state: PathBuf,
}

/// Decides how paths are read and compared. An argument, so that the rules of each are tested on all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum System {
    Linux,
    Mac,
    Windows,
}

const HERE: System = if cfg!(windows) {
    System::Windows
} else if cfg!(target_os = "macos") {
    System::Mac
} else {
    System::Linux
};

/// Gives the real path, links followed. The folder does not have to exist yet: then the nearest one above it that does
/// is followed. For a shared folder this has to be asked about `Shared::here`, and again before each copy, since a
/// folder can become a link later. It lists many folders, so it must not run on the main thread.
pub fn check_folder(folder: &Path, places: &Places) -> Result<PathBuf, String> {
    let text = folder.to_str().ok_or(NO_PATH)?;
    let is_top = folder.parent().is_none();
    let dots = text.split(is_separator).any(|p| p == "." || p == "..");
    if !folder.is_absolute() || dots || (text.ends_with(is_separator) && !is_top) {
        return Err(NO_PATH.into());
    }
    let (exists, real) = follow(folder)?;
    let home = follow(&places.home)?.1;
    let app_data = follow(&places.app_data)?.1;
    // As written too: `~/.ssh` may be a link to a folder with an ordinary name.
    for (folder, home, app_data) in [
        (folder, &places.home, &places.app_data),
        (&real, &home, &app_data),
    ] {
        let [folder, home, app_data] = [folder, home, app_data].map(parts_here);
        let name = std::env::var("COMPUTERNAME").unwrap_or_default();
        if is_bad_share(&folder[0], &name) {
            return Err(NETWORK.into());
        }
        judge(&folder, &home, &app_data, HERE)?;
    }
    let folder = parts_here(&real);
    for target in hidden_targets(&home, HERE)? {
        let names = parts_here(&target);
        let near = folder.starts_with(&names) || names.starts_with(&folder);
        if near && !is_only_media(&target, MOST_MEDIA) {
            return Err(KEYS.into());
        }
    }
    if is_in_other_programs(&real, &home, HERE) {
        return Err(KEYS.into());
    }
    if find_home(&real, MOST_FOLDERS).0 {
        return Err(HOLDS_MORE.into());
    }
    if exists == real && is_mounted_drive(&real) {
        return Err(HOLDS_MORE.into());
    }
    // Fails for files too.
    fs::read_dir(&exists).map_err(|_| NO_FOLDER)?;
    let real = real.to_str().ok_or(NO_PATH)?;
    Ok(plain(real, HERE).into())
}

/// The part of the path that exists, with links followed, and the same with the rest behind it.
fn follow(path: &Path) -> Result<(PathBuf, PathBuf), String> {
    if !path.is_absolute() {
        return Err(NO_FOLDER.into());
    }
    let mut missing = Vec::new();
    let mut above = path;
    loop {
        match fs::symlink_metadata(above) {
            // Fails for a link that leads nowhere.
            Ok(_) => break,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                missing.push(above.file_name().ok_or(NO_FOLDER)?);
                above = above.parent().ok_or(NO_FOLDER)?;
            }
            // It may exist, so nobody knows where it leads.
            Err(_) => return Err(NO_FOLDER.into()),
        }
    }
    let exists = fs::canonicalize(above).map_err(|_| NO_FOLDER)?;
    let mut real = exists.clone();
    real.extend(missing.iter().rev());
    Ok((exists, real))
}

/// Where the links lead that are hidden in the home folder or in a folder of programs there, or one level inside those:
/// `~/.ssh` may be kept in `~/dotfiles/ssh`. What cannot be read is left out, and so are links to the home folder or
/// above it, which say nothing about the folders in it.
fn hidden_targets(home: &Path, system: System) -> Result<Vec<PathBuf>, String> {
    let mut targets = Vec::new();
    // Nothing if it is no link.
    let target = |entry: &fs::DirEntry| {
        let is_link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
        is_link.then(|| fs::canonicalize(entry.path()).ok())?
    };
    let leads_up = |target: &Option<PathBuf>| target.as_ref().is_some_and(|t| home.starts_with(t));
    for entry in fs::read_dir(home).map_err(|_| NO_FOLDER)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with('.') && !is_for_programs(&name, system) {
            continue;
        }
        let own = target(&entry);
        if leads_up(&own) {
            continue;
        }
        let inside = fs::read_dir(entry.path()).into_iter().flatten().flatten();
        let inside = inside.map(|entry| target(&entry));
        targets.extend(inside.filter(|target| !leads_up(target)).flatten());
        targets.extend(own);
    }
    Ok(targets)
}

/// The folder of programs in any home folder, such as one of another person or on a disk from another computer.
fn is_of_programs(folder: &Path) -> bool {
    let name = folder.file_name().unwrap_or_default();
    [("AppData", "Roaming"), ("Library", "Keychains")]
        .iter()
        .any(|(programs, inside)| {
            name.eq_ignore_ascii_case(programs) && folder.join(inside).is_dir()
        })
}

/// In such a folder, but not only in this person's own: `judge` knows which parts of that are fine.
fn is_in_other_programs(folder: &Path, home: &Path, system: System) -> bool {
    let is_own = |path: &Path| {
        let name = path.file_name().unwrap_or_default();
        path.parent() == Some(home) && is_for_programs(&name.to_string_lossy(), system)
    };
    // What is above the home folder says nothing about the folders in it.
    let in_home = folder.starts_with(home);
    let below_home = |path: &&Path| !in_home || *path != home;
    let mut around = folder.ancestors().take_while(below_home);
    around.any(|path| !is_own(path) && is_of_programs(path))
}

/// Whether a home folder is in this one, or is this one, and how many folders were listed to know it, at most `most`.
/// Goes level by level. The engine copies neither through links nor hidden folders, so both are left out.
fn find_home(folder: &Path, most: usize) -> (bool, usize) {
    let mut listed = 0;
    let mut level = vec![folder.to_path_buf()];
    for _ in 0..=LEVELS_TO_HOMES {
        let mut next = Vec::new();
        for folder in level {
            if listed == most {
                return (false, listed);
            }
            listed += 1;
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if is_of_programs(&path) {
                    return (true, listed);
                }
                let hidden = entry.file_name().to_string_lossy().starts_with('.');
                let is_folder = || entry.file_type().is_ok_and(|kind| kind.is_dir());
                if next.len() < most && !hidden && is_folder() {
                    next.push(path);
                }
            }
        }
        level = next;
    }
    (false, listed)
}

/// A picture, video or sound file, or a folder with nothing but those and at most `most` entries. Many desktops have
/// such links, as `~/.face` to a picture of the person.
fn is_only_media(target: &Path, most: usize) -> bool {
    if target.is_file() {
        return is_media(target);
    }
    let Ok(entries) = fs::read_dir(target) else {
        return false;
    };
    let mut any = false;
    for (number, entry) in entries.enumerate() {
        let Ok(entry) = entry else { return false };
        // Not true for a link either.
        let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
        if number == most || !is_file {
            return false;
        }
        // The systems put these there themselves.
        let name = entry.file_name();
        let of_system = [".DS_Store", "Thumbs.db", "desktop.ini"];
        if of_system.iter().any(|own| name.eq_ignore_ascii_case(own)) {
            continue;
        }
        if !is_media(&entry.path()) {
            return false;
        }
        any = true;
    }
    any
}

fn is_media(file: &Path) -> bool {
    let endings = [
        "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "avif", "bmp", "tif", "tiff", "svg",
        "jxl", "dng", "mp4", "m4v", "mov", "mkv", "webm", "avi", "3gp", "mp3", "m4a", "aac", "wav",
        "flac", "ogg", "oga", "opus",
    ];
    let ending = file.extension().unwrap_or_default();
    endings
        .iter()
        .any(|known| ending.eq_ignore_ascii_case(known))
}

#[cfg(unix)]
fn is_mounted_drive(folder: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let drive = |path: &Path| fs::metadata(path).ok().map(|m| m.dev());
    folder
        .parent()
        .is_some_and(|above| drive(folder) != drive(above))
}

/// There, drives have letters, which `judge` knows.
#[cfg(not(unix))]
fn is_mounted_drive(_: &Path) -> bool {
    false
}

/// The rules, on paths from `parts`.
fn judge(
    folder: &[String],
    home: &[String],
    app_data: &[String],
    system: System,
) -> Result<(), String> {
    if system == System::Windows && folder.iter().skip(1).any(|name| !works_on_windows(name)) {
        return Err(NO_PATH.into());
    }
    let in_home = folder.strip_prefix(home);
    let below = in_home.unwrap_or(folder);
    let hidden = below.iter().any(|name| name.starts_with('.'));
    let of_programs = in_home
        .and_then(|names| names.first())
        .is_some_and(|name| is_for_programs(name, system))
        && !is_in_cloud_drive(below, system);
    // The home folder of root, for one, is in such a folder itself.
    let of_system =
        is_of_system(folder, system) && !(in_home.is_some() && is_of_system(home, system));
    // Other programs keep theirs next to the app's, wherever that was moved to.
    let around = &app_data[..app_data.len() - 1];
    let next_to_app = !home.starts_with(around) && folder.starts_with(around);
    if hidden || of_programs || of_system || next_to_app || folder.starts_with(app_data) {
        return Err(KEYS.into());
    }
    if folder.len() <= 1 || home.starts_with(folder) {
        return Err(HOLDS_MORE.into());
    }
    // After the home folder, which holds the app's data on most computers but has more to it than that.
    if app_data.starts_with(folder) {
        return Err(KEYS.into());
    }
    Ok(())
}

/// A Mac keeps cloud drives in the Library. Only what is inside one is fine, not the drive itself. `names` are those
/// below the home folder.
fn is_in_cloud_drive(names: &[String], system: System) -> bool {
    let at = |level: usize| names.get(level).map_or("", String::as_str);
    let is_drive = matches!(
        (at(0), at(1), at(2)),
        ("library", "mobile documents", "com~apple~clouddocs") | ("library", "cloudstorage", _)
    );
    system == System::Mac && names.len() > 3 && is_drive
}

/// As it is written when it cannot be opened now. `None` when it does not answer.
fn real_in_time(path: &Path) -> Option<PathBuf> {
    let folder = path.to_path_buf();
    let look = in_time(path, "follow", PATIENCE, move || follow(&folder))?;
    Some(look.map_or(path.into(), |(_, real)| real))
}

fn real(path: &Path) -> PathBuf {
    real_in_time(path).unwrap_or(path.into())
}

/// Which folder this is now, only to compare: also for one that is made in between. A Mac may write a name in another
/// way than it was made with.
pub fn identity(folder: &Path) -> Result<Vec<String>, String> {
    let names = parts_here(&real_in_time(folder).ok_or(NO_ANSWER)?);
    if HERE != System::Mac {
        return Ok(names);
    }
    let nfc = ComposingNormalizerBorrowed::new_nfc();
    let same = |name: &String| nfc.normalize(name).into_owned();
    Ok(names.iter().map(same).collect())
}

/// A service that keeps a folder in step with its servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cloud {
    pub name: &'static str,
    /// The sign for it is one that Apple does not document.
    pub maybe: bool,
}

/// Before a folder is used. One that does not answer is an error, since it may be in the cloud.
pub fn cloud_sign(folder: &Path, places: &Places) -> Result<Option<Cloud>, String> {
    let real = |path| real_in_time(path).ok_or(NO_ANSWER);
    Ok(cloud_at(&real(folder)?, &real(&places.home)?))
}

/// A guess: a folder with a name of its own is not noticed. On real paths.
fn cloud_at(folder: &Path, home: &Path) -> Option<Cloud> {
    let folder = parts_here(folder);
    let cloud = |maybe| move |name| Cloud { name, maybe };
    cloud_name(&folder, &parts_here(home), HERE)
        .map(cloud(false))
        .or_else(|| cloud_by_attribute(&folder, home, HERE, attribute).map(cloud(true)))
}

/// The name to show for such a folder, also while it does not answer.
pub fn cloud_of(folder: &Path, places: &Places) -> Option<Cloud> {
    cloud_at(&real(folder), &real(&places.home))
}

/// Never the name of the account, which is part of some of the folders' names. On paths from `parts`.
fn cloud_name(folder: &[String], home: &[String], system: System) -> Option<&'static str> {
    let in_home = folder.strip_prefix(home);
    let names = in_home.unwrap_or_default();
    let at = |level: usize| names.get(level).map_or("", String::as_str);
    if system == System::Mac && at(0) == "library" {
        return match at(1) {
            "mobile documents" => Some("iCloud Drive"),
            "cloudstorage" => Some(match at(2).split('-').next() {
                Some("dropbox") => "Dropbox",
                Some("onedrive") => "OneDrive",
                Some("googledrive") => "Google Drive",
                _ => "a cloud service",
            }),
            _ => None,
        };
    }
    // What is above the home folder says nothing, such as the name of the person. Elsewhere the first part can be a
    // server with the name of what it shares.
    let (share, names) = match in_home {
        Some(names) => (None, names),
        None => (folder[0].rsplit('\\').next(), &folder[1..]),
    };
    let mut names = share.into_iter().chain(names.iter().map(String::as_str));
    names.find_map(|name| match without_capitals(name).as_str() {
        "dropbox" => Some("Dropbox"),
        "google drive" => Some("Google Drive"),
        "iclouddrive" => Some("iCloud Drive"),
        "onedrive" => Some("OneDrive"),
        name if name.starts_with("onedrive - ") => Some("OneDrive"),
        name if name.starts_with("dropbox (") && name.ends_with(')') => Some("Dropbox"),
        _ => None,
    })
}

/// A Mac can keep Desktop and Documents in iCloud while they stay where they are. As far as is known it then marks both:
/// up to macOS 14 with the first attribute, later with the second, which names the service. Apple documents neither.
fn cloud_by_attribute(
    folder: &[String],
    home: &Path,
    system: System,
    read: impl Fn(&Path, &str) -> Option<Vec<u8>>,
) -> Option<&'static str> {
    let names = folder.strip_prefix(&*parts(&home.to_string_lossy(), system))?;
    let marked = match names.first()?.as_str() {
        "desktop" => home.join("Desktop"),
        "documents" => home.join("Documents"),
        _ => return None,
    };
    if system != System::Mac {
        return None;
    }
    if read(&marked, "com.apple.icloud.desktop").is_some() {
        return Some("iCloud Drive");
    }
    let service = read(&marked, "com.apple.file-provider-domain-id")?;
    if service.starts_with(b"com.apple.CloudDocs.") {
        return Some("iCloud Drive");
    }
    Some("a cloud service")
}

#[cfg(target_os = "macos")]
fn attribute(folder: &Path, name: &str) -> Option<Vec<u8>> {
    xattr::get(folder, name).ok()?
}

#[cfg(not(target_os = "macos"))]
fn attribute(_: &Path, _: &str) -> Option<Vec<u8>> {
    None
}

/// Names in the home folder. Flatpak's `.var` is hidden, so it needs no name here.
fn is_for_programs(name: &str, system: System) -> bool {
    match system {
        System::Linux => name == "snap",
        System::Mac => name.eq_ignore_ascii_case("Library"),
        System::Windows => name.eq_ignore_ascii_case("AppData"),
    }
}

/// Folders that belong to the system or to programs for everybody, on paths from `parts`.
fn is_of_system(folder: &[String], system: System) -> bool {
    let at = |level: usize| folder.get(level).map_or("", String::as_str);
    let top = at(1);
    match system {
        System::Linux => {
            // Drives, and the home folders and drives of systems such as Fedora Silverblue.
            let other = matches!(
                (top, at(2)),
                ("run", "media") | ("var", "home") | ("var", "mnt")
            );
            let names = [
                "etc", "proc", "sys", "dev", "boot", "root", "usr", "bin", "sbin", "lib", "lib32",
                "lib64", "libx32", "var", "run", "opt",
            ];
            names.contains(&top) && !other
        }
        System::Mac => {
            // `/private/var/folders/ab/xyz/T` is the temporary folder of a person; next to it are caches.
            let temporary = at(2) == "tmp" || (at(2), at(3), at(6)) == ("var", "folders", "t");
            let names = [
                "etc",
                "system",
                "library",
                "usr",
                "bin",
                "sbin",
                "opt",
                "applications",
            ];
            names.contains(&top) || (top == "private" && !temporary)
        }
        System::Windows => [
            "windows",
            "programdata",
            "program files",
            "program files (x86)",
            "$recycle.bin",
            "system volume information",
        ]
        .contains(&top),
    }
}

/// A network path of Windows to a whole drive (`C$`), or to this computer, where the rules would not know the folders
/// again. `drive` is from `parts`.
fn is_bad_share(drive: &str, this_computer: &str) -> bool {
    let Some((host, share)) = drive.strip_prefix(r"\\").and_then(|d| d.split_once('\\')) else {
        return false;
    };
    let whole_drive = share == "admin$" || (share.len() == 2 && share.ends_with('$'));
    // `localhost@8080` is a folder on a web server.
    let host = host.split('@').next().unwrap_or_default();
    // Windows has no `:` in paths, so `::1` is written `--1.ipv6-literal.net`.
    let address = host.trim_end_matches(".ipv6-literal.net").replace('-', ":");
    let loops = address.parse().is_ok_and(|ip: Ipv6Addr| ip.is_loopback());
    let name = host.split('.').next().unwrap_or_default();
    let this = without_capitals(this_computer);
    // The system's own variable has only the first 15 letters.
    let is_this =
        !this.is_empty() && (name == this || (this.len() == 15 && name.starts_with(&this)));
    whole_drive || loops || is_this || name == "localhost" || host.starts_with("127.")
}

fn parts_here(path: &Path) -> Vec<String> {
    parts(&path.to_string_lossy(), HERE)
}

/// The drive (or `/`) and the names after it, without capitals where the system ignores them.
fn parts(path: &str, system: System) -> Vec<String> {
    let path = plain(path, system);
    let slash = |c| c == '/' || (c == '\\' && system == System::Windows);
    let mut names = path.split(slash).filter(|name| !name.is_empty());
    let drive = if system != System::Windows {
        "/".to_string()
    } else if path.starts_with(r"\\") {
        let mut next = || names.next().unwrap_or_default();
        format!(r"\\{}\{}", next(), next())
    } else {
        names.next().unwrap_or_default().to_string()
    };
    let all = std::iter::once(drive).chain(names.map(String::from));
    if system == System::Linux {
        return all.collect();
    }
    let mut all: Vec<_> = all.map(|name| without_capitals(&name)).collect();
    if system == System::Mac
        && all.len() >= MAC_DATA.len()
        && all.iter().zip(MAC_DATA).all(|(a, b)| a == b)
    {
        all.drain(1..MAC_DATA.len());
    }
    all
}

/// Through the capitals, so that `ß` and `ss` are the same, as they are for a Mac.
fn without_capitals(name: &str) -> String {
    let capitals = name.chars().flat_map(char::to_uppercase);
    capitals.flat_map(char::to_lowercase).collect()
}

/// Real paths of Windows start with `\\?\`. The engine puts `/` between names, which does not work after that.
fn plain(path: &str, system: System) -> String {
    match path.strip_prefix(r"\\?\") {
        Some(rest) if system == System::Windows => match rest.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => rest.to_string(),
        },
        _ => path.to_string(),
    }
}

/// With another name Windows opens something else than what the name says.
fn works_on_windows(name: &str) -> bool {
    !name.ends_with(['.', ' ']) && !name.contains(':') && !is_reserved(name)
}

/// Names of devices in Windows, also with an ending.
fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default();
    let stem = stem.trim_end().to_ascii_uppercase();
    let numbered = |rest: &str| {
        let mut rest = rest.chars();
        let number = rest.next().is_some_and(|c| "0123456789¹²³".contains(c));
        number && rest.next().is_none()
    };
    let port = stem.strip_prefix("COM").or(stem.strip_prefix("LPT"));
    ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || port.is_some_and(numbered)
}

/// It is also the last part of the folder here, so the name has to work on every system.
pub fn check_phone_folder(name: &str) -> Result<(), String> {
    let levels: Vec<_> = name.split('/').collect();
    let works = |level: &&str| {
        let plain = |c: char| c.is_ascii_alphanumeric() || " -_".contains(c);
        let length = 1..=MOST_BYTES;
        length.contains(&level.len())
            && level.chars().all(plain)
            && level.trim() == *level
            && !is_reserved(level)
    };
    let android = levels[0].eq_ignore_ascii_case("Android");
    if levels.len() > 3 || android || !levels.iter().all(works) {
        return Err(PHONE_FOLDER.into());
    }
    Ok(())
}

/// Others count while they are off too: they may be turned on again.
pub fn check_not_shared_twice(mine: &Shared, others: &[Shared]) -> Result<(), String> {
    check_apart(&mine.here(), &paths(others), TWICE)
}

/// What comes from a phone is not meant for the AI model, and photos for a goal are not meant for the phone.
pub fn check_not_media(mine: &Shared, media: &[PathBuf]) -> Result<(), String> {
    check_apart(&mine.here(), media, IS_MEDIA)
}

/// The other way round.
pub fn check_not_shared(media: &Path, shared: &[Shared]) -> Result<(), String> {
    check_apart(media, &paths(shared), IS_SHARED)
}

fn paths(shared: &[Shared]) -> Vec<PathBuf> {
    shared.iter().map(Shared::here).collect()
}

/// Capitals never make a difference here, since a disk may ignore them on every system. Nor does it make one whether `é` is
/// written as one character or as two.
fn check_apart(mine: &Path, others: &[PathBuf], why: &str) -> Result<(), String> {
    let names = |path: &Path| -> Vec<_> {
        let nfc = ComposingNormalizerBorrowed::new_nfc();
        let same = |name: &String| nfc.normalize(&without_capitals(name)).into_owned();
        parts_here(path).iter().map(same).collect()
    };
    let here = mine.to_path_buf();
    let look = in_time(mine, "follow", PATIENCE, move || follow(&here));
    let mine = names(&look.ok_or(NO_ANSWER)??.1);
    for other in at_once(others, |other| real(other)) {
        let other = names(&other);
        if mine.starts_with(&other) || other.starts_with(&mine) {
            return Err(why.into());
        }
    }
    Ok(())
}

/// What a phone is offered first. Whether it is free is for `check_not_shared_twice` to say.
pub fn default_shared(home: &Path, device_name: &str) -> Shared {
    let odd = |c: char| c.is_control() || "<>:\"/\\|?*".contains(c);
    let space = |c: char| c == '.' || c.is_whitespace();
    let name = device_name.replace(odd, "-");
    let name = name.trim_matches(space);
    let name = name[..name.floor_char_boundary(MOST_BYTES)].trim_end_matches(space);
    let name = match name {
        "" => "Phone".to_string(),
        name if is_reserved(name) => format!("Phone {name}"),
        name => name.to_string(),
    };
    Shared {
        on: false,
        parent: home.join(OFFERED).join(name),
        on_phone: "Unstuck".into(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
    use std::sync::mpsc::{channel, Sender};

    /// A folder on a disk that does not answer, until this is dropped.
    pub struct Hanging(PathBuf);

    impl Hanging {
        pub fn new(folder: &Path) -> Self {
            let long_ago = Instant::now() - PATIENCE;
            looks().insert(folder.into(), Look::new("", long_ago));
            Self(folder.into())
        }

        /// One that takes its time, but not too long yet.
        pub fn slow(folder: &Path) -> Self {
            looks().insert(folder.into(), Look::new("", Instant::now()));
            Self(folder.into())
        }

        /// Whether somebody waits for it.
        pub fn is_asked(&self) -> bool {
            looks()
                .get(&self.0)
                .is_some_and(|look| Arc::strong_count(look) > 1)
        }
    }

    impl Drop for Hanging {
        fn drop(&mut self) {
            looks().remove(&self.0);
            LOOK_ENDED.notify_all();
        }
    }

    #[test]
    fn a_folder_that_does_not_answer_is_asked_once_until_it_does() {
        let (folder, other) = (Path::new("/dead/disk"), Path::new("/dead/other"));
        let short = Duration::from_millis(50);
        let (answer, wait) = channel::<()>();
        let (tell, ended) = channel::<()>();
        let hangs = move || {
            let _ = wait.recv_timeout(Duration::from_secs(3));
            // Dropped once the look is over.
            tell
        };
        assert!(in_time(folder, "", short, hangs).is_none());
        // No second thread for it, and no more waiting.
        let again = || panic!("asked again");
        assert_eq!(in_time(folder, "", short, again), None::<()>);
        assert_eq!(in_time(other, "", PATIENCE, || 1), Some(1));
        drop(answer);
        assert!(ended.recv().is_err());
        assert_eq!(in_time(folder, "", PATIENCE, || 2), Some(2));
    }

    /// The first look of these goes on until the test says so.
    fn while_one_looks(folder: &Path, others: impl FnOnce(Sender<()>)) {
        let (go_on, wait) = channel::<()>();
        let (begun, has_begun) = channel();
        std::thread::scope(|scope| {
            let first = scope.spawn(move || {
                let look = move || {
                    begun.send(()).unwrap();
                    wait.recv_timeout(PATIENCE).map_or(0u32, |()| 1)
                };
                in_time(folder, "same", PATIENCE * 2, look)
            });
            has_begun.recv_timeout(PATIENCE).unwrap();
            others(go_on);
            assert_eq!(first.join().unwrap(), Some(1));
        });
    }

    #[test]
    fn who_asks_the_same_about_a_folder_gets_the_same_answer() {
        let folder = Path::new("/busy/disk");
        while_one_looks(folder, |go_on| {
            let ask = |what: &'static str| {
                let own = Arc::new(AtomicU32::new(0));
                let looks = Arc::clone(&own);
                let look = move || looks.fetch_add(1, SeqCst) + 2;
                let asked = std::thread::spawn(move || in_time(folder, what, PATIENCE * 2, look));
                (asked, own)
            };
            let asked = [ask("same"), ask("same"), ask("other")];
            // They wait for it by then.
            let waits = || {
                looks()
                    .get(folder)
                    .is_some_and(|look| Arc::strong_count(look) == 6)
            };
            crate::test_app::until("all of them ask", waits);
            go_on.send(()).unwrap();
            let seen = asked.map(|(asked, own)| (asked.join().unwrap(), own.load(SeqCst)));
            assert_eq!(seen, [(Some(1), 0), (Some(1), 0), (Some(2), 1)]);
        });
        // One that panics leaves nothing behind.
        assert_eq!(
            in_time(folder, "", PATIENCE, || panic!("made up")),
            None::<()>
        );
        assert_eq!(in_time(folder, "", PATIENCE, || 3), Some(3));
    }

    /// A slow disk is not a dead one.
    #[test]
    fn another_look_at_a_folder_has_its_whole_time() {
        let (folder, limit) = (Path::new("/slow/disk"), Duration::from_secs(2));
        let part = limit * 3 / 5;
        while_one_looks(folder, |go_on| {
            let (_never, wait) = channel::<()>();
            let look = move || wait.recv_timeout(part).is_err();
            let asked = std::thread::spawn(move || in_time(folder, "other", limit, look));
            std::thread::sleep(part);
            go_on.send(()).unwrap();
            assert_eq!(asked.join().unwrap(), Some(true));
        });
    }

    #[test]
    fn a_folder_that_does_not_answer_is_not_used() {
        let computer = Computer::new("dead");
        let make = |path: &str| {
            let folder = computer.places.home.join(path);
            fs::create_dir_all(&folder).unwrap();
            folder
        };
        let (good, dead) = (make("Pictures"), make("Dropbox/Photos"));
        let share = |parent: &Path| Shared {
            on: true,
            parent: parent.into(),
            on_phone: "Unstuck".into(),
        };
        let mine = Storage {
            shared: Some(share(&good)),
            media: vec![dead.clone(), good.clone()],
        };
        let other = share(&dead);
        let _hanging = [&dead, &other.here()].map(|folder| Hanging::new(folder));
        let places = &computer.places;
        assert_eq!(check_there(&dead, places), Err(NO_ANSWER.into()));
        assert_eq!(mine.usable_media(places).media, [good]);
        // By its name, without a look.
        assert_eq!(
            cloud_of(&dead, places).map(|cloud| cloud.name),
            Some("Dropbox")
        );
        // That of another phone does not matter for this one.
        assert!(mine
            .check_shared(places, std::slice::from_ref(&other))
            .is_ok());
        let theirs = Storage {
            shared: Some(other),
            media: vec![],
        };
        assert_eq!(theirs.check_shared(places, &[]), Err(NO_ANSWER.into()));
    }

    /// A home folder, the app's data and a second drive, in a folder that goes away with the test.
    struct Computer {
        root: PathBuf,
        places: Places,
    }

    impl Computer {
        fn new(name: &str) -> Self {
            // The temporary folder of Windows is in AppData, which is refused.
            let temp = if cfg!(windows) {
                Path::new(env!("CARGO_MANIFEST_DIR")).join("target")
            } else {
                std::env::temp_dir()
            };
            let dir = temp.join(format!("storage {name} é {}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let root = fs::canonicalize(dir).unwrap();
            let root = PathBuf::from(plain(root.to_str().unwrap(), HERE));
            let places = Places {
                home: root.join("people/me"),
                app_data: root.join("programs/unstuck/data"),
                state: root
                    .join("programs/unstuck/data")
                    .join("computer-use-state"),
            };
            fs::create_dir_all(&places.home).unwrap();
            fs::create_dir_all(&places.app_data).unwrap();
            Self { root, places }
        }

        /// Makes the folder, in the home folder.
        fn home(&self, path: &str) -> PathBuf {
            let folder = self.places.home.join(path);
            fs::create_dir_all(&folder).unwrap();
            folder
        }

        /// Makes the folder, outside the home folder.
        fn outside(&self, path: &str) -> PathBuf {
            let folder = self.root.join(path);
            fs::create_dir_all(&folder).unwrap();
            folder
        }

        fn check(&self, folder: impl AsRef<Path>) -> Result<PathBuf, String> {
            check_folder(folder.as_ref(), &self.places)
        }
    }

    impl Drop for Computer {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn refused(message: &str) -> Result<PathBuf, String> {
        Err(message.to_string())
    }

    fn judged(folder: &str, home: &str, app_data: &str, system: System) -> Result<(), String> {
        let [folder, home, app_data] = [folder, home, app_data].map(|path| parts(path, system));
        judge(&folder, &home, &app_data, system)
    }

    fn on_windows(folder: &str) -> Result<(), String> {
        let app_data = r"C:\Users\Me\AppData\Roaming\sh.unstuck";
        judged(folder, r"C:\Users\Me", app_data, System::Windows)
    }

    fn on_a_mac(folder: &str) -> Result<(), String> {
        let app_data = "/Users/me/Library/Application Support/sh.unstuck";
        judged(folder, "/Users/me", app_data, System::Mac)
    }

    fn shared(parent: &Path, on_phone: &str) -> Shared {
        Shared {
            on: true,
            parent: parent.to_path_buf(),
            on_phone: on_phone.into(),
        }
    }

    #[test]
    fn the_messages_are_these() {
        assert_eq!(HOLDS_MORE, "This folder cannot be shared: it holds more than you may want to give away. Choose a folder inside it.");
        assert_eq!(
            KEYS,
            "This folder cannot be shared: programs keep passwords and keys there."
        );
    }

    #[test]
    fn folders_that_hold_too_much_are_refused() {
        let computer = Computer::new("much");
        let top = computer.root.ancestors().last().unwrap();
        for folder in [
            top,
            &computer.root,
            &computer.root.join("people"),
            &computer.places.home,
        ] {
            assert_eq!(computer.check(folder), refused(HOLDS_MORE), "{folder:?}");
        }
    }

    #[test]
    fn folders_where_programs_keep_keys_are_refused() {
        let computer = Computer::new("keys");
        let data = &computer.places.app_data;
        fs::create_dir_all(data.join("runs/1")).unwrap();
        for folder in [
            data.clone(),
            data.join("runs/1"),
            data.join("not made yet"),
            computer.root.join("programs/unstuck"),
            computer.root.join("programs"),
            computer.home(".ssh"),
            computer.home(".config/thing/pictures"),
            computer.home("work/.git/x"),
            computer.places.home.join(".new/inside"),
            computer.places.home.join("new/.inside"),
            computer.outside("drive/.hidden/x"),
            computer.outside("programs/unstuck/of another program"),
        ] {
            assert_eq!(computer.check(&folder), refused(KEYS), "{folder:?}");
        }
    }

    #[test]
    fn ordinary_folders_are_fine() {
        let computer = Computer::new("fine");
        let other = computer.root.join("drive/Photos");
        fs::create_dir_all(&other).unwrap();
        for folder in [
            computer.home("Pictures/Products"),
            other,
            // Windows has no `"` in names.
            computer.home(if cfg!(windows) {
                "My best pictures, it's"
            } else {
                "My \"best\" pictures, it's"
            }),
            computer.home("日本/写真"),
            computer.home("version 1.2..3"),
            computer.places.home.join("Unstuck/Pixel 7/Unstuck"),
        ] {
            assert_eq!(computer.check(&folder), Ok(folder.clone()));
        }
        assert!(
            !computer.places.home.join("Unstuck").exists(),
            "a check makes no folder"
        );
    }

    /// What is hidden above the home folder says nothing about the folders in it.
    #[test]
    fn a_hidden_folder_above_home_does_not_matter() {
        let computer = Computer::new("above");
        let home = computer.root.join(".people/me");
        let pictures = home.join("Pictures");
        fs::create_dir_all(&pictures).unwrap();
        let places = Places {
            home,
            app_data: computer.places.app_data.clone(),
            state: computer.places.app_data.join("computer-use-state"),
        };
        assert_eq!(check_folder(&pictures, &places), Ok(pictures));
    }

    #[test]
    fn paths_that_are_no_plain_folder_are_refused() {
        let computer = Computer::new("odd");
        let pictures = computer.home("Pictures");
        let file = pictures.join("cat.jpg");
        fs::write(&file, "cat").unwrap();
        let text = pictures.to_str().unwrap();
        for path in [
            String::new(),
            "Pictures".into(),
            "./Pictures".into(),
            "~/Pictures".into(),
            format!("{text}/"),
            format!("{text}/."),
            format!("{text}/../Pictures"),
            format!("{text}/nothing/../x"),
        ] {
            assert_eq!(computer.check(&path), refused(NO_PATH), "{path}");
        }
        for path in [file.clone(), file.join("inside"), pictures.join("a\0b")] {
            assert_eq!(computer.check(&path), refused(NO_FOLDER));
        }
    }

    #[test]
    fn nothing_is_shared_when_the_places_are_not_known() {
        let computer = Computer::new("unknown");
        let pictures = computer.home("Pictures");
        for home in ["", "me"] {
            let places = Places {
                home: home.into(),
                app_data: computer.places.app_data.clone(),
                state: computer.places.app_data.join("computer-use-state"),
            };
            assert_eq!(check_folder(&pictures, &places), refused(NO_FOLDER));
            let places = Places {
                home: computer.places.home.clone(),
                app_data: home.into(),
                state: Path::new(home).join("computer-use-state"),
            };
            assert_eq!(check_folder(&pictures, &places), refused(NO_FOLDER));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_hidden_folder_is_refused() {
        use std::os::unix::fs::symlink;
        let computer = Computer::new("links");
        let (ssh, home) = (computer.home(".ssh/more"), &computer.places.home);
        let link = home.join("Pictures");
        symlink(home.join(".ssh"), &link).unwrap();
        assert_eq!(computer.check(&link), refused(KEYS));
        assert_eq!(computer.check(link.join("more")), refused(KEYS));
        assert_eq!(computer.check(link.join("not made yet")), refused(KEYS));
        // From another drive, and through two links.
        let far = computer.root.join("far");
        symlink(&link, &far).unwrap();
        assert_eq!(computer.check(&far), refused(KEYS));
        assert!(ssh.exists());

        for (target, message) in [
            (home.clone(), HOLDS_MORE),
            (PathBuf::from("/"), HOLDS_MORE),
            (computer.places.app_data.clone(), KEYS),
        ] {
            fs::remove_file(&link).unwrap();
            symlink(&target, &link).unwrap();
            assert_eq!(computer.check(&link), refused(message), "{target:?}");
        }
    }

    /// `~/.ssh` that is kept elsewhere holds keys all the same.
    #[cfg(unix)]
    #[test]
    fn a_hidden_link_to_an_ordinary_folder_is_refused() {
        let computer = Computer::new("hidden link");
        let kept = computer.root.join("drive/ssh");
        fs::create_dir_all(&kept).unwrap();
        let link = computer.places.home.join(".ssh");
        std::os::unix::fs::symlink(kept, &link).unwrap();
        assert_eq!(computer.check(link), refused(KEYS));
    }

    /// Not the same as a folder that does not exist yet.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_looked_up_is_refused() {
        let computer = Computer::new("look up");
        let folder = computer.places.home.join("x".repeat(5000));
        assert_eq!(computer.check(folder), refused(NO_FOLDER));
    }

    #[cfg(unix)]
    #[test]
    fn links_are_followed_and_broken_ones_refused() {
        use std::os::unix::fs::symlink;
        let computer = Computer::new("follow");
        let photos = computer.root.join("drive/Photos");
        fs::create_dir_all(&photos).unwrap();
        let link = computer.places.home.join("Photos");
        symlink(&photos, &link).unwrap();
        assert_eq!(computer.check(&link), Ok(photos.clone()));
        assert_eq!(computer.check(link.join("new")), Ok(photos.join("new")));

        fs::remove_dir(&photos).unwrap();
        assert_eq!(computer.check(&link), refused(NO_FOLDER));
        assert_eq!(computer.check(link.join("new")), refused(NO_FOLDER));
        let round = computer.places.home.join("round");
        symlink(&round, &round).unwrap();
        assert_eq!(computer.check(round), refused(NO_FOLDER));
    }

    /// The home folder is often behind a link itself (`/home` to `/var/home`).
    #[cfg(unix)]
    #[test]
    fn places_behind_links_are_protected_too() {
        let computer = Computer::new("places");
        let ssh = computer.home(".ssh");
        let link = computer.root.join("link");
        std::os::unix::fs::symlink(&computer.root, &link).unwrap();
        let places = Places {
            // A home folder from the system may end with a separator.
            home: link.join("people/me/"),
            app_data: link.join("programs/unstuck/data"),
            state: link
                .join("programs/unstuck/data")
                .join("computer-use-state"),
        };
        for (folder, message) in [
            (ssh, KEYS),
            (link.join("people/me/.ssh"), KEYS),
            (computer.places.app_data.clone(), KEYS),
            (computer.places.home.clone(), HOLDS_MORE),
        ] {
            assert_eq!(check_folder(&folder, &places), refused(message));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_whole_drive_is_refused_wherever_it_is_mounted() {
        assert!(is_mounted_drive(Path::new("/proc")));
        assert!(!is_mounted_drive(Path::new("/proc/sys")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_name_that_is_no_text_is_refused() {
        use std::os::unix::ffi::OsStrExt;
        let computer = Computer::new("bytes");
        let folder = computer
            .places
            .home
            .join(std::ffi::OsStr::from_bytes(b"\xff"));
        assert_eq!(computer.check(folder), refused(NO_PATH));
    }

    /// Root may read everything, so as root this shows nothing.
    #[cfg(unix)]
    #[test]
    fn a_folder_in_a_closed_one_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let computer = Computer::new("closed");
        let closed = computer.home("closed");
        for mode in [0o000, 0o100] {
            fs::set_permissions(&closed, fs::Permissions::from_mode(mode)).unwrap();
            if fs::read_dir(&closed).is_err() {
                assert_eq!(computer.check(&closed), refused(NO_FOLDER));
                assert_eq!(computer.check(closed.join("new")), refused(NO_FOLDER));
            }
        }
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn the_rules_of_windows() {
        for folder in [
            r"C:\",
            "D:/",
            r"\\?\D:\",
            r"\\server\photos",
            r"\\?\UNC\server\photos\",
            r"C:\Users",
            r"c:\users\ME",
            r"\\?\C:\Users\Me",
        ] {
            assert_eq!(on_windows(folder), Err(HOLDS_MORE.into()), "{folder}");
        }
        for folder in [
            r"C:\Users\Me\AppData",
            r"c:\users\me\appdata\Local\Thing",
            r"\\?\C:\USERS\ME\APPDATA\Roaming",
            "C:/Users/Me/.ssh",
            r"C:\Users\Me\work\.git\x",
            r"D:\work\.git",
            r"c:\windows",
            r"\\?\C:\Windows\System32\config",
            r"D:\ProgramData\x",
            r"C:\Program Files",
            r"C:\Program Files (x86)\x",
            r"E:\$RECYCLE.BIN",
            r"E:\System Volume Information",
        ] {
            assert_eq!(on_windows(folder), Err(KEYS.into()), "{folder}");
        }
        for folder in [
            r"C:\Users\Me\Pictures\Products",
            r"\\?\D:\Photos",
            r"\\server\photos\2026",
            r"C:\Users\Me\Pictures\AppData",
            r"C:\Users\Melanie",
            r"C:\Windows photos",
            r"D:\Photos\Windows",
            r"D:\Users\Me",
        ] {
            assert_eq!(on_windows(folder), Ok(()), "{folder}");
        }
        // Windows would open another folder than the one that was checked.
        for folder in [
            r"C:\Users\Me\Pictures.\x",
            r"C:\Users\Me\Pictures ",
            r"C:\Users\Me\Pictures:x",
            r"C:\Users\Me\nul",
        ] {
            assert_eq!(on_windows(folder), Err(NO_PATH.into()), "{folder}");
        }
        // The app's data may be on another drive.
        let elsewhere = |folder| judged(folder, r"C:\Users\Me", r"D:\Apps\Data", System::Windows);
        assert_eq!(elsewhere(r"d:\apps"), Err(KEYS.into()));
        assert_eq!(elsewhere(r"d:\apps\data\x"), Err(KEYS.into()));
        // Next to it other programs keep theirs.
        assert_eq!(elsewhere(r"d:\apps\data 2"), Err(KEYS.into()));
        assert_eq!(elsewhere(r"d:\apps 2"), Ok(()));
    }

    #[test]
    fn the_rules_of_a_mac() {
        for folder in [
            "/",
            "/Users",
            "/users/ME",
            "/System/Volumes/Data/Users/me",
            "/System/Volumes/Data",
        ] {
            assert_eq!(on_a_mac(folder), Err(HOLDS_MORE.into()), "{folder}");
        }
        for folder in [
            "/Users/me/Library",
            "/users/me/library/Keychains",
            "/System/Volumes/Data/Users/me/.ssh",
            "/Users/me/.aws",
            "/Volumes/Card/.Trashes",
            "/System",
            "/System/Volumes",
            "/System/Library",
            "/library/Keychains",
            "/Applications",
            "/etc",
            "/usr/local",
            "/bin",
            "/sbin",
            "/opt/homebrew",
            "/private",
            "/private/etc/ssh",
            "/private/var",
            "/private/var/db",
            "/private/var/folders",
            "/private/var/folders/ab/xyz/C/x",
            "/System/Volumes/Data/private/var/root",
        ] {
            assert_eq!(on_a_mac(folder), Err(KEYS.into()), "{folder}");
        }
        for folder in [
            "/Users/me/Pictures",
            "/Users/me/Pictures/Library",
            "/Users/me/AppData",
            "/Volumes/Card/DCIM",
            "/Volumes/Card/Library",
            "/private/tmp/x",
            "/private/var/folders/ab/xyz/T/x",
        ] {
            assert_eq!(on_a_mac(folder), Ok(()), "{folder}");
        }
    }

    #[test]
    fn folders_inside_cloud_drives_of_a_mac_are_fine() {
        for folder in [
            "/Users/me/Library/Mobile Documents/com~apple~CloudDocs/Photos",
            "/users/me/library/mobile documents/COM~APPLE~CLOUDDOCS/a/b",
            "/System/Volumes/Data/Users/me/Library/CloudStorage/Dropbox/Photos",
            "/Users/me/Library/CloudStorage/GoogleDrive-me@example.com/My Drive",
        ] {
            assert_eq!(on_a_mac(folder), Ok(()), "{folder}");
        }
        for folder in [
            "/Users/me/Library/Mobile Documents",
            "/Users/me/Library/Mobile Documents/com~apple~CloudDocs",
            "/Users/me/Library/Mobile Documents/com~apple~CloudDocs/.Trash/x",
            "/Users/me/Library/Mobile Documents/com~apple~Pages/Documents/x",
            "/Users/me/Library/CloudStorage",
            "/Users/me/Library/CloudStorage/Dropbox",
            "/Users/me/Library/CloudStorage/Dropbox/work/.git",
            "/Users/me/Library/CloudStorage/.x/Photos",
            "/Users/me/Library/Mail/CloudStorage/Dropbox/Photos",
            "/Library/CloudStorage/Dropbox/Photos",
        ] {
            assert_eq!(on_a_mac(folder), Err(KEYS.into()), "{folder}");
        }
        let windows = r"C:\Users\Me\AppData\CloudStorage\Dropbox\Photos";
        assert_eq!(on_windows(windows), Err(KEYS.into()));
    }

    /// The Library of this person has keychains, but `judge` knows which folders in it are fine.
    #[test]
    fn ones_own_library_is_not_the_one_of_another_home() {
        let computer = Computer::new("own library");
        let home = &computer.places.home;
        computer.home("Library/Keychains");
        let photos = computer.home("Library/CloudStorage/Dropbox/Photos");
        assert!(!is_in_other_programs(&photos, home, System::Mac));
        assert!(is_in_other_programs(&photos, home, System::Linux));
        let old = computer.home("Library/CloudStorage/Dropbox/old/Library/Keychains");
        assert!(is_in_other_programs(&old, home, System::Mac));
        assert!(is_in_other_programs(
            &photos,
            &computer.root.join("people/other"),
            System::Mac
        ));
    }

    #[test]
    fn the_names_of_cloud_services() {
        let named = |folder: &str, home: &str, system| {
            cloud_name(&parts(folder, system), &parts(home, system), system)
        };
        let library = "/Users/me/Library";
        for (folder, name) in [
            (
                "Mobile Documents/com~apple~CloudDocs/Photos",
                "iCloud Drive",
            ),
            ("CloudStorage/Dropbox/Photos", "Dropbox"),
            ("CloudStorage/Dropbox-Personal/Photos", "Dropbox"),
            ("CloudStorage/OneDrive-Personal/x", "OneDrive"),
            ("CloudStorage/OneDrive-SharedLibraries-Acme/x", "OneDrive"),
            (
                "CloudStorage/GoogleDrive-me@example.com/My Drive",
                "Google Drive",
            ),
            ("CloudStorage/Box-Box/x", "a cloud service"),
            ("CloudStorage/me@example.com/x", "a cloud service"),
        ] {
            let folder = format!("{library}/{folder}");
            let found = named(&folder, "/Users/me", System::Mac);
            assert_eq!(found, Some(name), "{folder}");
        }
        for (home, system) in [
            ("/home/me", System::Linux),
            ("/Users/me", System::Mac),
            (r"C:\Users\Me", System::Windows),
        ] {
            for (folder, name) in [
                ("OneDrive", Some("OneDrive")),
                ("OneDrive/Photos", Some("OneDrive")),
                ("OneDrive - Acme Inc/Photos", Some("OneDrive")),
                ("Dropbox/Photos", Some("Dropbox")),
                ("Google Drive/x", Some("Google Drive")),
                ("iCloudDrive/x", Some("iCloud Drive")),
                ("Pictures", None),
                ("Dropbox (Acme)/Photos", Some("Dropbox")),
                ("Work/onedrive - acme/Photos", Some("OneDrive")),
                ("Pictures/Dropbox", Some("Dropbox")),
                ("OneDriver", None),
                ("OneDrive-old", None),
                ("Dropbox photos", None),
                ("Dropbox (old", None),
                ("My Google Drive", None),
            ] {
                let folder = format!("{home}/{folder}");
                assert_eq!(named(&folder, home, system), name, "{folder}");
            }
            assert_eq!(named(home, home, system), None);
        }
        for (folder, name) in [
            (r"D:\OneDrive", Some("OneDrive")),
            (r"D:\OneDrive - Acme\Photos", Some("OneDrive")),
            (r"D:\Data\Dropbox (Acme)\x", Some("Dropbox")),
            (r"\\nas\Dropbox\x", Some("Dropbox")),
            (r"\\nas\photos\x", None),
            (r"D:\Photos", None),
        ] {
            assert_eq!(named(folder, r"C:\Users\Me", System::Windows), name);
        }
        let elsewhere = named("/mnt/Dropbox/x", "/home/me", System::Linux);
        assert_eq!(elsewhere, Some("Dropbox"));
        // The name of a person says nothing.
        for (folder, name) in [
            ("/home/dropbox", None),
            ("/home/dropbox/Pictures", None),
            ("/home/dropbox/OneDrive/x", Some("OneDrive")),
            ("/mnt/Dropbox/x", Some("Dropbox")),
        ] {
            assert_eq!(named(folder, "/home/dropbox", System::Linux), name);
        }
        let not_a_mac = "/home/me/Library/CloudStorage/x";
        assert_eq!(named(not_a_mac, "/home/me", System::Linux), None);
    }

    #[test]
    fn desktop_and_documents_in_icloud_are_known_by_their_attributes() {
        let old = ("com.apple.icloud.desktop", "x");
        let new = |value| ("com.apple.file-provider-domain-id", value);
        let icloud = new("com.apple.CloudDocs.iCloudDriveFileProvider/1C1C");
        let found = |folder: &str, system, on: &str, (name, value): (&str, &str)| {
            let read = |path: &Path, asked: &str| {
                let is_it = path == Path::new("/Users/me").join(on) && asked == name;
                is_it.then(|| value.as_bytes().to_vec())
            };
            let folder = parts(folder, system);
            cloud_by_attribute(&folder, Path::new("/Users/me"), system, read)
        };
        for on in ["Desktop", "Documents"] {
            for folder in [on.to_string(), format!("{on}/Photos/2026")] {
                let folder = format!("/Users/me/{folder}");
                for sign in [old, icloud] {
                    let name = found(&folder, System::Mac, on, sign);
                    assert_eq!(name, Some("iCloud Drive"), "{folder}");
                    assert_eq!(found(&folder, System::Linux, on, sign), None);
                }
                let other = found(&folder, System::Mac, on, new("com.example.files/1"));
                assert_eq!(other, Some("a cloud service"));
                let nothing = found(&folder, System::Mac, on, ("com.apple.other", "x"));
                assert_eq!(nothing, None);
            }
        }
        for folder in ["/Users/me/Pictures", "/Users/me", "/Volumes/a/Desktop"] {
            assert_eq!(found(folder, System::Mac, "Desktop", icloud), None);
        }
        // The other one of the two.
        let documents = found("/Users/me/Documents", System::Mac, "Desktop", icloud);
        assert_eq!(documents, None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn attributes_of_a_folder_can_be_read() {
        let computer = Computer::new("attributes");
        let folder = computer.home("Desktop");
        assert_eq!(attribute(&folder, "sh.unstuck.test"), None);
        xattr::set(&folder, "sh.unstuck.test", b"yes").unwrap();
        assert_eq!(attribute(&folder, "sh.unstuck.test"), Some(b"yes".into()));
    }

    #[test]
    fn a_folder_of_a_cloud_service_is_known_by_its_real_path() {
        let computer = Computer::new("cloud");
        let photos = computer.home("Dropbox/Photos");
        let of = |folder: &Path| cloud_of(folder, &computer.places).map(|cloud| cloud.name);
        assert_eq!(of(&photos), Some("Dropbox"));
        assert_eq!(of(&photos.join("new")), Some("Dropbox"));
        assert_eq!(of(&computer.home("Pictures")), None);
        #[cfg(unix)]
        {
            let link = computer.places.home.join("link");
            std::os::unix::fs::symlink(&photos, &link).unwrap();
            assert_eq!(of(&link), Some("Dropbox"));
        }
    }

    #[test]
    fn capitals_and_names_of_other_systems_matter_on_linux() {
        let data = "/home/me/.local/share/sh.unstuck";
        let on_linux = |folder| judged(folder, "/home/me", data, System::Linux);
        for folder in [
            "/Home/Me",
            "/home/me/Library",
            "/home/me/AppData",
            "/home/me/a:b",
            "/home/me/pictures/snap",
            "/home/me/etc",
            "/mnt/photos",
            "/media/me/card/usr",
            "/run/media/me/card/DCIM",
            "/var/home/other/Pictures",
            "/var/mnt/photos",
            "/library",
        ] {
            assert_eq!(on_linux(folder), Ok(()), "{folder}");
        }
        assert_eq!(on_linux("/home"), Err(HOLDS_MORE.into()));
        assert_eq!(on_linux("/home/me/.local"), Err(KEYS.into()));
        assert_eq!(on_linux("/home/me/.other"), Err(KEYS.into()));
        for folder in [
            "/home/me/snap",
            "/home/me/snap/firefox/common",
            "/home/me/.var/app/x",
            "/mnt/.snapshots/1",
            "/home/other/.ssh",
            "/etc",
            "/etc/ssh",
            "/proc/1",
            "/sys",
            "/dev/shm",
            "/boot",
            "/root/Pictures",
            "/usr/share",
            "/bin",
            "/sbin",
            "/lib",
            "/lib64",
            "/var",
            "/var/lib",
            "/run/user/1000",
            "/run",
            "/opt/x",
        ] {
            assert_eq!(on_linux(folder), Err(KEYS.into()), "{folder}");
        }
    }

    #[test]
    fn a_home_folder_in_a_folder_of_the_system_can_be_used() {
        let judged = |folder, home| {
            let data = format!("{home}/.local/share/x");
            judged(folder, home, &data, System::Linux)
        };
        assert_eq!(judged("/root/Pictures", "/root"), Ok(()));
        assert_eq!(judged("/root/.ssh", "/root"), Err(KEYS.into()));
        assert_eq!(judged("/root", "/root"), Err(HOLDS_MORE.into()));
        assert_eq!(judged("/var/home/me/Pictures", "/var/home/me"), Ok(()));
        assert_eq!(judged("/var/home", "/var/home/me"), Err(HOLDS_MORE.into()));
        assert_eq!(judged("/etc/x", "/root"), Err(KEYS.into()));
        // Some programs run without a home folder of their own.
        assert_eq!(judged("/etc/x", "/"), Err(KEYS.into()));
    }

    #[test]
    fn network_paths_to_this_computer_or_to_a_whole_drive() {
        let refused = |path: &str, name: &str| is_bad_share(&parts(path, System::Windows)[0], name);
        for path in [
            r"\\server\C$\Users\Me",
            r"\\?\UNC\server\d$\x",
            r"\\server\ADMIN$",
            r"\\localhost\Users\Me\Pictures",
            r"\\LOCALHOST.\Users",
            r"\\localhost@8080\Users",
            r"\\127.0.0.1\Users",
            r"\\127.1\Users",
            r"\\::1\Users",
            r"\\--1.ipv6-literal.net\Users",
            r"\\0--1.ipv6-literal.net\Users",
            r"\\my-pc\Users",
            r"\\My-PC.example.com\Users",
        ] {
            assert!(refused(path, "MY-PC"), "{path}");
        }
        // Windows cuts the name of the computer after 15 letters.
        assert!(refused(r"\\photographers-computer\x", "PHOTOGRAPHERS-C"));
        for path in [
            r"\\server\photos\2026",
            r"\\server\users$\me",
            r"\\my-pc-2\photos",
            r"\\192.168.1.7\photos",
            r"\\fe80--1.ipv6-literal.net\photos",
            r"C:\Users\Me",
        ] {
            assert!(!refused(path, "MY-PC"), "{path}");
            assert!(!refused(path, ""), "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn folders_that_hidden_links_lead_to_are_refused() {
        use std::os::unix::fs::symlink;
        let computer = Computer::new("targets");
        let home = &computer.places.home;
        let inside = computer.home("dotfiles/ssh/more");
        computer.home("dotfiles/vim");
        fs::write(home.join("dotfiles/netrc"), "x").unwrap();
        computer.home("secrets/files");
        fs::write(home.join("secrets/files/netrc"), "x").unwrap();
        let config = computer.outside("drive/config/thing");
        computer.outside("drive/photos");
        let two = computer.home("two/deep");
        computer.home(".config/more");
        symlink(home.join("dotfiles/ssh"), home.join(".ssh")).unwrap();
        symlink(home.join("secrets/files/netrc"), home.join(".netrc")).unwrap();
        symlink(&config, home.join(".config/thing")).unwrap();
        symlink(&two, home.join(".config/more/link")).unwrap();
        // These say nothing about what is in them.
        symlink(home, home.join(".me")).unwrap();
        symlink("/", home.join(".config/all")).unwrap();
        symlink(home.join("gone"), home.join(".gone")).unwrap();
        symlink(home.join("dotfiles/vim"), home.join("vim")).unwrap();
        for folder in [
            home.join("dotfiles/ssh"),
            inside,
            home.join("dotfiles/ssh/new"),
            home.join("dotfiles"),
            home.join("secrets/files"),
            home.join("secrets"),
            config.clone(),
            config.join("new"),
            computer.root.join("drive"),
        ] {
            assert_eq!(computer.check(&folder), refused(KEYS), "{folder:?}");
        }
        for folder in [
            home.join("dotfiles/vim"),
            home.join("dotfiles/ssh 2"),
            computer.root.join("drive/photos"),
            two,
            computer.home("Pictures"),
        ] {
            assert_eq!(computer.check(&folder), Ok(folder.clone()));
        }
    }

    /// Two links, the first of them to a hidden one: the end has an ordinary name.
    #[cfg(unix)]
    #[test]
    fn a_link_through_a_hidden_link_is_refused() {
        use std::os::unix::fs::symlink;
        let computer = Computer::new("chain");
        let home = &computer.places.home;
        let kept = computer.outside("drive/kept/x");
        symlink(kept.parent().unwrap(), home.join(".vault")).unwrap();
        symlink(home.join(".vault/x"), home.join("Pictures")).unwrap();
        assert_eq!(computer.check(home.join("Pictures")), refused(KEYS));
    }

    #[cfg(unix)]
    #[test]
    fn links_in_the_folders_of_programs_count_too() {
        use std::os::unix::fs::symlink;
        let computer = Computer::new("programs");
        let home = &computer.places.home;
        for (system, name) in [
            (System::Linux, "snap"),
            (System::Mac, "Library"),
            (System::Windows, "AppData"),
        ] {
            let kept = computer.outside(&format!("drive/{name}"));
            symlink(&kept, computer.home(name).join("Keys")).unwrap();
            assert_eq!(hidden_targets(home, system), Ok(vec![kept]));
        }
    }

    #[test]
    fn a_home_folder_that_cannot_be_listed_shares_nothing() {
        let computer = Computer::new("no home");
        let places = Places {
            home: computer.root.join("people/nobody"),
            app_data: computer.places.app_data.clone(),
            state: computer.places.app_data.join("computer-use-state"),
        };
        let photos = computer.outside("drive/photos");
        assert_eq!(check_folder(&photos, &places), refused(NO_FOLDER));
    }

    #[test]
    fn homes_of_other_people_and_systems_are_refused() {
        let computer = Computer::new("others");
        computer.outside("disk/Users/Ana/AppData/Roaming/x");
        computer.outside("disk/Users/Ana/AppData/Local");
        computer.outside("disk/Users/Ana/Pictures");
        computer.outside("mac/Users/ben/Library/Keychains");
        computer.outside("mac/Users/ben/Library/Mail");
        computer.home("old/me/AppData/Roaming");
        computer.home("code/Library/src");
        computer.home("code/AppData");
        for (folder, message) in [
            ("disk/Users/Ana/AppData", KEYS),
            ("disk/Users/Ana/AppData/Roaming/x", KEYS),
            ("disk/Users/Ana/AppData/Local", KEYS),
            ("disk/Users/Ana/AppData/Local/new", KEYS),
            ("mac/Users/ben/Library", KEYS),
            ("mac/Users/ben/Library/Mail", KEYS),
            ("people/me/old/me/AppData/Roaming", KEYS),
            ("disk/Users/Ana", HOLDS_MORE),
            ("disk/Users", HOLDS_MORE),
            ("disk", HOLDS_MORE),
            ("mac/Users", HOLDS_MORE),
            ("people/me/old", HOLDS_MORE),
        ] {
            let folder = computer.root.join(folder);
            assert_eq!(computer.check(&folder), refused(message), "{folder:?}");
        }
        for folder in [
            "disk/Users/Ana/Pictures",
            "people/me/code/Library/src",
            "people/me/code",
        ] {
            let folder = computer.root.join(folder);
            assert_eq!(computer.check(&folder), Ok(folder.clone()));
        }
    }

    #[test]
    fn homes_are_searched_level_by_level_and_not_without_end() {
        let computer = Computer::new("search");
        let top = computer.outside("top");
        for folder in ["a/1/2", "a/3", "b", ".git/objects/x"] {
            computer.outside(&format!("top/{folder}"));
        }
        fs::write(top.join("file"), "x").unwrap();
        // top, a, b, 1, 3 and 2: no file, and nothing hidden.
        assert_eq!(find_home(&top, MOST_FOLDERS), (false, 6));
        assert_eq!(find_home(&top, 4), (false, 4));
        assert_eq!(find_home(&top, 0), (false, 0));

        computer.outside("top/b/Library/Keychains");
        // top and then a and b, before what is in a.
        let (found, listed) = find_home(&top, MOST_FOLDERS);
        assert!(found && listed <= 3, "{listed}");
        assert_eq!(find_home(&top, 1), (false, 1));

        // Three levels below is the last one.
        let deep = computer.outside("deep");
        computer.outside("deep/1/2/3/4/AppData/Roaming");
        assert_eq!(find_home(&deep, MOST_FOLDERS), (false, 4));
        computer.outside("deep/1/2/3/appdata/Roaming");
        assert_eq!(find_home(&deep, MOST_FOLDERS), (true, 4));
    }

    #[test]
    fn a_folder_with_very_many_folders_is_allowed() {
        assert_eq!(MOST_FOLDERS, 2_000);
        let computer = Computer::new("many");
        let many = computer.outside("many");
        for number in 0..MOST_FOLDERS + 5 {
            fs::create_dir(many.join(number.to_string())).unwrap();
        }
        assert_eq!(find_home(&many, MOST_FOLDERS), (false, MOST_FOLDERS));
        assert_eq!(computer.check(&many), Ok(many));
    }

    /// `~/.face` is the picture of a person on many desktops.
    #[cfg(unix)]
    #[test]
    fn hidden_links_to_pictures_do_not_matter() {
        use std::os::unix::fs::symlink;
        let computer = Computer::new("pictures");
        let home = &computer.places.home;
        let pictures = computer.home("Pictures");
        let wall = computer.home("Pictures/wall");
        for file in ["me.JPG", "wall/a.png", "wall/b.mp4", "wall/c.mp3"] {
            fs::write(pictures.join(file), "x").unwrap();
        }
        for file in [".DS_Store", "Thumbs.db", "desktop.ini"] {
            fs::write(wall.join(file), "x").unwrap();
        }
        symlink(pictures.join("me.JPG"), home.join(".face")).unwrap();
        symlink(&wall, home.join(".wallpapers")).unwrap();
        for folder in [&pictures, &wall] {
            assert_eq!(computer.check(folder), Ok(folder.clone()));
        }
        // The link itself stays hidden.
        assert_eq!(computer.check(home.join(".wallpapers")), refused(KEYS));

        fs::write(wall.join("id_ed25519"), "x").unwrap();
        for folder in [&pictures, &wall] {
            assert_eq!(computer.check(folder), refused(KEYS));
        }
    }

    #[test]
    fn only_folders_with_nothing_but_pictures_are_harmless() {
        let computer = Computer::new("harmless");
        let folder = computer.outside("folder");
        let file = |name: &str| fs::write(folder.join(name), "x").unwrap();
        assert!(!is_only_media(&folder, 10), "empty");
        file("Thumbs.db");
        assert!(!is_only_media(&folder, 10), "nothing to look at");
        file("a.jpeg");
        file("b.heic");
        assert!(is_only_media(&folder, 10));
        assert!(is_only_media(&folder, 3));
        assert!(!is_only_media(&folder, 2), "not all was looked at");
        assert!(is_only_media(&folder.join("a.jpeg"), 10));
        assert!(!is_only_media(&folder.join("Thumbs.db"), 10));
        assert!(!is_only_media(&folder.join("gone.jpg"), 10));

        for other in ["keys", "key.txt", ".jpg", "a.jpg.gpg"] {
            file(other);
            assert!(!is_only_media(&folder, 10), "{other}");
            fs::remove_file(folder.join(other)).unwrap();
        }
        // A folder, even with the name of a picture.
        fs::create_dir(folder.join("c.jpg")).unwrap();
        assert!(!is_only_media(&folder, 10));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_with_the_name_of_a_picture_is_not_harmless() {
        let computer = Computer::new("picture link");
        let folder = computer.outside("folder");
        fs::write(folder.join("a.jpg"), "x").unwrap();
        std::os::unix::fs::symlink("/etc", folder.join("b.jpg")).unwrap();
        assert!(!is_only_media(&folder, 10));
    }

    /// The home folder of a test or a guest may be in the app data of another.
    #[test]
    fn a_home_folder_inside_app_data_can_be_used() {
        let computer = Computer::new("inner");
        computer.outside("AppData/Roaming");
        let home = computer.outside("AppData/Local/me");
        let pictures = computer.outside("AppData/Local/me/Pictures");
        let places = Places {
            home,
            app_data: computer.places.app_data.clone(),
            state: computer.places.app_data.join("computer-use-state"),
        };
        assert_eq!(check_folder(&pictures, &places), Ok(pictures));
        let other = computer.outside("AppData/Local/other");
        assert_eq!(check_folder(&other, &places), refused(KEYS));
    }

    #[test]
    fn keys_come_before_folders_that_hold_too_much() {
        // The home folder inside the app's data: both rules apply.
        let both = judged("/data/x", "/data/x/me", "/data", System::Linux);
        assert_eq!(both, Err(KEYS.into()));
    }

    /// The engine joins the path with `/`, which does not work after `\\?\`.
    #[test]
    fn real_paths_of_windows_lose_their_prefix() {
        assert_eq!(plain(r"\\?\C:\Users\Me", System::Windows), r"C:\Users\Me");
        assert_eq!(
            plain(r"\\?\UNC\server\photos\x", System::Windows),
            r"\\server\photos\x"
        );
        assert_eq!(plain(r"D:\x", System::Windows), r"D:\x");
        assert_eq!(plain(r"\\?\C:\x", System::Linux), r"\\?\C:\x");
    }

    #[test]
    fn folders_on_the_phone() {
        for name in [
            "Unstuck",
            "DCIM/Camera",
            "My files_2",
            "a/b/c",
            "Androids",
            "a-b",
        ] {
            assert_eq!(check_phone_folder(name), Ok(()), "{name}");
        }
        let long = "x".repeat(MOST_BYTES + 1);
        for name in [
            "",
            " ",
            "/",
            "/a",
            "a/",
            "..",
            "../x",
            "a//b",
            "a/b/c/d",
            ".hidden",
            "a/.hidden",
            "Android",
            "android/data",
            "ANDROID/media/x",
            "a:b",
            r"a\b",
            "a\nb",
            "ends ",
            "ends /b",
            " begins",
            "é",
            "日本",
            "con",
            "a/COM1",
            &long,
        ] {
            assert_eq!(
                check_phone_folder(name),
                Err(PHONE_FOLDER.into()),
                "{name:?}"
            );
        }
    }

    #[test]
    fn the_folder_here_is_the_parent_with_the_name_on_the_phone() {
        let parent = Path::new("parent");
        assert_eq!(shared(parent, "Unstuck").here(), parent.join("Unstuck"));
        assert_eq!(
            shared(parent, "DCIM/Camera").here(),
            parent.join("DCIM").join("Camera")
        );
        assert!(shared(parent, "/etc").here().starts_with(parent));
    }

    #[test]
    fn two_devices_cannot_share_a_folder() {
        let computer = Computer::new("two");
        let home = &computer.places.home;
        let mine = shared(&home.join("Unstuck/Pixel"), "Unstuck");
        let free = shared(&home.join("Unstuck/Pixel 7"), "Unstuck");
        assert_eq!(check_not_shared_twice(&mine, &[]), Ok(()));
        assert_eq!(
            check_not_shared_twice(&mine, std::slice::from_ref(&free)),
            Ok(())
        );
        for other in [
            mine.clone(),
            Shared {
                on: false,
                ..mine.clone()
            },
            shared(&home.join("Unstuck/PIXEL"), "unstuck"),
            shared(&home.join("unstuck"), "PIXEL"),
            shared(&home.join("Unstuck/Pixel/Unstuck"), "DCIM"),
            shared(home, "Unstuck/Pixel"),
        ] {
            let others = [free.clone(), other];
            assert_eq!(
                check_not_shared_twice(&mine, &others),
                Err(TWICE.into()),
                "{others:?}"
            );
        }
    }

    /// A Mac opens the same folder for both.
    #[test]
    fn letters_written_in_two_ways_are_the_same_folder() {
        let computer = Computer::new("letters");
        let at = |name: &str| shared(&computer.places.home.join(name), "Unstuck");
        for (one, two) in [
            ("caf\u{e9}", "cafe\u{301}"),
            ("CAF\u{c9}", "cafe\u{301}"),
            ("\u{ac00}", "\u{1100}\u{1161}"),
        ] {
            let twice = check_not_shared_twice(&at(one), &[at(two)]);
            assert_eq!(twice, Err(TWICE.into()), "{one} {two}");
        }
        assert_eq!(check_not_shared_twice(&at("cafe"), &[at("café")]), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn two_devices_cannot_share_a_folder_through_a_link() {
        use std::os::unix::fs::symlink;
        let computer = Computer::new("two links");
        let (one, link) = (computer.home("one"), computer.places.home.join("link"));
        symlink(&one, &link).unwrap();
        let (mine, other) = (shared(&one, "Unstuck"), shared(&link, "Unstuck"));
        assert_eq!(
            check_not_shared_twice(&mine, std::slice::from_ref(&other)),
            Err(TWICE.into())
        );

        // Broken now: the other phone's is compared as it is written, one's own is refused.
        fs::remove_dir(&one).unwrap();
        assert_eq!(
            check_not_shared_twice(&mine, std::slice::from_ref(&other)),
            Ok(())
        );
        assert_eq!(
            check_not_shared_twice(&shared(&one, "Unstuck"), std::slice::from_ref(&mine)),
            Err(TWICE.into())
        );
        assert_eq!(
            check_not_shared_twice(&other, std::slice::from_ref(&mine)),
            Err(NO_FOLDER.into())
        );
    }

    #[test]
    fn the_folder_that_is_offered_first() {
        let home = Path::new("home");
        let offered = default_shared(home, "Pixel 7");
        assert_eq!(
            offered,
            Shared {
                on: false,
                parent: home.join("Unstuck").join("Pixel 7"),
                on_phone: "Unstuck".into()
            }
        );
        for (device, folder) in [
            ("a<b>c:d\"e/f\\g|h?i*j\nk", "a-b-c-d-e-f-g-h-i-j-k"),
            ("Ana's 電話", "Ana's 電話"),
            ("", "Phone"),
            (" . ", "Phone"),
            ("..", "Phone"),
            ("../..", "-"),
            (".ssh", "ssh"),
            ("Pixel. .", "Pixel"),
            ("CON", "Phone CON"),
            ("nul.txt", "Phone nul.txt"),
            ("com1", "Phone com1"),
            ("LPT¹", "Phone LPT¹"),
            ("Aux .x", "Phone Aux .x"),
            ("Console", "Console"),
            ("COM10", "COM10"),
        ] {
            let parent = default_shared(home, device).parent;
            assert_eq!(parent, home.join("Unstuck").join(folder), "{device:?}");
        }
    }

    #[test]
    fn a_long_name_is_cut_without_a_space_at_its_end() {
        let name = |device: &str| {
            let parent = default_shared(Path::new("home"), device).parent;
            parent.file_name().unwrap().to_str().unwrap().to_string()
        };
        assert_eq!(name(&"x".repeat(500)), "x".repeat(MOST_BYTES));
        let cut = name(&"電".repeat(500));
        assert!(cut.len() <= MOST_BYTES && cut.chars().all(|c| c == '電'));
        let before = "x".repeat(MOST_BYTES - 1);
        assert_eq!(name(&format!("{before} y")), before);
    }

    #[test]
    fn what_is_offered_first_is_allowed() {
        let computer = Computer::new("offer");
        for device in ["Pixel 7", ".ssh", "..", "NUL", "", "a/b"] {
            let offered = default_shared(&computer.places.home, device);
            assert_eq!(check_phone_folder(&offered.on_phone), Ok(()));
            assert_eq!(computer.check(offered.here()), Ok(offered.here()));
        }
    }

    #[test]
    fn settings_without_storage_share_nothing() {
        let none: Storage = serde_json::from_str("{}").unwrap();
        assert_eq!(none, Storage::default());
        assert!(none.shared.is_none() && none.media.is_empty());
        let some = Storage {
            shared: Some(shared(Path::new("/a \"b\""), "Unstuck")),
            media: vec!["/日本".into()],
        };
        let text = serde_json::to_string(&some).unwrap();
        assert_eq!(serde_json::from_str::<Storage>(&text).unwrap(), some);
    }

    fn gone(folder: &Path) -> String {
        let folder = folder.display();
        format!("The folder {folder} is not there. Is its drive connected?")
    }

    fn sharing(computer: &Computer, shared: &Shared) -> Result<Option<Shared>, String> {
        let storage = Storage {
            shared: Some(shared.clone()),
            media: vec!["/not looked at".into()],
        };
        let checked = storage.check_shared(&computer.places, &[])?;
        assert!(checked.media.is_empty());
        Ok(checked.shared.clone())
    }

    fn usable(computer: &Computer, media: &[&Path]) -> Vec<PathBuf> {
        let storage = Storage {
            shared: Some(shared(Path::new("/not looked at"), "x")),
            media: media.iter().map(|folder| folder.to_path_buf()).collect(),
        };
        let checked = storage.usable_media(&computer.places);
        assert!(checked.shared.is_none());
        checked.media.clone()
    }

    #[test]
    fn a_missing_folder_is_said_and_not_made() {
        let computer = Computer::new("missing");
        let there = computer.home("Pictures");
        let missing = computer.root.join("drive/Photos");
        let chosen = shared(&missing, "Unstuck");
        assert_eq!(sharing(&computer, &chosen), Err(gone(&missing)));
        assert_eq!(
            usable(&computer, &[&missing, &there]),
            std::slice::from_ref(&there)
        );
        let said = check_there(&missing, &computer.places);
        assert_eq!(said, Err(gone(&missing)));
        // Chosen by the person, so turning it on does not make it either.
        assert_eq!(
            make_default(&shared(&missing, "x"), &computer.places),
            Ok(())
        );
        assert!(!computer.root.join("drive").exists());

        // The engine makes the one inside.
        let fine = shared(&there, "DCIM/Camera");
        assert_eq!(sharing(&computer, &fine), Ok(Some(fine)));
        assert!(!there.join("DCIM").exists());
        // While it is off it is not used.
        let off = Shared {
            on: false,
            ..chosen
        };
        assert_eq!(sharing(&computer, &off), Ok(None));
    }

    #[test]
    fn the_folder_that_is_offered_first_is_made_when_sharing_is_turned_on() {
        let computer = Computer::new("first");
        let offered = default_shared(&computer.places.home, "Pixel 7");
        let on = Shared {
            on: true,
            ..offered.clone()
        };
        assert_eq!(sharing(&computer, &on), Err(gone(&offered.parent)));
        assert!(!offered.parent.exists());
        make_default(&offered, &computer.places).unwrap();
        assert!(offered.parent.is_dir());
        assert_eq!(sharing(&computer, &on), Ok(Some(on)));
        // Again does no harm.
        make_default(&offered, &computer.places).unwrap();
    }

    #[test]
    fn only_the_folder_that_is_offered_first_may_be_missing_when_it_is_chosen() {
        let computer = Computer::new("may share");
        let places = &computer.places;
        let offered = default_shared(&places.home, "Pixel 7");
        assert_eq!(may_share(&offered, places, &[]), Ok(offered.clone()));
        assert!(!offered.parent.exists());
        let others = std::slice::from_ref(&offered);
        assert_eq!(may_share(&offered, places, others), Err(TWICE.into()));
        let odd = Shared {
            on_phone: "../x".into(),
            ..offered.clone()
        };
        assert_eq!(may_share(&odd, places, &[]), Err(PHONE_FOLDER.into()));

        let chosen = shared(&places.home.join("Photos"), "Unstuck");
        let missing = may_share(&chosen, places, &[]);
        assert_eq!(missing, Err(gone(&chosen.parent)));
        computer.home("Photos");
        // Whether it is on stays as it is, and it is checked all the same.
        for on in [true, false] {
            let chosen = Shared {
                on,
                ..chosen.clone()
            };
            assert_eq!(may_share(&chosen, places, &[]), Ok(chosen.clone()));
            let ssh = Shared {
                parent: computer.home(".ssh"),
                ..chosen
            };
            assert_eq!(may_share(&ssh, places, &[]), Err(KEYS.into()));
        }
        let _hanging = Hanging::new(&offered.here());
        assert_eq!(may_share(&offered, places, &[]), Err(NO_ANSWER.into()));
        assert_eq!(make_default(&offered, places), Err(NO_ANSWER.into()));
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_that_is_offered_first_is_not_made_among_keys() {
        let computer = Computer::new("first link");
        let ssh = computer.home(".ssh");
        std::os::unix::fs::symlink(&ssh, computer.places.home.join("Unstuck")).unwrap();
        let offered = default_shared(&computer.places.home, "Pixel 7");
        let made = make_default(&offered, &computer.places);
        assert_eq!(made, Err(KEYS.into()));
        assert_eq!(fs::read_dir(ssh).unwrap().count(), 0);
    }

    #[test]
    fn every_folder_in_use_is_checked() {
        let computer = Computer::new("every");
        let (pictures, ssh) = (computer.home("Pictures"), computer.home(".ssh"));
        let file = pictures.join("cat.jpg");
        fs::write(&file, "cat").unwrap();
        assert_eq!(usable(&computer, &[]), Vec::<PathBuf>::new());
        let media: [&Path; 4] = [&ssh, &pictures, &file, &computer.places.home];
        assert_eq!(usable(&computer, &media), std::slice::from_ref(&pictures));
        for (parent, on_phone, error) in [
            (&ssh, "Unstuck", KEYS),
            (&computer.places.home, "Unstuck", HOLDS_MORE),
            (&file, "Unstuck", NO_FOLDER),
            // As a changed file could have it.
            (&pictures, "Android", PHONE_FOLDER),
            (&pictures, "../../.ssh", PHONE_FOLDER),
            (&pictures, "", PHONE_FOLDER),
        ] {
            let checked = sharing(&computer, &shared(parent, on_phone));
            assert_eq!(checked, Err(error.into()));
        }
    }

    #[test]
    fn a_folder_that_another_phone_has_by_now_is_not_shared() {
        let computer = Computer::new("both");
        let storage = Storage {
            shared: Some(shared(&computer.home("Pictures"), "Unstuck")),
            media: vec![],
        };
        let check = |other: &Shared| {
            let checked = storage.check_shared(&computer.places, std::slice::from_ref(other));
            checked.map(|_| ())
        };
        let elsewhere = shared(&computer.home("elsewhere"), "Unstuck");
        assert_eq!(check(&elsewhere), Ok(()));
        #[cfg(unix)]
        {
            fs::remove_dir(&elsewhere.parent).unwrap();
            let pictures = computer.places.home.join("Pictures");
            std::os::unix::fs::symlink(pictures, &elsewhere.parent).unwrap();
            assert_eq!(check(&elsewhere), Err(TWICE.into()));
        }
        let mut same = storage.shared.clone().unwrap();
        same.on = false;
        assert_eq!(check(&same), Err(TWICE.into()));
    }

    #[cfg(unix)]
    #[test]
    fn links_are_checked_and_written_as_what_they_lead_to() {
        use std::os::unix::fs::symlink;
        let computer = Computer::new("written");
        let (real, ssh) = (computer.home("real"), computer.home(".ssh"));
        let link = computer.places.home.join("link");
        symlink(&real, &link).unwrap();
        assert_eq!(usable(&computer, &[&link]), std::slice::from_ref(&real));
        let used = sharing(&computer, &shared(&link, "a/b"));
        assert_eq!(used, Ok(Some(shared(&real, "a/b"))));

        // The folder with the name on the phone is a link itself. The engine is told only the one that holds it.
        let elsewhere = computer.home("elsewhere");
        for (target, error) in [(&ssh, KEYS), (&elsewhere, MOVED)] {
            symlink(target, real.join("a")).unwrap();
            let used = sharing(&computer, &shared(&real, "a/b"));
            assert_eq!(used, Err(error.into()));
            fs::remove_file(real.join("a")).unwrap();
        }
        // Its drive is not connected.
        fs::remove_dir(&real).unwrap();
        assert_eq!(usable(&computer, &[&link, &elsewhere]), [elsewhere]);
        let said = check_there(&link, &computer.places);
        assert_eq!(said, Err(gone(&link)));
    }
}
