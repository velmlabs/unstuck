//! What the engine remembers of a shared folder, in the folder that `copy.toml` names as its `runs`: how each file looked
//! when it was last the same on both sides. With that, a file that changed on one side takes the place of the other one.
//! Without it, two different files are both kept, and a file that was deleted on one side comes back. So only what may not
//! be true is forgotten.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

/// The names of its files start with this. The rest is made of the serial of the phone.
const PREFIX: &str = "files-";

/// Is there while a copy goes on, and until it was looked at. When it is still there before the next one, the app ended in
/// between.
const UNCHECKED: &str = "unchecked";
/// Is there from when all was forgotten until a copy has ended well.
const FORGOTTEN: &str = "forgotten";

/// What is remembered while one copy goes on.
pub struct Record {
    folder: PathBuf,
    before: Notes,
    /// What was known was forgotten since the last copy that ended well.
    pub(super) is_anew: bool,
}

/// The names of the files and what is in them.
type Notes = BTreeMap<String, String>;

/// How a file looked: its size, and the time of its last change.
type Mark = (u64, i64);

#[derive(Deserialize)]
struct Same {
    here: Mark,
    there: Mark,
}

impl Record {
    /// Before a copy. `is_same` says whether the last one was for the same phone and folders.
    pub fn begin(folder: &Path, is_same: bool) -> io::Result<Self> {
        let unchecked = folder.join(UNCHECKED);
        if !is_same || unchecked.exists() {
            forget(folder)?;
        }
        fs::create_dir_all(folder)?;
        fs::write(unchecked, "")?;
        Ok(Self {
            folder: folder.into(),
            before: notes(folder),
            is_anew: folder.join(FORGOTTEN).exists(),
        })
    }

    /// Of `files`, named below the shared folder, those that were known, with its name before theirs.
    pub(super) fn forget_files(&self, files: &[String]) -> Vec<String> {
        self.forget_where(|name, _| files.iter().any(|file| file == name))
    }

    /// Forgets the files that are shorter here than on the phone, although they are noted to be the same: the phone went
    /// away while they were fetched, or the disk here was full. Whether there was one.
    pub(super) fn forget_cut(&self) -> bool {
        let is_cut = |_: &str, file: &Value| {
            Same::deserialize(file).is_ok_and(|same| same.here.0 < same.there.0)
        };
        !self.forget_where(is_cut).is_empty()
    }

    fn forget_where(&self, is_it: impl Fn(&str, &Value) -> bool) -> Vec<String> {
        let mut forgotten = vec![];
        for (file, text) in notes(&self.folder) {
            let mut noted: Value = serde_json::from_str(&text).unwrap_or_default();
            let before = forgotten.len();
            // A newer engine has them one level deeper, and says more about them.
            let folders = match noted.get("known") {
                Some(_) => &mut noted["known"],
                None => &mut noted,
            };
            for (folder, files) in folders.as_object_mut().into_iter().flatten() {
                let Some(files) = files.as_object_mut() else {
                    continue;
                };
                files.retain(|name, file| {
                    let is_it = is_it(name, file);
                    if is_it {
                        forgotten.push(format!("{folder}/{name}"));
                    }
                    !is_it
                });
            }
            let file = self.folder.join(file);
            if forgotten.len() > before && write(&file, &noted.to_string()).is_err() {
                // Rather nothing than what may not be true.
                let _ = fs::remove_file(file);
            }
        }
        forgotten
    }

    pub(super) fn is_changed(&self) -> bool {
        notes(&self.folder) != self.before
    }

    /// A copy ended well, and the person reads what was forgotten before it.
    pub(super) fn told(&self) {
        let _ = fs::remove_file(self.folder.join(FORGOTTEN));
    }

    /// After the copy. What cannot be deleted now is deleted before the next one.
    pub(super) fn end(self, keep: bool) {
        if keep || forget(&self.folder).is_ok() {
            let _ = fs::remove_file(self.folder.join(UNCHECKED));
        }
    }
}

/// All of it or nothing, also when the app ends.
fn write(file: &Path, text: &str) -> io::Result<()> {
    let new = file.with_file_name("app.new");
    fs::write(&new, text)?;
    fs::rename(new, file)
}

/// What cannot be read is empty here.
fn notes(folder: &Path) -> Notes {
    let text = |file: &Path| String::from_utf8(fs::read(file).ok()?).ok();
    let note = |file: PathBuf| {
        let name = file.file_name()?.to_str()?.to_string();
        Some((name, text(&file).unwrap_or_default()))
    };
    files(folder)
        .unwrap_or_default()
        .into_iter()
        .filter_map(note)
        .collect()
}

/// All of it. `folder` may be missing.
pub(crate) fn forget(folder: &Path) -> io::Result<()> {
    let files = files(folder)?;
    if !files.is_empty() {
        // A full disk may refuse this, and must not keep the rest from being deleted.
        let _ = fs::write(folder.join(FORGOTTEN), "");
    }
    for file in files {
        gone(fs::remove_file(file))?;
    }
    Ok(())
}

fn files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        entries => entries?.collect::<io::Result<Vec<_>>>()?,
    };
    let is_mine = |entry: &fs::DirEntry| {
        let name = entry.file_name();
        name.as_encoded_bytes().starts_with(PREFIX.as_bytes())
    };
    let mine = entries.iter().filter(|entry| is_mine(entry));
    Ok(mine.map(|entry| entry.path()).collect())
}

fn gone(removed: io::Result<()>) -> io::Result<()> {
    removed.or_else(|e| match e.kind() {
        ErrorKind::NotFound => Ok(()),
        _ => Err(e),
    })
}
