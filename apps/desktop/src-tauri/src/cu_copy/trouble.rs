//! Why a copy failed, in the words of adb, of the phone's shell or of this computer's system, and in plain ones.

use super::Copied;

const NOT_CONNECTED: &str = "The phone is not connected. Connect it and try once more.";
const CONNECTION_LOST: &str = "The connection to the phone was lost. Files that have arrived whole stay. Connect the phone again: the next copy goes on with the rest.";
const NO_ANSWER: &str = "The phone did not answer. The next copy goes on with the rest.";
const STILL_COPYING: &str =
    "An earlier copy with this phone is still finishing. Wait a moment and try once more.";
const NOT_ALLOWED: &str =
    "The phone does not allow this computer yet. Unlock the phone and tap Allow.";
const NOT_WRITTEN: &str = "The folder on the phone cannot be written. Choose another one.";
const NO_SPACE: &str = "There is not enough space on the phone or on this computer.";
const PHONE_FULL: &str =
    "The phone is full: less than 100 MB is free. Make space on it and try once more.";
const COMPUTER_FULL: &str =
    "This computer's disk is full: less than 100 MB is free. Make space on it and try once more.";
const STOOD_STILL: &str = "Nothing moved for some minutes, so copying was ended. Files that have arrived whole stay. The one that was being copied starts over with the next copy.";
const A_LINK: &str = "The shared folder, or a folder that it is in, is a link on the phone or on this computer. Nothing is copied through a link, so choose another folder.";
const NO_SIGN: &str = "The phone did not say for 30 minutes whether the copy goes on, so it was ended. Files that have arrived whole stay. The one that was being copied starts over with the next copy.";

const NOT_PLACED: &str = "it arrived on the phone but could not be put in its place";

/// In MB, as the engine counts it: with what has to stay free.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Space {
    needs: u64,
    has: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Trouble {
    NotConnected,
    /// It was there when the copy began.
    ConnectionLost,
    /// Nobody knows whether it still is.
    NoAnswer,
    /// An engine that outlived the app has not finished its copy.
    StillCopying,
    NotAllowed,
    /// On one of the two.
    NoSpace,
    NotWritten,
    PhoneFull,
    ComputerFull,
    /// The next file does not fit.
    PhoneShort(Space),
    ComputerShort(Space),
    StoodStill,
    /// Nor did the phone say whether it goes on.
    NoSign,
    /// The shared folder or one above it, on one of the two.
    ALink,
}

impl Trouble {
    pub(crate) fn text(self) -> String {
        let short = |whose: &str, Space { needs, has }| {
            format!("{whose} does not have enough space for the next file: {needs} MB must be free, and {has} MB is. Make space on it and try once more.")
        };
        let text = match self {
            Self::NotConnected => NOT_CONNECTED,
            Self::ConnectionLost => CONNECTION_LOST,
            Self::NoAnswer => NO_ANSWER,
            Self::StillCopying => STILL_COPYING,
            Self::NotAllowed => NOT_ALLOWED,
            Self::NoSpace => NO_SPACE,
            Self::NotWritten => NOT_WRITTEN,
            Self::PhoneFull => PHONE_FULL,
            Self::ComputerFull => COMPUTER_FULL,
            Self::PhoneShort(space) => return short("The phone", space),
            Self::ComputerShort(space) => return short("This computer's disk", space),
            Self::StoodStill => STOOD_STILL,
            Self::NoSign => NO_SIGN,
            Self::ALink => A_LINK,
        };
        text.into()
    }
}

/// What the engine says when the next file does not fit. It ends the copy then.
fn does_not_fit(said: &str) -> Option<Trouble> {
    let (_, said) = said.rsplit_once("there is not enough free space on ")?;
    let (side, said) = said.split_once(": it needs ")?;
    let (needs, has) = said
        .trim_end()
        .strip_suffix(" MB")?
        .split_once(" MB and has ")?;
    let space = Space {
        needs: needs.parse().ok()?,
        has: has.parse().ok()?,
    };
    match side {
        "the phone" => Some(Trouble::PhoneShort(space)),
        "this computer" => Some(Trouble::ComputerShort(space)),
        _ => None,
    }
}

/// In the words of the program, which are plain.
const NOT_WHOLE: &str = "it did not arrive whole";
const GONE: &str = "it was deleted, moved or renamed during the copy";
const LONG: &str = "its name is too long, together with its folders. Give it a shorter one";
const LOST: &str = "the connection to the phone was lost. Check the cable and copy once more";

pub(crate) fn trouble(said: &str) -> Option<Trouble> {
    if let Some(space) = does_not_fit(said) {
        return Some(space);
    }
    if said
        .trim_end()
        .ends_with(" is a link, and nothing is written through one")
    {
        return Some(Trouble::ALink);
    }
    let has = |any: &[&str]| any.iter().any(|part| said.contains(part));
    // Only the last part is the reason: the names of files before it can be anything.
    let reason = said.rsplit(": ").next().unwrap_or_default();
    let is = |any: &[&str]| any.iter().any(|start| reason.starts_with(start));
    if is(&[
        "No space left on device",
        "Disk quota exceeded",
        "Quota exceeded",
    ]) || reason.starts_with("it needs ") && has(&["there is not enough free space on "])
        || has(&["(os error 28)", "(os error 112)", "(os error 122)"])
    {
        return Some(Trouble::NoSpace);
    }
    if said == "another agent is already using this device" {
        return Some(Trouble::StillCopying);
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
    const PLAIN: [&str; 3] = [
        "its name does not work on every system",
        // Also when it changed meanwhile.
        NOT_WHOLE,
        "larger than ",
    ];
    // No name that is copied has a colon in it.
    let (file, reason) = said.split_once(": ")?;
    let is_plain = said.starts_with('"') || PLAIN.iter().any(|plain| reason.starts_with(plain));
    (!is_plain).then_some((file, reason))
}

/// Why one file was left out, in plain words. `None` when nobody knows this reason.
pub(crate) fn left_out_because(reason: &str) -> Option<String> {
    left_out_on(reason, cfg!(windows))
}

/// The same for a system: the numbers of errors are its own.
pub(crate) fn left_out_on(reason: &str, is_windows: bool) -> Option<String> {
    let twin = reason
        .strip_prefix("there is ")
        .and_then(|rest| rest.strip_suffix(" too, and the names differ only in capitals"));
    if let Some(twin) = twin {
        // What to do comes first, since a long text is cut.
        return Some(format!("rename this file or the other one, because their names differ only in capital letters: {twin}"));
    }
    let known = [
        (
            "it changed or came while files were being copied",
            "it changed during the copy. The next copy takes it along",
        ),
        (
            "a folder on the way to it is a link",
            "a folder that it is in is a link on one side, and nothing is copied through links",
        ),
        (
            "there is a link or folder in its place here",
            "a link or a folder is in its place on this computer",
        ),
        (
            "there is a link or folder in its place",
            "a link or a folder is in its place",
        ),
        ("it could not get its place", NOT_PLACED),
        // The same, when the phone says why. Only the first line of it comes here.
        ("mv: ", NOT_PLACED),
    ];
    if let Some((_, plain)) = known.iter().find(|(start, _)| reason.starts_with(start)) {
        return Some((*plain).into());
    }
    // As in `trouble`: only the last part is the reason.
    let last = reason.rsplit(": ").next().unwrap_or_default();
    let number = last
        .rsplit_once("(os error ")
        .and_then(|(_, number)| number.strip_suffix(')'));
    let plain = match number {
        Some(number) => on_this_computer(number.parse().ok()?, is_windows)?,
        None => on_the_phone(reason, last)?,
    };
    Some(plain.into())
}

/// The words before the number are in the language of the system.
fn on_this_computer(number: u32, is_windows: bool) -> Option<&'static str> {
    Some(match (is_windows, number) {
        (false, 17 | 20) | (true, 183) => "there is a file on this computer where its folder has to be. Rename or move that file",
        (false, 1 | 13 | 30) | (true, 5 | 19) => "this computer does not allow Unstuck to read or write it. Check who may use the file and its folder",
        (false, 2) | (true, 2 | 3) => GONE,
        // Linux and macOS.
        (false, 36 | 63) | (true, 206) => LONG,
        (false, 32) => LOST,
        (true, 32 | 33) => "another program has it open. Close it there and copy once more",
        _ => return None,
    })
}

fn on_the_phone(reason: &str, last: &str) -> Option<&'static str> {
    Some(match last {
        "File exists" | "Not a directory" => {
            "there is a file on the phone where its folder has to be. Rename or move that file"
        }
        "Permission denied" | "Operation not permitted" | "Read-only file system" => {
            "the phone does not allow Unstuck to read or write it"
        }
        "No such file or directory" => GONE,
        "File name too long" => LONG,
        "Connection reset by peer" | "Broken pipe" => LOST,
        "closed" if reason.contains("error: ") => LOST,
        _ => return None,
    })
}

/// When the phone goes away or a disk is full on the way, the program leaves out files and still ends well.
pub(super) fn went_away(copied: &Copied) -> Option<Trouble> {
    copied.skipped.iter().find_map(|said| {
        let found = trouble(odd_reason(said)?.1)?;
        match found {
            Trouble::NotWritten => None,
            Trouble::NotConnected => Some(Trouble::ConnectionLost),
            found => Some(found),
        }
    })
}

/// Whether a file was left out for what can be a lost connection. The program does not look for the phone after the last one.
pub(super) fn may_be_lost(copied: &Copied) -> bool {
    copied.skipped.iter().any(|said| {
        let reason = said.split_once(": ").map_or("", |(_, reason)| reason);
        reason.starts_with(NOT_WHOLE) || left_out_because(reason).is_some_and(|why| why == LOST)
    })
}

/// The phone has no program for the checksums, so nothing can be copied with it.
pub(crate) fn cannot_check(reason: &str) -> bool {
    reason.contains("sha256sum: ") && reason.ends_with("not found")
}
