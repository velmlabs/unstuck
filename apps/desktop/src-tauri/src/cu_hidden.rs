//! Where the engines keep what they hide on a device: what was copied, not allowed, and put in by a step anyway. What is in
//! the files is only the engine's business, and changes with it.
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "macos", all(test, unix)))]
use std::{thread::JoinHandle, time::Duration};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Runtime};

/// How the engine says that it cannot read or store that (computer-use/core/src/marks.rs). It may name the file after it,
/// but never the folder.
pub(crate) const BROKEN: &str = "what has to stay hidden on this device cannot be read or stored";

/// The same for the engines of all devices, as they know a phone again after it was removed and added. It is outside of
/// the folder with those of the devices, which are deleted with them, and on Windows not in the one that can go along to
/// other computers.
pub(crate) fn state_dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let local = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    Ok(local.join("computer-use-state"))
}

/// Only for the owner from its first moment on, and not in the backups of macOS. Linux and Windows have no simple way to
/// say that. An engine starts all the same, without waiting for the tool: it says itself when it cannot use the folder.
/// Said again at every start, as it can have failed before, or the folder can be a new one.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn leave_out_of_backups(state: &Path, tool: &Path, patience: Duration) -> JoinHandle<bool> {
    use std::os::unix::fs::DirBuilderExt;
    let mut dir = std::fs::DirBuilder::new();
    let made = dir.recursive(true).mode(0o700).create(state).is_ok();
    let (state, tool) = (state.to_path_buf(), tool.to_path_buf());
    std::thread::spawn(move || {
        let args = ["addexclusion", &state.to_string_lossy()];
        let left_out =
            made && crate::adb::ask(&tool, &args, patience, &|| true).is_some_and(|said| said.ok);
        if !left_out {
            eprintln!("unstuck-desktop: what computer use hides could not be left out of backups");
        }
        left_out
    })
}

/// Before an engine starts.
pub(crate) fn prepare(_state: &Path) {
    #[cfg(target_os = "macos")]
    leave_out_of_backups(
        _state,
        Path::new("/usr/bin/tmutil"),
        Duration::from_secs(10),
    );
}

/// For the person: the folder and, if it is known, the file that is broken. `says` is the sentence of the engine. When that
/// names none, it is one that cannot be opened.
pub(crate) fn reason(state: &Path, says: &str) -> Value {
    let shown = |path: &Path| path.to_string_lossy().into_owned();
    let mut told = json!({ "folder": shown(state) });
    let file = named(says).map(|name| state.join(name));
    let file = file.or_else(|| cannot_be_opened(state));
    if let Some(file) = file {
        told["file"] = shown(&file).into();
    }
    told
}

/// The names that the engine gives its files are plain ones.
fn named(says: &str) -> Option<String> {
    let (_, about) = says.split_once(BROKEN)?;
    let is_in_name = |c: &char| c.is_ascii_alphanumeric() || "._-".contains(*c);
    let name = about.split_once("the file ")?.1.chars();
    let name: String = name.take_while(is_in_name).collect();
    (!name.is_empty()).then_some(name)
}

fn cannot_be_opened(state: &Path) -> Option<PathBuf> {
    let files = std::fs::read_dir(state).into_iter().flatten().flatten();
    let can_open = |file: &PathBuf| {
        let mut options = std::fs::File::options();
        options.read(true).write(true).open(file).is_ok()
    };
    files.map(|file| file.path()).find(|file| !can_open(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("unstuck-hidden-{}-{name}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// As the engine says it (computer-use/core/src/told.rs).
    fn says_of(name: &str) -> String {
        format!("{BROKEN}, so the agent does not look at it: the file {name} is damaged, missing or cannot be written")
    }

    #[test]
    fn the_person_is_told_the_folder_and_the_file_that_the_engine_names() {
        let folder = Folder::new("told");
        let shown = |path: &Path| path.to_str().unwrap().to_string();
        let expect =
            |name: &str| json!({ "folder": shown(&folder.0), "file": shown(&folder.0.join(name)) });
        for name in ["key", "all.marks"] {
            let says = says_of(name);
            assert_eq!(reason(&folder.0, &says), expect(name));
            let over = format!("lost the connection to the file x: {says}");
            assert_eq!(reason(&folder.0, &over), expect(name));
        }
    }

    #[test]
    fn a_file_that_the_engine_does_not_name_is_one_that_cannot_be_opened() {
        let folder = Folder::new("unnamed");
        let shown = |path: &Path| path.to_str().unwrap().to_string();
        let only_folder = json!({ "folder": shown(&folder.0) });
        // Also when the engine says it in other words some day.
        let says = [
            BROKEN.into(),
            format!("{BROKEN}: the file"),
            format!("{BROKEN}: all.marks"),
        ];
        // What is in a file is only the engine's.
        std::fs::write(folder.0.join("a"), "damaged?").unwrap();
        for says in &says {
            assert_eq!(reason(&folder.0, says), only_folder, "{says}");
        }
        let none = folder.0.join("none");
        assert_eq!(reason(&none, BROKEN), json!({ "folder": shown(&none) }));
        let file = folder.0.join("lock");
        std::fs::create_dir(&file).unwrap();
        for says in &says {
            assert_eq!(
                reason(&folder.0, says),
                json!({ "folder": shown(&folder.0), "file": shown(&file) }),
                "{says}"
            );
        }
    }

    #[test]
    fn the_engine_says_it_in_these_words() {
        let engine = include_str!("../../../../computer-use/core/src/marks.rs");
        assert!(engine.contains(&format!("const BROKEN: &str = \"{BROKEN}")));
        assert!(engine.contains("var(\"PLAN6_STATE\")"));
        let told = include_str!("../../../../computer-use/core/src/told.rs");
        for name in ["key", "all.marks"] {
            assert!(told.contains(&says_of(name)), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_is_for_the_owner_only_and_left_out_of_backups_as_soon_as_that_works() {
        use std::os::unix::fs::PermissionsExt;
        let folder = Folder::new("backups");
        let tool = folder.0.join("tool");
        let said = folder.0.join("said");
        // It fails the first time.
        crate::test_app::script(
            &tool,
            &format!(
                "test -e '{0}'; ok=$?; echo \"$@\" >> '{0}'; exit $ok",
                said.display()
            ),
        );
        let state = folder.0.join("data/state");
        let leave_out = |state: &Path, tool: &Path| {
            let done = leave_out_of_backups(state, tool, Duration::from_secs(20));
            done.join().unwrap()
        };
        assert!(!leave_out(&state, &tool));
        assert!(leave_out(&state, &tool));
        let mode = std::fs::metadata(&state).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let expected = format!("addexclusion {}\n", state.display()).repeat(2);
        assert_eq!(std::fs::read_to_string(&said).unwrap(), expected);
        // The engine is started all the same.
        assert!(!leave_out(
            &folder.0.join("other"),
            &folder.0.join("missing")
        ));
        assert!(folder.0.join("other").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_that_hangs_holds_up_nothing_and_is_ended() {
        let folder = Folder::new("hangs");
        let tool = folder.0.join("tool");
        crate::test_app::script(&tool, "exec sleep 60");
        let state = folder.0.join("state");
        let start = std::time::Instant::now();
        let hangs = leave_out_of_backups(&state, &tool, Duration::from_secs(3));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(state.is_dir(), "before the engine starts");
        assert!(!hangs.join().unwrap());
        assert!(start.elapsed() < Duration::from_secs(30));
    }
}
