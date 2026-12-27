//! Which folders of this computer may be shared with a phone. Whatever is in them can be read by every app on the phone
//! that may read its storage, so places where programs keep passwords and keys are refused, and so is what holds such
//! places. Not noticed: a protected folder that the system shows in a second place (a bind mount).

use std::fs;
use std::io::ErrorKind;
use std::net::Ipv6Addr;
use std::path::{is_separator, Path, PathBuf};

use icu_normalizer::ComposingNormalizerBorrowed;
use serde::{Deserialize, Serialize};

const HOLDS_MORE: &str = "This folder cannot be shared: it holds more than you may want to give away. Choose a folder inside it.";
const KEYS: &str = "This folder cannot be shared: programs keep passwords and keys there.";
const NO_PATH: &str = "This is not the full path of a folder. Choose the folder again.";
const NO_FOLDER: &str = "This folder cannot be opened. Choose another folder.";
const NETWORK: &str = "This network path leads to a whole drive or back to this computer. Choose the folder where it really is.";
const TWICE: &str =
    "Another phone already uses this folder, or one inside or around it. Choose another folder.";
const PHONE_FOLDER: &str = "The folder on the phone can have plain letters, digits, spaces, - and _ in its name, and at most three levels, such as DCIM/Camera. It cannot be Android or a name that Windows keeps for itself.";
/// Of one name. The systems allow 255, and some of them count other units.
const MOST_BYTES: usize = 100;
/// So many levels below a chosen folder are searched for home folders, as in `Backup/C/Users/me`.
const LEVELS_TO_HOMES: usize = 3;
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

/// Folders of this computer that the rules are about.
pub struct Places {
    pub home: PathBuf,
    pub app_data: PathBuf,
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
/// folder can become a link later.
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
        let target = parts_here(&target);
        if folder.starts_with(&target) || target.starts_with(&folder) {
            return Err(KEYS.into());
        }
    }
    // What is above the home folder says nothing about the folders in it.
    let is_home = |folder: &&Path| *folder == home && real.starts_with(&home);
    if real
        .ancestors()
        .take_while(|f| !is_home(f))
        .any(is_of_programs)
    {
        return Err(KEYS.into());
    }
    if holds_a_home(&real, LEVELS_TO_HOMES) {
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
/// `~/.ssh` may be kept in `~/dotfiles/ssh`. What cannot be read is left out, and so are links to the home folder or above it, which
/// say nothing about the folders in it.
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

/// Links are not followed: the engine does not copy through them.
fn holds_a_home(folder: &Path, levels: usize) -> bool {
    if ["AppData", "Library"]
        .iter()
        .any(|programs| is_of_programs(&folder.join(programs)))
    {
        return true;
    }
    levels > 0
        && fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .any(|entry| holds_a_home(&entry.path(), levels - 1))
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
        .is_some_and(|name| is_for_programs(name, system));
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
            // Drives, and the home folders of systems such as Fedora Silverblue.
            let other = matches!((top, at(2)), ("run", "media") | ("var", "home"));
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

/// Others count while they are off too: they may be turned on again. Capitals never make a difference here, since a
/// disk may ignore them on every system. Nor does it make one whether `é` is written as one character or as two.
pub fn check_not_shared_twice(mine: &Shared, others: &[Shared]) -> Result<(), String> {
    let names = |path: &Path| -> Vec<_> {
        let nfc = ComposingNormalizerBorrowed::new_nfc();
        let same = |name: &String| nfc.normalize(&without_capitals(name)).into_owned();
        parts_here(path).iter().map(same).collect()
    };
    let mine = names(&follow(&mine.here())?.1);
    for other in others {
        let other = other.here();
        // One that cannot be opened now is compared as it is written.
        let other = names(&follow(&other).map_or(other, |(_, real)| real));
        if mine.starts_with(&other) || other.starts_with(&mine) {
            return Err(TWICE.into());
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
        parent: home.join("Unstuck").join(name),
        on_phone: "Unstuck".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
            };
            assert_eq!(check_folder(&pictures, &places), refused(NO_FOLDER));
            let places = Places {
                home: computer.places.home.clone(),
                app_data: home.into(),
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
}
