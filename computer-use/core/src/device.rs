//! The one interface every device offers, whether phone or desktop.
use crate::screen::{Kind, Screen, Shot};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Act {
    Tap { i: usize },
    #[serde(rename = "tap")] TapAt { x: i32, y: i32 },
    Long { i: usize },
    // these five on desktops only
    Double { i: usize }, Right { i: usize }, Hover { i: usize }, Drag { i: usize, to: usize },
    /** A shortcut such as "ctrl+s", written as `rules::shortcut` gives it. */ Keys { keys: String },
    Type { i: usize, text: String },
    Scroll { #[serde(skip_serializing_if = "Option::is_none")] i: Option<usize>, dir: String },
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
pub struct Acted { pub screen: Screen, pub changed: bool, pub typed: Option<bool> }
#[derive(Debug)]
pub enum DeviceError {
    /// The device did not do it. Safe to look again and decide anew.
    Refused { code: String, why: String, screen: Option<Box<Screen>> },
    /// The connection broke or the driver failed. It is unknown whether the action happened.
    Lost(String),
}
/// The refusal while a person uses the desktop's own mouse or keyboard.
pub const PERSON: &str = "person";
/// A WAV file in base64, and how loud its loudest moment was before it was made louder, 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound { pub wav: String, pub peak: f64 }
/// Pictures at even distances and the sound meanwhile.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Film { pub shots: Vec<Shot>, pub sound: Option<Sound> }
pub trait Device {
    fn kind(&self) -> Kind { Kind::Android }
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
    /// Pictures of the next `ms`, one every `every`. Without a way to record, only pictures.
    fn film(&mut self, ms: u64, every: u64) -> Result<Film, DeviceError> {
        let mut f = Film::default(); let start = std::time::Instant::now();
        for k in 0..ms.div_ceil(every.max(1)) { std::thread::sleep(std::time::Duration::from_millis(k * every).saturating_sub(start.elapsed())); match self.look(true) { Ok((_, s)) => f.shots.extend(s), Err(DeviceError::Refused { .. }) => break, Err(e) => return Err(e) } } Ok(f)
    }
    /// Pass on what a person does.
    fn hand(&mut self, _: &Hand) -> Result<(), DeviceError> { Err(DeviceError::Refused { code: "no_hands".into(), why: "a takeover needs our own driver, not Appium".into(), screen: None }) }
}
