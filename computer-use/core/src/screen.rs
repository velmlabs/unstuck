//! What is on the screen, as the driver reports it. On a desktop that is the front window with its menus and dialogs.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind { #[default] Android, Linux, Macos, Windows }
impl Kind {
    /// The computer this program runs on.
    pub fn here() -> Kind { if cfg!(target_os = "macos") { Kind::Macos } else if cfg!(windows) { Kind::Windows } else { Kind::Linux } }
    pub fn desktop(self) -> bool { self != Kind::Android }
    /// What the owner calls it.
    pub fn word(self) -> &'static str { if self.desktop() { "computer" } else { "phone" } }
    /// Who asks for permissions.
    pub fn system(self) -> &'static str { match self { Kind::Android => "Android", Kind::Macos => "macOS", Kind::Windows => "Windows", Kind::Linux => "the system" } }
    /// What a picture shows.
    pub fn picture(self) -> &'static str { if self.desktop() { "a window on a computer" } else { "a phone's screen" } }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Element {
    pub i: usize, pub kind: String, #[serde(rename = "box")] pub area: [i32; 4],
    pub text: String, pub label: String, pub hint: String, #[serde(rename = "ref")] pub id: String,
    /// Full length of `text`, when the driver cut it.
    pub length: Option<usize>,
    pub edit: bool, pub tap: bool, pub scroll: bool, pub password: bool,
    pub checked: bool, pub selected: bool, pub focused: bool, pub off: bool,
    /// Of a slider: from, to, now.
    pub range: Option<[f64; 3]>,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Screen { pub number: u64, pub app: String, /** Of the front window, on a desktop. */ #[serde(skip_serializing_if = "String::is_empty")] pub title: String, #[serde(skip)] pub kind: Kind, pub keyboard: bool, pub cut: bool, /** Messages that the app showed for a moment after the last action. */ #[serde(skip_serializing_if = "Vec::is_empty")] pub said: Vec<String>, /** The device waits for its owner's PIN or password. */ #[serde(skip_serializing_if = "std::ops::Not::not")] pub locked: bool, /** Why the app in front has no list. */ #[serde(skip_serializing_if = "String::is_empty")] pub unread: String, /** A step brought up what the owner had copied. The device hides it and says only that. */ #[serde(skip_serializing_if = "std::ops::Not::not")] pub theirs: bool, /** That step was taken back. */ #[serde(skip_serializing_if = "std::ops::Not::not")] pub undone: bool, /** It could not be, and it may have taken the place of words of theirs. */ #[serde(skip_serializing_if = "std::ops::Not::not")] pub lost: bool, /** Something is hidden only by a guess. The owner can settle it; nobody else hears of it. */ #[serde(skip_serializing)] pub unsure: bool, /** What the device hides says something like send, pay or delete, or nobody could look for that. */ #[serde(skip_serializing)] pub risky: bool, /** What the device found in the words that it hides. It never goes further than the rules. */ #[serde(skip_serializing)] pub stop: Option<Stop>, pub size: [i32; 2], pub elements: Vec<Element> }
/// Why only the owner can deal with a screen whose text is hidden.
#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)] #[serde(rename_all = "lowercase")] pub enum Stop { /** A sign-in or security check, or nobody could look for one. */ Check, Password }
/// A JPEG in base64 and its size, which can be smaller than the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot { pub jpeg: String, pub size: [i32; 2] }

/// What stands in the place of every text that the device hides.
pub const HIDDEN: &str = "(hidden)";
impl Element {
    /// Nobody here can say what it is. An app may show the same word, which only costs a question.
    pub fn hidden(&self) -> bool { self.text == HIDDEN }
    pub fn center(&self) -> (i32, i32) { ((self.area[0] + self.area[2]) / 2, (self.area[1] + self.area[3]) / 2) }
    pub fn holds(&self, (x, y): (i32, i32)) -> bool { self.area[0] <= x && x < self.area[2] && self.area[1] <= y && y < self.area[3] }
    fn space(&self) -> i64 { (self.area[2] - self.area[0]) as i64 * (self.area[3] - self.area[1]) as i64 }
    /// How a person would call it. Empty when nothing on screen says what it is.
    pub fn name(&self) -> &str { [&self.label, &self.text, &self.hint, &self.id].into_iter().find(|s| !s.trim().is_empty()).map_or("", |s| s.trim()) }
    /// One line for a model.
    pub fn line(&self) -> String {
        let mut o = self.kind.clone();
        for (k, v) in [("", &self.text), (" label=", &self.label), (" hint=", &self.hint), (" id=", &self.id)] {
            if !v.is_empty() { o += if k.is_empty() { " " } else { k }; o += &serde_json::to_string(v).unwrap(); }
        }
        if self.name().is_empty() { o += " (no name)"; }
        if self.edit && self.text.is_empty() { o += if self.password { " (password)" } else { " (empty)" }; }
        for (k, v) in [("text box", self.edit), ("scrolls", self.scroll), ("on", self.checked), ("selected", self.selected), ("focused", self.focused), ("disabled", self.off)] { if v { o += ", "; o += k; } }
        if let Some([a, b, v]) = self.range { o += &format!(", slider from {a} to {b}, now at {}", (v * 100.0).round() / 100.0); }
        if self.tap && !self.edit { o += ", can be tapped"; }
        o
    }
}
impl Screen {
    pub fn get(&self, i: usize) -> Option<&Element> { self.elements.iter().find(|e| e.i == i) }
    /// What a touch at this point would most likely hit: the smallest tappable element there.
    pub fn at(&self, p: (i32, i32)) -> Option<&Element> { self.elements.iter().filter(|e| (e.tap || e.edit) && e.holds(p)).min_by_key(|e| e.space()) }
    /// The same, without anything that an app shows.
    pub fn hidden(&self) -> Screen { Screen { elements: vec![], said: vec![], title: String::new(), ..self.clone() } }
    /// How a model is told what is in front.
    pub fn place(&self) -> String { format!("app {}{}{}", self.app, if self.title.is_empty() { String::new() } else { format!(", window {}", serde_json::to_string(&self.title).unwrap()) }, if self.said.is_empty() { String::new() } else { format!(". After the last action it showed this message for a moment: {}", serde_json::to_string(&self.said.join(" / ")).unwrap()) }) }
    /// For the list of what was done.
    pub fn told(&self) -> String { if self.said.is_empty() { String::new() } else { format!(" (then the app said \"{}\")", self.said.join(" / ").chars().take(200).collect::<String>().replace('\n', " ")) } }
    pub fn lines(&self) -> String { self.elements.iter().map(|e| format!("{} {} at {:?}\n", e.i, e.line(), e.area)).collect() }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_short_message_is_told() {
        let s: Screen = serde_json::from_value(serde_json::json!({"app": "a", "said": ["Saved", "to\n\"B\""]})).unwrap(); assert_eq!(s.place(), "app a. After the last action it showed this message for a moment: \"Saved / to\\n\\\"B\\\"\""); assert_eq!(s.told(), " (then the app said \"Saved / to \"B\"\")"); assert_eq!((s.hidden().place(), Screen::default().told()), ("app a".into(), String::new()));
    }
}
