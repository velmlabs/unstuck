//! Where the engines keep what they hide on a device: what was copied, not allowed, and put in by a step anyway. They
//! store only hashes, made with a key that is in the same folder.
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// How the engine says that it cannot read or store that (computer-use/core/src/marks.rs). It names the file only in its
/// log, since an agent could get to read what it says.
pub(crate) const BROKEN: &str = "what has to stay hidden on this device cannot be read or stored";

/// The same for the engines of all devices, as it knows a phone again after it was removed and added. It is outside of
/// the folder with those of the devices, which are deleted with them.
pub(crate) fn state_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("computer-use-state")
}

/// For the person: the folder and, when it can be told from here, the file that is the reason.
pub(crate) fn reason(state: &Path) -> Value {
    let shown = |path: &Path| path.to_string_lossy().into_owned();
    let mut told = json!({ "folder": shown(state) });
    if let Some(file) = broken_file(state) {
        told["file"] = shown(&file).into();
    }
    told
}

/// The first file that the engine would not take. Only looks: whether there is room for a new one stays open.
fn broken_file(state: &Path) -> Option<PathBuf> {
    let (key, lock) = (state.join("key"), state.join("lock"));
    let files = std::fs::read_dir(state).ok()?.flatten();
    let mut marks: Vec<_> = files
        .map(|file| file.path())
        .filter(|path| path.extension().is_some_and(|e| e == "marks"))
        .collect();
    marks.sort();
    if lock.exists() && std::fs::File::options().write(true).open(&lock).is_err() {
        return Some(lock);
    }
    // Without the key nobody can know what is in the others.
    if !is_key(&key) && (key.exists() || !marks.is_empty()) {
        return Some(key);
    }
    marks.into_iter().find(|file| !is_marks(file))
}

fn is_key(file: &Path) -> bool {
    std::fs::read_to_string(file)
        .is_ok_and(|key| key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn is_marks(file: &Path) -> bool {
    let read = std::fs::read(file).ok();
    read.and_then(|text| serde_json::from_slice::<Value>(&text).ok())
        .is_some_and(|marks| marks["list"].is_array() && marks["new"].is_object())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "0123456789abcdef0123456789abcdef";
    const MARKS: &str = r#"{"list":[],"new":{}}"#;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("unstuck-hidden-{}-{name}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.0.join(name), text).unwrap();
        }

        fn broken(&self) -> Option<String> {
            let file = broken_file(&self.0)?;
            assert_eq!(file.parent(), Some(self.0.as_path()));
            Some(file.file_name()?.to_str()?.into())
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_file_that_the_engine_does_not_take_is_found() {
        let folder = Folder::new("found");
        assert_eq!(folder.broken(), None, "nothing is stored yet");
        folder.write("other.txt", "{");
        folder.write("lock", "");
        folder.write("key", KEY);
        folder.write("b.marks", MARKS);
        assert_eq!(folder.broken(), None);
        for text in ["", "{", "[]", r#"{"list":1,"new":{}}"#, r#"{"list":[]}"#] {
            folder.write("a.marks", text);
            assert_eq!(folder.broken().as_deref(), Some("a.marks"), "{text}");
        }
        folder.write("key", "short");
        assert_eq!(folder.broken().as_deref(), Some("key"));
        std::fs::remove_file(folder.0.join("key")).unwrap();
        assert_eq!(folder.broken().as_deref(), Some("key"), "it is missing");
        for name in ["a.marks", "b.marks"] {
            std::fs::remove_file(folder.0.join(name)).unwrap();
        }
        assert_eq!(folder.broken(), None, "nothing was hidden");
        std::fs::remove_file(folder.0.join("lock")).unwrap();
        std::fs::create_dir(folder.0.join("lock")).unwrap();
        assert_eq!(folder.broken().as_deref(), Some("lock"));
    }

    #[test]
    fn the_person_is_told_the_folder_and_the_file_if_it_is_known() {
        let folder = Folder::new("told");
        let shown = folder.0.to_str().unwrap();
        assert_eq!(reason(&folder.0), json!({ "folder": shown }));
        assert_eq!(
            reason(&folder.0.join("none")),
            json!({ "folder": folder.0.join("none").to_str().unwrap() })
        );
        folder.write("key", "x");
        let file = folder.0.join("key");
        assert_eq!(
            reason(&folder.0),
            json!({ "folder": shown, "file": file.to_str().unwrap() })
        );
    }

    #[test]
    fn the_engine_says_it_in_these_words() {
        let engine = include_str!("../../../../computer-use/core/src/marks.rs");
        assert!(engine.contains(&format!("const BROKEN: &str = \"{BROKEN}")));
        assert!(engine.contains("var(\"PLAN6_STATE\")"));
    }
}
