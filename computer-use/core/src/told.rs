//! What a model, or an app that hands over goals, may hear about an error. A real error text can name the owner's phone, folders, account or address, so only these sentences go out. The real one goes to the log on this computer.
use std::cell::RefCell;

// The real texts of this thread that nobody has written down yet.
thread_local! { static REAL: RefCell<Vec<String>> = const { RefCell::new(vec![]) }; }
/// More than these are not kept.
const MOST: usize = 20;
/// The real texts since the last time, for the log.
pub fn real() -> Vec<String> { REAL.with(|r| std::mem::take(&mut *r.borrow_mut())) }
/// The first of `all` that is in the text, or by what the text says.
fn tell(real: &str, all: &[&'static str], find: &[(&[&str], &'static str)], other: &'static str) -> &'static str {
    let low = real.to_lowercase(); let own = all.iter().chain(find.iter().map(|f| &f.1)).chain([&other]).find(|s| real.contains(**s)).copied();
    let s = own.unwrap_or_else(|| find.iter().find(|(w, _)| w.iter().any(|w| low.contains(w))).map_or(other, |f| f.1));
    if s != real { REAL.with(|r| { let mut r = r.borrow_mut(); if r.len() < MOST && r.last().is_none_or(|l| l != real) { r.push(real.into()); } }); } s
}

/// Why a file could not be copied, sent or kept.
pub fn files(real: &str) -> &'static str {
    if real.contains("\"adb\": ") { return tell(real, &[], &[], "the program adb is missing on the owner's computer"); }
    tell(real, &["the program adb is missing on the owner's computer", "a folder on the way to it is a link", "there is a link or folder in its place", "it did not arrive whole", "it is empty", "this connection cannot record the screen", "nothing is kept"], &[
        (&["not enough free space", "no space", "disk full", "quota"], "there is not enough free space"), (AWAY, "the device cannot be reached just now"), (&["permission denied", "operation not permitted", "read-only"], "writing is not allowed there"), (&["no such file", "not found"], "a file or folder is missing")], "it did not work")
}
const AWAY: &[&str] = &["device '", "device \"", "device not found", "no devices", "offline", "unauthorized", "no such container", "is not running", "cannot connect", "failed to connect", "connection refused", "connection reset", "daemon", "closed", "broken pipe", "adb", "unreachable", "timed out"];

/// The same as `BROKEN`, with the file that is to blame. Its folder has the owner's name in it.
const LIST: &str = "what has to stay hidden on this device cannot be read or stored, so the agent does not look at it: the file all.marks is damaged, missing or cannot be written";
const KEY: &str = "what has to stay hidden on this device cannot be read or stored, so the agent does not look at it: the file key is damaged, missing or cannot be written";
/// Why the connection to the device broke or could not be made.
pub fn device(real: &str) -> &'static str {
    if let Some((_, e)) = real.split_once(crate::marks::BROKEN) { let f = e.trim_start_matches(':').split(": ").next().unwrap_or_default().trim(); for (n, s) in [("all.marks", LIST), ("key", KEY)] { if f.ends_with(&format!("/{n}")) || f.ends_with(&format!("\\{n}")) { return tell(real, &[], &[], s); } } }
    tell(real, &["the connection is broken", "the connection was made again", "the connection broke while you showed it; please show it again", "another agent is already using this device", LIST, KEY, crate::marks::BROKEN], &[
        (&["paused for its owner"], "it is paused for its owner"), (&["another version than plan6"], "the driver on the device is of another version than plan6"), (&["unauthorized"], "the phone has not allowed this computer yet; its owner has to accept that on the phone"), (&["no answer", "timed out", "does not answer"], "the device did not answer in time"),
        (&["lacks a permission", "permission"], "a permission is missing on the device"), (AWAY, "the device cannot be reached; it may be off or not connected"), (&["did not start", "build it with", "build.sh", "protocol"], "the driver on the device did not start")], "the device reported an error")
}

/// To the person who typed.
pub fn letters(n: usize) -> String { format!("up to {n} letters were not typed; look at the text box before you go on") }
/// To the person who used the device while the connection broke: letters, keys and taps.
pub fn broke(letters: usize, [keys, taps]: [usize; 2]) -> String {
    let s = |n: usize| if n == 1 { "" } else { "s" }; let mut l = vec![];
    if letters > 0 { l.push(format!("up to {letters} letters")); }
    if keys > 0 { l.push(format!("{keys} key{} (such as enter)", s(keys))); }
    if taps > 0 { l.push(format!("{taps} tap{0} or click{0}", s(taps))); }
    let last = l.pop().unwrap_or_default(); let all = if l.is_empty() { last } else { format!("{} and {last}", l.join(", ")) }; format!("the connection broke, and {all} may not have arrived; look at the screen before you go on")
}
/// To the person who typed far too much.
pub const FLOOD: &str = "too much was typed at once, so a part of it was left out; look at the text box before you go on";

/// What a driver says when it does not do something. Its other sentences are its own words about the screen; these codes can come with words of the system.
pub fn refusal(code: &str, why: &str) -> String {
    const OWN: &[&str] = &["the camera did not start", "this phone has no camera that can be shown something. That needs our own phone with Android 15 or later, started anew after the update", "Android did not say what was copied", "nothing was copied on the phone", "what was copied is not text",
        "it could not be told apart or found in the opened notifications", "that notification has no title to find it by", "that notification is gone", "that notification opens nothing", "this Android version has another way to open notifications", "Android does not show the notifications of this phone to the agent",
        "Android recorded no picture", "Android recorded nothing", "Android's own screen recorder does not run on this phone", "nothing is being recorded", "the connection broke during the recording", "Android did not start the recording", "listening needs Android 12 or later", "was started from"];
    let of = |other| tell(why, OWN, &[(&["ffmpeg"], "it needs the program ffmpeg there")], other);
    match code {
        "no_app" => if why.contains("was started from") { "plan6 itself was started from that app, so it is never read or used" } else { tell(why, &[], &[], "that app is not installed or cannot be opened") }.into(),
        "not_opened" => of("the app was started, but its window did not come up in time").into(), "no_clip" => of("what was copied cannot be read").into(), "no_sound" => of("the sound cannot be recorded").into(), "no_recording" => of("the screen could not be recorded").into(),
        "no_screenshot" => of("there is no picture of the screen").into(), "no_notice" => of("that notification could not be opened").into(), "no_notices" => of("the notifications cannot be read there").into(), "no_camera" => of("nothing can be shown to the camera").into(),
        "old_screen" | "covered" | "off_screen" | "not_yours" | "password" | "not_editable" | "no_element" | "bad_request" | "not_settable" | "not_set" | "no_switch" | "not_taken" | "not_recording" | "not_typed" | "not_supported" | "gone" | "no_quick" | "no_follow" | "no_hands" | "no_list" | crate::stop::CANCELLED => why.into(),
        _ => of("the device refused it").into(),
    }
}

/// Why a model gave no answer.
pub fn model(real: &str) -> &'static str {
    tell(real, &["no voice is set up", "these ears do not understand speech", "the answer was cut off", crate::stop::CANCELLED], &[
        (&["environment variable", "answered 401", "answered 403", "must start with https", "unclosed {"], "its key or address in the settings does not work, so trying again changes nothing"), (&["answered 429", "answered 402", "credit", "quota"], "it takes no more requests just now"), (&["declined this request"], "it declined this request"),
        (&["did not call", "no usable plan", "unreadable", "could not be read"], "its answer could not be used"), (&["not at cloudflare"], "speech needs a [music] model at Cloudflare")], "it could not be reached")
}
/// A model that cannot even be asked.
pub fn unusable(real: &str) -> String { format!("a model cannot be used: {}", model(real)) }
/// The file with what was learned about apps.
pub fn memory(real: &str) -> &'static str { tell(real, &[], &[], "what was learned about apps cannot be read; the owner can repair or delete that file") }
/// Why a goal could not begin.
pub fn begin(real: &str) -> String { if real.contains(crate::marks::BROKEN) { device(real).into() } else if ["environment variable", "must start with https", "unclosed {"].iter().any(|w| real.contains(w)) { unusable(real) } else if real.contains("Repair or delete it") { "a file with settings or notes cannot be read; the owner can repair or delete it".into() } else { device(real).into() } }
/// How a goal ended, for whoever handed it over. What the planner's server answered stays here.
pub fn ended(why: &str) -> String { const P: &str = "planning model: "; match why.split_once(P) { Some((a, e)) => format!("{a}{P}{}", model(e)), None => why.into() } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_damaged_state_file_is_named_without_its_folder() {
        for f in ["all.marks", "key"] { let e = device(&format!("{}: /home/ana/.local/state/plan6/{f}: it is damaged. If so, delete the files key and *.marks in /home/ana", crate::marks::BROKEN)); assert!(e.contains(crate::marks::BROKEN) && e.contains(&format!("the file {f} ")) && !e.contains("ana"), "{e}"); assert_eq!(device(e), e); }
        assert_eq!(device(&format!("{}: there is no home folder", crate::marks::BROKEN)), crate::marks::BROKEN); real();
    }
    use crate::driver::OLD_DRIVER;
    #[test] fn the_real_text_stays_here() {
        real(); let adb = "adb: device 'R58N30XYZ12' not found"; for t in [files(adb), device(adb), &refusal("no_recording", adb), &refusal("made up", adb), model(adb)] { assert!(!t.contains("R58N") && !t.is_empty(), "{t}"); } assert_eq!(real(), [adb]); assert!(real().is_empty());
        assert_eq!((files(adb), device("error: device unauthorized. R58N")), ("the device cannot be reached just now", "the phone has not allowed this computer yet; its owner has to accept that on the phone"));
        assert_eq!(files("there is not enough free space on the phone: it needs 105 MB and has 3 MB"), "there is not enough free space"); assert_eq!(files("/home/ana/x: No such file or directory"), "a file or folder is missing"); assert_eq!(files("whatever /home/ana"), "it did not work"); assert_eq!(device(OLD_DRIVER), "the driver on the device is of another version than plan6");
        assert_eq!(model("answered 401: account 12ab at https://x"), "its key or address in the settings does not work, so trying again changes nothing"); assert_eq!(ended("planning model: answered 500: secret"), "planning model: it could not be reached"); assert_eq!(ended("the owner did not approve: tap"), "the owner did not approve: tap");
        assert_eq!(refusal("no_app", "/home/ana/app: no such file"), "that app is not installed or cannot be opened"); assert_eq!(refusal("covered", "the keyboard covers that element"), "the keyboard covers that element");
    }
    #[test] fn a_sentence_told_again_stays_the_same_and_is_not_written_down() {
        real(); for e in ["x", "device 'A' not found", "no answer", "permission", "unauthorized", "no space", "the driver did not start: x", OLD_DRIVER] { let (f, d) = (files(e), device(e)); real(); assert_eq!((files(f), device(d)), (f, d)); assert!(real().is_empty()); assert_eq!(device(&format!("lost the connection: {d}")), d); real(); }
        for k in 0..50 { files(&format!("e{k}")); } assert_eq!(real().len(), MOST);
    }
}
