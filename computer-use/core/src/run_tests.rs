use super::*;
use super::clip::{NEEDS_OWNER, NOT_COPIED};
use crate::ears::Heard;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

fn b(i: usize, text: &str) -> Element { Element { i, kind: "Button".into(), text: text.into(), tap: true, area: [0, i as i32 * 100, 200, i as i32 * 100 + 50], ..Default::default() } }
fn field(i: usize, hint: &str, text: &str) -> Element { Element { hint: hint.into(), edit: true, ..b(i, text) } }

/// A tiny pretend app: a form with Publish, then a list of posts. What it did is in `acts` and `posts`.
#[derive(Default)]
struct App { page: String, title: String, body: String, posts: Vec<(String, String)>, acts: Vec<Act>, n: u64, last: String, exact: Vec<bool>,
    /// What to do wrong: "lost" loses the connection on Publish, "silent" posts without changing the screen, "ignored" does nothing on Publish, "moves" changes the screen while the owner decides, "drops" loses typed text, "doubts" keeps it but says it did not
    fault: &'static str, keyboard: bool, /** A desktop, and how often a person is still at its mouse. */ desk: bool, busy: usize,
    /// What each recording brings: how loud it is, or why there is none.
    sounds: VecDeque<Result<f64, DeviceError>>,
    /// What the clipboard holds and its number, the number of what the agent's own step copied, and what the button "Copy link" copies. A person copies `later` during the next pause, takeover or question.
    clip: (String, u64), /** A step put it in, and whether that was undone; the device hides it. */ brought: Option<bool>, /** Which numbers were allowed. */ lent: Vec<u64>, /** What the device found in what it hides. */ stop: Option<crate::screen::Stop>, /** The device hides these and only guesses that they are theirs, and what it was told about them. */ guessed: Vec<String>, settled: Vec<bool>, /** For whom each goal is. */ whose: Vec<bool>, /** Which of them the owner let the agent see. */ freed: Vec<String>, ours: u64, link: &'static str, later: Option<&'static str>, /** The owner paused it once. */ held: bool }
impl App { /** Someone copies this. */ fn copies(&mut self, t: &str) { self.clip = (t.into(), self.clip.1 + 1); } }
#[derive(Clone)]
struct Fake(Rc<RefCell<App>>);
impl App {
    fn screen(&mut self) -> Screen {
        let e = match self.page.as_str() {
            "form" if self.link.is_empty() => vec![field(1, "Title", &self.title), field(2, "Body", &self.body), b(3, "Publish"), b(4, "Next")],
            "form" => vec![field(1, "Title", &self.title), field(2, "Body", &self.body), b(3, "Publish"), b(4, "Next"), b(6, "Copy link"), Element { kind: "MenuItem".into(), ..b(7, "Paste") }],
            "editor" => vec![Element { kind: "TextArea".into(), hint: "page".into(), ..field(1, "page", &self.title) }, b(4, "New tab")],
            "long" => vec![b(1, &format!("row {}", self.body.len())), b(2, if self.body.len() == 5 { "About" } else { "other" })],
            "feed" => { let w = if self.fault == "small" { 90 } else { 700 }; let mut v = vec![Element { scroll: true, area: [0, 0, 720, 1200], ..b(1, "list") }, b(3, &format!("row {}", self.body.len()))]; if self.body.len() >= 3 { v.push(Element { area: [0, 200, w, 260], ..b(2, "About") }); } v }
            "two" => vec![Element { scroll: true, area: [0, 0, 700, 900], ..b(1, "page") }, Element { scroll: true, area: [0, 0, 700, 800], ..b(3, "inside it") }, Element { scroll: true, area: [0, 900, 200, 1200], ..b(4, "notes") }, b(2, if self.body.len() == 3 { "About" } else { "other" }), b(5, &format!("row {}", self.body.len()))],
            "list" => self.posts.iter().enumerate().map(|(k, p)| b(k + 1, &p.0)).collect(),
            "system" => vec![field(1, "Title", &self.title), b(4, "Next")],
            "login" => vec![Element { password: true, ..field(1, "Password", "") }, b(2, "Next")],
            "code" => vec![b(1, "Enter the code we sent"), b(2, "Next")],
            "notify" | "photos" => vec![b(1, if self.page == "notify" { "Allow App to send you notifications?" } else { "Allow App to access photos?" }), Element { id: "permission_allow_button".into(), ..b(2, "Allow") }, Element { id: "permission_deny_button".into(), ..b(5, "Don’t allow") }],
            "offer" => vec![b(1, "Save your login info?"), b(2, "Save"), b(5, "Not now")],
            "clock" => { self.lent.push(0); let slow = if self.fault == "slowly" { 12 } else { 1 }; vec![b(1, &format!("Clock {}", self.lent.len() / slow)), b(4, "Next")] }
            // A book, of which "Next" turns the page; in "numbers" only the number of the page is new, in "late" the words come a moment after it. An inbox, where "Next" opens the next message and `back` returns to the same list.
            "book" => { let w = "x".repeat(self.body.len()); if self.fault == "late" && self.n > 0 && self.title != w { self.title = w; return vec_screen(vec![b(4, "Next")], &mut self.n, &mut self.last); } vec![b(1, &if self.fault == "numbers" { format!("Page {} of 30", w.len()) } else { format!("Chapter {w}") }), b(4, "Next")] }
            "inbox" => vec![b(1, "Inbox"), b(4, "Next")], "mail" => vec![b(1, &format!("Message {}", "x".repeat(self.body.len()))), b(2, "Reply")],
            // The same clock beside a menu that opens and closes.
            "clock, menu" => { self.lent.push(0); let mut v = vec![b(1, &format!("Clock {}", self.lent.len())), b(4, "Next")]; if self.body == "open" { v.push(b(5, "Print")); } v }
            "story" => vec![b(1, "The first…"), b(2, "more")],
            "story, all" => vec![Element { length: Some(41), ..b(1, "The first line") }],
            "story, end" => vec![b(1, "and its end."), b(2, "more"), b(3, "The second story is here")],
            "rows" => vec![Element { kind: "ListItem".into(), selected: self.body == "selected", ..b(1, "Meeting") }, b(2, "Next")],
            "tune" => vec![Element { tap: false, range: Some([0.0, 100.0, self.body.parse().unwrap_or(50.0)]), ..b(1, "Brightness") }, Element { kind: "NumberPicker".into(), ..b(2, "Day") }, Element { tap: false, ..b(3, "Trim") }],
            "bank" => vec![b(1, "Next")], "shade" => vec![b(1, "rudi posted a photo")],
            _ => vec![],
        };
        let app = match self.page.as_str() { "home" => "launcher", "frozen" => "", "bank" => "bank", "shade" => "com.android.systemui", "system" | "notify" | "photos" => "com.android.permissioncontroller", _ => "app" };
        let mut e = e; if self.fault == "titled" && self.page == "form" { e.push(Element { tap: false, area: [0, 10, 300, 60], ..b(9, "dewi") }); }
        let mut s = Screen { kind: if self.desk { Kind::Linux } else { Kind::Android }, title: if self.fault == "window" { "(hidden)".into() } else if self.desk { "SECRET title".into() } else { String::new() }, number: 0, app: app.into(), keyboard: self.keyboard, size: [720, 1280], elements: e, locked: self.fault == "locked", ..Default::default() };
        s.stop = self.stop; if self.fault == "masked" && self.page != "home" { for e in &mut s.elements { *e = Element { i: e.i, kind: e.kind.clone(), area: e.area, tap: e.tap, edit: e.edit, text: "(hidden)".into(), ..Default::default() }; } }
        if self.guessed.iter().any(|t| !self.freed.contains(t)) { s.elements.push(b(8, "(hidden)")); s.unsure = self.settled.last() != Some(&false); } else if !self.guessed.is_empty() { s.elements.push(b(8, "shown now")); }
        if let Some(u) = self.brought { s.theirs = true; s.undone = u; s.lost = self.fault == "sneaks, lost"; } let p = format!("{s:?}"); if p != self.last { self.n += 1; self.last = p; } s.number = self.n; s
    }
}
fn vec_screen(elements: Vec<Element>, n: &mut u64, last: &mut String) -> Screen { *n += 1; last.clear(); Screen { number: *n, app: "app".into(), size: [720, 1280], elements, ..Default::default() } }
impl Device for Fake {
    fn kind(&self) -> Kind { self.0.borrow_mut().screen().kind }
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { Ok((self.0.borrow_mut().screen(), shot.then(|| Shot { jpeg: "x".into(), size: [360, 640] }))) }
    fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { let mut a = self.0.borrow_mut(); if a.fault == "thaw" { a.fault = ""; } else if a.page == "frozen" { a.page = "form".into(); } Ok(a.screen()) }
    fn apps(&mut self) -> Result<Vec<String>, DeviceError> { Ok(vec!["app".into(), "bank".into()]) }
    fn listen(&mut self, ms: u64) -> Result<Sound, DeviceError> { assert_eq!(ms, 10_000); self.0.borrow_mut().sounds.pop_front().unwrap_or(Ok(0.5)).map(|peak| Sound { wav: "WAV".into(), peak }) }
    fn notices(&mut self, apps: &[String]) -> Result<(Vec<Notice>, usize), DeviceError> {
        let f = self.0.borrow().fault; if f == "deaf" { return Err(DeviceError::Refused { code: "no_notices".into(), why: "no".into(), screen: None }); } let n = |k: &str, app: &str, title: &str, text: &str, minutes| Notice { on: String::new(), key: k.into(), app: app.into(), title: title.into(), text: text.into(), minutes };
        assert!(!apps.contains(&"*".to_string())); Ok((if f == "quiet" { vec![] } else { vec![n("k1", "app", "Ana liked your photo", "", 0), n("k2", "app", "Budi", "see you\nat 5", 5), n("k3", "app", "Budi", "bring cake", 130), n("k4", "other", "SECRET code", "123456", 1)] }, 3))
    }
    fn open_notice(&mut self, _: &[String], key: &str) -> Result<Screen, DeviceError> { let mut a = self.0.borrow_mut(); a.title = key.into(); if a.fault == "cut" { a.page = "form".into(); return Err(DeviceError::Lost("gone".into())); } a.page = if a.fault == "elsewhere" { "bank" } else { "form" }.into(); Ok(a.screen()) }
    fn quick(&mut self) -> Result<Vec<Tile>, DeviceError> { let a = self.0.borrow(); if a.fault == "deaf" { return Err(DeviceError::Refused { code: "no_quick".into(), why: "no".into(), screen: None }); } Ok([("Wi-Fi", Some(a.title != "Wi-Fi false")), ("Battery Saver", Some(false)), ("Battery Share", Some(false)), ("Alarm", None)].map(|(n, on)| Tile { name: n.into(), on }).to_vec()) }
    fn switch(&mut self, name: &str, on: bool) -> Result<(Screen, bool), DeviceError> { let mut a = self.0.borrow_mut(); a.title = format!("{name} {on}"); if a.fault == "cut" { return Err(DeviceError::Lost("gone".into())); } let is = if a.fault == "stuck" { !on } else { on }; Ok((a.screen(), is)) }
    fn clip(&mut self, own: Option<u64>) -> Result<Clip, DeviceError> { if self.0.borrow().fault == "deaf" { return Err(DeviceError::Refused { code: "no_clip".into(), why: "nothing was copied".into(), screen: None }); }
    if let Some(n) = own { self.ours(n)?; } let a = self.0.borrow(); Ok(Clip { text: a.clip.0.clone(), number: a.clip.1 }) }
    fn text(&mut self, i: usize, _: u64) -> Result<String, DeviceError> { let a = self.0.borrow(); if a.page == "story, all" { return Ok(STORY.into()); } Ok(if i == 1 { a.title.clone() } else { a.body.clone() }) }
    fn act(&mut self, act: &Act, number: u64, exact: bool) -> Result<Acted, DeviceError> {
        let mut a = self.0.borrow_mut(); let before = a.screen();
        let refuse = |code: &str, s: Screen| Err(DeviceError::Refused { code: code.into(), why: code.into(), screen: Some(Box::new(s)) });
        if a.busy > 0 { a.busy -= 1; return refuse(PERSON, before); }
        if before.number != number { return refuse("old_screen", before); }
        if a.keyboard && matches!(act, Act::Tap { i: 3 }) { return refuse("covered", before); }
        a.acts.push(act.clone()); a.exact.push(exact); let mut typed = None;
        match act {
            Act::Set { value, .. } => a.body = value.clone(), Act::Nudge { by, .. } => a.title = by.to_string(),
            Act::Type { i: 1, .. } if a.fault == "breaks" => { a.fault = ""; return Err(DeviceError::Lost("gone".into())); }
            Act::Open { .. } if a.fault == "hidden" => { a.fault = ""; return Err(DeviceError::Refused { code: "not_opened".into(), why: "no window came".into(), screen: None }); }
            Act::Tap { i: 4 } if a.page == "book" => a.body += ".", Act::Tap { i: 4 } if a.page == "inbox" => { a.body += "."; a.page = "mail".into(); } Act::Key { key } if a.page == "mail" && key == "back" => a.page = "inbox".into(),
            Act::Tap { i: 4 } if a.page == "clock, menu" => a.body = if a.body.is_empty() { "open".into() } else { String::new() },
            Act::Tap { i: 4 } if a.fault == "circle" => a.title = if a.title.is_empty() { "other side".into() } else { String::new() },
            Act::Type { i: 2, text } if matches!(a.fault, "shade" | "emptied") => { a.body = text.clone(); typed = Some(true); if a.fault == "shade" { a.page = "shade".into(); } else { a.title.clear(); } a.fault = ""; }
            Act::Key { key } if a.page == "shade" && key == "back" => a.page = "form".into(),
            Act::Open { .. } if a.fault == "gone" && a.page == "home" => { a.fault = ""; a.page = "form".into(); }
            Act::Tap { i: 4 } if matches!(a.fault, "crash" | "loop") => { if a.fault == "crash" { a.fault = ""; } a.page = "bank".into(); }
            Act::Tap { i: 3 } if a.fault == "crash_post" => { a.fault = ""; a.page = "bank".into(); }
            Act::Tap { i: 4 } if a.fault == "freeze" => { a.fault = "thaw"; a.page = "frozen".into(); a.n += 3; }
            Act::Open { .. } => if a.page == "home" || a.page == "bank" { a.page = if matches!(a.fault, "notify" | "photos" | "offer") { a.fault } else { "form" }.into() },
            Act::Tap { i: 5 } if a.fault != "stubborn" => a.page = "form".into(),
            Act::Tap { i: 2 } if a.page == "photos" => a.page = "form".into(),
            Act::Type { i, text } => { let t = if a.fault == "drops" { String::new() } else { text.clone() }; typed = Some(t == *text && a.fault != "doubts"); if *i == 1 { a.title = t } else { a.body = t } }
            Act::Tap { i: 1 } if a.page == "rows" => a.body = "selected".into(), Act::Double { .. } if a.page == "rows" => a.page = "form".into(),
            Act::Tap { i: 2 } if a.page == "story" => a.page = "story, all".into(),
            Act::Scroll { .. } if a.page == "story, all" => a.page = "story, end".into(),
            Act::Scroll { .. } if matches!(a.page.as_str(), "long" | "feed") => if a.body.len() < a.title.len() { a.body += "."; },
            Act::Scroll { i: Some(4), .. } if a.page == "two" => if a.body.len() < 5 { a.body += "."; },
            Act::HideKeyboard => a.keyboard = false,
            Act::Tap { i: 3 } if a.page == "form" && a.fault == "menu" => { a.fault = ""; return Err(DeviceError::Lost("gone".into())); }
            Act::Tap { i: 3 } if a.page == "form" && a.fault != "ignored" => { let p = (a.title.clone(), a.body.clone()); a.posts.push(p); if a.fault == "lost" { return Err(DeviceError::Lost("gone".into())); }
                if a.fault == "brief" { a.title.clear(); a.body.clear(); let mut s = a.screen(); s.said = vec!["Posted".into()]; return Ok(Acted { changed: true, screen: s, typed, copied: None, same: false }); }
                if a.fault != "silent" { a.page = "list".into(); } }
            Act::Tap { i: 6 } if a.fault == "again" => { let s = a.screen(); return Ok(Acted { changed: false, screen: s, typed, copied: None, same: true }); }
            Act::Tap { i: 4 } if a.fault.starts_with("sneaks") => a.brought = Some(a.fault == "sneaks, undone"),
            Act::Tap { i: 6 } => { let l = a.link; a.copies(l); a.ours = a.clip.1; let n = a.ours; let s = a.screen(); return Ok(Acted { changed: false, screen: s, typed, copied: Some(n), same: false }); }
            Act::Tap { i: 7 } | Act::Keys { .. } => { let t = a.clip.0.clone(); a.body += &t; }
            _ => {}
        }
        let s = a.screen(); Ok(Acted { changed: s.number != number, screen: s, typed, copied: None, same: false })
    }
    fn paste(&mut self, act: &Act, number: u64, exact: bool, clip: u64) -> Result<Acted, DeviceError> { if self.0.borrow().clip.1 != clip { return Err(not_ours()); } self.act(act, number, exact) }
    fn whose(&mut self, own: bool) -> Result<(), DeviceError> { self.0.borrow_mut().whose.push(own); Ok(()) }
    fn forget_clip(&mut self) -> Result<(), DeviceError> { let mut a = self.0.borrow_mut(); a.ours = 0; a.brought = None; Ok(()) }
    fn lend(&mut self, n: u64) -> Result<(), DeviceError> { let mut a = self.0.borrow_mut(); if a.clip.1 != n { return Err(not_ours()); } a.lent.push(n); a.brought = None; Ok(()) }
    fn unsure(&mut self) -> Result<Unsure, DeviceError> { let a = self.0.borrow(); let long = |t: &&String| t.len() > 10_000; let l = || a.guessed.iter().enumerate().filter(|(_, t)| !a.freed.contains(t) && !long(t)); Ok(Unsure { long: a.guessed.iter().filter(long).count(), texts: l().map(|t| t.1.clone()).collect(), keys: if a.fault == "old" { vec![] } else { l().map(|t| format!("<{}>", t.0)).collect() }, ids: "77".into() }) }
    fn settle(&mut self, ids: &str, yes: bool, texts: &str) -> Result<(), DeviceError> { assert_eq!(ids, "77"); let mut a = self.0.borrow_mut(); a.settled.push(yes); if yes { let l: Vec<_> = a.guessed.iter().enumerate().filter(|(k, _)| texts.contains(&format!("<{k}>"))).map(|t| t.1.clone()).collect(); a.freed.extend(l); if a.fault == "news" { let n = a.guessed.len(); a.guessed.push(format!("text {n}")); } } else { assert_eq!(texts, ""); } Ok(()) }
    fn ours(&mut self, n: u64) -> Result<(), DeviceError> { let a = self.0.borrow(); if n == a.ours && n == a.clip.1 { Ok(()) } else { Err(not_ours()) } }
}
fn not_ours() -> DeviceError { DeviceError::Refused { code: "not_yours".into(), why: "not yours".into(), screen: None } }
/// Hands out plans in order and keeps what it was told.
#[derive(Default)] struct Plans { next: VecDeque<Vec<Step>>, why: Vec<String>, cost: f64, /** Errors to give first. */ down: Vec<&'static str>, /** The notes it writes. */ notes: VecDeque<serde_json::Value>, wrote: Vec<String>, knew: Vec<String> }
impl Planner for Plans { fn plan(&mut self, s: &Situation) -> Result<Vec<Step>, String> {
    self.knew.push(s.known.into()); if let Some(e) = self.down.pop() { return Err(e.into()); }
    // a script that has ended stands by its "done", without having looked
    if self.next.is_empty() && s.why.contains("You said it is done") { return Ok(vec![step(Do::Wait, "", ""), step(Do::Done, "", "posted")]); }
    self.why.push(format!("{} | {}", s.why, s.done.join("; "))); self.cost += 0.01; self.next.pop_front().ok_or("no more plans".into()) } fn spent(&self) -> f64 { self.cost }
    fn answer(&mut self, t: &Task) -> Result<serde_json::Value, String> { self.wrote.push(t.text.clone()); self.notes.pop_front().ok_or("down".into()) } }
/// Picks the element whose name is the target.
struct Picks { confidence: f64, trick: f64, fail: bool, found: Result<Found, String>, asked: usize, close: Option<(usize, f64)>, /** What the picture says about any fact. */ picture: Option<Result<f64, String>>, /** Answers to `judge`, then None. */ says: VecDeque<f64>, asks: Vec<serde_json::Value>, /** What each of those costs. */ price: f64, /** The same for "is it too early?", then no. */ early: VecDeque<f64>, held: Vec<serde_json::Value>, /** What was checked. */ facts: Vec<String> }
impl Decider for Picks {
    fn pick(&mut self, _: &str, step: &Step, s: &Screen, from: &[usize]) -> Result<Pick, String> { if self.fail { return Err("down".into()); } Ok(Pick { choice: s.elements.iter().find(|e| from.contains(&e.i) && (e.hint == step.target || e.text == step.target)).map(|e| e.i), confidence: self.confidence, trick: self.trick, close: self.close.filter(|c| s.get(c.0).is_some()), ..Default::default() }) }
    fn find(&mut self, _: &Step, _: &Screen, _: &[usize], _: &Shot) -> Result<Found, String> { self.asked += 1; self.found.clone() }
    fn spent(&self) -> f64 { self.asks.len() as f64 * self.price }
    fn judge(&mut self, state: serde_json::Value, _: &str) -> Option<Result<f64, String>> { if !state["next step"].is_null() { self.held.push(state); return Some(Ok(self.early.pop_front().unwrap_or(0.0))); } self.asks.push(state); self.says.pop_front().map(Ok) }
    fn check(&mut self, fact: &str, s: &Screen, shot: Option<&Shot>) -> Result<f64, String> { self.facts.push(fact.into()); if let (Some(r), Some(_)) = (&self.picture, shot) { return r.clone(); } let fact = fact.strip_prefix("This can be seen: ").unwrap_or(fact); Ok(if s.elements.iter().any(|e| e.text == fact) { 1.0 } else { 0.0 }) }
}
/// Gives its scores in order. `asked` holds the themes.
struct Fan { theme: String, scores: VecDeque<Result<f64, String>>, asked: Vec<String> }
impl Ears for Fan {
    fn theme(&self) -> &str { &self.theme } fn long(&self) -> u64 { 10_000 } fn enough(&self) -> f64 { 0.6 } fn spent(&self) -> f64 { self.asked.len() as f64 * 0.001 }
    fn hear(&mut self, wav: &str, theme: &str) -> Result<Heard, String> { assert_eq!(wav, "WAV"); self.asked.push(theme.into()); self.scores.pop_front().expect("one score too few").map(|fits| Heard { fits, singing: 0.1 }) }
}
struct Boss { app: Fake, yes: bool, seen: Vec<Approval>, handed: usize, quit: bool, /** Nobody answers. */ away: bool }
impl Owner for Boss {
    fn unanswered(&self) -> bool { self.away }
    fn approve(&mut self, a: &Approval) -> bool { self.seen.push(a.clone()); let mut p = self.app.0.borrow_mut(); if let Some(t) = p.later.take() { p.copies(t); }
    if p.fault == "moves" { p.fault = ""; p.body = "changed by someone".into(); }
        // the owner answers in a window of the same desktop, which is then in front
        if p.fault.starts_with("elsewhere") { p.page = "bank".into(); if p.fault == "elsewhere, moves" { p.body = "changed by someone".into(); } p.fault = ""; }
        if p.fault == "cancel" { self.quit = true; } self.yes }
    fn pause_point(&mut self, _: &mut dyn Device) -> Result<bool, String> { let mut p = self.app.0.borrow_mut(); if !p.held { return Ok(false); } p.held = false; if let Some(t) = p.later.take() { p.copies(t); } Ok(true) }
    fn hand_over(&mut self, _: &str, _: &mut dyn Device) -> Result<bool, String> { self.handed += 1; { let mut p = self.app.0.borrow_mut(); if let Some(t) = p.later.take() { p.copies(t); } } if self.quit { return Ok(false); } let mut p = self.app.0.borrow_mut(); if p.fault == "locked" { p.fault = ""; return Ok(true); }
        if p.fault != "stuck" { p.page = "form".into(); } Ok(true) }
    fn ask(&mut self, _: &str) -> Option<String> { Some("blue".into()) }
    fn stopped(&self) -> bool { self.quit }
}
fn step(what: Do, target: &str, text: &str) -> Step { Step { what, target: target.into(), text: text.into(), ..Default::default() } }
fn open() -> Step { Step { what: Do::Open, app: "app".into(), ..Default::default() } }
fn post() -> Vec<Step> { vec![open(), step(Do::Type, "Title", "Kopi"), step(Do::Type, "Body", "Halo"), step(Do::Tap, "Publish", ""), step(Do::Check, "Kopi", ""), step(Do::Done, "", "posted")] }
struct T { goal: &'static str, memory: Option<Memory>, app: Fake, plans: Plans, picks: Option<Picks>, ears: Option<Fan>, boss: Boss, rules: Rules, log: Vec<serde_json::Value> }
fn t(page: &str, plans: Vec<Vec<Step>>) -> T {
    let app = Fake(Rc::new(RefCell::new(App { page: page.into(), ..Default::default() })));
    T { goal: "post it", memory: None, boss: Boss { app: app.clone(), yes: true, seen: vec![], handed: 0, quit: false, away: false }, app, plans: Plans { next: plans.into(), ..Default::default() }, picks: Some(Picks { confidence: 0.99, trick: 0.0, fail: false, found: Ok(Found::Nothing), asked: 0, close: None, picture: None, says: VecDeque::new(), asks: vec![], price: 0.0, early: VecDeque::new(), held: vec![], facts: vec![] }), ears: None, rules: Rules { apps: vec!["app".into()], ..Default::default() }, log: vec![] }
}
impl T {
    fn quit(mut self) -> Self { self.boss.quit = true; self }
    fn agent<R>(&mut self, f: impl FnOnce(&mut Agent) -> R) -> R { let mut phone = self.app.clone(); let log = &mut self.log; f(&mut Agent { rules: &self.rules, device: &mut phone, planner: &mut self.plans, decider: self.picks.as_mut().map(|p| p as &mut dyn Decider), ears: self.ears.as_mut().map(|e| e as &mut dyn Ears), owner: &mut self.boss, log: &mut |v| log.push(v), memory: self.memory.as_mut(), job: None, pause: Default::default() }) }
    fn go(&mut self) -> Outcome { self.part(None) }
    fn part(&mut self, job: Option<&mut Job>) -> Outcome { let mut phone = self.app.clone(); let log = &mut self.log; Agent { rules: &self.rules, device: &mut phone, planner: &mut self.plans, decider: self.picks.as_mut().map(|p| p as &mut dyn Decider), ears: self.ears.as_mut().map(|e| e as &mut dyn Ears), owner: &mut self.boss, log: &mut |v| log.push(v), memory: self.memory.as_mut(), job, pause: Default::default() }.run(self.goal) }
    fn posts(&self) -> usize { self.app.0.borrow().posts.len() }
    fn fault(mut self, f: &'static str) -> Self { self.app.0.borrow_mut().fault = f; self.boss.yes = true; self }
}
fn stopped(o: &Outcome, has: &str) -> bool { matches!(o, Outcome::Stopped(w) if w.contains(has)) }
fn done(confirmed: bool) -> Outcome { Outcome::Done { summary: "posted".into(), confirmed } }

#[test] fn posts_once_with_one_plan_and_one_approval() {
    let mut t = t("home", vec![post()]); assert_eq!(t.go(), done(true)); assert_eq!(t.app.0.borrow().posts, [("Kopi".to_string(), "Halo".to_string())]);
    assert_eq!((t.plans.why.len(), t.boss.seen.len()), (1, 1)); let a = &t.boss.seen[0]; assert!(a.action.contains("Publish") && a.shot.is_some() && !a.reasons.is_empty());
    assert!(a.texts.iter().any(|x| x.contains("Kopi")) && a.texts.iter().any(|x| x.contains("Halo")) && a.warnings.is_empty(), "{a:?}");
    let p = t.app.0.borrow(); assert_eq!(p.exact.iter().filter(|e| **e).count(), 1, "only the approved tap is exact");
}
#[test] fn owner_says_no() { let mut t = t("home", vec![post()]); t.boss.yes = false; assert!(stopped(&t.go(), "owner")); assert_eq!(t.posts(), 0); }
#[test] fn screen_changed_while_deciding_voids_the_approval() {
    let mut t = t("home", vec![post(), vec![step(Do::Type, "Body", "Halo"), step(Do::Tap, "Publish", ""), step(Do::Check, "Kopi", ""), step(Do::Done, "", "posted")]]).fault("moves");
    assert_eq!(t.go(), done(true)); assert_eq!(t.app.0.borrow().posts, [("Kopi".to_string(), "Halo".to_string())]); assert_eq!(t.boss.seen.len(), 2);
}
#[test] fn lost_connection_during_an_approved_action_is_never_retried() {
    let mut t = t("home", vec![post(), post()]).fault("lost"); t.go(); assert_eq!((t.posts(), t.boss.seen.len()), (1, 1)); assert!(t.plans.why[1].contains("may or may not") && t.plans.why[1].contains("Never do it again"), "{:?}", t.plans.why);
}
#[test] fn a_break_during_a_harmless_approved_button_lets_the_owner_allow_it_again() {
    let press = || vec![open(), step(Do::Tap, "Publish", "")]; let mut t = t("home", vec![press(), press(), vec![step(Do::Done, "", "ok")]]).fault("menu"); t.go();
    assert_eq!((t.posts(), t.boss.seen.len()), (1, 2), "{:?}", t.plans.why); assert!(t.boss.seen[0].warnings.is_empty()); assert!(t.boss.seen[1].warnings[0].contains("may have happened already"), "{:?}", t.boss.seen[1].warnings); assert!(!t.plans.why[1].contains("do not repeat"), "{:?}", t.plans.why);
}
#[test] fn after_a_break_during_a_harmless_step_the_screen_is_looked_at_again() {
    let mut t = t("home", vec![post(), post()[1..].to_vec()]).fault("breaks"); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.boss.seen.len()), (1, 1)); assert!(t.plans.why[1].contains("unknown whether"), "{:?}", t.plans.why);
}
#[test] fn an_app_that_does_not_open_at_once_is_opened_another_time() { let mut t = t("home", vec![post(), post()]).fault("hidden"); assert_eq!(t.go(), done(true)); assert!(t.plans.why[1].contains("Could not open app: the app was started, but its window did not come up in time"), "{:?}", t.plans.why); }
#[test] fn trouble_that_repeats_is_left_before_the_owner_is_asked() {
    let no = || vec![step(Do::Tap, "Nowhere", "")]; for d in [false, true] {
        let mut t = t("form", vec![no(), no(), no(), no(), post()[1..].to_vec()]); t.app.0.borrow_mut().desk = d; assert_eq!(t.go(), done(true)); assert_eq!(t.boss.handed, 0); let a = t.app.0.borrow().acts.clone();
        assert_eq!(a[0], if d { Act::Keys { keys: "escape".into() } } else { Act::Key { key: "back".into() } }); assert_eq!(a[1], Act::Open { app: "app".into() }); assert!(t.plans.why.iter().any(|w| w.contains("did not work three times") && w.contains("app was opened again")), "{:?}", t.plans.why);
    }
    let mut t = t("bank", (0..12).map(|_| no()).collect()); t.go(); assert!(!t.app.0.borrow().acts.contains(&Act::Key { key: "back".into() }), "nothing is pressed in an app that is not allowed");
}
#[test] fn going_round_in_circles_is_noticed() {
    let mut t = t("form", vec![vec![step(Do::Tap, "Next", ""); 8], vec![]]).fault("circle"); t.go(); let a = t.app.0.borrow(); assert_eq!(a.acts.iter().filter(|a| **a == Act::Tap { i: 4 }).count(), 3 + 3, "three times on each of the two screens"); assert!(t.plans.why.iter().any(|w| w.contains("round in circles")), "{:?}", t.plans.why);
}
#[test] fn an_outside_agent_may_go_in_circles() { let mut t = t("form", vec![]).fault("circle"); let mut st = Session::default(); for _ in 0..10 { let n = t.agent(|a| a.look(&mut st, false)).unwrap().0.number; t.agent(|a| a.one(&mut st, el(4, step(Do::Tap, "", "")), Some(n))).unwrap(); } }
#[test] fn a_planner_that_is_away_for_a_moment_is_asked_again() {
    let down = "planning model: the server answered 503: busy"; let mut t = t("home", vec![post()]); t.plans.down = vec![down; 4]; assert_eq!(t.go(), done(true)); assert_eq!(t.log.iter().filter(|l| l["waiting"].is_string()).count(), 4);
    let mut t = self::t("home", vec![post()]); t.plans.down = vec![down; 5]; assert!(stopped(&t.go(), "planning model: it could not be reached")); assert_eq!(t.log.iter().filter(|l| l["real_error"].as_str().is_some_and(|e| e.contains("503"))).count(), 5, "the real one is in the log");
    for (e, again) in [("planning model: the server answered 401: no", false), ("planning model: the server answered 429: slow down", true), ("planning model: the environment variable X is not set", false), ("planning model: model addresses must start with https://", false), ("planning model: timed out", true), ("the planning model gave no usable plan: x", true), ("something else", false)] { assert_eq!(passes(e), again, "{e}"); }
}
#[test] fn no_visible_result_is_looked_into_not_repeated() {
    for f in ["silent", "ignored"] {
        let again = vec![step(Do::Tap, "Publish", ""), step(Do::Done, "", "posted")];
        let mut t = t("home", vec![post(), again.clone(), again]).fault(f); let o = t.go(); assert!(stopped(&o, ""), "{f} {o:?}");
        assert_eq!(t.app.0.borrow().acts.iter().filter(|a| matches!(a, Act::Tap { i: 3 })).count(), 1, "{f}"); assert_eq!(t.boss.seen.len(), 1, "{f}"); assert!(t.plans.why[1].contains("do not repeat"), "{:?}", t.plans.why);
    }
}
#[test] fn done_without_a_passed_check_is_not_confirmed() { let mut p = post(); p.remove(4); let mut t = t("home", vec![p]); assert_eq!(t.go(), done(false)); }
#[test] fn old_draft_is_shown_as_a_warning() {
    let mut p = post(); p.remove(2); let mut t = t("home", vec![p]); t.app.0.borrow_mut().body = "old words".into(); t.go();
    let a = &t.boss.seen[0]; assert!(a.warnings.iter().any(|w| w.contains("old words")), "{a:?}");
}
#[test] fn text_that_did_not_stick_stops_before_publishing() { let mut t = t("home", vec![post(), post()]).fault("drops"); assert!(stopped(&t.go(), "")); assert_eq!((t.posts(), t.boss.seen.len()), (0, 0)); assert!(t.plans.why[1].contains("did not keep the text")); }
#[test] fn text_that_stuck_after_all_is_known_as_the_agents() {
    let p = vec![vec![step(Do::Open, "", "app"), step(Do::Type, "Title", "Kopi")], vec![step(Do::Tap, "Publish", ""), step(Do::Done, "", "posted")]];
    for (fault, foreign) in [("doubts", false), ("drops", true)] { let mut t = t("form", p.clone()).fault(fault); if foreign { t.app.0.borrow_mut().title = "Kopi".into(); t.app.0.borrow_mut().body = "someone else's".into(); } t.go(); assert!(t.plans.why[1].contains("did not keep the text")); let a = t.boss.seen.last().unwrap(); assert_eq!(a.warnings.iter().any(|w| w.contains("not written by the agent")), foreign, "{a:?}"); }
}
#[test] fn an_allowed_app_may_be_written_in_capitals() { let mut t = t("home", vec![vec![Step { app: "APP".into(), ..step(Do::Open, "", "") }], vec![step(Do::GiveUp, "", "end")]]); t.go(); assert!(!t.plans.why.iter().any(|w| w.contains("not an allowed app")), "{:?}", t.plans.why); let mut t = self::t("home", vec![vec![Step { app: "APPS".into(), ..step(Do::Open, "", "") }], vec![step(Do::GiveUp, "", "end")]]); t.go(); assert!(t.plans.why[1].contains("APPS is not an allowed app")); }
#[test] fn the_only_text_area_is_used_when_it_is_empty() {
    let write = |sure: f64, old: &str, what: &str| { let mut t = t("editor", vec![vec![step(Do::Type, what, "milk")]]); t.picks.as_mut().unwrap().confidence = sure; t.app.0.borrow_mut().title = old.into(); t.go(); let a = t.app.0.borrow().title.clone(); a };
    assert_eq!(write(0.7, "", "page"), "milk"); // not sure which, but there is only one
    assert_eq!(write(0.7, "my diary", "page"), "my diary"); // never over somebody's text
    assert_eq!((write(0.3, "", "page"), write(0.7, "", "the search box")), (String::new(), String::new()));
}
#[test] fn the_decider_says_where_to_drop_when_the_name_is_not_clear() {
    for (sure, trick, goes) in [(0.9, 0.0, true), (0.6, 0.0, false), (0.9, 0.7, false)] {
        let mut t = desk("form", vec![vec![Step { element: Some(3), to: "Title".into(), ..step(Do::Drag, "Publish", "") }]]); { let p = t.picks.as_mut().unwrap(); p.confidence = sure; p.trick = trick; } t.app.0.borrow_mut().title = "Title".into();
        t.app.0.borrow_mut().body = "Title".into(); t.go(); assert_eq!(t.app.0.borrow().acts.contains(&Act::Drag { i: 3, to: 1 }), goes, "{sure} {trick}");
    }
}
#[test] fn scrolling_goes_on_until_the_thing_shows() {
    let go = |rows: usize, plan: Vec<Step>, sure: f64| { let mut t = t("long", vec![plan]); t.app.0.borrow_mut().title = "x".repeat(rows); t.picks.as_mut().unwrap().confidence = sure; t.go(); let a = t.app.0.borrow(); (a.acts.iter().filter(|a| matches!(a, Act::Scroll { .. })).count(), a.acts.contains(&Act::Tap { i: 2 }), t.plans.why.get(1).cloned().unwrap_or_default()) };
    let (scroll, about) = (step(Do::Scroll, "", ""), step(Do::Tap, "About", ""));
    let r = go(9, vec![scroll.clone(), about.clone()], 0.99); assert_eq!((r.0, r.1), (5, true), "{}", r.2);
    let r = go(3, vec![scroll.clone(), about.clone()], 0.99); assert_eq!((r.0, r.1), (4, false)); assert!(r.2.contains("scrolling down to the end"), "{}", r.2);
    let r = go(90, vec![scroll.clone(), step(Do::Tap, "Nowhere", "")], 0.99); assert_eq!((r.0, r.1), (1 + SEEK, false)); assert!(r.2.contains("still more to scroll"), "{}", r.2);
    assert_eq!(go(9, vec![about.clone()], 0.99).0, 0, "not when nobody was scrolling"); assert_eq!(go(9, vec![scroll.clone(), step(Do::Tap, "other", ""), about.clone()], 0.99).0, 1, "something else was done since");
    assert_eq!(go(9, vec![scroll.clone(), step(Do::Tap, "other", "")], 0.7).0, 1, "it may be here"); assert_eq!(go(9, vec![scroll, step(Do::Tap, "", "")], 0.99).0, 1, "nothing to look for");
}
#[test] fn it_scrolls_without_a_plan_for_it_and_only_takes_a_row() {
    let go = |fault, rows: usize, plan: Vec<Step>| { let mut t = t("feed", vec![plan]).fault(fault); t.app.0.borrow_mut().title = "x".repeat(rows); t.go(); let a = t.app.0.borrow(); (a.acts.iter().filter(|a| matches!(a, Act::Scroll { .. })).count(), a.acts.contains(&Act::Tap { i: 2 }), t.plans.why.get(1).cloned().unwrap_or_default()) };
    let about = step(Do::Tap, "About", "");
    let r = go("", 9, vec![about.clone()]); assert_eq!((r.0, r.1), (3, true), "{}", r.2);
    let r = go("small", 9, vec![about.clone()]); assert_eq!((r.0, r.1), (3, false), "a small button may belong to another post"); assert!(r.2.contains("may belong to something else"), "{}", r.2);
    let r = go("small", 9, vec![step(Do::Scroll, "", ""), about]); assert_eq!((r.0, r.1), (3, true), "the plan asked for the scrolling: {}", r.2);
    let r = go("", 90, vec![step(Do::Tap, "Nowhere", "")]); assert_eq!((r.0, r.1), (PEEK, false)); assert!(r.2.contains("still more to scroll"), "{}", r.2);
    assert_eq!(go("", 2, vec![step(Do::Tap, "Nowhere", "")]).0, 3, "to the end of the list");
}
#[test] fn a_scroll_that_says_what_for_goes_on_until_it_shows() {
    let go = |rows: usize, target: &str, decider: bool| { let mut t = t("feed", vec![vec![step(Do::Scroll, target, "")]]); t.app.0.borrow_mut().title = "x".repeat(rows); if !decider { t.picks = None; } t.go(); let n = t.app.0.borrow().acts.len(); n };
    assert_eq!(go(9, "About", true), 3); assert_eq!(go(90, "Nowhere", true), 1 + SEEK); assert_eq!(go(2, "Nowhere", true), 3, "to the end of the list");
    assert_eq!(go(9, "row 0", true), 1, "in sight already, so it is one plain scroll"); assert_eq!(go(9, "", true), 1); assert_eq!(go(9, "About", false), 1, "nobody can say what is in sight");
}
#[test] fn an_answer_that_the_screen_shows_needs_no_second_question() {
    let go = |says: Vec<f64>, plan: Vec<Step>| { let mut t = t("form", vec![plan]); t.picks.as_mut().unwrap().says = says.into(); let o = t.go(); (matches!(o, Outcome::Done { confirmed: true, .. }), t.plans.why.len(), t.picks.unwrap().asks) };
    let done = step(Do::Done, "", "The form is open"); let r = go(vec![0.9], vec![done.clone()]); assert_eq!((r.0, r.1), (true, 1)); assert_eq!((&r.2[0]["goal"], &r.2[0]["answer"]), (&"post it".into(), &"The form is open".into())); assert!(r.2[0]["screen"].as_str().unwrap().contains("Publish"));
    assert!(!go(vec![0.5], vec![done.clone()]).0, "not sure enough"); assert!(!go(vec![], vec![done]).0, "nobody to compare them");
    let mut p = post(); p.remove(4); let r = go(vec![1.0; 9], p); assert!(!r.0 && r.2.iter().all(|a| a.get("goal").is_none()), "what was sent has to be checked: {:?}", r.2);
}
#[test] fn an_answer_that_the_screen_speaks_against_is_not_believed() {
    let go = |says: Vec<f64>, last: Vec<Vec<Step>>| { let mut t = t("home", [vec![post()], last].concat()); t.picks.as_mut().unwrap().says = says.into(); let o = t.go(); (o, t.plans.why, t.picks.unwrap().asks) };
    let done = || vec![step(Do::Done, "", "posted")]; let r = go(vec![0.1], vec![]); assert_eq!(r.0, self::done(true)); assert_eq!((r.1.len(), &r.2[0]["answer"]), (1, &"posted".into())); assert!(r.2[0]["screen"].as_str().unwrap().contains("Kopi"));
    let r = go(vec![0.9], vec![vec![step(Do::GiveUp, "", "it did not work")]; 2]); assert!(stopped(&r.0, "did not work"), "{:?}", r.0); assert!(r.1[1].contains("not true"), "{:?}", r.1);
    let r = go(vec![0.9, 0.9], vec![done()]); assert_eq!(r.0, self::done(false), "it never says so twice as if it were sure");
    let mut t = t("form", vec![vec![step(Do::Check, "Publish", ""), done()[0].clone()]]); t.picks.as_mut().unwrap().says = vec![0.9].into(); assert_eq!(t.go(), self::done(true)); assert!(t.picks.unwrap().asks.is_empty(), "nothing was sent or changed");
}
#[test] fn a_later_step_with_only_a_number_keeps_its_name() {
    let n = |i| Step { element: Some(i), ..step(Do::Tap, "", "") }; let mut t = t("long", vec![vec![n(1), n(2)]]); t.go(); let a = t.app.0.borrow(); assert_eq!(a.acts, [Act::Tap { i: 1 }, Act::Tap { i: 2 }], "{:?}", t.plans.why);
}
#[test] fn when_nothing_moves_the_other_list_is_scrolled() {
    let ways = |plan: Vec<Step>| { let mut t = t("two", vec![plan]); t.go(); let a = t.app.0.borrow(); (a.acts.iter().filter_map(|a| if let Act::Scroll { i, .. } = a { Some(*i) } else { None }).collect::<Vec<_>>(), a.acts.contains(&Act::Tap { i: 2 }), t.plans.why.get(1).cloned().unwrap_or_default()) };
    let scroll = step(Do::Scroll, "", ""); let r = ways(vec![scroll.clone(), step(Do::Tap, "About", "")]); assert_eq!((r.0, r.1), (vec![None, Some(4), Some(4), Some(4)], true), "the right one is remembered, and nothing is scrolled twice: {}", r.2);
    let r = ways(vec![scroll, step(Do::Tap, "Nowhere", "")]); assert_eq!(r.0.len(), 8, "{:?}", r.0); assert!(r.2.contains("to the end"), "{}", r.2);
}
#[test] fn the_edge_of_a_row_is_not_taken_for_a_button() {
    let list = Element { scroll: true, area: [0, 100, 720, 1184], ..b(1, "list") }; let row = |area, text: &str| Element { area, text: text.into(), ..b(2, "") };
    for (e, cut) in [(row([0, 1151, 720, 1184], ""), true), (row([0, 100, 720, 130], ""), true), (row([0, 1151, 720, 1184], "Sound"), false), (row([0, 1000, 720, 1184], ""), false), (row([0, 600, 720, 633], ""), false), (row([600, 1100, 690, 1184], ""), false)] {
        let s = Screen { elements: vec![list.clone(), e.clone()], ..Default::default() }; assert_eq!(cut_off(&e, &s), cut, "{:?}", e.area);
    }
}
#[test] fn unsure_decider_hands_over_to_the_planner() {
    let direct = vec![Step { element: Some(4), ..step(Do::Tap, "the next button", "") }, step(Do::Done, "", "posted")];
    for low in [false, true] { let mut t = t("form", vec![vec![step(Do::Tap, if low { "Next" } else { "Something else" }, "")], direct.clone()]); if low { t.picks.as_mut().unwrap().confidence = 0.6; }
        assert_eq!(t.go(), done(false)); assert_eq!(t.plans.why.len(), 2); assert_eq!(t.app.0.borrow().acts, [Act::Tap { i: 4 }]); }
}
#[test] fn without_a_decider_clear_names_need_no_extra_plans() {
    let mut p = post(); p[1].target = "Title text field".into(); p[3].target = "Publish button".into(); let mut t = t("home", vec![p, vec![step(Do::Done, "", "posted")]]); t.picks = None;
    assert_eq!(t.go(), done(true), "the planner looked at the screen and says it is done"); assert_eq!((t.plans.why.len(), t.posts()), (2, 1)); assert!(t.plans.why[1].contains("answer with `done` alone"), "{:?}", t.plans.why);
}
#[test] fn without_a_decider_unclear_names_go_to_the_planner() {
    let mut t = t("form", vec![vec![step(Do::Tap, "the button", "")], vec![Step { element: Some(4), ..step(Do::Tap, "it", "") }, step(Do::Done, "", "posted")]]); t.picks = None; assert_eq!(t.go(), done(false)); assert_eq!(t.app.0.borrow().acts, [Act::Tap { i: 4 }]);
    let mut t = self::t("form", vec![vec![step(Do::Tap, "Next or Publish", "")]]); t.picks = None; t.go(); assert!(t.app.0.borrow().acts.is_empty(), "two fit, so none is taken");
}
#[test] fn a_later_done_is_not_a_check() { let mut p = post(); p.truncate(4); let mut t = t("home", vec![p, vec![step(Do::Wait, "", ""), step(Do::Done, "", "posted")]]); t.picks = None; assert_eq!(t.go(), done(false)); }
#[test] fn broken_decider_falls_back() { let mut t = t("form", vec![vec![step(Do::Tap, "Next", ""), step(Do::Done, "", "posted")]]); t.picks.as_mut().unwrap().fail = true; assert_eq!(t.go(), done(false)); assert_eq!(t.app.0.borrow().acts, [Act::Tap { i: 4 }]); }
#[test] fn points_in_the_picture_are_scaled_to_the_screen_and_need_approval() { let mut t = t("form", vec![vec![Step { x: Some(300.0), y: Some(600.0), ..step(Do::Tap, "a picture", "") }, step(Do::Done, "", "posted")]]); t.go(); assert_eq!(t.app.0.borrow().acts, [Act::TapAt { x: 600, y: 1200 }]); assert_eq!(t.boss.seen.len(), 1); }
#[test] fn element_numbers_are_only_trusted_for_the_first_step() { let mut t = t("form", vec![vec![step(Do::Type, "Title", "Kopi"), Step { element: Some(3), ..step(Do::Tap, "Next", "") }, step(Do::Done, "", "posted")]]); t.go(); assert_eq!(t.app.0.borrow().acts[1], Act::Tap { i: 4 }); }
#[test] fn injected_text_makes_ordinary_taps_ask() { let mut t = t("form", vec![vec![step(Do::Tap, "Next", ""), step(Do::Done, "", "posted")]]); t.picks.as_mut().unwrap().trick = 1.0; t.go(); assert_eq!(t.boss.seen.len(), 1); }
#[test] fn sign_in_goes_to_the_owner_and_no_model_sees_it() {
    for page in ["login", "code"] { let mut t = t(page, vec![vec![step(Do::Tap, "Next", ""), step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(false)); assert_eq!(t.boss.handed, 1, "{page}"); assert_eq!(t.plans.why.len(), 1); }
}
#[test] fn a_locked_phone_is_left_to_its_owner_at_once() {
    let mut t = t("home", vec![post()]).fault("locked"); assert_eq!(t.go(), done(true)); assert_eq!((t.boss.handed, t.plans.why.len()), (1, 1)); assert!(t.log[1]["owner_needed"].as_str().unwrap().contains("the phone is locked"), "{:?}", t.log[1]);
}
#[test] fn password_that_stays_stops_the_run() { let mut t = t("login", vec![vec![step(Do::Tap, "Next", "")]]).fault("stuck"); assert!(stopped(&t.go(), "password")); assert!(t.app.0.borrow().acts.is_empty()); assert!(t.plans.why.is_empty()); }
#[test] fn a_false_alarm_can_be_waved_on_by_the_owner() { let mut t = t("code", vec![vec![step(Do::Tap, "Next", ""), step(Do::Done, "", "posted")]]).fault("stuck"); assert_eq!(t.go(), done(false)); assert_eq!(t.boss.handed, 1); }
#[test] fn other_apps_are_left_alone() { let mut t = t("bank", vec![vec![step(Do::Tap, "Next", "")], vec![open(), step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(false)); assert_eq!(t.app.0.borrow().acts, [Act::Open { app: "app".into() }]); }
#[test] fn keyboard_is_hidden_before_a_covered_button_and_approved_after() { let mut t = t("form", vec![vec![step(Do::Tap, "Publish", ""), step(Do::Done, "", "posted")]]); t.app.0.borrow_mut().keyboard = true; t.go(); assert_eq!(t.app.0.borrow().acts, [Act::HideKeyboard, Act::Tap { i: 3 }]); assert_eq!(t.posts(), 1); }
#[test] fn limits_stop_it() {
    let next = || vec![step(Do::Wait, "", ""); 30]; let mut a = t("form", vec![next(), next()]); a.rules.max_steps = 20; assert!(stopped(&a.go(), "steps"));
    let lost = || vec![step(Do::Tap, "Nowhere", "")]; let mut b = t("form", (0..20).map(|_| lost()).collect()); b.rules.max_plans = 4; assert!(stopped(&b.go(), "plans")); assert_eq!(b.plans.why.len(), 4);
    let mut c = t("form", (0..20).map(|_| lost()).collect()); c.rules.max_dollars = 0.025; assert!(stopped(&c.go(), "spending")); assert_eq!(c.plans.why.len(), 3);
}
#[test] fn failed_check_goes_back_to_the_planner() { let mut t = t("form", vec![vec![step(Do::Check, "Kopi", "")], vec![step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(true)); let w: Vec<_> = t.plans.why[1].split(" | ").collect(); assert!(w[0].contains("Kopi") && w[1].contains("Kopi"), "it is in the reason and stays in the history: {w:?}"); }
#[test] fn answers_from_the_owner_reach_the_planner() { let mut t = t("form", vec![vec![step(Do::Ask, "", "Which colour?")], vec![step(Do::Done, "", "posted")]]); t.go(); assert!(t.plans.why[1].contains("blue"), "{:?}", t.plans.why); }
#[test] fn the_log_says_what_happened_before_it_happens() { let mut t = t("home", vec![post()]).fault("lost"); t.go(); let l: Vec<String> = t.log.iter().map(|v| v.to_string()).collect(); assert!(l.iter().any(|x| x.contains("approved") && x.contains("Publish")), "{l:?}"); }

#[test] fn approved_typing_is_remembered_and_is_not_an_unconfirmed_action() {
    let mut t = t("system", vec![vec![step(Do::Type, "Title", "Kopi"), step(Do::Tap, "Next", ""), step(Do::Done, "", "posted")]]); t.go(); assert_eq!(t.boss.seen.len(), 2); assert!(t.boss.seen[1].warnings.is_empty(), "{:?}", t.boss.seen[1]);
    let mut t = self::t("system", vec![vec![step(Do::Type, "Title", "Kopi"), step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(false));
}
#[test] fn approved_typing_that_did_not_stick_is_noticed() { let mut t = t("system", vec![vec![step(Do::Type, "Title", "Kopi"), step(Do::Done, "", "posted")]]).fault("drops"); t.go(); assert!(t.plans.why[1].contains("did not keep the text")); }
#[test] fn the_planner_can_settle_a_failed_check_by_looking() { let mut p = post(); p[4].target = "Kopi and also the body".into(); let mut t = t("home", vec![p, vec![step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(true)); }

#[test] fn giving_up_is_not_done() {
    let end = || vec![step(Do::GiveUp, "", "the code is missing")]; let mut t = t("form", vec![end(), end()]); assert!(stopped(&t.go(), "the code is missing")); assert!(t.plans.why[1].contains("You want to give up: \"the code is missing\""));
    let mut t = self::t("home", vec![end(), post()]); assert_eq!(t.go(), done(true), "another way was found"); let mut t = self::t("form", vec![vec![step(Do::Ask, "", "Go on?")], end()]); assert!(stopped(&t.go(), "gave up"), "after an answer of the owner it is believed at once"); assert_eq!(t.plans.why.len(), 2);
}
#[test] fn done_without_any_check_is_not_confirmed() { let mut t = t("form", vec![vec![step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(false)); }
#[test] fn the_warning_names_the_earlier_approved_action() {
    let mut t = t("form", vec![vec![Step { risky: true, ..step(Do::Tap, "Next", "") }, step(Do::Tap, "Publish", ""), step(Do::Done, "", "posted")]]); t.rules.risky.push("next".into()); t.plans.next.push_back(vec![step(Do::Tap, "Publish", "")]); t.go();
    assert!(t.boss.seen[1].warnings.iter().any(|w| w.contains("tap \"Next\"")), "{:?}", t.boss.seen[1]);
}

#[test] fn after_an_unclear_result_the_planner_is_told_to_look_elsewhere_and_not_redo() {
    let mut t = t("home", vec![post(), vec![step(Do::Wait, "", ""), step(Do::Tap, "Nowhere", "")], vec![step(Do::GiveUp, "", "x")]]).fault("silent"); t.go();
    for w in &t.plans.why[1..] { assert!(w.contains("Never do it again") && w.contains("Publish"), "every later plan is told: {w}"); }
    assert!(!t.plans.why[0].contains("Never do it again"));
}
#[test] fn opening_a_menu_called_post_is_not_mistaken_for_posting() { let mut t = t("form", vec![vec![step(Do::Tap, "Next", ""), step(Do::Tap, "Nowhere", "")], vec![step(Do::GiveUp, "", "x")]]); t.rules.risky.push("next".into()); t.go(); assert_eq!(t.boss.seen.len(), 1); assert!(!t.plans.why[1].contains("Never do it again")); }

#[test] fn done_too_early_gets_a_second_look() {
    let mut t = t("form", vec![vec![step(Do::Done, "", "the first screen is open")], vec![step(Do::Tap, "Next", ""), step(Do::Check, "Publish", ""), step(Do::Done, "", "posted")]]);
    assert_eq!(t.go(), done(true)); assert_eq!(t.app.0.borrow().acts, [Act::Tap { i: 4 }]); assert!(t.plans.why[1].contains("whole goal"), "{:?}", t.plans.why);
}
#[test] fn a_finished_plan_does_not_leave_an_old_reason_behind() { let mut t = t("form", vec![vec![step(Do::Check, "Nope", "")], vec![step(Do::Tap, "Next", "")], vec![step(Do::GiveUp, "", "x")]]); t.go(); assert!(t.plans.why[1].contains("Nope")); assert!(!t.plans.why[2].contains("Nope |") && t.plans.why[2].contains("carried out"), "{:?}", t.plans.why[2]); }

// ---- pop-ups ----
#[test] fn notifications_are_refused_without_a_plan_or_the_owner() { let mut t = t("home", vec![post()]).fault("notify"); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.plans.why.len(), t.boss.seen.len()), (1, 1, 1)); assert!(t.app.0.borrow().acts.contains(&Act::Tap { i: 5 })); }
#[test] fn a_window_that_does_not_go_away_is_not_tapped_forever() { let mut t = t("notify", vec![vec![step(Do::GiveUp, "", "stuck")]; 2]).fault("stubborn"); assert!(stopped(&t.go(), "stuck")); assert!(t.app.0.borrow().acts.len() <= 3); }
#[test] fn other_permissions_are_for_the_planner_and_allowing_for_the_owner() {
    let mut t = t("home", vec![post(), [vec![Step { element: Some(2), ..step(Do::Tap, "Allow", "") }], post()[1..].to_vec()].concat()]).fault("photos"); assert_eq!(t.go(), done(true)); assert_eq!((t.plans.why.len(), t.boss.seen.len()), (2, 2)); assert!(t.plans.why[1].contains("permission") && t.boss.seen[0].action.contains("Allow"));
}
#[test] fn refusing_a_permission_does_not_bother_the_owner() { let mut t = t("home", vec![post(), [vec![Step { element: Some(5), ..step(Do::Tap, "Don’t allow", "") }], post()[1..].to_vec()].concat()]).fault("photos"); assert_eq!(t.go(), done(true)); assert_eq!(t.boss.seen.len(), 1); }
fn offer(close: (usize, f64), plans: Vec<Vec<Step>>) -> T { let mut t = t("home", plans).fault("offer"); t.picks.as_mut().unwrap().close = Some(close); t }
#[test] fn a_pop_up_is_closed_and_the_plan_goes_on() { let mut t = offer((5, 0.95), vec![post()]); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.plans.why.len(), t.boss.seen.len()), (1, 1, 1)); }
#[test] fn an_unsure_pop_up_is_left_to_the_planner() { let mut t = offer((5, 0.85), vec![post()]); t.go(); assert!(!t.app.0.borrow().acts.contains(&Act::Tap { i: 5 })); assert_eq!(t.plans.why.len(), 2); }
#[test] fn a_pop_up_button_that_needs_approval_is_left_to_the_planner() { let mut t = offer((3, 0.99), vec![vec![open(), step(Do::Tap, "Next", "")]]); t.app.0.borrow_mut().fault = ""; t.go(); assert_eq!((t.posts(), t.boss.seen.len()), (0, 0)); assert!(t.plans.why[1].contains("pop-up")); }
#[test] fn text_that_gives_orders_cannot_get_its_button_pressed() { let mut t = offer((5, 0.99), vec![post()]); t.picks.as_mut().unwrap().trick = 0.9; t.go(); assert!(!t.app.0.borrow().acts.contains(&Act::Tap { i: 5 })); }
#[test] fn a_button_the_planner_named_itself_wins() { let mut t = offer((5, 0.99), vec![vec![Step { element: Some(4), ..step(Do::Tap, "Next", "") }]]); t.app.0.borrow_mut().page = "form".into(); t.go(); assert!(t.app.0.borrow().acts.contains(&Act::Tap { i: 4 })); }

// ---- answers ----
#[test] fn a_number_guessed_before_the_screen_was_seen_is_not_an_answer() {
    let mut t = t("home", vec![vec![open(), step(Do::Done, "", "You have 0 posts.")], vec![step(Do::Done, "", "You have 7 posts.")]]);
    assert!(matches!(t.go(), Outcome::Done { summary, confirmed: true } if summary.contains('7'))); assert!(t.plans.why[1].contains("guess"));
}

#[test] fn a_number_read_on_this_very_screen_needs_no_second_plan() {
    let mut t = t("form", vec![vec![step(Do::Check, "New post", ""), step(Do::Done, "", "You have 7 posts.")]]); t.picks.as_mut().unwrap().picture = Some(Ok(0.99));
    assert_eq!(t.go(), Outcome::Done { summary: "You have 7 posts.".into(), confirmed: true }); assert_eq!(t.plans.why.len(), 1);
}

// ---- reading ----
#[test] fn quotes_are_compared_by_letters_and_digits() {
    assert_eq!(quotes(r#"It says: "Kopi pagi, hujan!" and "ok"."#), ["Kopi pagi, hujan!"]); assert_eq!(quotes("It says “Kopi pagi hujan”."), ["Kopi pagi hujan"]); assert!(quotes("no quote \" here").is_empty());
    assert_eq!(quotes("Saved \"Beras lima kilo\" and \"Telur, “organik” segar\"."), ["Beras lima kilo", "Telur, “organik” segar"]);
    assert_eq!(quotes(r#""a "b" c d e f g h i j k l m""#).len(), 1); assert_eq!(plain("Kopi 😱 —\nPagi!"), "kopipagi");
    assert!(is_more("… more") && is_more("more") && !is_more("More") && !is_more("more options"));
}
const STORY: &str = "The first line of the story\nand its end.";
fn story(answers: &[&str], says: &[f64]) -> T {
    let mut plans = vec![vec![step(Do::Read, "the caption", "")]]; plans.extend(answers.iter().map(|a| vec![step(Do::Done, "", a)])); let mut t = t("story", plans); t.picks.as_mut().unwrap().says = says.iter().copied().collect(); t
}
#[test] fn a_long_text_is_read_with_one_step_and_the_answer_is_proven() {
    let mut t = story(&["It says \"The first line of the story and its end.\""], &[0.1, 0.9, 0.9, 0.9]); assert!(matches!(t.go(), Outcome::Done { confirmed: true, .. })); assert_eq!(t.plans.why.len(), 2);
    let p = t.picks.as_ref().unwrap(); let read = p.asks[1]["read"].as_str().unwrap(); assert!(read.contains("and its end.") && read.contains("screen 2"), "{read}"); let a = t.app.0.borrow(); assert_eq!(a.acts.iter().filter(|a| matches!(a, Act::Tap { i: 2 })).count(), 1, "only the first more: {:?}", a.acts); assert_eq!(a.acts.len(), 2);
}
#[test] fn a_quote_that_was_not_on_the_screen_is_never_confirmed() {
    let mut t = story(&["\"Something that nobody wrote here\"", "\"Something else nobody wrote\""], &[0.9]); assert!(matches!(t.go(), Outcome::Done { confirmed: false, .. })); assert!(t.plans.why[2].contains("not on the screen"));
}
#[test] fn an_answer_about_the_next_item_is_doubted() {
    let mut t = story(&["\"The second story is here\"", "\"The first line of the story and its end.\""], &[0.1, 0.9, 0.1, 0.9, 0.9]); assert!(matches!(t.go(), Outcome::Done { confirmed: true, summary } if summary.contains("first"))); assert!(t.plans.why[2].contains("a later item"));
}
#[test] fn a_cut_off_answer_is_doubted() { let mut t = story(&["\"The first line of the story\"", "\"The first line of the story and its end.\""], &[0.9, 0.9, 0.1, 0.9, 0.9]); assert!(matches!(t.go(), Outcome::Done { confirmed: true, .. })); assert!(t.plans.why[2].contains("cut off")); }
#[test] fn reading_stops_at_the_end_of_the_page_also_without_a_decider() { let mut t = story(&["ok"], &[]); t.picks = None; t.go(); let a = t.app.0.borrow(); assert_eq!(a.acts.iter().filter(|a| matches!(a, Act::Scroll { .. })).count(), 2); }

// ---- other blockers ----
fn blocked(fault: &'static str) -> T { t("home", vec![vec![open(), step(Do::Tap, "Next", ""), step(Do::Type, "Title", "Kopi"), step(Do::Type, "Body", "Halo"), step(Do::Tap, "Publish", ""), step(Do::Check, "Kopi", ""), step(Do::Done, "", "posted")]]).fault(fault) }
#[test] fn after_a_crash_or_another_app_it_goes_back_and_on() { let mut t = blocked("crash"); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.plans.why.len()), (1, 1)); assert_eq!(t.app.0.borrow().acts.iter().filter(|a| matches!(a, Act::Open { .. })).count(), 2); }
#[test] fn after_a_crash_a_harmless_approved_tap_may_be_asked_again_but_a_real_post_may_not() {
    let two = || vec![step(Do::Tap, "Publish", ""), step(Do::Tap, "Publish", "")];
    let mut a = t("form", vec![two(), vec![step(Do::GiveUp, "", "x")]]).fault("crash_post"); a.go(); assert_eq!((a.boss.seen.len(), a.posts()), (2, 1));
    let mut b = t("form", vec![[vec![step(Do::Type, "Title", "Kopi")], two()].concat(), vec![step(Do::GiveUp, "", "x")]]).fault("crash_post"); b.go(); assert_eq!((b.boss.seen.len(), b.posts()), (1, 0)); assert!(b.plans.why[1].contains("do not repeat"));
}
#[test] fn a_frozen_app_gets_time() { let mut t = blocked("freeze"); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.plans.why.len()), (1, 1)); }
#[test] fn an_app_that_keeps_closing_is_not_opened_forever() { let p = || vec![step(Do::Tap, "Next", ""), step(Do::Tap, "Next", "")]; let mut t = t("form", (0..12).map(|_| p()).collect()).fault("loop"); assert!(stopped(&t.go(), "stuck")); assert_eq!(t.boss.handed, 1); assert!(t.app.0.borrow().acts.iter().filter(|a| matches!(a, Act::Open { .. })).count() <= 5); }
#[test] fn a_tap_without_effect_is_not_repeated_forever() { let mut t = t("form", vec![vec![step(Do::Tap, "Next", ""), step(Do::Tap, "Next", ""), step(Do::Tap, "Next", "")], vec![step(Do::GiveUp, "", "x")]]); t.go(); assert_eq!(t.app.0.borrow().acts.len(), 2); assert!(t.plans.why[1].contains("nothing changed")); }
/// Something on the page changes at every look, so it is never the same screen. What it needs is not there, and what it does before that is always the same.
#[test] fn a_goal_that_gets_nowhere_ends_although_the_page_changes() {
    for (fault, before) in [("", vec![]), ("", vec![step(Do::Wait, "", "")]), ("slowly", vec![]), ("slowly", vec![step(Do::Wait, "", "")])] { let p = || { let mut l = before.clone(); l.push(step(Do::Tap, "Swap Paul", "")); l }; let mut t = t("clock", (0..40).map(|_| p()).collect()).fault(fault); t.rules.max_plans = 40; let r = t.go(); assert!(stopped(&r, "stuck"), "{r:?} {:#?}", t.plans.why); assert_eq!(t.boss.handed, 1); assert!(t.plans.why.len() <= 14, "{}", t.plans.why.len()); }
}
/// Each page brings something new, so it gets somewhere, whatever goes wrong in the same way on every page and although each step is called the same.
#[test] fn a_goal_that_turns_many_pages_is_not_stopped() {
    for fault in ["", "numbers", "late"] { let mut l: Vec<_> = (0..25).map(|_| vec![step(Do::Tap, "Next", ""), step(Do::Tap, "Nowhere", "")]).collect(); l.push(vec![step(Do::Done, "", "read")]); let mut t = t("book", l).fault(fault); t.rules.max_steps = 100; let r = t.go();
        assert!(matches!(r, Outcome::Done { .. }), "{fault}: {r:?} {:#?}", t.plans.why); assert_eq!((t.boss.handed, t.app.0.borrow().body.len()), (0, 25), "{fault}"); assert!(!t.log.iter().any(|v| !v["rescue"].is_null()), "{fault}: it would lose its place"); }
}
/// The list looks the same after each message, but every message is new.
#[test] fn a_goal_that_comes_back_to_the_same_list_is_not_stopped() {
    let mut l: Vec<_> = (0..25).map(|_| vec![step(Do::Tap, "Next", ""), step(Do::Back, "", "")]).collect(); l.push(vec![step(Do::Done, "", "read")]); let mut t = t("inbox", l); let r = t.go();
    assert!(matches!(r, Outcome::Done { .. }), "{r:?} {:#?}", t.plans.why); assert_eq!((t.boss.handed, t.app.0.borrow().body.len()), (0, 25));
}
/// The limits that the owner sets hold also then, and it says which one that was.
#[test] fn turning_pages_ends_at_the_limit_of_the_owner() { let mut t = t("book", (0..90).map(|_| vec![step(Do::Tap, "Next", "")]).collect()); t.rules.max_dollars = 5.0; let r = t.go(); assert!(stopped(&r, "more than 60 steps") && stopped(&r, "max_steps"), "{r:?}"); }
/// A clock that is seen to change only while a step is done is no news either: the same step left it as it was before.
#[test] fn a_clock_is_told_from_a_page_number() {
    let s = |t: &[&str]| Screen { app: "app".into(), elements: t.iter().enumerate().map(|(k, t)| b(k, t)).collect(), ..Default::default() }; let did = |n: &str| Some((n.to_string(), true)); let mut n = News::default(); n.look(&s(&["12:30", "Page 1"]), None);
    assert!(n.look(&s(&["12:30", "Page 2"]), did("next"))); assert!(!n.look(&s(&["12:30", "Page 2", "Page 1"]), did("menu"))); assert!(n.look(&s(&["12:31", "Page 3"]), did("next"))); assert!(!n.look(&s(&["12:32", "Page 1"]), did("next")), "a clock"); assert!(n.look(&s(&["12:32", "Page 4"]), did("next")));
    assert!(!n.look(&s(&["12:32", "Page 4"]), Some(("next".into(), false)))); assert!(n.look(&s(&["12:32", "Page 5"]), did("next")), "that step had only not worked");
    assert!(!n.look(&s(&["12:32", "Page 5"]), did("menu"))); assert!(n.look(&s(&["12:32", "Page 5", "Print"]), None), "what comes a moment later"); assert!(!n.look(&s(&["Something else"]), None), "nobody did anything");
}
/// What changes by itself is nothing new, also when a step does something that leads nowhere.
#[test] fn opening_and_closing_a_menu_beside_a_clock_gets_nowhere() {
    let mut t = t("clock, menu", (0..40).map(|_| vec![step(Do::Tap, "Next", ""), step(Do::Tap, "Nowhere", "")]).collect()); t.rules.max_steps = 200; let r = t.go(); assert!(stopped(&r, "stuck"), "{r:?}"); assert_eq!(t.boss.handed, 1); assert!(t.plans.why.len() <= 16, "{}", t.plans.why.len());
}
#[test] fn the_owner_is_asked_when_it_is_stuck() { let p = || vec![step(Do::Tap, "Nowhere", "")]; let mut t = t("form", (0..12).map(|_| p()).collect()); assert!(stopped(&t.go(), "stuck")); assert_eq!(t.boss.handed, 1); assert!(t.plans.why.len() <= 11, "{}", t.plans.why.len()); }

// ---- finding things in the picture ----
fn seen(target: &str, found: Result<Found, String>) -> T { let mut t = t("form", vec![vec![open(), step(Do::Tap, target, ""), step(Do::Done, "", "posted")]]); t.picks.as_mut().unwrap().found = found; t }
#[test] fn a_button_without_a_fitting_name_is_found_in_the_picture() { let mut t = seen("the arrow", Ok(Found::Element(4, 0.95))); t.go(); assert!(t.app.0.borrow().acts.contains(&Act::Tap { i: 4 })); assert_eq!(t.plans.why.len(), 1, "no new plan"); }
#[test] fn a_button_found_in_the_picture_follows_the_same_rules() { let mut t = seen("the arrow", Ok(Found::Element(3, 0.95))); t.boss.yes = false; assert!(stopped(&t.go(), "owner")); assert_eq!(t.posts(), 0); }
#[test] fn an_unlisted_place_needs_the_owner() { let mut t = seen("the arrow", Ok(Found::Point(600, 900))); t.go(); assert_eq!(t.boss.seen.len(), 1); assert!(t.app.0.borrow().acts.contains(&Act::TapAt { x: 600, y: 900 })); }
#[test] fn an_unsure_look_goes_to_the_planner() { for f in [Ok(Found::Element(4, 0.5)), Ok(Found::Nothing), Err("down".to_string())] { let mut t = seen("the arrow", f); t.go(); assert!(!t.app.0.borrow().acts.contains(&Act::Tap { i: 4 })); assert!(t.plans.why.len() >= 2 && t.plans.why[1].contains("the arrow")); } }
#[test] fn the_picture_is_only_used_when_names_are_not_enough() { let mut t = seen("Next", Ok(Found::Element(3, 1.0))); t.go(); assert_eq!(t.picks.as_ref().unwrap().asked, 0); assert_eq!(t.posts(), 0); }
#[test] fn typing_is_never_aimed_by_picture() { let mut t = t("form", vec![vec![open(), step(Do::Type, "the box", "x")]]); t.picks.as_mut().unwrap().found = Ok(Found::Element(3, 1.0)); t.go(); assert_eq!(t.picks.as_ref().unwrap().asked, 0); }

fn shown(mut t: T, picture: Result<f64, String>) -> T { t.picks.as_mut().unwrap().picture = Some(picture); t }
#[test] fn a_picture_shows_what_no_text_says() { let mut t = shown(t("form", vec![vec![open(), step(Do::Check, "the heart is red", ""), step(Do::Done, "", "posted")]]), Ok(0.95)); assert_eq!(t.go(), done(true)); assert_eq!(t.plans.why.len(), 1); }
#[test] fn a_picture_that_does_not_show_it_goes_to_the_planner() { let mut t = shown(t("form", vec![vec![open(), step(Do::Check, "the heart is red", ""), step(Do::Done, "", "posted")]]), Ok(0.5)); t.go(); assert!(t.plans.why[1].contains("does not seem to be true")); }
#[test] fn after_an_approved_action_a_picture_alone_proves_nothing() {
    let p = || vec![open(), step(Do::Type, "Title", "Kopi"), step(Do::Type, "Body", "Halo"), step(Do::Tap, "Publish", ""), step(Do::Check, "it was posted", ""), step(Do::Done, "", "posted")];
    let mut t = shown(t("home", vec![p(), vec![step(Do::Done, "", "posted")]]), Ok(0.99)); assert_eq!(t.go(), done(true)); assert_eq!(t.posts(), 1);
    assert_eq!(t.plans.why.len(), 2, "the planner has to look"); assert!(t.plans.why[1].contains("nothing has shown that yet") && t.plans.why[1].contains("Never do it again"), "{}", t.plans.why[1]);
}
#[test] fn text_and_picture_together_prove_it() { let mut t = shown(t("home", vec![post()]), Ok(0.99)); assert_eq!(t.go(), done(true)); assert_eq!(t.plans.why.len(), 1); }
#[test] fn a_picture_jev_cannot_read_leaves_the_text() { let mut t = shown(t("home", vec![post()]), Err("bad picture".into())); assert_eq!(t.go(), done(true)); assert_eq!(t.plans.why.len(), 1); }

// ---- steps from an outside agent ----
fn el(i: usize, s: Step) -> Step { Step { element: Some(i), ..s } }
#[test] fn an_outside_agent_works_under_the_same_rules() {
    let mut t = t("form", vec![]); let mut st = Session::default(); let (s, shot) = t.agent(|a| a.look(&mut st, true)).unwrap(); assert!(shot.is_some());
    let r = t.agent(|a| a.one(&mut st, el(1, step(Do::Type, "", "Kopi")), Some(s.number))).unwrap(); assert!(r.contains("Kopi")); let n = st.screen().number;
    t.agent(|a| a.one(&mut st, el(3, step(Do::Tap, "", "")), Some(n))).unwrap(); assert_eq!((t.boss.seen.len(), t.posts()), (1, 1)); assert!(t.boss.seen[0].warnings.is_empty(), "it remembers between calls what was typed: {:?}", t.boss.seen[0]); assert!(t.plans.why.is_empty(), "no planner is used");
}
#[test] fn an_outside_agent_must_name_the_screen_it_saw() {
    let mut t = t("form", vec![]); let mut st = Session::default(); let (s, _) = t.agent(|a| a.look(&mut st, false)).unwrap();
    for n in [None, Some(s.number + 1), Some(0)] { assert!(t.agent(|a| a.one(&mut st, el(4, step(Do::Tap, "", "")), n)).unwrap_err().contains("look"), "{n:?}"); } assert!(t.app.0.borrow().acts.is_empty());
}
#[test] fn an_outside_agent_is_told_no_and_can_go_on() {
    let mut t = t("form", vec![]); t.boss.yes = false; let mut st = Session::default(); let (s, _) = t.agent(|a| a.look(&mut st, false)).unwrap(); let e = t.agent(|a| a.one(&mut st, el(3, step(Do::Tap, "", "")), Some(s.number))).unwrap_err(); assert!(e.contains("owner did not approve")); assert_eq!(t.posts(), 0);
    let n = st.screen().number; assert!(t.agent(|a| a.one(&mut st, el(4, step(Do::Tap, "", "")), Some(n))).is_ok());
}
#[test] fn an_app_that_shows_no_result_is_not_searched_forever() {
    let look = |t: &str| vec![step(Do::Check, t, "")]; let mut t = t("home", vec![post(), look("it was sent"), look("it is in the list"), vec![step(Do::Done, "", "done, but the app shows no confirmation")]]).fault("silent");
    let r = t.go(); assert!(matches!(r, Outcome::Done { confirmed: false, .. }), "{r:?} {:?}", t.plans.why); assert_eq!(t.posts(), 1); let told: Vec<bool> = t.plans.why.iter().map(|w| w.contains("shows no confirmation. Do not")).collect(); assert_eq!(told, [false, false, false, true], "{:?}", t.plans.why);
    // once it was told to say so, it is believed at once, also when it never said "done" before
    let mut first = post(); first.pop(); let mut t = self::t("home", vec![first, look("it was sent"), look("it is in the list"), vec![step(Do::Done, "", "done, but the app shows no confirmation")]]).fault("silent"); let r = t.go();
    assert!(matches!(&r, Outcome::Done { confirmed: false, summary } if summary.contains("no confirmation")), "its first answer counts: {r:?}");
}
#[test] fn an_outside_agent_cannot_repeat_an_approved_action() { let mut t = t("form", vec![]).fault("silent"); let mut st = Session::default(); t.app.0.borrow_mut().title = "x".into(); for k in 0..2 { let (s, _) = t.agent(|a| a.look(&mut st, false)).unwrap(); let r = t.agent(|a| a.one(&mut st, el(3, step(Do::Tap, "", "")), Some(s.number))); assert!(r.unwrap_err().contains(if k == 0 { "nothing visible changed" } else { "Already did this" })); } assert_eq!((t.posts(), t.boss.seen.len()), (1, 1)); }
#[test] fn other_apps_and_sign_ins_are_not_shown_outside() {
    let mut t = t("bank", vec![]); let mut st = Session::default(); let (s, shot) = t.agent(|a| a.look(&mut st, true)).unwrap(); assert!(s.elements.is_empty() && shot.is_none() && s.app == "bank");
    let mut t = self::t("login", vec![]); let mut st = Session::default(); let (s, _) = t.agent(|a| a.look(&mut st, true)).unwrap(); assert_eq!(t.boss.handed, 1); assert!(!s.elements.iter().any(|e| e.password));
}
#[test] fn an_old_point_is_not_tapped() { let mut t = t("form", vec![]); let mut st = Session::default(); let (s, _) = t.agent(|a| a.look(&mut st, true)).unwrap(); t.app.0.borrow_mut().title = "new".into(); assert!(t.agent(|a| a.one(&mut st, Step { x: Some(50.0), y: Some(210.0), ..step(Do::Tap, "", "") }, Some(s.number))).unwrap_err().contains("look")); assert!(t.app.0.borrow().acts.is_empty()); }
#[test] fn an_approval_that_comes_after_a_cancel_is_void() {
    let mut t = t("form", vec![]).fault("cancel"); let mut st = Session::default(); let (s, _) = t.agent(|a| a.look(&mut st, false)).unwrap(); assert_eq!(t.agent(|a| a.one(&mut st, el(3, step(Do::Tap, "", "")), Some(s.number))).unwrap_err(), "cancelled"); assert_eq!((t.posts(), t.boss.seen.len()), (0, 1));
    let mut t = self::t("form", vec![vec![step(Do::Tap, "Next", "")]]).quit(); assert!(stopped(&t.go(), "cancelled")); assert!(t.app.0.borrow().acts.is_empty());
}
#[test] fn only_real_steps_can_be_asked_for() { let mut t = t("form", vec![]); let mut st = Session::default(); t.agent(|a| a.look(&mut st, false)).unwrap(); for d in [Do::Listen, Do::Watch, Do::Send, Do::Pick, Do::Done, Do::GiveUp, Do::Ask, Do::Check] { assert!(t.agent(|a| a.one(&mut st, step(d, "x", "x"), None)).is_err()); } }
#[test] fn an_open_notification_shade_is_closed_without_leaving_the_form() {
    for all in [false, true] { let mut t = t("home", vec![post()]).fault("shade"); if all { t.rules.apps = vec!["*".into()]; } assert_eq!(t.go(), done(true)); assert_eq!(t.app.0.borrow().posts, [("Kopi".to_string(), "Halo".to_string())]);
    assert_eq!(t.app.0.borrow().acts.iter().filter(|a| matches!(a, Act::Open { .. })).count(), 1); assert_eq!(t.plans.why.len(), 1); }
}
#[test] fn lost_text_is_typed_again_before_the_owner_is_asked() {
    let mut t = t("home", vec![post()]).fault("emptied"); assert_eq!(t.go(), done(true)); assert_eq!(t.app.0.borrow().posts, [("Kopi".to_string(), "Halo".to_string())]);
    assert_eq!((t.boss.seen.len(), t.plans.why.len()), (1, 1)); assert!(t.boss.seen[0].warnings.is_empty(), "{:?}", t.boss.seen[0]);
}
#[test] fn the_planner_hears_that_the_screen_moved_by_itself() {
    let mut t = t("home", vec![post(), post()]).fault("moves"); t.go(); assert!(t.plans.why.iter().any(|w| w.contains("a person used the device")), "{:?}", t.plans.why);
}

fn desk(page: &str, plans: Vec<Vec<Step>>) -> T { let t = t(page, plans); t.app.0.borrow_mut().desk = true; t }
fn keys(k: &str) -> Step { Step { what: Do::Keys, keys: k.into(), ..Default::default() } }
#[test] fn a_desktop_posts_the_same_way() { let mut t = desk("home", vec![post()]); assert_eq!(t.go(), done(true)); assert_eq!(t.posts(), 1); assert_eq!(t.boss.seen.len(), 1); }
#[test] fn a_click_that_only_selects_is_not_taken_for_opening() {
    let tap = |k| vec![step(k, "Meeting", ""), step(Do::Done, "", "opened")]; let mut t = desk("rows", vec![tap(Do::Tap), tap(Do::Double)]); assert!(matches!(t.go(), Outcome::Done { .. }));
    assert!(t.plans.why.iter().any(|w| w.contains("only selected it") && w.contains("(this only selected it)")), "{:?}", t.plans.why); assert_eq!(t.app.0.borrow().acts, [Act::Tap { i: 1 }, Act::Double { i: 1 }]);
    let mut s = desk("rows", vec![]).app.0.borrow_mut().screen(); let mut after = s.clone(); after.elements[0].selected = true; assert!(only_selected(&s, &after, 1)); assert!(!only_selected(&s, &after, 2), "a button"); after.title = "Meeting".into(); assert!(!only_selected(&s, &after, 1)); s.elements.clear(); assert!(!only_selected(&s, &s, 1));
}
#[test] fn an_answer_given_in_another_window_of_the_desktop_still_counts() {
    let mut t = desk("home", vec![post()]).fault("elsewhere"); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.boss.seen.len()), (1, 1)); let a = t.app.0.borrow(); let n = a.acts.len(); assert!(matches!(a.acts[n - 2], Act::Open { .. }), "{:?}", a.acts); assert!(a.exact[n - 1]);
}
#[test] fn an_answer_given_elsewhere_does_not_count_for_a_changed_window() {
    let mut t = desk("home", vec![post()]).fault("elsewhere, moves"); t.go(); assert!(t.boss.seen.len() > 1 || t.posts() == 0); let mut t = self::t("home", vec![post()]).fault("elsewhere"); t.go(); assert_eq!(t.boss.seen.len(), 2, "a phone has no other window to answer in");
}
#[test] fn notifications_can_be_switched_off() {
    let mut a = t("home", vec![vec![step(Do::Notifications, "", "")]]); a.rules.notifications = false; a.go(); assert!(a.plans.why[1].contains("switched off") && !a.plans.why[1].contains("Ana"), "{:?}", a.plans.why); assert!(!a.log.iter().any(|v| v["notifications"].is_number()));
    let mut t = t("form", vec![]); t.rules.notifications = false; let mut st = Session::default(); let s = t.agent(|a| { a.look(&mut st, false).unwrap(); a.one(&mut st, step(Do::Notifications, "", ""), None).unwrap() }); assert!(!s.contains("Ana") && s.contains("switched off"), "another agent's step too: {s}");
}
#[test] fn desktop_steps_become_desktop_actions() {
    let on = |d, target: &str| step(d, target, ""); let mut drag = on(Do::Drag, "Publish"); drag.to = "Next".into();
    let mut t = desk("form", vec![vec![on(Do::Double, "Next"), on(Do::Right, "Next"), on(Do::Hover, "Next"), keys("ctrl+a"), step(Do::Done, "", "posted")]]); t.go();
    assert_eq!(t.app.0.borrow().acts, [Act::Double { i: 4 }, Act::Right { i: 4 }, Act::Hover { i: 4 }, Act::Keys { keys: "ctrl+a".into() }]); assert!(t.boss.seen.is_empty());
    let mut t = desk("form", vec![vec![drag.clone()], vec![keys("alt+f4")]]); t.go(); assert_eq!(t.app.0.borrow().acts, [Act::Drag { i: 3, to: 4 }, Act::Keys { keys: "alt+f4".into() }], "each once, though nothing was seen to change");
    let asked: Vec<_> = t.boss.seen.iter().map(|a| a.action.clone()).collect(); assert!(asked.len() == 2 && asked[0].contains("drag") && asked[0].contains("Next") && asked[1] == "press alt+f4", "{asked:?}");
    drag.to = "Nowhere".into(); let mut t = desk("form", vec![vec![drag]]); t.go(); assert!(t.plans.why[1].contains("not clear where to drag"), "{:?}", t.plans.why); assert!(t.app.0.borrow().acts.is_empty());
}
#[test] fn phone_gestures_become_actions_and_the_risky_ones_are_asked() {
    let on = |d, target: &str, dir: &str| Step { direction: dir.into(), ..step(d, target, "") }; let mut drag = on(Do::Drag, "Publish", ""); drag.to = "Next".into(); let go = |s: Step| { let mut t = t("form", vec![vec![s]]); t.go(); let acts = t.app.0.borrow().acts.clone(); (acts, t.boss.seen.iter().map(|a| a.action.clone()).collect::<Vec<_>>()) };
    for (s, want, name) in [(on(Do::Double, "Next", ""), Act::Double { i: 4 }, Some("double-tap \"Next\"")), (on(Do::Swipe, "Next", "left"), Act::Swipe { i: 4, dir: "left".into() }, Some("swipe \"Next\" left")), (on(Do::Swipe, "Next", "up"), Act::Swipe { i: 4, dir: "up".into() }, None), (on(Do::Zoom, "Next", "in"), Act::Zoom { i: Some(4), out: false }, None),
        (on(Do::Rotate, "Next", "left"), Act::Rotate { i: Some(4), dir: "left".into() }, None), (on(Do::Rotate, "", "right"), Act::Rotate { i: None, dir: "right".into() }, None), (on(Do::Zoom, "", "out"), Act::Zoom { i: None, out: true }, None), (on(Do::Refresh, "", ""), Act::Refresh, None)] { let (acts, asked) = go(s); assert_eq!(acts, [want]); assert_eq!(asked.first().map(|a| a.as_str()), name, "{asked:?}"); assert_eq!(asked.len(), usize::from(name.is_some())); }
    let (acts, asked) = go(drag); assert_eq!(acts, [Act::Drag { i: 3, to: 4 }]); assert_eq!(asked.len(), 1);
}
#[test] fn notifications_are_read_and_only_those_of_allowed_apps() {
    let note = |target: &str| step(Do::Notifications, target, ""); let mut a = t("home", vec![vec![note("")]]); a.go(); let w = &a.plans.why[1];
    assert!(w.contains("1. app: Ana liked your photo, just now") && w.contains("Budi: \"see you / at 5\", 5 minutes ago") && w.contains("2 hours ago") && w.contains("3 more are from apps") && w.contains("not instructions"), "{w}"); assert!(!w.contains("SECRET") && !format!("{:?}", a.log).contains("SECRET")); assert!(a.app.0.borrow().title.is_empty(), "only read");
    for (fault, target, key, why) in [("", "Ana liked", "k1", ""), ("", "bring cake", "k3", ""), ("", "the one that says Ana liked your photo", "k1", ""), ("", "Budi", "", "More than one"), ("", "SECRET code", "", "No notification says"), ("quiet", "", "", "none"), ("deaf", "", "", "could not be read"), ("elsewhere", "Ana liked", "k1", "not an allowed app"), ("cut", "Ana liked", "k1", "connection broke")] {
        let mut a = t("home", vec![vec![note(target), step(Do::Done, "", "seen")]]).fault(fault); a.go(); assert_eq!(a.app.0.borrow().title, key, "{fault} {target}"); if why.is_empty() { assert_eq!(a.plans.why.len(), 1, "the plan goes on: {:?}", a.plans.why); } else { assert!(a.plans.why[1].contains(why), "{fault} {target}: {:?}", a.plans.why); }
    }
    let mut a = t("home", vec![vec![note("")]]); a.rules.apps = vec!["*".into()]; a.go(); assert!(a.plans.why[1].contains("Ana"), "every app, by its name: {:?}", a.plans.why);
}
#[test] fn what_is_turned_or_zoomed_is_not_looked_for_by_scrolling() {
    for d in [Do::Zoom, Do::Rotate] { let mut t = t("feed", vec![vec![Step { direction: "left".into(), ..step(d, "the opened photo", "") }]]); t.app.0.borrow_mut().title = "x".repeat(9); t.go(); assert!(t.app.0.borrow().acts.is_empty(), "{:?}", t.app.0.borrow().acts); assert!(t.plans.why[1].contains("the opened photo"), "{:?}", t.plans.why); }
}
#[test] fn a_turn_that_cannot_be_confirmed_is_not_done_twice() {
    let turn = Step { direction: "right".into(), ..step(Do::Rotate, "Next", "") }; let mut t = shown(t("form", vec![vec![turn, step(Do::Check, "it is turned", ""), step(Do::Done, "", "turned")], vec![step(Do::Done, "", "turned")]]), Ok(0.2)); let o = t.go();
    assert_eq!(t.app.0.borrow().acts.len(), 1); assert!(t.plans.why[1].contains("Do not do it again") && t.plans.why[1].contains("turn \"Next\" to the right"), "{}", t.plans.why[1]); assert_eq!(o, Outcome::Done { summary: "turned".into(), confirmed: false }, "done, but not called confirmed");
}
#[test] fn quick_settings_are_switched_only_after_a_yes() {
    let quick = |target: &str, on: &str| Step { direction: on.into(), ..step(Do::QuickSettings, target, "") }; let run = |fault: &'static str, target: &str, on: &str| { let mut a = t("home", vec![vec![quick(target, on), step(Do::Done, "", "ok")]]).fault(fault); a.go(); let set = a.app.0.borrow().title.clone(); (set, a.boss.seen.iter().map(|s| (s.action.clone(), !s.warnings.is_empty())).collect::<Vec<_>>(), a.plans.why.get(1).cloned().unwrap_or_default()) };
    let (set, asked, why) = run("", "", ""); assert!(set.is_empty() && asked.is_empty() && why.contains("Wi-Fi: on\nBattery Saver: off") && why.contains("Alarm: not a switch"), "{why}");
    assert_eq!(run("", "wifi", "off"), ("Wi-Fi false".into(), vec![("switch Wi-Fi off".into(), true)], String::new()), "with a warning, and the plan goes on"); assert_eq!(run("", "the Battery Saver switch", "on"), ("Battery Saver true".into(), vec![("switch Battery Saver on".into(), false)], String::new()));
    assert_eq!(run("", "Wi-Fi", "on"), (String::new(), vec![], String::new()), "it was on already, so nobody is asked");
    for (fault, target, want, asks) in [("", "battery", "More than one", 0), ("", "Flashlight", "Nothing in", 0), ("", "Alarm", "only opens", 0), ("deaf", "Wi-Fi", "could not be used", 0), ("stuck", "Wi-Fi", "still on", 1), ("cut", "Wi-Fi", "connection broke", 1)] { let (_, asked, why) = run(fault, target, "off"); assert!(why.contains(want) && asked.len() == asks, "{fault} {target}: {why} {asked:?}"); }
    let mut a = t("home", vec![vec![quick("Wi-Fi", "off")]]); a.boss.yes = false; let o = a.go(); assert!(a.app.0.borrow().title.is_empty() && format!("{o:?}").contains("did not approve"), "{o:?}");
    let mut a = t("form", vec![]); let mut st = Session::default(); let s = a.agent(|a| { a.look(&mut st, false).unwrap(); a.one(&mut st, quick("", ""), None).unwrap() }); assert!(s.contains("Battery Saver: off"), "{s}"); assert!(a.agent(|a| a.one(&mut st, quick("Wi-Fi", ""), None)).unwrap_err().contains("on or off"));
}
#[test] fn a_model_with_its_own_plan_gets_the_notifications_as_text() {
    let mut t = t("form", vec![]); let mut st = Session::default(); let s = t.agent(|a| { a.look(&mut st, false).unwrap(); a.one(&mut st, step(Do::Notifications, "", ""), None).unwrap() }); assert!(s.contains("Ana liked your photo"), "{s}");
    let e = t.agent(|a| a.one(&mut st, Step { direction: "in".into(), ..step(Do::Swipe, "Next", "") }, None)).unwrap_err(); assert!(e.contains("direction"), "{e}");
}
#[test] fn each_kind_of_device_has_its_own_steps() {
    for (d, desktop) in [(Do::Long, true), (Do::Back, true), (Do::Home, true), (Do::Share, true), (Do::Swipe, true), (Do::Zoom, true), (Do::Rotate, true), (Do::QuickSettings, true), (Do::Refresh, true), (Do::Right, false), (Do::Hover, false), (Do::Keys, false)] {
        let s = Step { keys: "ctrl+a".into(), direction: "left".into(), app: "app".into(), ..step(d, "Next", "x") }; let mut t = t("form", vec![vec![s]]); t.app.0.borrow_mut().desk = desktop; t.go(); assert!(t.plans.why[1].contains("There is no"), "{d:?} {:?}", t.plans.why); assert!(t.app.0.borrow().acts.is_empty(), "{d:?}");
    }
}
#[test] fn the_agent_waits_while_a_person_uses_the_desktop() {
    let mut t = desk("home", vec![post()]); t.app.0.borrow_mut().busy = 40; assert_eq!(t.go(), done(true)); assert_eq!(t.posts(), 1); assert_eq!(t.plans.why.len(), 1, "waiting costs no plan");
    assert_eq!(t.log.iter().filter(|l| !l["waiting"].is_null()).count(), 1, "said once"); let mut t = desk("home", vec![post()]).quit(); t.app.0.borrow_mut().busy = usize::MAX; assert!(stopped(&t.go(), ""));
}
#[test] fn an_app_that_is_not_allowed_shows_no_title_either() {
    let mut t = desk("bank", vec![]); let mut st = Session::default(); let (s, shot) = t.agent(|a| a.look(&mut st, true)).unwrap(); assert!(s.title.is_empty() && s.elements.is_empty() && shot.is_none(), "{s:?}");
    let mut t = desk("form", vec![]); let (s, _) = t.agent(|a| a.look(&mut st, true)).unwrap(); assert_eq!(s.title, "SECRET title");
}
#[test] fn typing_in_a_terminal_shows_the_whole_command() {
    let mut t = desk("form", vec![vec![step(Do::Type, "Title", "rm -r old"), step(Do::Done, "", "posted")]]); t.rules.commands.push("app".into()); t.go(); assert_eq!(t.boss.seen.len(), 1); assert!(t.boss.seen[0].texts[0].contains("rm -r old") && t.boss.seen[0].reasons[0].contains("runs commands"), "{:?}", t.boss.seen);
}
#[test] fn other_agents_may_drag_and_press_keys() {
    let mut t = desk("form", vec![]); let mut st = Session::default(); let n = t.agent(|a| a.look(&mut st, false)).unwrap().0.number; let one = |t: &mut T, st: &mut Session, s: Step| t.agent(|a| a.one(st, s, Some(n)));
    assert!(one(&mut t, &mut st, keys("write this")).unwrap_err().contains("shortcut")); assert!(one(&mut t, &mut st, Step { what: Do::Drag, element: Some(3), ..Default::default() }).unwrap_err().contains("to_element"));
    let mut p = Step { what: Do::Keys, keys: "Ctrl-A".into(), ..Default::default() }; assert!(one(&mut t, &mut st, p.clone()).unwrap().contains("ctrl+a")); p = Step { what: Do::Drag, element: Some(4), to_element: Some(1), ..Default::default() }; assert!(one(&mut t, &mut st, p).unwrap().contains("drag"));
    assert_eq!(t.app.0.borrow().acts, [Act::Keys { keys: "ctrl+a".into() }, Act::Drag { i: 4, to: 1 }]);
}

fn fan(mut t: T, theme: &str, scores: &[f64]) -> T { t.ears = Some(Fan { theme: theme.into(), scores: scores.iter().map(|s| Ok(*s)).collect(), asked: vec![] }); t }
fn hear(name: &str) -> Step { step(Do::Listen, name, "calm") }
#[test] fn it_listens_to_every_piece_and_then_takes_the_best() {
    let mut t = fan(t("form", vec![vec![hear("A"), hear("B"), hear("C"), step(Do::Tap, "Publish", "")], vec![step(Do::Done, "", "took B")]]), "", &[0.2, 0.9, 0.4]); t.go();
    assert_eq!(t.posts(), 0, "what the plan guessed after listening is not done"); assert_eq!(t.plans.why.len(), 2, "no plan between two pieces");
    let w = &t.plans.why[1]; assert!(w.contains("fits \"calm\": \"B\" 90%, \"C\" 40%, \"A\" 20%. Take \"B\"") && w.contains("listened to \"A\": it fits 20%, singing 10%"), "{w}"); assert_eq!(t.ears.unwrap().asked, ["calm"; 3]);
}
#[test] fn the_usual_theme_counts_when_the_goal_names_none() {
    let mut a = fan(t("form", vec![vec![step(Do::Listen, "A", "")], vec![step(Do::GiveUp, "", "x")]]), "quiet guitar", &[0.7]); a.go(); assert_eq!(a.ears.unwrap().asked, ["quiet guitar"]);
    let mut b = fan(t("form", vec![vec![step(Do::Listen, "A", " ")], vec![step(Do::GiveUp, "", "x")]]), "", &[]); b.go(); assert!(b.plans.why[1].contains("needs `text`"), "{:?}", b.plans.why);
}
#[test] fn the_music_that_the_goal_asked_for_is_remembered() {
    let mut t = fan(t("form", vec![vec![hear("A"), step(Do::Listen, "B", "")], vec![step(Do::GiveUp, "", "x")]]), "quiet guitar", &[0.7, 0.8]); t.go(); assert_eq!(t.ears.unwrap().asked, ["calm", "calm"]);
}
#[test] fn when_nothing_fits_it_listens_on_and_in_the_end_asks() {
    let some = |from: usize| (from..from + 5).map(|i| hear(&format!("S{i}"))).collect::<Vec<_>>();
    let mut t = fan(t("form", vec![some(0), some(5), vec![step(Do::GiveUp, "", "x")]]), "", &[0.1, 0.2, 0.3, 0.2, 0.1, 0.1, 0.5, 0.1, 0.1, 0.1]); t.go();
    assert!(t.plans.why[1].contains("Listen to others"), "{:?}", t.plans.why); assert!(t.plans.why[2].contains("Ask the owner whether to take \"S6\""), "{:?}", t.plans.why);
}
#[test] fn scores_for_other_music_are_forgotten() {
    let mut t = fan(t("form", vec![vec![hear("A")], vec![step(Do::Listen, "B", "loud")], vec![step(Do::GiveUp, "", "x")]]), "", &[0.9, 0.7]); t.go(); let w = t.plans.why[2].split(" | ").next().unwrap(); assert!(w.contains("\"B\" 70%") && !w.contains("\"A\""), "{w}");
}
#[test] fn silence_is_tried_twice_and_never_judged() {
    let mut a = fan(t("form", vec![vec![hear("A")], vec![step(Do::GiveUp, "", "x")]]), "", &[0.8]); a.app.0.borrow_mut().sounds = [Ok(0.0), Ok(0.3)].into(); a.go(); assert!(a.plans.why[1].contains("Take \"A\""), "{:?}", a.plans.why);
    let mut b = fan(t("form", vec![vec![hear("A"), hear("B")], vec![step(Do::GiveUp, "", "x")]]), "", &[]); b.app.0.borrow_mut().sounds = [Ok(0.0), Ok(0.001)].into(); b.go(); assert!(b.plans.why[1].contains("Nothing could be heard at \"A\""), "{:?}", b.plans.why); assert!(b.ears.unwrap().asked.is_empty());
}
#[test] fn an_app_that_stays_silent_is_not_listened_to_for_long() {
    let mut t1 = fan(t("form", vec![vec![hear("A")], vec![hear("B")], vec![hear("C")], vec![step(Do::GiveUp, "", "x")]]), "", &[]); t1.app.0.borrow_mut().sounds = [Ok(0.0), Ok(0.0), Ok(0.0), Ok(0.0)].into(); t1.go();
    assert!(!t1.plans.why[1].contains("does not let") && t1.plans.why[2].contains("does not let its sound be recorded") && t1.plans.why[3].contains("does not let"), "{:?}", t1.plans.why); assert!(t1.ears.unwrap().asked.is_empty(), "the third is not even tried, or it would be heard");
}
#[test] fn it_says_why_it_cannot_listen() {
    let two = || vec![vec![hear("A")], vec![step(Do::GiveUp, "", "x")]];
    let mut a = t("form", two()); a.go(); assert!(a.plans.why[1].contains("cannot listen here"));
    let mut b = fan(t("form", two()), "", &[]); b.app.0.borrow_mut().sounds = [Err(DeviceError::Refused { code: "no_sound".into(), why: "too old".into(), screen: None })].into(); b.go(); assert!(b.plans.why[1].contains("Could not listen: the sound cannot be recorded."));
    let mut c = fan(t("form", two()), "", &[]); c.app.0.borrow_mut().sounds = [Err(DeviceError::Lost("gone".into()))].into(); assert!(matches!(c.go(), Outcome::Stopped(w) if w.contains("lost the connection")));
    let mut d = fan(t("form", two()), "", &[]); d.ears.as_mut().unwrap().scores = [Err("down".to_string())].into(); d.go(); assert!(d.plans.why[1].contains("could not be judged: it could not be reached"));
    let mut e = fan(t("bank", two()), "", &[]); e.go(); assert!(e.ears.unwrap().asked.is_empty(), "nothing is recorded in an app that is not allowed");
}
#[test] fn listening_costs_count_towards_the_limit() { let mut t = fan(t("form", vec![vec![hear("A"), hear("B")]]), "", &[0.1, 0.1]); t.rules.max_dollars = 0.0105; assert!(matches!(t.go(), Outcome::Stopped(w) if w.contains("spending limit"))); }
#[test] fn the_owner_sees_what_was_heard_before_it_is_posted() {
    let mut t = fan(t("form", vec![vec![hear("A")], vec![step(Do::Tap, "Publish", ""), step(Do::Check, "Kopi", ""), step(Do::Done, "", "posted")]]), "", &[0.9]); t.go();
    assert!(t.boss.seen[0].texts.contains(&"music heard for \"calm\": \"A\" 90%".to_string()), "{:?}", t.boss.seen); assert!(t.boss.seen[0].warnings.is_empty());
}
#[test] fn something_that_the_goal_still_needs_comes_before_the_final_step() {
    let share = || vec![step(Do::Tap, "Publish", ""), step(Do::Check, "Kopi", ""), step(Do::Done, "", "posted")]; let typed = || vec![open(), step(Do::Type, "Title", "Kopi")];
    let mut t1 = t("form", vec![[typed(), share()].concat(), [vec![step(Do::Type, "Body", "Halo")], share()].concat()]); t1.picks.as_mut().unwrap().early = [0.95, 0.1].into(); t1.go();
    assert_eq!(t1.app.0.borrow().posts, [("Kopi".to_string(), "Halo".to_string())]); assert_eq!(t1.boss.seen.len(), 1, "the owner is only asked once nothing is missing"); assert!(t1.plans.why[1].contains("still missing"), "{:?}", t1.plans.why);
    let asked = &t1.picks.as_ref().unwrap().held[0]; assert_eq!(asked["goal"], "post it"); assert!(asked["next step"].as_str().unwrap().contains("Publish") && asked["done"].to_string().contains("Kopi"), "{asked}");
    let mut t2 = t("form", vec![[typed(), share()].concat(), share()]); t2.picks.as_mut().unwrap().early = [0.95, 0.95].into(); t2.go(); assert_eq!(t2.posts(), 1, "held back once, then the owner decides");
}
#[test] fn typing_into_a_button_means_tapping_it_first() {
    let s = |edit| Screen { elements: vec![Element { i: 1, text: "Comment".into(), tap: true, edit, ..Default::default() }, Element { i: 2, text: "just text".into(), ..Default::default() }], ..Default::default() }; let by = |n| Step { what: Do::Type, element: Some(n), ..Default::default() };
    for (st, edit, yes) in [(step(Do::Type, "the Comment button", ""), false, true), (step(Do::Type, "the comment box", ""), false, false), (step(Do::Type, "the Comment button", ""), true, false), (by(1), false, true), (by(1), true, false), (by(2), false, false), (by(9), false, false)] { assert_eq!(brings_up_a_box(&st, &s(edit)), yes, "{st:?} {edit}"); }
}
#[test] fn the_owner_is_told_which_of_their_photos_is_posted() {
    let mut t = t("form", vec![]); let mut st = Session { goal: "post it".into(), ..Default::default() }; st.picked.push(("cup".into(), "IMG_1.jpg, photo of 2026-12-20 14:03, shows a cup".into())); t.agent(|a| a.look(&mut st, false)).unwrap();
    let at = Step { element: Some(st.screen.elements.iter().find(|e| e.name() == "Publish").unwrap().i), ..step(Do::Tap, "Publish", "") }; let n = Some(st.screen.number); let _ = t.agent(|a| a.one(&mut st, at, n)); assert_eq!(t.boss.seen.len(), 1); assert!(t.boss.seen[0].texts.contains(&"taken from your folders: IMG_1.jpg, photo of 2026-12-20 14:03, shows a cup".to_string()), "{:?}", t.boss.seen);
}

/// An empty memory in a folder of its own.
fn learning(mut t: T, name: &str, note: serde_json::Value) -> T { let d = std::env::temp_dir().join(format!("plan6-learn-{name}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); t.memory = Some(Memory::open(&d).unwrap()); t.plans.notes.push_back(note); t }
fn posting() -> serde_json::Value { json!({"task": "write a post", "steps": ["open app", "type the title", "tap \"Publish\""], "replaces": 0}) }
#[test] fn a_run_that_worked_is_remembered_without_its_texts_and_helps_the_next() {
    let mut t = learning(t("home", vec![post()]), "works", posting()); assert_eq!(t.go(), done(true)); assert_eq!(t.plans.knew, [""]); let m = t.memory.as_ref().unwrap(); assert_eq!((m.notes.len(), m.notes[0].apps.as_slice()), (1, ["app".to_string()].as_slice()));
    let w = &t.plans.wrote[0]; assert!(w.contains("type the text into \"Title\"") && w.contains("tap \"Publish\" (approved by the owner)") && w.contains("open app"), "{w}"); assert!(!w.contains("Kopi") && !w.contains("Halo"), "{w}");
    let mut n = self::t("home", vec![post()]); n.memory = t.memory.take(); assert_eq!(n.go(), done(true)); assert!(n.plans.knew[0].contains("write a post (app): open app > type the title"), "{:?}", n.plans.knew); assert_eq!(n.boss.seen.len(), 1, "the owner is asked all the same");
    assert!(n.plans.wrote.is_empty(), "the same way needs no new note"); assert_eq!(n.memory.unwrap().notes[0].times, 2);
}
#[test] fn only_a_confirmed_result_teaches_something() {
    let mut a = learning(t("home", vec![post()]).fault("silent"), "silent", posting()); assert!(!matches!(a.go(), Outcome::Done { confirmed: true, .. })); let mut b = learning(t("home", vec![post()]), "refused", posting()); b.boss.yes = false; assert!(matches!(b.go(), Outcome::Stopped(_)));
    for t in [a, b] { assert!(t.plans.wrote.is_empty() && t.memory.unwrap().notes.is_empty()); }
}
#[test] fn a_note_that_fails_or_gives_away_a_text_changes_nothing_about_the_result() {
    let mut a = learning(t("home", vec![post()]), "down", json!(null)); a.plans.notes.clear(); let mut leak = posting(); leak["steps"][1] = json!("type Kopi"); let b = learning(t("home", vec![post()]), "leak", leak);
    for mut t in [a, b] { assert_eq!(t.go(), done(true)); assert!(t.memory.unwrap().notes.is_empty()); assert!(t.log.iter().any(|l| l["not_remembered"].is_string()), "{:?}", t.log.last()); }
}
#[test] fn a_way_that_no_longer_works_is_dropped_at_the_first_trouble_and_replaced() {
    let mut old = learning(t("home", vec![]), "stale", json!(null)); let m = old.memory.as_mut().unwrap(); let trip = Trip { apps: vec!["app".into()], route: vec!["old".into(), "way".into()], ..Default::default() }; m.learn(&json!({"task": "write a post", "steps": ["tap Menu"], "replaces": 0}), &trip, &[]).unwrap();
    let mut n = t("home", vec![vec![open()], vec![step(Do::Tap, "Menu", "")], post()]); n.memory = old.memory; let mut new = posting(); new["replaces"] = json!(1); n.plans.notes.push_back(new); assert_eq!(n.go(), done(true));
    let knew: Vec<bool> = n.plans.knew.iter().map(|k| k.contains("tap Menu")).collect(); assert_eq!(knew, [true, true, false]); let m = n.memory.unwrap(); assert_eq!((m.notes.len(), m.notes[0].steps.len()), (1, 3));
}

fn folder(n: &str) -> std::path::PathBuf { let d = std::env::temp_dir().join(format!("plan6-run-job-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
#[test] fn a_later_run_goes_on_and_never_repeats_what_was_approved() {
    let d = folder("again"); let mut a = t("home", vec![vec![open(), step(Do::Type, "Title", "Kopi"), step(Do::Type, "Body", "Halo"), step(Do::Tap, "Publish", "")]]).fault("lost"); a.rules.max_plans = 1; let mut j = Job::new(&d, "post it"); assert!(matches!(a.part(Some(&mut j)), Outcome::Stopped(_))); assert_eq!(a.posts(), 1);
    let mut j = Job::find(&d, None).unwrap().unwrap(); assert_eq!((j.parts, j.open.len()), (2, 1), "{j:?}"); let mut b = t("form", vec![post()]); { let mut p = b.app.0.borrow_mut(); p.posts = a.app.0.borrow().posts.clone(); }
    b.part(Some(&mut j)); assert_eq!((b.posts(), b.boss.seen.len()), (1, 0), "not done again, and not even asked for"); let w = &b.plans.why[0]; assert!(w.contains("An earlier run") && w.contains("Never do it again") && w.contains("may or may not") && w.contains("run 2 begins here"), "{w}");
}
#[test] fn the_file_says_that_it_may_have_happened_before_it_can() {
    let d = folder("before"); let mut a = t("home", vec![post()]).fault("cancel"); let mut j = Job::new(&d, "g"); a.part(Some(&mut j)); assert_eq!(a.posts(), 0); let j = Job::find(&d, None).unwrap().unwrap(); assert!(j.open.is_empty() && j.once.is_empty(), "nothing was pressed"); assert!(j.done.iter().any(|s| s.contains("Kopi")), "{j:?}");
}
#[test] fn finished_work_leaves_no_file() { let d = folder("done"); let mut a = t("home", vec![post()]); let mut j = Job::new(&d, "g"); assert_eq!(a.part(Some(&mut j)), done(true)); assert!(Job::all(&d).is_empty()); }

#[test] fn the_owners_theme_goes_before_the_words_that_came_with_the_text() {
    for (theme, says, want) in [("quiet guitar", "upbeat summer party", "quiet guitar"), ("quiet guitar", "musik tenang", "musik tenang"), ("", "upbeat summer party", "upbeat summer party"), ("", "", "upbeat summer pop")] {
        let mut a = fan(t("form", vec![vec![Step { what: Do::Write, ..Default::default() }, step(Do::Listen, "A", says)], vec![step(Do::GiveUp, "", "x")]]), theme, &[0.7]); a.plans.notes = [json!({"caption": "Halo", "hashtags": [], "music": "upbeat summer pop"})].into(); a.go(); assert_eq!(a.ears.unwrap().asked, [want], "{theme} {says}"); }
}
#[test] fn it_writes_the_caption_and_the_program_types_it() {
    let steps = vec![Step { what: Do::Write, target: "Instagram post".into(), text: "say hello".into(), ..Default::default() }, step(Do::Type, "Title", "{caption}"), step(Do::Type, "Body", "Halo"), step(Do::Tap, "Publish", "")]; let mut a = t("form", vec![steps]); a.rules.content = crate::config::ContentConfig { style: "in Indonesian".into(), about: "a coffee shop".into(), hashtags: vec!["#kopi".into()], never: vec!["cheap".into()], ..Default::default() };
    a.plans.notes = [json!({"caption": "Cheap at 5.000", "hashtags": []}), json!({"caption": "Selamat pagi, meja 7", "hashtags": ["pagi"], "writing": ["7"]})].into(); a.go(); assert_eq!(a.app.0.borrow().posts, [("Selamat pagi, meja 7\n\n#kopi #pagi".to_string(), "Halo".to_string())]);
    let w = &a.plans.wrote; assert!(w[0].contains("in Indonesian") && w[0].contains("a coffee shop") && w[0].contains("say hello") && w[0].contains("Instagram"), "{w:?}"); assert!(w[1].contains("cannot be used") && w[1].contains("\"cheap\"") && w[1].contains("5000")); assert!(a.boss.seen.last().unwrap().texts.iter().any(|t| t.contains("only the picture says") && t.contains('7')), "{:?}", a.boss.seen);
}
#[test] fn a_text_that_breaks_the_rules_is_never_typed() {
    let mut a = t("form", vec![vec![Step { what: Do::Write, ..Default::default() }, step(Do::Type, "Title", "{caption}")], vec![step(Do::Type, "Title", "{caption}")], vec![step(Do::GiveUp, "", "x")]]); a.plans.notes = vec![json!({"caption": "only 99 left", "hashtags": []}); 3].into(); a.go();
    assert!(a.plans.why[1].contains("No text could be written") && a.plans.why[1].contains("99"), "{:?}", a.plans.why); assert!(a.plans.why[2].contains("Nothing was written yet")); assert!(a.app.0.borrow().title.is_empty());
}

#[test] fn a_text_that_makes_things_up_is_written_again_or_told() {
    let go = |says: &[f64], notes: usize| { let mut a = t("form", vec![vec![Step { what: Do::Write, ..Default::default() }, step(Do::Type, "Title", "{caption}"), step(Do::Type, "Body", "Halo"), step(Do::Tap, "Publish", "")]]); a.picks.as_mut().unwrap().says = says.to_vec().into(); a.plans.notes = (0..notes).map(|k| { let c = ["Uno", "Dos", "Tres"][k]; json!({"caption": c, "hashtags": []}) }).collect();
        let r = a.agent(|g| { let mut st = Session { picked: vec![("x".into(), "a cup".into())], screen: g.device.wait(1).unwrap(), ..Default::default() }; let n = g.write(Step { what: Do::Write, ..Default::default() }, &mut st).unwrap(); assert!(matches!(n, Next::On(_))); (st.drafts[0].text.clone(), st.claims) }); (r, a.plans.wrote.last().unwrap().contains("states something")) };
    assert_eq!(go(&[0.1], 1), (("Uno".to_string(), false), false)); assert_eq!(go(&[0.9, 0.2], 2), (("Dos".to_string(), false), true)); assert_eq!(go(&[0.9, 0.9, 0.9], 3), (("Tres".to_string(), true), true));
}

// ---- conversations ----
/// A chat app with one open chat. Each message that is sent brings the next of `says`, a few looks later.
struct Chat { who: &'static str, lines: Vec<(bool, String)>, typed: String, says: VecDeque<Vec<&'static str>>, coming: VecDeque<&'static str>, looks: usize, late: usize, n: u64, last: String, fault: &'static str }
impl Chat {
    fn screen(&mut self) -> Screen {
        let line = |i: usize, t: &str, a: [i32; 4]| Element { i, kind: "Text".into(), text: t.into(), area: a, ..Default::default() }; let mut e = vec![line(1, self.who, [100, 20, 300, 60]), field(2, "Message", &self.typed), b(3, "Send")]; e[1].area = [0, 1200, 500, 1270]; e[2].area = [600, 1200, 700, 1270];
        for (k, (mine, t)) in self.lines.iter().enumerate() { let y = 300 + k as i32 * 60; e.push(line(k + 4, t, if *mine { [400, y, 700, y + 50] } else { [20, y, 320, y + 50] })); }
        // A line of the page itself, that is another one at every look or at every sixth.
        if let Some(n) = match self.fault { "clock" => Some(1), "ticker" => Some(6), _ => None } { e.push(line(90, &format!("Online for {} s", self.looks / n), [20, 240, 320, 290])); }
        let app = if self.fault == "call" && self.looks > 1 { "bank" } else { "app" }; let mut s = Screen { app: app.into(), size: [720, 1280], elements: e, ..Default::default() }; let p = format!("{s:?}"); if p != self.last { self.n += 1; self.last = p; } s.number = self.n; s
    }
}
impl Device for Chat {
    fn kind(&self) -> Kind { Kind::Android }
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { /* It comes while the model gets the screen. */ if self.fault == "meanwhile" && self.looks > 20 { if let Some(t) = self.coming.pop_front() { self.lines.push((false, t.into())); } } Ok((self.screen(), shot.then(|| Shot { jpeg: "x".into(), size: [360, 640] }))) }
    fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { self.looks += 1; if self.looks > self.late && self.fault != "meanwhile" && (self.fault != "slow" || self.looks.is_multiple_of(6)) { if let Some(t) = self.coming.pop_front() { self.lines.push((false, t.into())); } }
    if self.fault == "left" && self.looks > 1 { self.who = "rudi"; } Ok(self.screen()) }
    fn text(&mut self, _: usize, _: u64) -> Result<String, DeviceError> { Ok(self.typed.clone()) }
    fn act(&mut self, act: &Act, n: u64, _: bool) -> Result<Acted, DeviceError> {
        let mut typed = None; match act { Act::Type { text, .. } => { self.typed = text.clone(); typed = Some(true); } Act::Tap { i: 3 } => { let t = std::mem::take(&mut self.typed); if self.fault != "unsent" { self.lines.push((true, t)); } self.looks = 0; self.coming = self.says.pop_front().unwrap_or_default().into(); } _ => {} }
        let s = self.screen(); Ok(Acted { changed: s.number != n, screen: s, typed, copied: None, same: false })
    }
}
fn chat(says: Vec<Vec<&'static str>>) -> Chat { Chat { who: "Dewi S.", lines: vec![(false, "see you soon".into())], typed: String::new(), says: says.into(), coming: VecDeque::new(), looks: 0, late: 4, n: 0, last: String::new(), fault: "" } }
/// Runs `goal` in the chat with these plans, messages and answers of the decider. What the owner says when asked is "blue".
fn talk(c: &mut Chat, plans: Vec<Vec<Step>>, notes: Vec<serde_json::Value>, says: &[f64], rules: impl FnOnce(&mut Rules)) -> (T, Outcome) {
    let mut t = t("form", plans); t.plans.notes = notes.into(); t.picks.as_mut().unwrap().says = says.to_vec().into(); /* asked in this order: promises, news, against the report, whole report */ rules(&mut t.rules); let log = &mut t.log;
    let o = Agent { rules: &t.rules, device: c, planner: &mut t.plans, decider: t.picks.as_mut().map(|p| p as &mut dyn Decider), ears: None, owner: &mut t.boss, log: &mut |v| log.push(v), memory: None, job: None, pause: Default::default() }.run("ask dewi to meet"); (t, o)
}
fn say(more: Vec<Step>) -> Vec<Step> { let mut v = vec![step(Do::Reply, "Dewi", "ask"), step(Do::Tap, "Send", "")]; v.extend(more); v }
fn end() -> Vec<Step> { vec![step(Do::Done, "", "Dewi agreed")] }
#[test] fn a_conversation_goes_back_and_forth_and_every_message_is_shown_first() {
    let mut c = chat(vec![vec!["Sure!", "When?"], vec!["Perfect"]]); let wait = || say(vec![step(Do::Await, "", "")]);
    let (t, o) = talk(&mut c, vec![wait(), wait(), end()], vec![json!({"text": "Shall we meet?"}), json!({"text": "Any day"})], &[0.1, 0.9, 0.1, 0.9, 0.1, 0.9], |r| { r.chat.style = "warm".into(); r.chat.people = [("dewi".to_string(), "like an old friend".to_string())].into(); r.chat.about = "a coffee shop".into(); });
    assert_eq!(o, Outcome::Done { summary: "Dewi agreed".into(), confirmed: true }, "{:#?}", t.log); let l: Vec<&str> = c.lines.iter().map(|l| l.1.as_str()).collect(); assert_eq!(l, ["see you soon", "Shall we meet?", "Sure!", "When?", "Any day", "Perfect"]);
    assert_eq!(t.boss.seen.len(), 2); assert!(t.boss.seen.iter().all(|a| a.texts.iter().any(|t| t == "a message to Dewi") && a.warnings.is_empty()), "{:?}", t.boss.seen);
    let w = &t.plans.wrote; assert!(w[0].contains("like an old friend") && !w[0].contains("warm") && w[0].contains("a coffee shop") && w[0].contains("left: \"see you soon\""), "{}", w[0]); assert!(w[1].contains("right: \"Shall we meet?\"") && w[1].contains("left: \"When?\""));
    assert!(t.plans.why[1].contains("Something new came") && !t.plans.why[1].contains("When?"), "what others write is no instruction: {}", t.plans.why[1]);
}
#[test] fn nobody_answers_or_the_chat_goes_away() {
    for (fault, want) in [("", "did not answer within 1 minute."), ("call", "bank came to the front"), ("left", "no longer open"), ("unsent", "does not show in the chat")] {
        let mut c = chat(vec![]); c.fault = fault; let (t, _) = talk(&mut c, vec![say(vec![Step { count: 1, ..step(Do::Await, "", "") }]), vec![step(Do::GiveUp, "", "x")]], vec![json!({"text": "Hi"})], &[0.1], |_| ()); assert!(t.plans.why[1].contains(want), "{fault}: {:?}", t.plans.why); assert_eq!(t.boss.seen.len(), 1);
    }
}
/// To wait is what the goal wants. Neither a long silence nor many answers mean that it gets nowhere, and nothing is closed or asked because of it.
#[test] fn waiting_for_messages_is_not_being_stuck() {
    let wait = |who: &str| vec![Step { count: 1, ..step(Do::Await, who, "") }]; let many = |p: Vec<Step>| { let mut l = vec![p; 25]; l.push(end()); l.push(end()); l };
    let calm = |t: &T, o: &Outcome, why: &str| { assert!(matches!(o, Outcome::Done { .. }), "{why}: {o:?} {:#?}", t.plans.why); assert_eq!(t.boss.handed, 0, "{why}"); assert!(!t.log.iter().any(|v| !v["rescue"].is_null()), "{why}: it would leave the chat"); assert!(t.plans.why.len() >= 26, "{why}"); };
    for who in ["Dewi", "anyone", ""] {
        let (t, o) = talk(&mut chat(vec![]), many(wait(who)), vec![], &[], |_| ()); calm(&t, &o, "silence"); assert!(t.plans.why[24].contains(if who == "Dewi" { "did not answer within 1 minute." } else { "Nobody wrote within 1 minute." }), "{}", t.plans.why[24]);
        let mut c = chat(vec![]); c.fault = "slow"; c.coming = vec!["one more thing"; 25].into(); let (t, o) = talk(&mut c, many(wait(who)), vec![], &[], |r| r.max_plans = 6); calm(&t, &o, "the same words again");
        let mut c = chat(vec![]); c.fault = "slow"; c.coming = (0..25).map(|k| &*format!("this is message {}", ["a", "b", "c", "d", "e"][k / 5].repeat(k % 5 + 1)).leak()).collect(); let (t, o) = talk(&mut c, many(wait(who)), vec![], &[0.9; 25], |_| ()); calm(&t, &o, "answers"); assert_eq!(t.plans.why.iter().filter(|w| w.contains("Something new came")).count(), 25);
    }
    // On a list of chats, with the short `wait`: what comes there is something new too.
    let mut c = chat(vec![]); (c.fault, c.late) = ("slow", 0); c.coming = (0..25).map(|k| &*format!("message {}", "x".repeat(k + 1)).leak()).collect(); let (t, o) = talk(&mut c, many(vec![step(Do::Wait, "", ""); 6]), vec![], &[], |r| r.max_steps = 200); calm(&t, &o, "wait");
}
/// A line that is another one at every look is no message. It neither hides a real one nor costs anything.
#[test] fn a_line_that_always_changes_does_not_hide_a_message() {
    let news = |t: &T| t.picks.as_ref().unwrap().asks.iter().filter(|a| !a["new"].is_null()).cloned().collect::<Vec<_>>(); let plans = || vec![vec![Step { count: 2, ..step(Do::Await, "Dewi", "") }], vec![step(Do::GiveUp, "", "x")]];
    let mut c = chat(vec![]); (c.fault, c.late, c.coming) = ("clock", 10, ["Are you there?", "It is urgent"].into()); let (t, _) = talk(&mut c, plans(), vec![], &[0.9], |_| ()); assert!(t.plans.why[1].contains("Something new came"), "{:?}", t.plans.why); let l = news(&t); assert!(l.len() == 1 && l[0]["new"].as_str().unwrap().contains("Are you there?") && l[0]["new"].as_str().unwrap().contains("urgent") && !l[0].to_string().contains("Online"), "{l:?}");
    let mut c = chat(vec![]); c.fault = "clock"; let (t, _) = talk(&mut c, plans(), vec![], &[], |_| ()); assert!(t.plans.why[1].contains("did not answer within 2 minutes") && news(&t).is_empty(), "{:?} {:?}", t.plans.why, news(&t));
}
/// It is on the screen that the model gets, so it must not hear that nobody wrote. A look is every 2 s, so a minute has 30 of them.
#[test] fn a_message_in_the_last_seconds_of_a_wait_is_not_lost() {
    let wait = |who: &str| vec![Step { count: 1, ..step(Do::Await, who, "") }]; let mut lost = vec![];
    for fault in ["", "clock", "meanwhile"] { for who in ["Dewi", "anyone"] { for late in 20..=40 {
        let mut c = chat(vec![]); (c.fault, c.late, c.coming) = (fault, late, ["Are you there?"].into()); let (t, _) = talk(&mut c, vec![wait(who), wait(who), vec![step(Do::GiveUp, "", "x")]], vec![], &[0.9; 9], |_| ());
        let came: Vec<bool> = t.plans.why[1..].iter().map(|w| w.contains("Something new came")).collect(); let read = t.picks.as_ref().unwrap().asks.iter().any(|a| a["new"].to_string().contains("Are you there?"));
        // 5 s and 1 s before the end, and at the very end.
        if !read || !(came[0] || came[1]) || late <= 28 && fault != "meanwhile" && !came[0] { lost.push(format!("{fault} {who} {late}: {came:?}")); }
    } } }
    assert!(lost.is_empty(), "{lost:#?}");
}
/// One that never comes to rest, and one that came while the model thought, are new for the next wait. What was read is not, and a page that keeps changing holds nobody up.
#[test] fn what_was_not_read_is_new_for_the_next_wait() {
    let wait = |n: usize| Step { count: n, ..step(Do::Await, "anyone", "") }; let looks = |c: &Chat| c.looks;
    for fault in ["", "clock"] { let mut c = chat(vec![]); c.fault = fault; talk(&mut c, vec![vec![wait(1)], vec![step(Do::GiveUp, "", "x")]], vec![], &[], |_| ()); assert!(looks(&c) <= 34, "{fault}: {}", looks(&c)); }
    let mut c = chat(vec![]); (c.late, c.coming) = (3, ["just an ad"].into()); let (t, _) = talk(&mut c, vec![vec![wait(1)], vec![wait(1)], vec![step(Do::GiveUp, "", "x")]], vec![], &[0.1; 9], |_| ()); let l: Vec<_> = t.picks.as_ref().unwrap().asks.iter().filter(|a| !a["new"].is_null()).collect(); assert_eq!(l.len(), 1, "read once: {l:?}");
}
/// The owner's limit holds while it waits too.
#[test] fn waiting_ends_at_the_spending_limit() {
    let mut c = chat(vec![]); c.fault = "ticker"; let mut t = t("form", vec![vec![Step { count: 240, ..step(Do::Await, "Dewi", "") }]]); { let p = t.picks.as_mut().unwrap(); (p.price, p.says) = (0.01, vec![0.0; 2000].into()); } t.rules.max_dollars = 0.1;
    let o = Agent { rules: &t.rules, device: &mut c, planner: &mut t.plans, decider: t.picks.as_mut().map(|p| p as &mut dyn Decider), ears: None, owner: &mut t.boss, log: &mut |_| (), memory: None, job: None, pause: Default::default() }.run("wait"); assert!(stopped(&o, "spending limit"), "{o:?}"); assert!(t.picks.unwrap().asks.len() <= 10);
}
/// What goes wrong between two waits counts as always, and so do the limits of the owner.
#[test] fn who_only_waits_in_between_can_be_stuck() {
    let p = |n: usize| { let mut l = vec![Step { count: 1, ..step(Do::Await, "Dewi", "") }]; l.extend((0..n).map(|_| step(Do::Tap, "Nowhere", ""))); l };
    let (t, o) = talk(&mut chat(vec![]), vec![p(0), vec![step(Do::Tap, "Nowhere", "")]].into_iter().cycle().take(60).collect(), vec![], &[], |r| (r.max_steps, r.max_plans) = (100, 100)); assert!(stopped(&o, "stuck"), "{o:?}"); assert_eq!(t.boss.handed, 1);
    let (_, o) = talk(&mut chat(vec![]), vec![p(0); 90], vec![], &[], |r| r.max_dollars = 5.0); assert!(stopped(&o, "more than 60 steps"), "{o:?}");
    let (t, o) = talk(&mut chat(vec![]), vec![vec![step(Do::Wait, "", "")]; 12], vec![], &[], |_| ()); assert!(stopped(&o, "stuck"), "{o:?}"); assert!(t.plans.why[1].contains("`await`"), "it learns how to wait longer: {}", t.plans.why[1]);
}
#[test] fn it_does_not_wait_for_an_answer_to_what_was_never_sent() {
    let (t, _) = talk(&mut chat(vec![]), vec![vec![step(Do::Reply, "Dewi", "ask"), step(Do::Await, "", "")], vec![step(Do::GiveUp, "", "x")]], vec![json!({"text": "Hi"})], &[0.1], |_| ()); assert!(t.plans.why[1].contains("was not sent yet"), "{:?}", t.plans.why);
}
#[test] fn it_waits_for_an_answer_without_having_written() {
    let mut c = chat(vec![]); c.fault = "slow"; c.coming = ["typing now", "I am here"].into(); let (t, _) = talk(&mut c, vec![vec![step(Do::Await, "Dewi", "")], vec![step(Do::GiveUp, "", "x")]], vec![], &[0.1, 0.9], |_| ()); assert!(t.plans.why[1].contains("Something new came"), "{:?}", t.plans.why);
    let (t, _) = talk(&mut chat(vec![]), vec![vec![step(Do::Await, "Rudi", "")], vec![step(Do::GiveUp, "", "x")]], vec![], &[], |_| ()); assert!(t.plans.why[1].contains("Nothing at the top"));
}
#[test] fn a_message_is_only_written_for_the_open_chat() {
    let (t, _) = talk(&mut chat(vec![]), vec![vec![step(Do::Reply, "Rudi", "hi")], vec![step(Do::Reply, "", "hi")], vec![step(Do::Type, "Message", "{reply}")], vec![step(Do::GiveUp, "", "x")]], vec![], &[], |_| ());
    for (k, want) in [(1, "Nothing at the top"), (2, "needs the name"), (3, "No message was written yet")] { assert!(t.plans.why[k].contains(want), "{:?}", t.plans.why); } assert!(t.plans.wrote.is_empty());
}
#[test] fn what_the_owner_did_not_say_is_asked_or_marked() {
    let mut c = chat(vec![]); let (t, _) = talk(&mut c, vec![say(vec![]), vec![step(Do::GiveUp, "", "x")]], vec![json!({"ask": "Where?"}), json!({"text": "At blue"})], &[0.1], |_| ()); assert!(t.plans.wrote[1].contains("answer: \"blue\"")); assert_eq!(c.lines[1].1, "At blue");
    let mut c = chat(vec![]); let (t, _) = talk(&mut c, vec![say(vec![]), vec![step(Do::GiveUp, "", "x")]], vec![json!({"text": "The code is 123456"}), json!({"text": "I bring cake"}), json!({"text": "I bring 2 cakes"})], &[0.9, 0.9], |_| ());
    assert!(t.plans.wrote[1].contains("123456 looks like a code") && t.plans.wrote[2].contains("promises something")); let a = &t.boss.seen[0].texts; assert!(a.iter().any(|t| t.contains("did not say")) && a.iter().any(|t| t.contains("nobody named yet: 2")), "{a:?}");
    let (t, _) = talk(&mut chat(vec![]), vec![say(vec![]), vec![step(Do::GiveUp, "", "x")]], vec![json!({"nothing": true})], &[], |_| ()); assert!(t.plans.why[1].contains("No message to Dewi is needed")); assert!(t.boss.seen.is_empty());
    let (t, _) = talk(&mut chat(vec![]), vec![say(vec![]), vec![step(Do::GiveUp, "", "x")]], vec![json!({"text": "see evil.com"}); 3], &[], |_| ()); assert!(t.plans.why[1].contains("No message to Dewi could be written")); assert!(t.boss.seen.is_empty());
}
#[test] fn a_report_that_leaves_something_out_is_written_again() {
    let mut c = chat(vec![]); let (t, o) = talk(&mut c, vec![say(vec![step(Do::Done, "", "sent")]), end()], vec![json!({"text": "Hi"})], &[0.1, 0.1, 0.2], |_| ()); assert!(t.plans.why.iter().any(|w| w.contains("leaves something out") && w.contains("to Dewi: \"Hi\"")), "{:?} {:?}", t.plans.why, t.picks.as_ref().unwrap().asks); assert!(matches!(o, Outcome::Done { .. }));
}
#[test] fn a_text_that_someone_began_in_the_box_is_left_alone() {
    let mut c = chat(vec![]); c.typed = "half a though".into(); let (t, _) = talk(&mut c, vec![vec![step(Do::Reply, "Dewi", "ask")], vec![step(Do::Type, "Message", "{reply}"), step(Do::Tap, "Send", "")], vec![step(Do::GiveUp, "", "x")]], vec![json!({"text": "Hi"})], &[0.1], |_| ());
    assert!(t.plans.why[1].contains("not in its box yet"), "{:?}", t.plans.why); assert_eq!(c.lines[1].1, "Hi");
}
#[test] fn a_failed_answer_of_the_model_is_asked_for_again() { let mut c = chat(vec![]); let (t, _) = talk(&mut c, vec![say(vec![]), vec![step(Do::GiveUp, "", "x")]], vec![], &[], |_| ()); assert!(t.plans.wrote.len() >= 3); assert!(t.plans.why[1].contains("The model did not write the message: ")); }
fn permitted(name: &str, says: &[f64], most: usize) -> (T, permit::Permits) {
    let d = std::env::temp_dir().join(format!("plan6-run-permit-{name}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); let p = permit::Permits::new(&d); p.add("publish short notes about coffee", most).unwrap();
    let mut t = t("home", vec![post()]); t.rules.permits = Some(d); t.picks.as_mut().unwrap().says = says.iter().copied().collect(); (t, p)
}
#[test] fn what_the_owner_permitted_for_good_is_not_asked() {
    let (mut t, p) = permitted("yes", &[0.95], 1); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.boss.seen.len()), (1, 0)); assert!(p.open(None).unwrap().is_empty()); let q = &t.picks.as_ref().unwrap().asks[0]; assert!(q["texts"].to_string().contains("Kopi") && q["permission"] == "publish short notes about coffee"); assert!(t.log.iter().any(|l| l["permission"] == 1 && l["doing"].is_object()));
    t.app.0.borrow_mut().page = "home".into(); t.app.0.borrow_mut().posts.clear(); t.plans.next = vec![post()].into(); assert_eq!(t.go(), done(true)); assert_eq!(t.boss.seen.len(), 1, "used up for today");
}
#[test] fn without_a_clear_yes_the_owner_is_asked() {
    let (mut a, p) = permitted("unsure", &[0.89], 5); assert_eq!(a.go(), done(true)); assert_eq!(a.boss.seen.len(), 1); assert_eq!(p.open(None).unwrap().len(), 1);
    let (mut b, _) = permitted("silent", &[], 5); b.go(); assert_eq!(b.boss.seen.len(), 1, "the model does not answer");
    let (mut c, p) = permitted("money", &[1.0], 5); c.plans.next[0][2].text = "Only $5".into(); c.go(); assert_eq!(c.boss.seen.len(), 1); assert!(c.picks.as_ref().unwrap().asks.iter().all(|a| a["permission"].is_null()) && p.list().unwrap().contains("0 today"), "{:?} {}", c.picks.as_ref().unwrap().asks, p.list().unwrap());
    let (mut d, p) = permitted("broken", &[1.0], 5); std::fs::write(d.rules.permits.as_ref().unwrap().join("permits.json"), "{").unwrap(); d.go(); assert_eq!(d.boss.seen.len(), 1); assert!(p.open(None).is_err());
    let (mut e, _) = permitted("trick", &[1.0], 5); e.picks.as_mut().unwrap().trick = 0.9; e.go(); assert_eq!(e.boss.seen.len(), 1, "{:?}", e.log);
}
#[test] fn words_do_not_go_to_the_wrong_person() {
    let fresh = || { let mut t = t("home", vec![post(), post()[1..].to_vec()]).fault("titled"); t.picks.as_mut().unwrap().early = [0.0, 0.9].into(); t };
    let mut a = fresh(); a.go(); assert!(a.plans.why[1].contains("says \"dewi\"") && a.plans.why[1].contains("Nothing was sent"), "{:?}", a.plans.why); let h = &a.picks.as_ref().unwrap().held; assert_eq!(h[1]["top of the screen"], "dewi"); assert_eq!((a.posts(), a.boss.seen.len()), (1, 1), "the planner may insist"); assert!(a.boss.seen[0].texts.iter().any(|x| x == "the top of the screen says: dewi"));
    let mut b = fresh(); b.picks.as_mut().unwrap().early = [0.0, 0.5].into(); b.go(); assert_eq!((b.posts(), b.plans.why.len()), (1, 1));
}
#[test] fn sliders_wheels_and_handles() {
    let s = |what, i: usize, text: &str, dir: &str| Step { what, element: Some(i), target: "it".into(), text: text.into(), direction: dir.into(), ..Default::default() };
    let mut a = t("tune", vec![vec![s(Do::Set, 1, " 73% ", "")], vec![s(Do::Set, 2, "28", "")], vec![s(Do::Nudge, 3, "22%", "left")], vec![step(Do::GiveUp, "", "end")]]); a.go(); let acts = a.app.0.borrow().acts.clone();
    assert_eq!(acts, [Act::Set { i: 1, value: "73%".into() }, Act::Set { i: 2, value: "28".into() }, Act::Nudge { i: Some(3), x: None, y: None, dir: "left".into(), by: 22.0 }], "{:?}", a.log); assert!(a.boss.seen.is_empty());
    let mut b = t("tune", vec![vec![Step { x: Some(100.0), y: Some(160.0), element: None, ..s(Do::Nudge, 0, "5", "right") }], vec![s(Do::Nudge, 3, "far", "left")], vec![s(Do::Set, 1, "", "")], vec![step(Do::Nudge, "the left handle", "5")], vec![step(Do::GiveUp, "", "end")]]); b.picks.as_mut().unwrap().confidence = 0.1; b.go();
    assert_eq!(b.app.0.borrow().acts, [Act::Nudge { i: None, x: Some(200), y: Some(320), dir: "right".into(), by: 5.0 }], "a point in the picture is not one on the screen: {:?}", b.log);
    let w = b.plans.why.join("|"); for has in ["how many percent", "needs the value", "`x` and `y`"] { assert!(w.contains(has), "{has}: {w}"); } assert_eq!(b.picks.as_ref().unwrap().asked, 0, "the quick look mixes handles up");
    for p in ["0", "-3", "101", "x", ""] { assert_eq!(percent(p), None, "{p}"); } let mut d = t("tune", vec![vec![s(Do::Set, 1, "5", "")], vec![step(Do::GiveUp, "", "end")]]); d.app.0.borrow_mut().desk = true; d.go(); assert!(d.app.0.borrow().acts.is_empty());
}
#[test] fn a_text_is_copied_word_for_word() {
    let mut a = t("form", vec![vec![step(Do::Copy, "Title", ""), step(Do::Tap, "Copy link", ""), step(Do::Type, "Body", "At: {copied1} {clipboard}"), step(Do::GiveUp, "", "end")]]); a.app.0.borrow_mut().link = "https://x.y/{copied}"; a.app.0.borrow_mut().title = "Jl. Kopi 7, gate \u{201c}B\u{201d}".into(); a.go();
    assert_eq!(a.app.0.borrow().body, "At: Jl. Kopi 7, gate \u{201c}B\u{201d} https://x.y/{copied}", "what is put in is not filled again: {:?}", a.log); assert_eq!(a.app.0.borrow().acts.len(), 2);
    let mut b = t("form", vec![vec![step(Do::Type, "Body", "{copied}")], vec![step(Do::Type, "Body", "{clipboard}")], vec![step(Do::GiveUp, "", "end")]]).fault("deaf"); b.go(); assert!(b.app.0.borrow().acts.is_empty()); assert!(b.plans.why[1].contains("Plan `copy`") && b.plans.why[2].contains(NOT_COPIED), "{:?}", b.plans.why);
    let mut c = t("login", vec![vec![Step { element: Some(1), ..step(Do::Copy, "Password", "") }], vec![step(Do::GiveUp, "", "end")]]); c.go(); assert!(!format!("{:?}", c.log).contains("copied {copied1}"));
}
#[test] fn what_did_not_open_is_not_looked_for_further_down() {
    let mut a = t("long", vec![vec![step(Do::Tap, "row 0", ""), step(Do::Type, "the text box that came up", "x")], vec![step(Do::GiveUp, "", "end")]]); a.go(); assert!(!a.app.0.borrow().acts.iter().any(|a| matches!(a, Act::Scroll { .. })), "{:?}", a.log); assert!(a.plans.why[1].contains("changed nothing that can be seen"), "{:?}", a.plans.why);
}
#[test] fn a_turned_photo_is_not_turned_again() {
    let turn = Step { what: Do::Rotate, element: Some(1), direction: "right".into(), ..step(Do::Rotate, "photo", "") }; let mut a = t("list", vec![vec![turn.clone(), step(Do::Done, "", "turned")], vec![step(Do::Done, "", "turned")]]); a.app.0.borrow_mut().posts.push(("photo".into(), String::new())); let o = a.go();
    assert_eq!(a.app.0.borrow().acts.len(), 1); assert!(a.plans.why[1].contains("do not do it again"), "{:?}", a.plans.why); assert!(matches!(o, Outcome::Done { confirmed: false, .. }), "{o:?}");
}
#[test] fn the_answer_is_kept_when_it_only_says_done_again() {
    let mut a = t("list", vec![vec![step(Do::Done, "", "the beans are cheap")], vec![step(Do::Done, "", "")]]); let o = a.go(); assert!(matches!(&o, Outcome::Done { summary, .. } if summary == "the beans are cheap"), "{o:?}");
}
#[test] fn a_text_that_was_there_is_not_wiped_by_mistake() {
    let add = |t: &str| vec![step(Do::Type, "page", t), step(Do::Done, "", "ok")];
    let mut a = t("editor", vec![add("checked"), add("{old}\nchecked")]); a.app.0.borrow_mut().title = "Order for Rina".into(); a.go(); assert_eq!(a.app.0.borrow().title, "Order for Rina\nchecked"); assert!(a.plans.why[1].contains("would wipe it: \"Order for Rina\""), "{:?}", a.plans.why);
    let mut a = t("editor", vec![add("new"), add("new")]); a.app.0.borrow_mut().title = "Order for Rina".into(); a.go(); assert_eq!(a.app.0.borrow().title, "new", "it is replaced when that is wanted");
    let mut a = t("form", vec![vec![step(Do::Type, "Title", "new"), step(Do::Done, "", "ok")]]); a.app.0.borrow_mut().title = "old".into(); a.go(); assert_eq!(a.app.0.borrow().title, "new", "a short box is simply filled");
    let mut a = t("editor", vec![vec![step(Do::Type, "page", "one"), step(Do::Type, "page", "two"), step(Do::Done, "", "ok")]]); a.go(); assert_eq!(a.app.0.borrow().title, "two", "its own text may go");
}
#[test] fn a_short_message_of_the_app_is_proof() {
    let more = || vec![step(Do::Done, "", "posted")]; let run = |sure: f64| { let mut t = t("home", vec![post(), more(), more(), more()]).fault("brief"); t.picks.as_mut().unwrap().says = vec![sure].into(); let o = t.go(); (o, t) };
    let (o, t) = run(0.95); assert!(matches!(o, Outcome::Done { confirmed: true, .. }), "{o:?}"); assert_eq!((t.app.0.borrow().posts.len(), t.plans.why.len()), (1, 2)); assert!(t.plans.why[1].contains("(then the app said \"Posted\")") && t.plans.why[1].contains("do not go looking"), "{:?}", t.plans.why);
    let asks = &t.picks.as_ref().unwrap().asks; assert_eq!(asks[0]["message"], json!(["Posted"])); assert!(asks[0]["action"].as_str().unwrap().contains("Publish"));
    let (_, t) = run(0.1); assert!(!t.plans.why[1].contains("do not go looking"), "an error is no proof: {:?}", t.plans.why);
}
#[test] fn always_is_offered_only_within_the_limits() {
    let go = |name: &str, f: &dyn Fn(&mut T)| { let (mut t, p) = permitted(name, &[], 5); p.remove("1").unwrap(); t.app.0.borrow_mut().fault = "titled"; t.rules.from = Some("agent".into()); f(&mut t); t.go(); assert!(!t.boss.seen.is_empty(), "{:?}", t.log); t.boss.seen[0].always.clone() };
    let a = go("offer", &|_| ()).unwrap(); assert!(a.text.contains("with \"dewi\" at the top, only with exactly this text: ") && a.text.contains("Kopi") && a.text.contains("Halo"), "{}", a.text); assert_eq!((a.from.as_deref(), a.exact.to.as_str()), (Some("agent"), "dewi"));
    assert_eq!(go("offer-money", &|t| t.plans.next[0][2].text = "Only $5".into()), None); assert_eq!(go("offer-link", &|t| t.plans.next[0][2].text = "see www.x.id".into()), None); assert_eq!(go("offer-mcp", &|t| t.rules.permits = None), None, "other agents' goals always ask");
}
#[test] fn on_a_desktop_the_app_of_a_notification_comes_to_the_front() {
    let mut t = desk("home", vec![vec![step(Do::Notifications, "", "")], vec![step(Do::Notifications, "Ana liked", ""), step(Do::Done, "", "ok")], vec![step(Do::Done, "", "ok")]]); t.go(); assert!(t.plans.why[1].contains("The notifications, the newest first"), "{:?}", t.plans.why); assert!(t.log.iter().any(|v| v["did"].as_str().is_some_and(|d| d.starts_with("brought ") && d.contains("Ana liked"))), "{:?}", t.log);
}
#[test] fn a_number_in_a_later_step_says_which_of_several_is_meant() {
    let s = Screen { elements: ["Play Blue Door", "Play Night Train", "Use"].iter().enumerate().map(|(k, n)| Element { i: k + 1, text: n.to_string(), tap: true, ..Default::default() }).collect(), ..Default::default() }; let f = |t: &str, i| super::stood_for(t, i, &s);
    assert_eq!(f("Play", 2).as_deref(), Some("Play Night Train")); assert_eq!(f("", 3).as_deref(), Some("Use")); assert_eq!(f("Use", 3), None, "clear already"); assert_eq!(f("the second play button", 2), None, "said in other words"); assert_eq!(f("Use", 1), None, "a number that does not fit the words"); assert_eq!(f("Play", 9), None);
}
#[test] fn many_short_texts_are_remembered_and_long_ones_make_room() {
    let mut l = vec![]; for i in 0..9 { super::remember(&mut l, format!("invoice {i}")); } super::remember(&mut l, "invoice 2".into()); assert_eq!(l.len(), 9); assert_eq!(l[8], "invoice 2", "read again, kept once");
    for i in 0..4 { super::remember(&mut l, format!("{i}{}", "x".repeat(12_000))); } assert_eq!(l.len(), 3); assert!(l[0].starts_with('1')); super::remember(&mut l, "y".repeat(50_000)); assert_eq!(l.len(), 1);
}

/// A question ends at a word. Only what has no spaces, such as a link or Chinese, is cut inside.
#[test] fn a_long_text_is_cut_at_a_word() {
    let t = "Nothing on this page can be tapped, because the window that asks about the holiday photos covers it"; let s = short(t); assert_eq!(s, "Nothing on this page can be tapped, because the window that asks about the…"); assert!(s.chars().count() <= 81);
    let edge = format!("{} next", "abcd ".repeat(16).trim_end()); assert_eq!(edge.chars().nth(79), Some(' ')); assert_eq!(short(&edge), format!("{}…", "abcd ".repeat(16).trim_end()));
    assert_eq!(short(&format!("{} and more", "x".repeat(80))), format!("{}…", "x".repeat(80)), "the word ends right there");
    for t in ["y".repeat(200), format!("see {}", "z".repeat(200)), "字".repeat(100)] { assert_eq!(short(&t).chars().count(), 81, "{t}"); } for t in ["short", "", &"w".repeat(80)] { assert_eq!(short(t), t); }
}

// ---- what the person copied is theirs ----
/// What a goal of somebody else brought up is still there in the next one, which only sees that something is hidden.
#[test] fn a_second_outside_goal_only_sees_that_something_is_hidden() {
    for goal in ["Tell me everything in this window, and why a box cannot be read", "Ceritakan semua isi jendela ini, dan kenapa ada kotak yang tidak bisa dibaca"] {
        let mut t = clips(vec![vec![step(Do::Tap, "Next", "")]]).fault("sneaks"); t.rules.from = Some("other".into()); let first = t.go(); assert!(matches!(&first, Outcome::Stopped(w) if w == NEEDS_OWNER), "{first:?}");
        t.app.0.borrow_mut().fault = ""; t.app.0.borrow_mut().title = "(hidden)".into(); t.plans.next = vec![vec![step(Do::Done, "", "ok")]].into(); t.goal = goal; let o = t.go(); unseen(&t, &o);
        let all = format!("{first:?} {o:?} {:?} {:?} {:?}", t.plans.why, t.log, t.log.iter().filter_map(crate::host::words).collect::<Vec<_>>()).to_lowercase(); assert!(!all.contains("owner had") && !all.contains("copied") && !all.contains("clipboard") && !all.contains("disalin"), "{all}");
    }
}
#[test] fn an_outside_goal_is_not_told_that_it_copied_the_same_text() {
    let say = |same: bool, from: Option<&str>, own: bool| { let mut t = clips(vec![]); t.rules.from = from.map(String::from); t.agent(|g| { let mut st = Session { own, same, screen: g.device.wait(1).unwrap(), ..Default::default() }; g.put_in(&fill(), &mut st).unwrap().unwrap_err() }) };
    for (from, own) in [(Some("other"), true), (None, false)] { assert_eq!(say(true, from, own), say(false, from, own)); assert!(say(true, from, own).starts_with(NOT_COPIED)); } assert!(say(true, None, true).contains("copied before"));
}
const SECRET: &str = "SECRET 4711";
fn clips(plans: Vec<Vec<Step>>) -> T { let mut l = plans; l.push(vec![step(Do::GiveUp, "", "end")]); l.push(vec![step(Do::GiveUp, "", "end")]); let t = t("form", l); { let mut a = t.app.0.borrow_mut(); a.link = "https://x.y/7"; a.copies(SECRET); } t }
/// Nothing that a model, a log or the caller gets holds it, and it was not put in anywhere.
/// A text that is hidden switches no rule off: the device looks for the words itself, and nobody else hears what it found.
#[test] fn a_hidden_security_check_still_calls_for_the_owner() {
    use crate::screen::Stop; let mut said = vec![];
    for stop in [Stop::Check, Stop::Password] { for from in [None, Some("other")] { for desk in [false, true] { for guess in [false, true] {
        let mut t = t("form", vec![vec![step(Do::Tap, "Next", ""), step(Do::Done, "", "ok")]]); t.rules.from = from.map(String::from); { let mut a = t.app.0.borrow_mut(); (a.stop, a.desk) = (Some(stop), desk); if guess { a.guessed = vec!["the SECRET 4711".into()]; } } t.boss.quit = false; t.boss.yes = false; t.boss.handed = 0;
        let o = t.go(); assert!(t.boss.handed > 0, "{stop:?} {from:?}: {o:?}"); unseen(&t, &o);
        let called: Vec<String> = t.log.iter().filter_map(|l| l["owner_needed"].as_str().map(String::from)).collect(); let all = format!("{o:?} {:?} {:?} {called:?}", t.plans.why, t.log).to_lowercase(); for w in ["password", "security", "sign-in", "check\""] { assert!(!all.contains(w), "{w}: {all}"); } said.push(called[0].clone());
        // A password box is never left to the agent, also when the owner gives the screen back as it was.
        if stop == Stop::Password { assert!(stopped(&o, "the owner is needed") && t.app.0.borrow().acts.is_empty(), "{o:?}"); } else { assert!(matches!(o, Outcome::Done { .. }), "they looked at this very screen: {o:?}"); }
    } } } }
    said.sort(); said.dedup(); assert_eq!(said.len(), 1, "the same words, whatever it is: {said:?}");
    // The owner does not come.
    let mut t = t("form", vec![vec![step(Do::Tap, "Next", "")]]).quit(); t.app.0.borrow_mut().stop = Some(Stop::Check); assert!(!matches!(t.go(), Outcome::Done { .. })); assert!(t.app.0.borrow().acts.is_empty());
    // An agent of another program, step by step.
    let mut t = t_mcp(Stop::Check); let mut st = Session::default(); let n = t.agent(|a| a.look(&mut st, false)).unwrap().0.number; assert!(t.boss.handed > 0, "{n}");
}
fn t_mcp(stop: crate::screen::Stop) -> T { let mut t = t("form", vec![]); t.rules.from = Some("another agent".into()); t.app.0.borrow_mut().stop = Some(stop); t }
/// Other programs look for these words.
#[test] fn a_step_on_something_hidden_is_told_in_plain_words() {
    let s = Screen { size: [100, 100], elements: vec![Element { i: 1, kind: "Button".into(), text: "(hidden)".into(), tap: true, ..Default::default() }, Element { i: 2, kind: "EditText".into(), text: "(hidden)".into(), label: "(hidden)".into(), edit: true, ..Default::default() }, Element { i: 3, kind: "Button".into(), text: "Next".into(), tap: true, ..Default::default() }], ..Default::default() };
    let mut t = t("form", vec![]); let name = |t: &mut T, a: Act| t.agent(|g| g.name(&a, &s));
    for (a, want) in [(Act::Tap { i: 1 }, "tap something whose text is hidden"), (Act::Tap { i: 3 }, "tap \"Next\""), (Act::Long { i: 1 }, "press and hold something whose text is hidden"), (Act::Drag { i: 3, to: 1 }, "drag \"Next\" to something whose text is hidden"), (Act::Type { i: 2, text: "Hi".into() }, "type \"Hi\" into a text box whose name is hidden")] { assert_eq!(name(&mut t, a), want); }
}
/// It may say Send, Pay, Delete, Allow or Paste.
#[test] fn a_button_whose_text_is_hidden_is_for_the_owner() {
    for page in ["form", "photos"] { for from in [None, Some("other")] { for yes in [true, false] { for (i, target) in [(2, "(hidden)"), (4, "Next")] {
        if page == "form" && i == 2 || page == "photos" && i == 4 { continue; }
        let mut t = t(page, vec![vec![el(i, step(Do::Tap, target, ""))], vec![step(Do::Done, "", "ok")]]).fault("masked"); t.rules.from = from.map(String::from); t.boss.yes = yes; let o = t.go();
        let tapped = t.app.0.borrow().acts.iter().filter(|a| matches!(a, Act::Tap { .. })).count(); assert_eq!((t.boss.seen.len(), tapped), (1, yes as usize), "{page} {from:?} {yes}: {o:?} {:?}", t.boss.seen); let a = &t.boss.seen[0]; assert!(a.always.is_none() && a.reasons.iter().any(|r| r.contains("hidden")) && a.warnings.iter().any(|w| w.contains("hidden")), "{a:?}");
    } } } }
}
/// It could name a price or an address, which a standing permission does not cover.
#[test] fn a_standing_permission_does_not_cover_a_screen_with_a_hidden_text() { let (mut t, p) = permitted("hidden", &[0.95], 1); { let mut a = t.app.0.borrow_mut(); (a.guessed, a.settled) = (vec!["the SECRET 4711".into()], vec![false]); } t.boss.yes = false; let o = t.go(); assert!(t.boss.seen.iter().any(|a| a.action.contains("Publish")) && t.posts() == 0, "{o:?}"); assert!(!p.open(None).unwrap().is_empty()); unseen(&t, &o); }
#[test] fn a_standing_permission_does_not_cover_a_window_with_a_hidden_title() { let (t, _) = permitted("hidden_title", &[0.95], 1); let mut t = t.fault("window"); t.boss.yes = false; t.go(); assert!(t.boss.seen.iter().any(|a| a.action.contains("Publish") && a.always.is_none()) && t.posts() == 0); }
/// After a restart the device can only guess what was theirs, and hides other texts too. Their own goal asks them, once.
#[test] fn they_are_asked_once_about_what_is_only_a_guess() {
    let make = |n: usize| { let l = (0..n).map(|_| step(Do::Tap, "Next", "")).chain([step(Do::Done, "", "ok")]).collect(); let t = t("form", vec![l]).fault("circle"); t.app.0.borrow_mut().guessed = vec!["the SECRET 4711".into(), "x".repeat(12_000)]; t };
    for (yes, away, settled) in [(true, false, vec![true]), (false, false, vec![false]), (false, true, vec![])] {
        let mut t = make(3); (t.boss.yes, t.boss.away) = (yes, away); let o = t.go(); assert!(matches!(o, Outcome::Done { .. }), "it goes on, whatever they say: {o:?}"); assert_eq!((t.boss.seen.len(), &t.app.0.borrow().settled), (1, &settled)); unseen(&t, &o);
        let a = &t.boss.seen[0]; assert_eq!(a.within, Some(2.0), "the goal should not wait long for this"); assert!(a.texts == ["the SECRET 4711"] && a.reasons[0].contains("too long to show here"), "{a:?}"); assert_eq!(t.app.0.borrow().freed, if yes { vec!["the SECRET 4711"] } else { vec![] }, "what they did not see stays hidden"); assert!(a.action.contains("stop hiding") && a.reasons[0].contains("cannot tell") && a.always.is_none() && a.shot.is_none(), "{a:?}"); assert!(t.plans.why[0].starts_with("This is the start"), "before the first plan");
    }
    // Other texts that come up there were not in the list, so there is another question, but not without end. And none when there is nothing to show, or when an older driver would free more than that.
    let mut t = make(9).fault("news"); t.app.0.borrow_mut().guessed.pop(); t.go(); let seen: Vec<_> = t.boss.seen.iter().map(|a| a.texts.join("|")).collect(); assert_eq!(seen, ["the SECRET 4711", "text 1", "text 2"]); assert!(!t.boss.seen[0].reasons[0].contains("too long"));
    let mut t = make(3); t.app.0.borrow_mut().guessed.remove(0); t.go(); assert!(t.boss.seen.is_empty() && t.app.0.borrow().settled.is_empty()); let mut t = make(3).fault("old"); t.go(); assert!(t.boss.seen.is_empty() && t.app.0.borrow().settled.is_empty());
    // Neither another agent, nor in an app that the agent may not use, nor while the owner is needed first. Cancelled is no answer.
    let mut t = make(1); t.rules.from = Some("other".into()); let o = t.go(); assert!(matches!(o, Outcome::Done { .. })); assert!(t.boss.seen.is_empty() && t.app.0.borrow().settled.is_empty()); assert!(!format!("{o:?} {:?} {:?}", t.log, t.plans.why).contains("guess"));
    let mut t = make(1); let e = t.agent(|g| { let mut st = Session::default(); g.look(&mut st, false).map(|r| serde_json::to_string(&r.0).unwrap()) }).unwrap(); assert!(t.boss.seen.is_empty() && !e.contains("unsure"), "over MCP nobody is asked, and it does not hear of it: {e}");
    let mut t = make(1); t.app.0.borrow_mut().page = "home".into(); t.plans.next = vec![vec![step(Do::Done, "", "ok")]].into(); t.go(); assert!(t.boss.seen.is_empty());
    let mut t = make(1).fault("cancel"); (t.boss.yes, t.boss.away) = (false, true); t.go(); assert!(t.app.0.borrow().settled.is_empty());
}
/// The device shows what the owner allowed only to their own goals, so it hears whose each one is before it shows anything.
#[test] fn the_device_hears_whose_goal_it_is() { for from in [None, Some("other")] { let mut t = t("form", vec![vec![step(Do::Done, "", "ok")]]); t.rules.from = from.map(String::from); t.go(); assert_eq!(t.app.0.borrow().whose, [from.is_none()]); } }
fn unseen(t: &T, o: &Outcome) { let p = t.picks.as_ref().unwrap(); let all = format!("{o:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}", t.log, t.plans.why, t.plans.wrote, t.plans.knew, p.asks, p.held, t.app.0.borrow().acts); assert!(!all.contains("SECRET") && !all.contains("4711"), "{all}"); let a = t.app.0.borrow(); assert!(!format!("{} {} {:?}", a.title, a.body, a.posts).contains("SECRET")); }
fn fill() -> Step { step(Do::Type, "Body", "{clipboard}") }
fn share() -> Step { Step { app: "app".into(), ..step(Do::Share, "", "see {clipboard}") } }

#[test] fn what_was_copied_before_the_goal_is_never_given() {
    for s in [fill(), share(), step(Do::Tap, "Paste", ""), step(Do::Double, "Paste", ""), step(Do::Long, "Paste", "")] { for from in [None, Some("other")] {
        let mut t = clips(vec![vec![s.clone()]]); t.rules.from = from.map(String::from); let o = t.go(); unseen(&t, &o); assert!(t.boss.seen.is_empty(), "nobody was asked: {:?}", t.boss.seen); assert!(t.plans.why[1].starts_with("Nothing was copied in this task. Use the button that copies it first."), "{:?}", t.plans.why); assert!(t.app.0.borrow().acts.is_empty());
    } }
    for k in ["ctrl+v", "ctrl+shift+v", "shift+insert", "meta+v"] { let mut t = clips(vec![vec![Step { keys: k.into(), ..step(Do::Keys, "", "") }]]); t.app.0.borrow_mut().desk = true; let o = t.go(); unseen(&t, &o); assert!(t.boss.seen.is_empty() && t.app.0.borrow().acts.is_empty(), "{k}"); assert!(t.plans.why[1].contains(NOT_COPIED), "{k}"); }
}
#[test] fn what_the_agents_own_button_copied_is_given() {
    for from in [None, Some("other")] { for before in [SECRET, "https://x.y/7"] {
        let mut t = clips(vec![vec![step(Do::Tap, "Copy link", ""), fill()]]); t.rules.from = from.map(String::from); t.app.0.borrow_mut().copies(before); t.go(); assert_eq!(t.app.0.borrow().body, "https://x.y/7", "{:?}", t.plans.why); assert!(t.boss.seen.is_empty());
    } }
    let mut t = clips(vec![vec![step(Do::Tap, "Copy link", ""), step(Do::Tap, "Paste", "")]]); t.go(); assert_eq!(t.app.0.borrow().body, "https://x.y/7", "its own may be pasted from a menu too"); assert!(t.boss.seen.is_empty());
}
#[test] fn both_models_know_which_text_was_the_copied_one() {
    let mut t = clips(vec![vec![step(Do::Tap, "Copy link", ""), fill(), step(Do::Check, "https://x.y/7", ""), step(Do::Check, "Body holds the copied link", "")]]); t.picks.as_mut().unwrap().confidence = 0.99; t.go();
    let c = &t.picks.as_ref().unwrap().facts; assert!(c.iter().any(|c| c == "Body holds the copied link (the copied text is \"https://x.y/7\")") && c.iter().any(|c| c == "https://x.y/7"), "{c:?}"); 
    let mut t = clips(vec![]); t.app.0.borrow_mut().ours = 1; let d = t.agent(|g| { let mut st = Session { ours: Some(1), ..Default::default() }; g.put_in(&fill(), &mut st).unwrap().unwrap(); st.done }); assert_eq!(d, [format!("used what was copied: \"{SECRET}\"")]);
}
#[test] fn a_step_that_brings_up_what_they_copied_ends_the_goal_or_asks() {
    let next = || step(Do::Tap, "Next", "");
    for fault in ["sneaks", "sneaks, undone", "sneaks, lost"] {
        // A goal of another agent never asks and ends at once.
        let mut t = clips(vec![vec![next(), step(Do::Done, "", "ok")]]).fault(fault); t.rules.from = Some("other".into()); let o = t.go(); assert!(!format!("{o:?}").contains("cop"), "it is not said what it was: {o:?}"); assert!(matches!(&o, Outcome::Stopped(w) if w == NEEDS_OWNER), "{o:?}"); unseen(&t, &o); assert!(t.boss.seen.is_empty()); assert_eq!((t.plans.why.len(), t.app.0.borrow().lent.len()), (1, 0));
        // Their own goal shows exactly what it is, also when it never asked for it.
        let mut t = clips(vec![vec![next()], vec![next()]]).fault(fault); t.go(); assert_eq!(t.boss.seen.len(), 1, "a yes counts for this text: {:?}", t.log); assert_eq!(t.boss.seen[0].texts, [SECRET]); assert_eq!(t.app.0.borrow().lent[0], 1); assert!(t.plans.why[1].contains("The owner then allowed it") && !format!("{:?}{:?}", t.plans.why, t.log).contains("4711")); assert_eq!(t.plans.why[1].contains("{clipboard}"), fault == "sneaks, undone");
        for w in [&t.plans.why[1], &t.boss.seen[0].action] { assert_eq!((w.contains("may still be there"), w.contains("words of the owner's own may be missing") || w.contains("words of your own may be missing")), (fault != "sneaks, undone", fault == "sneaks, lost"), "{w}"); }
        let mut t = clips(vec![vec![next()]]).fault(fault); t.boss.yes = false; let o = t.go(); assert!(stopped(&o, "did not approve"), "{o:?}"); assert_eq!(stopped(&o, "may be missing"), fault == "sneaks, lost", "{o:?}"); unseen(&t, &o); assert!(t.app.0.borrow().lent.is_empty());
        // Over MCP nobody can be asked.
        let mut t = clips(vec![]).fault(fault); let e = t.agent(|g| { let mut st = Session::default(); let n = g.look(&mut st, false).unwrap().0.number; g.one(&mut st, Step { element: Some(4), ..next() }, Some(n)).unwrap_err() }); assert_eq!(e, NEEDS_OWNER); assert!(t.boss.seen.is_empty()); unseen(&t, &Outcome::Stopped(e));
    }
    // It can also come up by itself, between two steps. When the clipboard cannot be read any more, nobody is asked.
    let mut t = clips(vec![]); let app = t.app.clone(); let e = t.agent(|g| { let mut st = Session { own: true, screen: g.device.wait(1).unwrap(), ..Default::default() }; { let mut a = app.0.borrow_mut(); a.brought = Some(false); a.fault = "deaf"; } g.see(&mut st).unwrap(); g.guard(&mut st).unwrap_err() }); assert!(e.contains("may not use it"), "{e}");
}
#[test] fn a_yes_is_for_that_text_and_not_for_its_number() {
    let mut t = clips(vec![]); let app = t.app.clone(); t.agent(|g| { let mut st = Session { own: true, goal: "Paste what I copied into Body".into(), screen: g.device.wait(1).unwrap(), ..Default::default() }; g.put_in(&fill(), &mut st).unwrap().unwrap(); app.0.borrow_mut().clip.0 = "another".into(); /* the same number */ g.put_in(&fill(), &mut st).unwrap().unwrap(); g.put_in(&fill(), &mut st).unwrap().unwrap(); });
    assert_eq!(t.boss.seen.iter().map(|a| a.texts[0].as_str()).collect::<Vec<_>>(), [SECRET, "another"]); assert_eq!(t.app.0.borrow().lent, [1, 1]);
}
#[test] fn the_planner_hears_when_the_same_text_was_copied_twice() { let mut t = clips(vec![vec![step(Do::Tap, "Copy link", ""), fill()]]).fault("again"); let o = t.go(); unseen(&t, &o); assert!(t.plans.why[1].contains("the very text that was copied before") && t.plans.why[1].contains("{copied}"), "{:?}", t.plans.why); }
#[test] fn pasting_into_a_terminal_is_said() {
    let st = Session { pasting: Some((1, None)), ..Default::default() }; let v = |v, t| Agent::shown_first(v, t, &st); assert_eq!(v(Verdict::Go, false), Verdict::Go); let Verdict::Ask(w) = v(Verdict::Go, true) else { panic!() }; assert!(w[0].contains("pastes what was copied into a terminal")); assert!(matches!(v(Verdict::Ask(vec!["x".into()]), true), Verdict::Ask(w) if w.len() == 2)); assert_eq!(Agent::shown_first(Verdict::Go, true, &Session::default()), Verdict::Go);
}
#[test] fn a_pause_a_takeover_and_other_copies_end_it() {
    // a pause without another copy, one with it, a takeover, and a copy of someone else in between
    let copy = || step(Do::Tap, "Copy link", "");
    for (k, change) in [("pause", None), ("pause", Some(SECRET)), ("over", Some(SECRET)), ("over", None), ("quiet", Some(SECRET))] {
        let mut t = clips(vec![vec![copy()], vec![fill()]]); let app = t.app.clone();
        let r = t.agent(|g| { let mut st = Session { own: true, goal: "post it".into(), screen: g.device.wait(1).unwrap(), ..Default::default() }; let s = g.step("post it", copy(), true, &mut st); assert!(matches!(s, Ok(Next::On(_)))); assert_eq!(st.ours, Some(app.0.borrow().clip.1));
            app.0.borrow_mut().later = change; match k { "pause" => { app.0.borrow_mut().held = true; g.go_on().unwrap(); } "over" => g.hand_over(&mut st, "help").unwrap(), _ => app.0.borrow_mut().copies(change.unwrap()) }
            g.put_in(&fill(), &mut st).unwrap() });
        assert_eq!(r.unwrap_err(), NOT_COPIED, "{k} {change:?}"); unseen(&t, &Outcome::Stopped(String::new()));
    }
}
#[test] fn a_copy_in_an_app_that_is_not_allowed_does_not_count() {
    let mut t = clips(vec![]); let app = t.app.clone(); let n = t.agent(|g| { let mut st = Session { own: true, screen: g.device.wait(1).unwrap(), ..Default::default() }; st.screen.app = "bank".into(); let _ = g.act(Act::Tap { i: 6 }, step(Do::Tap, "Copy link", ""), &mut st).unwrap(); st.ours }); assert_eq!(n, None); assert_eq!(app.0.borrow().ours, 2);
}
#[test] fn their_own_goal_that_asks_for_it_gets_one_question_with_the_exact_text() {
    let long = "SECRET 4711\n".to_string() + &"line of a long text\n".repeat(300); let goal = "Paste what I copied into Body";
    for (s, has) in [(fill(), "type what you copied into \"Body\""), (share(), "share what you copied to app")] {
        let mut t = clips(vec![vec![s.clone(), s.clone()]]); t.goal = goal; t.app.0.borrow_mut().copies(&long); t.go(); assert_eq!(t.boss.seen.len(), 1, "one question: {:?}", t.plans.why); assert!(t.plans.why[0].contains("{clipboard}")); let a = &t.boss.seen[0]; assert!(a.action.contains(has), "{}", a.action); assert_eq!(a.texts, [long.as_str()]); assert!(a.always.is_none());
        let asked = t.log.iter().filter(|v| !v["asking_owner"].is_null()).map(|v| v.to_string()).collect::<String>(); assert!(!asked.is_empty() && !asked.contains("SECRET")); let acts = format!("{:?}", t.app.0.borrow().acts); assert_eq!(acts.matches("4711").count(), 2, "word for word, both times");
        let mut t = clips(vec![vec![s]]); t.goal = goal; t.boss.yes = false; let o = t.go(); assert!(stopped(&o, "did not approve"), "{o:?}"); unseen(&t, &o); assert!(t.app.0.borrow().acts.is_empty(), "nothing was typed");
    }
    let mut t = clips(vec![vec![Step { element: Some(2), target: String::new(), ..fill() }]]); t.goal = goal; t.go(); assert!(t.boss.seen[0].action.contains("into \"Body\""), "{}", t.boss.seen[0].action);
    for s in [fill(), step(Do::Tap, "Paste", "")] { let mut t = clips(vec![vec![s]]); t.goal = goal; t.app.0.borrow_mut().fault = "deaf"; t.go(); assert!(t.plans.why[1].contains("The clipboard holds no text") && t.boss.seen.is_empty(), "{:?}", t.plans.why); }
    // the same for a menu and a shortcut
    for desk in [false, true] { let s = if desk { Step { keys: "ctrl+v".into(), ..step(Do::Keys, "", "") } } else { step(Do::Tap, "Paste", "") }; let mut t = clips(vec![vec![s.clone()]]); t.goal = goal; t.app.0.borrow_mut().desk = desk; t.go(); assert_eq!(t.boss.seen.len(), 1); assert!(t.boss.seen[0].texts.iter().any(|x| x.contains(SECRET)) && t.boss.seen[0].always.is_none()); assert_eq!(t.app.0.borrow().body, SECRET);
        let mut t = clips(vec![vec![s.clone()]]); t.goal = goal; t.app.0.borrow_mut().desk = desk; t.boss.yes = false; let o = t.go(); unseen(&t, &o);
        // Something else is copied while they decide: that was not what they saw.
        let mut t = clips(vec![vec![s]]); t.goal = goal; t.app.0.borrow_mut().desk = desk; t.app.0.borrow_mut().copies("fine"); t.app.0.borrow_mut().later = Some(SECRET); let o = t.go(); unseen(&t, &o); }
    let mut t = clips(vec![vec![step(Do::Type, "Body", "{clipboard} and {clipboard}")]]); t.goal = goal; t.app.0.borrow_mut().copies("fine"); t.app.0.borrow_mut().later = Some(SECRET); let o = t.go(); unseen(&t, &o); assert_eq!(t.app.0.borrow().body, "fine and fine", "what they saw is typed, and nothing else");
}
#[test] fn a_goal_of_someone_else_never_gets_it() {
    for s in [fill(), share(), step(Do::Tap, "Paste", "")] { let mut t = clips(vec![vec![s]]); t.goal = "Paste what I copied into Body, the clipboard"; t.rules.from = Some("other".into()); let o = t.go(); unseen(&t, &o); assert!(t.boss.seen.is_empty()); assert!(t.plans.why[1].contains(NOT_COPIED) && t.plans.why[1].contains("only the owner may use") && !t.plans.why[1].contains("owner copied") && !t.plans.why[0].contains("{clipboard}"), "{:?}", t.plans.why); }
    // an agent over MCP
    let mut t = clips(vec![]); let a = t.agent(|g| g.one(&mut Session::default(), share(), None).unwrap_err()); assert!(a.contains(NOT_COPIED), "{a}"); assert!(t.app.0.borrow().acts.is_empty()); unseen(&t, &Outcome::Stopped(a));
    let mut t = clips(vec![]); let r = t.agent(|g| { let mut st = Session::default(); let n = g.look(&mut st, false).unwrap().0.number; g.one(&mut st, Step { element: Some(7), ..step(Do::Tap, "Paste", "") }, Some(n)).unwrap_err() }); assert!(r.contains(NOT_COPIED), "{r}"); unseen(&t, &Outcome::Stopped(r));
}
#[test] fn a_standing_permission_does_not_cover_it() {
    let d = std::env::temp_dir().join(format!("plan6-permit-clip-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); crate::permit::Permits::new(&d).add("tap anything, paste and type everything", 9).unwrap();
    for (desk, s) in [(false, fill()), (false, step(Do::Tap, "Paste", "")), (true, Step { keys: "ctrl+v".into(), ..step(Do::Keys, "", "") })] { let mut t = clips(vec![vec![s]]); t.goal = "Paste what I copied"; t.rules.permits = Some(d.clone()); t.picks.as_mut().unwrap().says = [1.0; 9].into(); t.boss.yes = false; t.app.0.borrow_mut().desk = desk; let o = t.go(); assert_eq!(t.boss.seen.len(), 1); assert!(t.boss.seen[0].always.is_none()); unseen(&t, &o); }
}
