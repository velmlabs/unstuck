//! What every operating system has to offer. `driver.rs` does the thinking and knows none of them.
use std::time::Duration;

/// Left, top, right, bottom, in the units the system counts clicks in.
pub type Area = [i32; 4];
pub type At = (i32, i32);
pub fn inside(a: &Area, (x, y): At) -> bool { x >= a[0] && x < a[2] && y >= a[1] && y < a[3] }
pub fn cross(a: &Area, b: &Area) -> Area { [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])] }
pub fn join(a: &Area, b: &Area) -> Area { [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])] }
pub fn empty(a: &Area) -> bool { a[2] <= a[0] || a[3] <= a[1] }
pub fn center(a: &Area) -> At { ((a[0] + a[2]) / 2, (a[1] + a[3]) / 2) }
pub fn space(a: &Area) -> i64 { if empty(a) { 0 } else { (a[2] - a[0]) as i64 * (a[3] - a[1]) as i64 } }

/// A window on the screen, whoever it belongs to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Win { pub id: u64, pub pid: u32, pub area: Area, pub title: String, /** What its app calls itself, as `App::names` may hold it. */ pub class: String }
/// What an app told the person in a small message at the edge of the screen. `from` holds what the app calls itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note { pub from: Vec<String>, pub title: String, pub text: String }
/// Why a recording that was not to have sound has none.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub const NO_SOUND: &str = "it would hold what every program on this desktop plays, so it needs a [music] block in the settings";
/// Messages with their number and age, and how many came from other apps.
pub type Told = (Vec<(u64, Note, Duration)>, usize);
/// Whether a message may be kept, by the names of its app.
pub type May = std::sync::Arc<dyn Fn(&[String]) -> bool + Send + Sync>;
/// Something an app shows, in the order the app lists it.
#[derive(Clone, Debug, Default)]
pub struct Node<H> {
    pub handle: H, pub parent: Option<usize>, pub role: &'static str, pub name: String, pub value: String, pub hint: String, pub help: String, pub id: String, pub area: Option<Area>,
    pub visible: bool, pub enabled: bool, pub focused: bool, pub active: bool, pub editable: bool, pub password: bool, pub checked: bool, pub selected: bool, /** The app offers to press it. */ pub press: bool,
}
/// An installed app. The first name is the one we use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App { pub names: Vec<String>, /** How the system starts it. */ pub start: Vec<String> }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button { Left, Middle, Right }
#[derive(Clone, Debug, PartialEq)]
pub enum Input { Click(At, Button, u32), Move(At), Down(Button), Up(Button), Drag(At, At), /** Notches right and down. */ Wheel(At, i32, i32), /** "ctrl+s" */ Keys(String), Text(String) }
/// The whole desktop, 4 bytes a pixel. It can have more pixels than the desktop has units.
#[derive(Clone, Debug, Default)]
pub struct Image { pub width: usize, pub height: usize, pub rgba: Vec<u8> }

/// In the order the app lists them, and whether there was more than could be read.
pub type Nodes<H> = (Vec<Node<H>>, bool);

/// A recording that goes on. Dropped, it leaves nothing behind.
pub trait Film { /** End it: the file, the loudest moment from 0 to 1, and why it has no sound. */ fn end(self: Box<Self>) -> Result<(String, f64, Option<String>), String>; }
pub trait Desk {
    type Handle: Clone + Default;
    /// Why it cannot work here, such as a permission that is missing.
    fn check(&mut self) -> Result<(), String>;
    /// "linux", "macos" or "windows".
    fn kind(&self) -> &'static str;
    fn area(&mut self) -> Result<Area, String>;
    /// From the top one to the bottom one, with menus and hints.
    fn windows(&mut self) -> Result<Vec<Win>, String>;
    /// The window that gets the keys.
    fn front(&mut self) -> Result<Option<u64>, String>;
    /// The programs that have a window of an app at all, also when it is minimized or hidden.
    fn housed(&mut self) -> Result<Vec<u32>, String>;
    /// The programs that started us, one after the other.
    fn starters(&mut self) -> Vec<u32> { crate::starter::parents() }
    /// What an app shows, in all its windows.
    fn nodes(&mut self, pid: u32) -> Result<Nodes<Self::Handle>, String>;
    fn read(&mut self, h: &Self::Handle) -> Result<String, String>;
    fn write(&mut self, h: &Self::Handle, text: &str) -> Result<(), String>;
    /// Marks this part of a text, counted in UTF-16, and says what is marked then.
    fn mark(&mut self, h: &Self::Handle, from: u32, to: u32) -> Result<String, String>;
    fn focused(&mut self, h: &Self::Handle) -> bool;
    fn input(&mut self, i: &Input) -> Result<(), String>;
    fn picture(&mut self) -> Result<Image, String>;
    fn apps(&mut self) -> Vec<App>;
    fn start(&mut self, app: &App, url: Option<&str>) -> Result<(), String>;
    fn raise(&mut self, w: &Win) -> Result<(), String>;
    /// The text that was copied last. An error says why there is none; "secret" when an app marked it so, unless `all`: that is only for the guard and never leaves this program.
    fn clip(&mut self, all: bool) -> Result<String, String>;
    /// A number that changes with every copy, also of the same text, and where the system says so the program that copied.
    fn stamp(&mut self) -> Result<(u64, Option<u32>), String>;
    /// What the system calls the last copy. Unlike the number, another program or a later one gets the same, and it says nothing about the text. None when there is no such thing, as on Windows and the Mac.
    fn copy(&mut self) -> Option<u64> { None }
    /// Listens to what this computer plays.
    fn ear(&mut self) -> Result<crate::ear::Ear, String>;
    /// Records this part of the desktop, with what the computer plays, for at most so long.
    fn film(&mut self, _: &Area, _ms: u64, _sound: bool) -> Result<Box<dyn Film>, String> { Err("recording the screen works on Linux, Windows and phones so far".into()) }
    /// The messages of apps, the newest first: a number, what it says, and how long ago.
    /// Begins to listen when it is asked for the first time. Only what `may` allows is kept, by the names that the message gives for its app; the rest is counted.
    fn notices(&mut self, may: May) -> Result<Told, String>;
    /// Stop listening, and forget them all.
    fn unheard(&mut self) {}
    /// Since anyone, a person or this program, last used the mouse or keyboard.
    fn idle(&mut self) -> Duration;
}
