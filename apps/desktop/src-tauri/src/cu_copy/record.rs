//! What the engine remembers of a shared folder, in the folder that `copy.toml` names as its `runs`: how each file looked
//! when it was last the same on both sides. With that, a file that changed on one side takes the place of the other one.
//! Without it, two different files are both kept, and a file that was deleted on one side comes back.
//!
//! The engine writes all of it, `files-….json`, once in a copy, as `.new` that is then renamed. After each file, once that
//! is stored whole on both sides, it adds a line to `files-….lines`. That one counts only together with the `.json` and for
//! the same folder, and the engine stops reading it at a damaged line, so a stop costs at most the file on its way.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The names of its files start with this. The rest is made of the serial of the phone.
const PREFIX: &str = "files-";

/// Is there from when all was forgotten until a copy has ended well.
const FORGOTTEN: &str = "forgotten";

/// What is remembered while one copy goes on.
pub struct Record {
    folder: PathBuf,
    /// What was known was forgotten since the last copy that ended well.
    pub(super) is_anew: bool,
}

impl Record {
    /// Before a copy. `is_same` says whether the last one was for the same phone and folders.
    pub fn begin(folder: &Path, is_same: bool) -> io::Result<Self> {
        // One that is not finished was never read, and the engine writes it anew.
        let mut finished = files(folder)?.into_iter().filter(|file| is_finished(file));
        if !is_same || !finished.all(|file| is_read(&file)) {
            forget(folder)?;
        }
        fs::create_dir_all(folder)?;
        Ok(Self {
            folder: folder.into(),
            is_anew: folder.join(FORGOTTEN).exists(),
        })
    }

    /// A copy ended well, and the person reads what was forgotten before it.
    pub(super) fn told(&self) {
        let _ = fs::remove_file(self.folder.join(FORGOTTEN));
    }
}

/// Whether the engine reads this file. It says nothing of one from an older version, or a damaged one, and goes on without.
fn is_read(file: &Path) -> bool {
    let raw = fs::read(file).unwrap_or_default();
    serde_json::from_slice::<Value>(&raw).is_ok_and(|noted| noted["known"].is_object())
}

/// All of it: the `.json`, its `.lines` and a `.new` that was not finished. `folder` may be missing.
pub(crate) fn forget(folder: &Path) -> io::Result<()> {
    let files = files(folder)?;
    if files.iter().any(|file| is_finished(file)) {
        // A full disk may refuse this, and must not keep the rest from being deleted.
        let _ = fs::write(folder.join(FORGOTTEN), "");
    }
    for file in files {
        gone(fs::remove_file(file))?;
    }
    Ok(())
}

/// Whether it is the record itself. Neither the lines that were added to it nor a new one that was not finished say
/// anything without it.
fn is_finished(file: &Path) -> bool {
    file.extension()
        .is_some_and(|extension| extension == "json")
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
