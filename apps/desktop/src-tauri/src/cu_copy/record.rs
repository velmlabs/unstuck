//! What the engine remembers of a shared folder, in the folder that `copy.toml` names as its `runs`: how each file looked
//! when it was last the same on both sides. With that, a file that changed on one side takes the place of the other one.
//! Without it, two different files are both kept. So it is deleted whenever it may not be true, which costs one full
//! comparison.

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

/// What is remembered while one copy goes on.
pub struct Record {
    folder: PathBuf,
    before: Notes,
}

/// The files and what is in them.
type Notes = Vec<(PathBuf, Vec<u8>)>;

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
        })
    }

    /// Whether a file here is shorter than the one on the phone that it is noted to be the same as: the phone went away
    /// while it was fetched, or the disk here was full.
    pub(super) fn has_cut_file(&self) -> bool {
        notes(&self.folder).iter().any(|(_, notes)| {
            let noted: Value = serde_json::from_slice(notes).unwrap_or_default();
            // A newer engine has them one level deeper, and says more about them.
            let folders = noted.get("known").unwrap_or(&noted).as_object();
            let files = folders.into_iter().flat_map(|folders| folders.values());
            let mut files = files.filter_map(Value::as_object).flat_map(|f| f.values());
            files.any(|file| Same::deserialize(file).is_ok_and(|same| same.here.0 < same.there.0))
        })
    }

    pub(super) fn is_changed(&self) -> bool {
        notes(&self.folder) != self.before
    }

    /// After the copy. What cannot be deleted now is deleted before the next one.
    pub(super) fn end(self, keep: bool) {
        if keep || forget(&self.folder).is_ok() {
            let _ = fs::remove_file(self.folder.join(UNCHECKED));
        }
    }
}

/// What cannot be read is empty here.
fn notes(folder: &Path) -> Notes {
    let mut notes: Notes = files(folder)
        .unwrap_or_default()
        .into_iter()
        .map(|file| (fs::read(&file).unwrap_or_default(), file))
        .map(|(text, file)| (file, text))
        .collect();
    notes.sort();
    notes
}

/// `folder` may be missing.
pub(crate) fn forget(folder: &Path) -> io::Result<()> {
    for file in files(folder)? {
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
