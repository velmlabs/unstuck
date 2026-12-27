//! Why a copy failed, in the words of adb, of the phone's shell or of this computer's system, and in plain ones.

use super::Copied;

const NOT_CONNECTED: &str = "The phone is not connected. Connect it and try once more.";
const NOT_ALLOWED: &str =
    "The phone does not allow this computer yet. Unlock the phone and tap Allow.";
const NOT_WRITTEN: &str = "The folder on the phone cannot be written. Choose another one.";
const NO_SPACE: &str = "There is not enough space on the phone or on this computer.";
const PHONE_FULL: &str =
    "The phone is full: less than 100 MB is free. Make space on it and try once more.";
const COMPUTER_FULL: &str =
    "This computer's disk is full: less than 100 MB is free. Make space on it and try once more.";
const STOOD_STILL: &str = "Nothing moved for 5 minutes, so copying was ended. What has arrived stays. The next copy may compare all files first, which takes longer.";
const CUT: &str = "A file from the phone did not arrive whole here. The next copy brings it once more, with \"(phone)\" in its name.";
const NO_SIGN: &str = "The phone did not say for 30 minutes whether the copy goes on, so it was ended. What has arrived stays. The next copy may compare all files first, which takes longer.";
/// Of a file that only the memory of the phone still has all of, not its disk, or that has holes. After its name.
pub(super) const DOUBTFUL: &str = "the phone may not have all of it. Restart the phone. If this comes back, delete or move the file on the phone";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Trouble {
    NotConnected,
    NotAllowed,
    /// On one of the two.
    NoSpace,
    NotWritten,
    PhoneFull,
    ComputerFull,
    StoodStill,
    /// A file here is shorter than on the phone.
    Cut,
    /// Nor did the phone say whether it goes on.
    NoSign,
}

impl Trouble {
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::NotConnected => NOT_CONNECTED,
            Self::NotAllowed => NOT_ALLOWED,
            Self::NoSpace => NO_SPACE,
            Self::NotWritten => NOT_WRITTEN,
            Self::PhoneFull => PHONE_FULL,
            Self::ComputerFull => COMPUTER_FULL,
            Self::StoodStill => STOOD_STILL,
            Self::Cut => CUT,
            Self::NoSign => NO_SIGN,
        }
    }
}

pub(crate) fn trouble(said: &str) -> Option<Trouble> {
    let has = |any: &[&str]| any.iter().any(|part| said.contains(part));
    // Only the last part is the reason: the names of files before it can be anything.
    let reason = said.rsplit(": ").next().unwrap_or_default();
    let is = |any: &[&str]| any.iter().any(|start| reason.starts_with(start));
    if is(&[
        "No space left on device",
        "Disk quota exceeded",
        "Quota exceeded",
    ]) || has(&["(os error 28)", "(os error 112)", "(os error 122)"])
    {
        return Some(Trouble::NoSpace);
    }
    // The last line of what adb says about a phone that asks.
    if said.contains("check for a confirmation dialog on your device") {
        return Some(Trouble::NotAllowed);
    }
    let adb = ["adb: ", "error: "]
        .iter()
        .find_map(|by| said.strip_prefix(by));
    if let Some(adb) = adb {
        let is_gone = adb.starts_with("device '") && adb.ends_with("' not found");
        return match adb {
            "device offline" | "device still connecting" => Some(Trouble::NotConnected),
            _ if is_gone || adb.starts_with("no devices") => Some(Trouble::NotConnected),
            _ if adb.starts_with("device unauthorized") => Some(Trouble::NotAllowed),
            "device still authorizing" => Some(Trouble::NotAllowed),
            _ => None,
        };
    }
    // `find` only reads. What this computer's own system says has a number at its end.
    let could_not_write = [
        "Permission denied",
        "Operation not permitted",
        "Read-only file system",
        "File exists",
        "Not a directory",
    ];
    let is_on_phone = !said.starts_with("find: ") && !reason.contains("(os error ");
    (is_on_phone && is(&could_not_write)).then_some(Trouble::NotWritten)
}

/// The file that was left out, and why, unless the program says that in plain words of its own.
pub(crate) fn odd_reason(said: &str) -> Option<(&str, &str)> {
    const PLAIN: [&str; 6] = [
        DOUBTFUL,
        "its name does not work on every system",
        "there is a link or folder in its place here",
        "it did not arrive whole, or changed meanwhile",
        "it is gone again",
        "larger than ",
    ];
    // No name that is copied has a colon in it.
    let (file, reason) = said.split_once(": ")?;
    let is_plain = said.starts_with('"') || PLAIN.iter().any(|plain| reason.starts_with(plain));
    (!is_plain).then_some((file, reason))
}

/// When the phone goes away or a disk is full on the way, the program leaves out files and still ends well.
pub(super) fn went_away(copied: &Copied) -> Option<Trouble> {
    copied.skipped.iter().find_map(|said| {
        let found = trouble(odd_reason(said)?.1)?;
        (found != Trouble::NotWritten).then_some(found)
    })
}
