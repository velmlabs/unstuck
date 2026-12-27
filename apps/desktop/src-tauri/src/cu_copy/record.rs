//! What the engine remembers of a shared folder, in the folder that `copy.toml` names as its `runs`: how each file looked
//! when it was last the same on both sides. With that, a file that changed on one side takes the place of the other one.
//! Without it, two different files are both kept. So it is deleted whenever it may not be true, which costs one full
//! comparison.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// The names of its files start with this. The rest is made of the serial of the phone.
const PREFIX: &str = "files-";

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
