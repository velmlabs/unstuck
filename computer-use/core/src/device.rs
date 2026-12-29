//! The one interface every device offers, whether phone or desktop.
use crate::screen::{Kind, Screen, Shot};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Act {
    Tap { i: usize },
    #[serde(rename = "tap")] TapAt { x: i32, y: i32 },
    Long { i: usize },
    /** Double and drag also on phones, the others on desktops only. */ Double { i: usize }, Right { i: usize }, Hover { i: usize }, Drag { i: usize, to: usize },
    /** A shortcut such as "ctrl+s", written as `rules::shortcut` gives it. */ Keys { keys: String },
    Type { i: usize, text: String },
    /** On phones: a button that records. The microphone then hears this file, or without one the video that the camera sees. With `hold` the finger stays on it until the end. */ Record { i: usize, file: String, hold: bool, /** For people. */ #[serde(skip)] what: String },
    Scroll { #[serde(skip_serializing_if = "Option::is_none")] i: Option<usize>, dir: String },
    /** On phones: a finger that starts on this element and goes this way. */ Swipe { i: usize, dir: String },
    /** On phones: two fingers. `out` shows more, smaller. */ Zoom { #[serde(skip_serializing_if = "Option::is_none")] i: Option<usize>, out: bool },
    /** On phones: two fingers turn a quarter, "left" or "right" (clockwise). */ Rotate { #[serde(skip_serializing_if = "Option::is_none")] i: Option<usize>, dir: String },
    /** On phones: put a slider or a wheel on a value. */ Set { i: usize, value: String },
    /** On phones: a slow finger from here, that moves by so many percent of the screen and stops. */ Nudge { #[serde(skip_serializing_if = "Option::is_none")] i: Option<usize>, #[serde(skip_serializing_if = "Option::is_none")] x: Option<i32>, #[serde(skip_serializing_if = "Option::is_none")] y: Option<i32>, dir: String, by: f64 },
    /** On phones: up to the top of the list, then pull it down. */ Refresh,
    Key { key: String },
    HideKeyboard,
    Open { app: String },
    Link { app: String, url: String },
    Share { app: String, text: String },
}
/// What a person's hands do during a takeover: no checks, no waiting. `button`, `Wheel` and `Keys` are for desktops.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Hand {
    Down { x: i32, y: i32, #[serde(skip_serializing_if = "Option::is_none")] button: Option<String> }, Move { x: i32, y: i32 }, Up { x: i32, y: i32, #[serde(skip_serializing_if = "Option::is_none")] button: Option<String> },
    Wheel { x: i32, y: i32, dx: i32, dy: i32 }, Key { key: String }, Keys { keys: String }, Text { text: String },
}
#[derive(Clone, Debug)]
pub struct Acted { pub screen: Screen, pub changed: bool, /** Whether the box holds the whole text, or the recording all that was to be heard. */ pub typed: Option<bool>, /** This step copied something: its number. Every copy has another one, also of the same text. */ pub copied: Option<u64>, /** It copied, but the same text as the owner before it, so nobody can say whose it is. */ pub same: bool }
/// What was copied, and its number.
pub struct Clip { pub text: String, pub number: u64 }
/// A recording of the screen that lies on the device.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tape { pub file: String, pub ms: u64, /** Why it has no sound. */ pub mute: Option<String>, /** The loudest moment, 0 to 1. */ pub peak: f64, /** Something of the owner's lay over the app, such as a notification. */ pub covered: bool }
/// The code for something a person did that may have been lost, because the connection broke.
pub const BROKE: &str = "connection_broke";
#[derive(Debug)]
pub enum DeviceError {
    /// The device did not do it. Safe to look again and decide anew.
    Refused { code: String, why: String, screen: Option<Box<Screen>> },
    /// The connection broke or the driver failed. It is unknown whether the action happened.
    Lost(String),
}
/// The refusal of everything after a stop.
pub const CANCELLED: &str = crate::stop::CANCELLED;
impl DeviceError {
    pub(crate) fn cancelled() -> DeviceError { DeviceError::Refused { code: CANCELLED.into(), why: CANCELLED.into(), screen: None } }
    pub(crate) fn is_cancelled(&self) -> bool { matches!(self, DeviceError::Refused { code, .. } if code == CANCELLED) }
}
/// The refusal while a person uses the desktop's own mouse or keyboard.
pub const PERSON: &str = "person";
/// A WAV file in base64, and how loud its loudest moment was before it was made louder, 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound { pub wav: String, pub peak: f64 }
/// Pictures at even distances and the sound meanwhile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Film { pub shots: Vec<Shot>, pub sound: Option<Sound> }
fn no_notices() -> DeviceError { DeviceError::Refused { code: "no_notices".into(), why: "this connection cannot read notifications".into(), screen: None } }
fn no_tape() -> DeviceError { DeviceError::Refused { code: "no_recording".into(), why: "this connection cannot record the screen".into(), screen: None } }
fn no_clip() -> DeviceError { DeviceError::Refused { code: "no_clip".into(), why: "this connection cannot tell what was copied".into(), screen: None } }
fn no_quick() -> DeviceError { DeviceError::Refused { code: "no_quick".into(), why: "this connection cannot use the quick settings".into(), screen: None } }
/// One of the switches in the quick settings. `on` is missing when it opens something instead.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Tile { pub name: String, pub on: Option<bool> }
/// One of the phone's notifications.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Notice { /** On which of several devices it is. Empty when there is only one. */ #[serde(skip)] pub on: String, pub key: String, pub app: String, pub title: String, pub text: String, pub minutes: u64 }
/// Something that a person did, as Android told it.
#[derive(Clone, Debug, Default, serde::Deserialize, PartialEq)]
#[serde(default)]
pub struct Seen { /** tap, long, swipe (`text` is the way), pinch, type, scroll, back, or page for a window that opened. */ pub what: String, pub app: String, pub name: String, pub text: String, pub password: bool }
/// Pictures for a person who watches. They can be asked for from elsewhere, also while the device is busy with something.
pub trait Eyes: Send + Sync {
    /// The whole screen: its size, and a JPEG as base64. None when it is the same as the last one, unless a `fresh` one is wanted.
    fn peek(&self, fresh: bool) -> Result<Option<([i32; 2], String)>, String>;
}
/// Texts that are hidden by a guess, and what the device calls the places.
#[derive(Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct Unsure { pub texts: Vec<String>, /** One for each of the texts, to say which of them the owner saw. */ pub keys: Vec<String>, /** Places with a text that is too long to show. They stay hidden. */ pub long: usize, pub ids: String }
pub trait Device {
    fn kind(&self) -> Kind { Kind::Android }
    /// None when pictures only come in turn with everything else.
    fn eyes(&mut self) -> Option<std::sync::Arc<dyn Eyes>> { None }
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError>;
    /// Everything there is to see, for a person who takes over. On a desktop `look` shows no more than the front window.
    fn view(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { self.look(shot) }
    /// Wait until the screen comes to rest, at most `ms`.
    fn wait(&mut self, ms: u64) -> Result<Screen, DeviceError>;
    /// The full text of a field on screen `number`.
    fn text(&mut self, i: usize, number: u64) -> Result<String, DeviceError>;
    /// Act on screen `number`. With `exact`, refuse if anything at all has changed since.
    fn act(&mut self, act: &Act, number: u64, exact: bool) -> Result<Acted, DeviceError>;
    /// Every app that can be opened.
    fn apps(&mut self) -> Result<Vec<String>, DeviceError> { Err(DeviceError::Refused { code: "no_list".into(), why: "this connection cannot list the apps; name them in rules.apps instead of \"*\"".into(), screen: None }) }
    /// Record what the device itself plays, for `ms`.
    fn listen(&mut self, _ms: u64) -> Result<Sound, DeviceError> { Err(DeviceError::Refused { code: "no_sound".into(), why: "this connection cannot record sound".into(), screen: None }) }
    /// Let the cameras see this picture or video, a file on the device.
    fn camera(&mut self, _file: &str) -> Result<(), DeviceError> { Err(DeviceError::Refused { code: "no_camera".into(), why: "this connection has no camera that can be shown something".into(), screen: None }) }
    /// Tap this element, then record what the device plays until it is quiet, at most `ms`.
    fn hear(&mut self, _i: usize, _number: u64, _ms: u64) -> Result<Sound, DeviceError> { Err(DeviceError::Refused { code: "no_sound".into(), why: "this connection cannot record sound".into(), screen: None }) }
    /// What waits in the notifications of these apps, the newest first, and how many others have.
    fn notices(&mut self, _apps: &[String]) -> Result<(Vec<Notice>, usize), DeviceError> { Err(no_notices()) }
    /// Open one of them, by its key.
    /// Nobody wants to know of notifications any more.
    fn unheard(&mut self) {}
    fn open_notice(&mut self, _apps: &[String], _key: &str) -> Result<Screen, DeviceError> { Err(no_notices()) }
    /// With apps: from now on, write down what a person does in them. Without: stop, and give it back.
    fn follow(&mut self, _apps: Option<&[String]>) -> Result<Vec<Seen>, DeviceError> { Err(DeviceError::Refused { code: "no_follow".into(), why: "watching what you do needs a phone with our own driver".into(), screen: None }) }
    /// The text that was copied last, such as by a button "Copy link". With `own`, only if it is still what the step with that number copied.
    fn clip(&mut self, _own: Option<u64>) -> Result<Clip, DeviceError> { Err(no_clip()) }
    /// The same without the text.
    fn ours(&mut self, _own: u64) -> Result<(), DeviceError> { Err(no_clip()) }
    /// The owner saw what they had copied and allowed it: it may be shown from now on.
    fn lend(&mut self, _number: u64) -> Result<(), DeviceError> { Err(no_clip()) }
    /// What the device hides although it only guesses that the owner copied it. For a question to the owner, and for nobody else.
    fn unsure(&mut self) -> Result<Unsure, DeviceError> { Ok(Unsure::default()) }
    /// What they said to that. After a yes it is not hidden any more, after a no it stays hidden and nobody asks again.
    fn settle(&mut self, _ids: &str, _yes: bool, _texts: &str) -> Result<(), DeviceError> { Ok(()) }
    /// Whether the next goal is one of the owner's own. What they allowed is shown to no other.
    fn whose(&mut self, _own: bool) -> Result<(), DeviceError> { Ok(()) }
    /// Someone else had the device: what our own steps copied before counts no longer.
    /// After a break: hide what the owner copied, wherever it is on the screen now. The driver before may have brought it up.
    fn forget_clip(&mut self) -> Result<(), DeviceError> { Ok(()) }
    /// Like `act`, for a step that pastes: only if what was copied last has this number.
    fn paste(&mut self, _act: &Act, _number: u64, _exact: bool, _clip: u64) -> Result<Acted, DeviceError> { Err(no_clip()) }
    /// The quick settings and how they stand.
    fn quick(&mut self) -> Result<Vec<Tile>, DeviceError> { Err(no_quick()) }
    /// Switch one of them. Gives back how it stands then.
    fn switch(&mut self, _name: &str, _on: bool) -> Result<(Screen, bool), DeviceError> { Err(no_quick()) }
    /// Pictures of the next `ms`, one every `every`. Without a way to record, only pictures.
    fn film(&mut self, ms: u64, every: u64, _sound: bool) -> Result<Film, DeviceError> {
        let mut f = Film::default(); let start = std::time::Instant::now();
        for k in 0..ms.div_ceil(every.max(1)) { if !crate::stop::nap(std::time::Duration::from_millis(k * every).saturating_sub(start.elapsed())) { return Err(DeviceError::cancelled()); } match self.look(true) { Ok((_, s)) => f.shots.extend(s), Err(DeviceError::Refused { .. }) => break, Err(e) => return Err(e) } } Ok(f)
    }
    /// Record the screen with what the device itself plays, for at most `ms`, while other things go on.
    fn tape(&mut self, _ms: u64, _sound: bool) -> Result<(), DeviceError> { Err(no_tape()) }
    /// Stop that. Whoever gets the file deletes it from the device.
    fn taped(&mut self) -> Result<Tape, DeviceError> { Err(no_tape()) }
    /// Give the recording up. Nothing of it stays.
    fn untape(&mut self) {}
    /// The screen, with a picture as large as there is.
    fn snap(&mut self) -> Result<(Screen, Option<Shot>), DeviceError> { self.look(true) }
    /// Pass on what a person does.
    fn hand(&mut self, _: &Hand) -> Result<(), DeviceError> { Err(DeviceError::Refused { code: "no_hands".into(), why: "a takeover needs our own driver, not Appium".into(), screen: None }) }
}
