//! Reads the front window, clicks and types. Knows no operating system: that is `Desk`.
use crate::{desk::*, guard::{hex, unhex, Guard, Piece, Stops, HIDDEN, TITLE}, picture};
use base64::Engine;
use serde_json::{json, Value};
use std::{io::{BufRead, Write}, sync::{mpsc::{channel, Receiver, RecvTimeoutError}, Mutex}, thread::sleep, time::{Duration, Instant}};

/// Longest text put in a list entry; `text` requests return the rest.
const CUT: usize = 300;
const MAX_ELEMENTS: usize = 250;
const QUIET: Duration = Duration::from_millis(300);
/// So long plan6 may take to store what has to stay hidden. Before that no step is made that could bring it up.
const STORED: Duration = Duration::from_secs(20);
/// How long after an input of ours the system may still count it as new.
const OURS: Duration = Duration::from_millis(150);
/// They differ only in their spaces and line ends.
fn spaced(a: &str, b: &str) -> bool { a.chars().filter(|c| !c.is_whitespace()).eq(b.chars().filter(|c| !c.is_whitespace())) }
/// It is the old text with one piece missing.
fn less(now: &str, old: &str) -> bool { let (a, b) = (even(old).0, even(now).0); let from = a.iter().zip(&b).take_while(|(x, y)| x == y).count(); let end = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count(); from + end >= b.len() }
/// How high the title of a window is at most.
const BAR: i32 = 60;
/// One turn of the wheel for a scroll.
const NOTCHES: i32 = 5;
/// Programs of the system that ask for permission in a window over the app, which stays the front one.
/// The desktop itself and its file managers. They start every program, so having started us says nothing.
const SHELLS: [&str; 18] = ["explorer", "explorer.exe", "finder", "dock", "gnome-shell", "plasmashell", "kwin_x11", "cinnamon", "xfdesktop", "xfce4-panel", "xfce4-session", "thunar", "nautilus", "org.gnome.nautilus", "nemo", "caja", "dolphin", "pcmanfm"];
const PROMPTS: [&str; 5] = ["UserNotificationCenter", "SecurityAgent", "CoreServicesUIAgent", "universalAccessAuthWarn", "CredentialUIBroker"];
/// How long an app may take to show its window, and after what time a window behind another one is raised.
const OPENS: Duration = Duration::from_secs(60);
/// A slow computer needs this long at most; an app is not started a second time before.
const STARTS: Duration = Duration::from_secs(180);
/// After what time an app whose window cannot be raised is started once more, which usually shows it.
const STUBBORN: Duration = Duration::from_secs(10);
const BEHIND: Duration = Duration::from_millis(800);
/// The clock while an app opens. The tests have one of their own, so that a slow computer changes nothing in them.
#[cfg(not(test))] fn now() -> Instant { Instant::now() }
#[cfg(not(test))] fn nap(d: Duration) { sleep(d) }
#[cfg(test)] thread_local! { static CLOCK: std::cell::Cell<Instant> = std::cell::Cell::new(Instant::now()); }
#[cfg(test)] fn now() -> Instant { CLOCK.get() }
#[cfg(test)] fn nap(d: Duration) { CLOCK.set(CLOCK.get() + d) }
/// What can be clicked even if the app does not say so.
const CLICKED: [&str; 16] = ["Button", "CheckBox", "RadioButton", "ComboBox", "ListItem", "MenuItem", "Tab", "TableRow", "TableCell", "Link", "TreeItem", "Switch", "Slider", "SpinButton", "ScrollThumb", "Icon"];
/// What shows only a part of what is in it.
const SCROLLED: [&str; 5] = ["List", "Table", "WebArea", "TextArea", "Tree"];

pub struct Refused { code: &'static str, why: String }
type Res<T> = Result<T, Refused>;
fn no<T>(code: &'static str, why: impl Into<String>) -> Res<T> { Err(Refused { code, why: why.into() }) }
/// What the system itself reports. It is unknown how far it got.
impl From<String> for Refused { fn from(why: String) -> Self { Refused { code: "failed", why } } }

#[derive(Clone, Default)]
struct Item<H> { handle: H, area: Area, kind: &'static str, text: String, label: String, hint: String, id: String, edit: bool, tap: bool, scroll: bool, password: bool, checked: bool, selected: bool, focused: bool, off: bool, /** It holds what the owner copied and a step of ours pasted, so nobody is told. */ hidden: bool }
impl<H> Item<H> {
    /// Same thing in the same place, whatever it says about focus.
    fn key(&self) -> String { format!("{}|{}|{}|{}|{}|{:?}", self.kind, if self.edit { "" } else { &self.text }, self.label, self.hint, self.id, self.area) }
    fn all(&self) -> String { format!("{}|{}|{}{}{}", self.key(), self.text, self.checked, self.selected, self.off) }
    fn named(&self) -> bool { !self.text.is_empty() || !self.label.is_empty() || !self.hint.is_empty() }
}
#[derive(Clone, Default)]
struct Screen<H> { number: u64, app: String, title: String, /** Positions of items count from its corner. */ region: Area, /** Our windows, by id. */ ours: Vec<u64>, items: Vec<Item<H>>, cut: bool, windows: Vec<Win>, print: String, /** Why the app in front has no list. */ unread: String, pid: u32, /** The title holds it too. */ title_hidden: bool, /** What was found in the hidden texts that only the owner may deal with. */ stop: Option<&'static str>, /** They hold a word such as send, pay or delete. */ risky: bool }
impl<H> Screen<H> {
    /// All words, for the guard.
    fn pieces(&self) -> Vec<Piece> {
        let mut out = vec![Piece { of: TITLE, text: self.title.clone(), ..Default::default() }]; for (of, i) in self.items.iter().enumerate() { let key = if i.edit { format!("{}|{}|{}|{}", i.kind, i.label, i.hint, i.id) } else { String::new() }; out.push(Piece { of, text: i.text.clone(), edit: i.edit, key }); for t in [&i.label, &i.hint] { if !t.is_empty() { out.push(Piece { of, text: t.clone(), ..Default::default() }); } } } out
    }
}

/// A busy app takes a moment to move the cursor to where a person clicked. Keys that come sooner go to the wrong place.
/// How long to wait for an app that does not say what it shows.
const BUSY: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
const AFTER_CLICK: Duration = Duration::from_millis(300);
/// On macOS 26 an app freezes for good when it is told to save while it still saves by itself what was just typed. Seen in 9 of 16 tries at once and still in 1 of 21 after this long, so it is rare, not gone.
const SAVES_ITSELF: Duration = Duration::from_millis(if cfg!(test) { 600 } else { 4000 });
struct Reel { film: Box<dyn Film>, area: Area, pid: u32, since: Instant, /** Something of another app lay over it. */ covered: bool }
pub struct Driver<'a, D: Desk> { desk: D, /** Says something that nobody asked for. */ tell: Box<dyn FnMut(Value) -> bool + 'a>, quiet: Duration, last: Option<Screen<D::Handle>>, /** The programs that started us, the nearest first. */ hosts: Option<Vec<u32>>, counter: u64, /** When we last used the mouse or keyboard. */ ours: Option<Instant>, held: Option<Button>, /** The screen is being recorded. */ film: Option<Reel>, /** When a person last clicked through us. */ clicked: Option<Instant>, /** When text was last typed. */ typed: Option<Instant>, apps: Vec<App>, /** An app that never said what it shows, so nobody waits for it again. */ mute: Option<u32>, /** What was started and has not come to the front yet. */ tape: Option<crate::ear::Ear>, /** The number of what our own last step copied. Gone as soon as a person uses the computer. */ copied: Option<u64>, guard: Guard, risks: Stops, stops: Stops, starting: Option<(String, Instant)> }

/// Marks a question for a picture, which does not wait in the same row as everything else. In a text its quotes would be escaped.
const PEEK: &str = "\"peek\":";
/// Pictures of the whole desktop for a person who watches, also while something is being done. "same" when nothing changed since the last one.
fn peek(asked: Receiver<String>, picture: &mut dyn FnMut() -> Result<(Area, Image), String>, say: &dyn Fn(Value)) {
    let mut had: Option<Vec<u8>> = None;
    for l in asked {
        let Ok(q) = serde_json::from_str::<Value>(&l) else { continue };
        let r = picture().and_then(|(all, p)| {
            if q["fresh"] != true && had.as_ref() == Some(&p.rgba) { return Ok(json!({"same": true})); }
            let c = picture::cut(&p, &all, &all, None); let r = json!({"size": [all[2] - all[0], all[3] - all[1]], "shot": base64::engine::general_purpose::STANDARD.encode(picture::jpeg(&c)?), "shot_size": [c.width, c.height]}); had = Some(p.rgba); Ok(r)
        });
        let mut r = r.unwrap_or_else(|why| json!({"error": "no_screenshot", "why": why})); r["peek"] = q["peek"].clone(); say(r);
    }
}
/// Answers until the input ends. False when the desktop cannot be used. `eyes` makes what gives the pictures in between, in a thread of its own.
pub fn serve<D: Desk, P: FnMut() -> Result<(Area, Image), String>>(desk: D, eyes: impl FnOnce() -> P + Send, quiet: Duration, input: impl BufRead + Send, out: &mut (impl Write + Send)) -> bool {
    let out = Mutex::new(out); let say = |v: Value| { let mut o = out.lock().unwrap(); let _ = writeln!(o, "{v}"); let _ = o.flush(); }; let say = &say;
    let mut d = Driver { desk, tell: Box::new(|_| true), quiet, last: None, hosts: None, counter: 0, ours: None, held: None, clicked: None, typed: None, apps: vec![], mute: None, starting: None, tape: None, film: None, copied: None, guard: Guard::default(), stops: Default::default(), risks: Default::default() };
    if let Err(why) = d.desk.check() { say(json!({"ready": false, "protocol": 1, "why": why})); return false; }
    d.apps = d.desk.apps(); say(json!({"ready": true, "protocol": 1, "hides": 6, "eyes": true, "device": d.desk.kind()}));
    let mut wait = Duration::ZERO; let ((row, lines), (asks, peeks), (kept, stored)) = (channel::<String>(), channel(), channel());
    d.tell = Box::new(move |v| { say(v); stored.recv_timeout(STORED).is_ok() });
    std::thread::scope(|s| {
    s.spawn(move || for l in input.lines() { let Ok(l) = l else { break }; if l.trim().is_empty() { continue; } let _ = if l.contains(PEEK) { asks.send(l) } else if l.starts_with("{\"kept\":") { kept.send(l) } else { row.send(l) }; });
    s.spawn(move || peek(peeks, &mut eyes(), say));
    loop {
        // Nobody asks for some seconds: what the last step brings up late is found all the same.
        let line = match d.guard.due() { None => match lines.recv() { Ok(l) => l, Err(_) => break }, Some(t) => match lines.recv_timeout(t.max(wait)) { Ok(l) => l, Err(RecvTimeoutError::Disconnected) => break, Err(RecvTimeoutError::Timeout) => { wait = if d.look().is_ok() { Duration::ZERO } else { Duration::from_secs(1) }; if d.guard.news { let m = d.guard.save(); say(json!({"marks": m})); } continue; } } };
        let q: Value = match serde_json::from_str(&line) { Ok(q) => q, Err(e) => { say(json!({"id": null, "error": "failed", "why": e.to_string()})); continue; } };
        let mut r = d.handle(&q).unwrap_or_else(|e| { let mut r = json!({"error": e.code, "why": e.why}); if let Some(s) = &d.last { r["screen"] = show(s); } r });
        r["id"] = q["id"].clone(); if d.guard.news { let m = d.guard.save(); say(json!({"marks": m})); } say(r);
    }
    });
    let _ = d.lift(); true // never leave a button pressed
}
fn text<'a>(q: &'a Value, k: &str) -> Res<&'a str> { q[k].as_str().ok_or(Refused { code: "bad_request", why: format!("{k} is missing") }) }
fn number(q: &Value, k: &str) -> Res<i32> { q[k].as_i64().and_then(|n| i32::try_from(n).ok()).ok_or(Refused { code: "bad_request", why: format!("{k} is missing") }) }
fn same(a: &str, b: &str) -> bool { let f = |s: &str| s.replace("\r\n", "\n").replace(['\r', '\u{2029}'], "\n").replace('\u{a0}', " ").trim_end_matches('\n').to_string(); f(a) == f(b) }
/// Which text box it is.
fn spot<H>(i: &Item<H>) -> (&str, &str, &str, &str, Area) { (i.kind, &i.label, &i.hint, &i.id, i.area) }
/// Its letters, with every line break as one sign, and where each begins in UTF-16.
fn even(t: &str) -> (Vec<char>, Vec<u32>) {
    let (mut l, mut at, mut n) = (vec![], vec![], 0); let mut c = t.chars().peekable();
    while let Some(x) = c.next() { at.push(n); n += x.len_utf16() as u32; if x == '\r' { n += c.next_if_eq(&'\n').map_or(0, |_| 1); } l.push(match x { '\r' | '\u{2029}' => '\n', '\u{a0}' => ' ', x => x }); } at.push(n); (l, at)
}
fn button(q: &Value) -> Button { match q["button"].as_str() { Some("right") => Button::Right, Some("middle") => Button::Middle, _ => Button::Left } }

fn show<H>(s: &Screen<H>) -> Value {
    let e: Vec<Value> = s.items.iter().enumerate().map(|(k, i)| {
        let a = i.area; let (x, y) = (s.region[0], s.region[1]); let mut o = json!({"i": k + 1, "kind": i.kind, "box": [a[0] - x, a[1] - y, a[2] - x, a[3] - y]}); if i.hidden { o["text"] = json!(HIDDEN); for (k, v) in [("edit", i.edit), ("tap", i.tap)] { if v { o[k] = json!(true); } } return o; }
        // What it is called is its label, and what it holds its text, as for a box.
        let (words, called) = if !i.edit && !i.text.is_empty() && !i.label.is_empty() { (&i.label, &i.text) } else { (&i.text, &i.label) };
        for (k, v) in [("text", words), ("label", called), ("hint", &i.hint), ("ref", &i.id)] { if !v.is_empty() { o[k] = json!(v.chars().take(CUT).collect::<String>()); } }
        let n = words.chars().count(); if n > CUT { o["length"] = json!(n); }
        for (k, v) in [("edit", i.edit), ("tap", i.tap), ("scroll", i.scroll), ("password", i.password), ("checked", i.checked), ("selected", i.selected), ("focused", i.focused), ("off", i.off)] { if v { o[k] = json!(true); } } o
    }).collect();
    let mut r = json!({"number": s.number, "app": s.app, "title": if s.title_hidden { HIDDEN.into() } else { s.title.chars().take(CUT).collect::<String>() }, "keyboard": false, "cut": s.cut, "size": [s.region[2] - s.region[0], s.region[3] - s.region[1]], "elements": e});
    if let Some(w) = s.stop { r["stop"] = json!(w); } if s.risky { r["risky"] = json!(true); }
    if !s.unread.is_empty() { r["unread"] = json!(s.unread.chars().take(200).collect::<String>()); } r
}

/// What of all that an app lists can be seen in `ours`, its windows in front. `region` holds all of them.
fn items<H: Clone + Default>(nodes: &[Node<H>], region: &Area, wins: &[Win], pid: u32, ours: &[u64]) -> (Vec<Item<H>>, bool) {
    #[derive(Clone)] struct Place { gone: bool, clip: Area, edit: bool, /** The nearest listed thing around it. */ holder: Option<usize> }
    let mut at: Vec<Place> = Vec::with_capacity(nodes.len()); let mut out: Vec<Item<H>> = vec![]; let mut more = false; let mut menus: Vec<Area> = vec![];
    let same_app: Vec<&Win> = wins.iter().filter(|w| w.pid == pid).collect(); let any_active = nodes.iter().any(|n| n.active);
    for n in nodes {
        let up = n.parent.and_then(|p| at.get(p)).cloned(); let top = n.parent == Some(0);
        let mut p = up.unwrap_or(Place { gone: false, clip: *region, edit: false, holder: None });
        if top { if let Some(a) = n.area.filter(|a| !empty(a)) {
            // An app lists all its windows, also those behind. Find out which one this is.
            let fit = |w: &&&Win| { let both = space(&cross(&a, &w.area)) as f64; (!w.title.is_empty() && w.title == n.name, both / (space(&a) + space(&w.area)) as f64) };
            let best = same_app.iter().max_by(|x, y| { let (x, y) = (fit(x), fit(y)); x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)) }); // the last of equals, which is the lowest
            let twins = best.map_or(0, |b| same_app.iter().filter(|w| w.title == b.title && w.area == b.area).count());
            match best.filter(|b| fit(b).1 > 0.0) {
                _ if n.active && ours.iter().any(|o| wins.iter().any(|w| w.id == *o && !empty(&cross(&w.area, &a)))) => {}
                Some(b) if ours.contains(&b.id) && !(any_active && matches!(n.role, "Window") && twins > 1) => p.clip = cross(&p.clip, &b.area),
                _ => p.gone = true,
            }
        } }
        // An open menu is a window of its own, wherever the app lists it. So is a dialog on a Mac, which is listed in the window behind it.
        if let (false, "Menu" | "Dialog", Some(a)) = (top, n.role, n.area.filter(|a| !empty(a))) { if let Some(w) = same_app.iter().find(|w| ours.contains(&w.id) && 3 * space(&cross(&a, &w.area)) > space(&a) + space(&w.area)) { p.clip = cross(region, &w.area); if n.role == "Menu" { menus.push(w.area); } else { p.gone = false; } } }
        p.gone |= !n.visible && n.parent.is_some(); let area = n.area.map(|a| cross(&a, &p.clip)).filter(|a| !empty(a));
        let mut i = Item { handle: n.handle.clone(), kind: n.role, id: n.id.clone(), password: n.password, checked: n.checked, selected: n.selected, focused: n.focused, off: !n.enabled, hint: n.hint.clone(), ..Default::default() };
        i.edit = (n.editable || n.password) && !p.edit && !matches!(n.role, "TableCell" | "TreeItem" | "ListItem" | "TableRow"); i.scroll = SCROLLED.contains(&n.role);
        i.tap = !matches!(n.role, "StaticText" | "Window" | "Application" | "Dialog" | "Group" | "Heading" | "WebArea" | "TextArea" | "TextField") && (n.press || CLICKED.contains(&n.role)) || (n.press && matches!(n.role, "Group" | "Image" | "Heading"));
        if i.edit { i.text = if n.password { String::new() } else { n.value.clone() }; i.label = n.name.clone(); } else { i.text = n.name.clone(); if n.value != n.name { if i.text.is_empty() { i.text = n.value.clone(); } else { i.label = n.value.clone(); } } }
        if !i.named() { i.label = n.help.clone(); }
        let window = matches!(n.role, "Application" | "Window") || (top && !i.edit && !i.tap); let clip = if i.scroll || top { area } else { None };
        let mut next = Place { edit: p.edit || i.edit, clip: clip.unwrap_or(p.clip), ..p.clone() };
        // A sliver of something that is scrolled away cannot be clicked well.
        let sliver = |a: &Area| n.area.is_some_and(|f| (a[3] - a[1] < 5 && f[3] - f[1] > 9) || (a[2] - a[0] < 5 && f[2] - f[0] > 9));
        if let (Some(a), false, false, false) = (area.filter(|a| !sliver(a)), p.gone, window, p.edit) {
            i.area = a; let held = p.holder.map(|h| &out[h]); let words = |s: &str| held.is_some_and(|h| h.tap && !s.is_empty() && (h.text.contains(s) || h.label.contains(s)));
            // A button's own writing or picture is the button.
            // GTK 3 puts a cell around the picture and the name of a file, which are cells again.
            let again = i.kind == "TableCell" && !i.checked && held.is_some_and(|h| h.kind == "TableCell" && !h.label.is_empty() && h.label == i.text);
            let part = again || (i.kind == "TableCell" && !i.named() && held.is_some_and(|h| h.kind == "TableRow" && h.label == inner(nodes, at.len()))) || !i.tap && !i.edit && !i.scroll && (words(&i.text) || (i.text.is_empty() && words(&i.label)) || held.is_some_and(|h| h.text == i.text && !i.text.is_empty()));
            if i.tap && !i.edit && !i.named() { i.label = inner(nodes, at.len()); }
            if (i.named() || i.edit || i.tap || i.scroll) && !part { if out.len() >= MAX_ELEMENTS { more = true; } else { next.holder = Some(out.len()); out.push(i); } }
        }
        at.push(next);
    }
    // While a menu is open, a click anywhere else only closes it.
    if !menus.is_empty() { for i in out.iter_mut().filter(|i| i.kind != "MenuItem" && !menus.iter().any(|m| inside(m, center(&i.area)))) { i.off = true; } }
    (out, more)
}
/// The words inside a row or card that has no name of its own.
fn inner<H>(nodes: &[Node<H>], of: usize) -> String {
    let mut within = vec![of]; let mut s: Vec<&str> = vec![];
    for (k, n) in nodes.iter().enumerate().skip(of + 1) { let Some(p) = n.parent else { break }; if !within.contains(&p) { continue; } if !n.visible || n.password { continue; } let t = if n.name.is_empty() { &n.value } else { &n.name }; if t.is_empty() { within.push(k); } else { s.push(t); } if s.iter().map(|t| t.len()).sum::<usize>() > 120 { break; } }
    s.join(", ").chars().take(120).collect()
}
/// The name we use for the app of this window.
/// Its own name counts before the names that apps share: the file manager and its settings may be one program.
fn known<'a>(apps: &'a [App], name: &str) -> Option<&'a App> { apps.iter().find(|a| a.names[0].eq_ignore_ascii_case(name)).or_else(|| apps.iter().find(|a| a.names.iter().any(|n| n.eq_ignore_ascii_case(name)))) }
/// "Firefox" says so also when it is listed as firefox-esr. Only when no other app begins like that.
fn edition<'a>(apps: &'a [App], name: &str) -> Option<&'a App> { let n = format!("{}-", name.trim().to_lowercase()); let mut l = apps.iter().filter(|a| n.len() > 3 && a.names[0].to_lowercase().starts_with(&n)); l.next().filter(|_| l.next().is_none()) }
/// The app of a message, by its name in our list.
fn sender(apps: &[App], from: &[String]) -> String { from.iter().find_map(|f| known(apps, f).or_else(|| edition(apps, f))).map_or_else(|| from.first().cloned().unwrap_or_default(), |a| a.names[0].clone()) }
fn called(apps: &[App], class: &str) -> String { let c = class.trim(); known(apps, c).map_or_else(|| c.to_string(), |a| a.names[0].clone()) }

/// What is in the clipboard is not from us.
const NOT_OURS: &str = "not_yours";
impl<D: Desk> Driver<'_, D> {
    fn handle(&mut self, q: &Value) -> Res<Value> {
        if self.copied.is_some() && self.touched() { self.copied = None; }
        self.watch_film();
        match q["cmd"].as_str().unwrap_or_default() {
            "tape" => self.record(q),
            "look" if q["whole"] == true => self.whole(q["shot"] == true),
            "look" => { self.look()?; self.reply(q) }
            "wait" => { let ok = self.settle(q["ms"].as_u64().unwrap_or(6000))?; let mut r = self.reply(q)?; r["settled"] = json!(ok); Ok(r) }
            "text" => { let i = self.item(q)?; if i.password { return no("password", "passwords are never read"); } if i.hidden { return no("theirs", "it is hidden"); } Ok(json!({"text": if i.edit { self.desk.read(&i.handle)? } else if i.text.is_empty() || i.label.is_empty() { i.text } else { i.label }})) }
            "act" => self.act(q),
            "apps" => { self.apps = self.desk.apps(); let mut l: Vec<String> = self.apps.iter().map(|a| a.names[0].clone()).collect(); for w in self.desk.windows()? { l.push(called(&self.apps, &w.class)); } l.retain(|n| !n.is_empty() && n != "dunst" /* it only shows the messages of others */); l.sort_by_key(|n| n.to_lowercase()); l.dedup(); Ok(json!({"apps": l})) }
            "clip" => self.clip(q),
            // Someone else had the computer, so what we copied before counts no longer.
            "stops" => { let l = |k: &str| serde_json::from_value::<Vec<String>>(q[k].clone()).or_else(|_| no("bad_request", format!("stops needs `{k}`"))); (self.stops, self.risks) = (Stops::new(&l("words")?), Stops::new(&l("risky")?).but(&l("harmless")?)); Ok(json!({"ok": true})) }
            "whose" => { let Some(own) = q["own"].as_bool() else { return no("bad_request", "whose needs `own`") }; self.guard.own = own; Ok(json!({"ok": true})) }
            "forget" => { self.copied = None; self.film = None; self.guard.over(); Ok(json!({"ok": true})) }
            // They saw what they had copied and said yes to it.
            // After a break, for a driver that knows nothing of the steps before.
            // The first command of plan6: what the driver before this one had hidden, and the key to know it by.
            "marks" => match self.guard.load(text(q, "key")?, &q["marks"]) { Some(()) => { if self.guard.asks() { self.know(); } Ok(json!({"ok": true})) } None => no("bad_marks", "what was hidden before cannot be read") },
            "lend" => { let n = self.stamp(); if n.is_none() || n != q["number"].as_u64() { return no(NOT_OURS, "something else was copied meanwhile"); } self.know(); if self.stamp() != n { return no(NOT_OURS, "something else was copied meanwhile"); } self.guard.lend(); if let Some(l) = &mut self.last { l.title_hidden = false; for i in &mut l.items { i.hidden = false; } } Ok(json!({"ok": true})) }
            // For the owner only, in a question: what is hidden although nobody knows whether it is theirs. And what they said to it.
            "unsure" => { self.look()?; let (l, long) = self.unsure(); let keys: Vec<_> = self.guard.keys(l.iter().copied()).into_iter().map(|k| hex([k])).collect(); Ok(json!({"texts": l, "keys": keys, "long": long, "ids": hex(self.guard.doubt.0.iter().copied())})) }
            "settle" => { let (Some(ids), Some(yes)) = (unhex(&q["ids"]), q["yes"].as_bool()) else { return no("bad_request", "settle needs `ids` and `yes`") }; let Some(texts) = unhex(&q["texts"]).or((!yes).then(Vec::new)) else { return no("bad_request", "a yes needs `texts`") }; self.guard.settle(&ids, yes, &texts); self.look()?; Ok(json!({"ok": true})) }
            "notices" => self.notices(q),
            "listen" => self.listen(q),
            "hand" => { self.film = None; self.hand(q)?; Ok(json!({"ok": true})) }
            _ => no("bad_request", "unknown cmd"),
        }
    }
    /// What was copied last. `own` is the number that a step of ours gave: the text is told only if it is still from that step.
    fn clip(&mut self, q: &Value) -> Res<Value> {
        let own = if q["own"].is_null() { None } else { let n = q["own"].as_u64(); if n.is_none() || self.copied != n || self.stamp() != n { return no(NOT_OURS, "it was not copied by the last step of the agent that copied something"); } n };
        let before = self.stamp(); if before.is_none() { return no("no_clip", "this computer does not say whether something else was copied meanwhile"); } let r = match if q["check"] == true { Ok("-".into()) } else { self.desk.clip(false) } { Ok(t) if t.is_empty() => return no("no_clip", "nothing was copied, or it is not text"), Ok(t) => t, Err(w) if w == "secret" => return no("password", "what was copied is marked as secret"), Err(w) => return no("no_clip", w) };
        if self.stamp() != before || own.is_some() && before != own { return no(NOT_OURS, "something else was copied just now"); } if q["check"] == true { return Ok(json!({"number": before})); } Ok(json!({"text": r, "number": before}))
    }
    /// Has the guard know what was copied last, if it is not from us. Read again only after another copy.
    fn know(&mut self) {
        let n = self.stamp(); if n.is_some() && n == self.copied { self.guard.theirs(n, None); return; } if !self.guard.unknown(n) { return; }
        let t = self.desk.clip(true).ok(); let now = self.stamp(); self.guard.theirs(now, t.as_deref()); // Windows may count the reading itself
        // Windows and the Mac only count, and after logging out the count can begin anew: the number of another copy would tell of the wrong text.
        let copy = t.filter(|_| self.desk.kind() == "linux" && n.is_some() && n == now).and_then(|_| self.desk.copy()); if copy.is_some() && self.stamp() == n { self.guard.named(copy); }
    }
    fn stamp(&mut self) -> Option<u64> { self.desk.stamp().ok().map(|s| s.0) }
    /// A person used the mouse or keyboard after we last did.
    fn touched(&mut self) -> bool { let since = self.desk.idle(); self.ours.is_some_and(|t| since.saturating_add(OURS) < t.elapsed()) }
    /// What the computer plays. With `i` that is clicked first and heard to its end. `tape` records alongside other requests: true starts it, false gives what it holds.
    fn listen(&mut self, q: &Value) -> Res<Value> {
        let deaf = |why| Refused { code: "no_sound", why }; let ms = q["ms"].as_u64().unwrap_or(10_000).max(500);
        match q["tape"].as_bool() { Some(true) => { self.tape = None; self.tape = Some(self.desk.ear().map_err(deaf)?); return Ok(json!({"ok": true})); } Some(false) => return self.tape.take().map(|t| t.all()).ok_or(deaf("nothing was recorded".into())), None => {} }
        let ear = self.desk.ear().map_err(deaf)?; if q["i"].is_null() { return ear.listen(ms.min(20_000), None).map_err(deaf); }
        self.act(&json!({"kind": "tap", "i": q["i"], "screen": q["screen"], "ms": 500}))?; ear.listen(ms.min(120_000), Some(2500)).map_err(deaf)
    }
    /// Record the window in front, while other requests are answered.
    fn record(&mut self, q: &Value) -> Res<Value> {
        let cannot = |why| Refused { code: "no_recording", why }; if q["drop"] == true { self.film = None; return Ok(json!({"ok": true})); }
        if q["stop"] == true { let r = self.film.take().ok_or(cannot("nothing is being recorded".into()))?; let (ms, covered) = (r.since.elapsed().as_millis() as u64, r.covered); let (file, peak, mute) = r.film.end().map_err(cannot)?; let mut r = json!({"file": file, "ms": ms, "peak": peak, "covered": covered}); if let Some(m) = mute { r["no_sound"] = json!(m); } return Ok(r); }
        self.film = None; self.look()?; let l = self.last.as_ref().unwrap(); let (a, pid) = (l.region, l.pid); let film = self.desk.film(&a, q["ms"].as_u64().unwrap_or(30_000).clamp(1000, 180_000), q["sound"] == true).map_err(cannot)?; self.film = Some(Reel { film, area: a, pid, since: Instant::now(), covered: false }); Ok(json!({"ok": true}))
    }
    /// Another app's window over the recorded one, such as a message, is for the owner only.
    fn watch_film(&mut self) {
        let Some((a, pid)) = self.film.as_ref().filter(|r| !r.covered).map(|r| (r.area, r.pid)) else { return }; let Ok(wins) = self.desk.windows() else { return };
        if wins.iter().take_while(|w| w.pid != pid).any(|w| !empty(&cross(&w.area, &a))) { self.film.as_mut().unwrap().covered = true; }
    }
    /// What the allowed apps told the person, or the app of one of these messages in front.
    fn notices(&mut self, q: &Value) -> Res<Value> {
        if q["stop"] == true { self.desk.unheard(); return Ok(json!({"ok": true})); } if self.apps.is_empty() { self.apps = self.desk.apps(); }
        let (apps, l) = (self.apps.clone(), q["apps"].as_array().map_or(vec![], |l| l.iter().filter_map(|a| a.as_str().map(String::from)).collect::<Vec<_>>())); let may: crate::desk::May = std::sync::Arc::new(move |from| { let a = sender(&apps, from); l.iter().any(|x| x.eq_ignore_ascii_case(&a)) });
        let (all, others) = self.desk.notices(may.clone()).map_err(|why| Refused { code: "no_notices", why })?; let mine: Vec<_> = all.into_iter().filter(|(_, n, _)| may(&n.from)).map(|(k, n, t)| (sender(&self.apps, &n.from), k.to_string(), n, t)).collect();
        if let Some(k) = q["open"].as_str() { let Some(n) = mine.iter().find(|n| n.1 == k) else { return no("gone", "that notification is not there any more") }; let app = n.0.clone(); self.open(&app, None)?; self.settle(3000)?; return self.reply(q); }
        Ok(json!({"notices": mine.iter().map(|(a, k, n, t)| json!({"key": k, "app": a, "title": n.title, "text": n.text, "minutes": t.as_secs() / 60})).collect::<Vec<_>>(), "others": others}))
    }
    /// An app can be too busy to say what it shows, for example while it opens a big window. An empty list would look like an empty window, so wait for it.
    fn patient(&mut self) -> Res<()> {
        let end = Instant::now() + BUSY;
        loop {
            let s = self.last.as_ref().unwrap(); let pid = s.pid;
            if s.unread.is_empty() { if self.mute == Some(pid) { self.mute = None; } return Ok(()); } if self.mute == Some(pid) { return Ok(()); }
            if Instant::now() >= end { self.mute = Some(pid); return Ok(()); } sleep(Duration::from_millis(150)); self.look()?;
        }
    }
    /// What is hidden only by a guess, for the owner. Never a password. An element with a text that is too long to show stays hidden whatever they say, so it is only counted.
    fn unsure(&self) -> (Vec<&str>, usize) {
        const MOST: usize = 10_000; let Some(s) = &self.last else { return Default::default() }; let mut k: Vec<_> = self.guard.doubt.1.iter().collect(); k.sort(); let (mut out, mut long): (Vec<&str>, usize) = Default::default();
        for k in k { let l = match s.items.get(*k) { Some(i) if i.password => continue, Some(i) => vec![&i.text, &i.label, &i.hint], None => vec![&s.title] }; if l.iter().any(|t| t.chars().count() > MOST) { long += 1; continue; } for t in l { if !t.is_empty() && !out.contains(&t.as_str()) { out.push(t); } } } (out, long)
    }
    fn reply(&mut self, q: &Value) -> Res<Value> {
        self.patient()?;
        let s = self.last.as_ref().unwrap(); let mut r = json!({"screen": show(s)}); if self.guard.came { r["screen"]["theirs"] = json!(true); } else if !self.unsure().0.is_empty() { r["screen"]["unsure"] = json!(true); }
        if q["shot"] == true {
            let shown: Vec<_> = s.windows.iter().rev().map(|w| (w.area, s.ours.contains(&w.id))).collect(); let region = s.region; let mut dark: Vec<Area> = s.items.iter().filter(|i| i.hidden).map(|i| i.area).collect(); if s.title_hidden { dark.extend(s.windows.iter().filter(|w| s.ours.contains(&w.id)).map(|w| [w.area[0], w.area[1], w.area[2], w.area[1] + BAR])); }
            self.shot(&mut r, &region, Some(&shown), &dark, q["most"].as_f64().unwrap_or(1280.0).clamp(320.0, 4096.0))?;
        }
        Ok(r)
    }
    fn shot(&mut self, r: &mut Value, region: &Area, shown: Option<&[(Area, bool)]>, dark: &[Area], most: f64) -> Res<()> {
        let all = self.desk.area()?; let p = self.desk.picture().map_err(|why| Refused { code: "no_screenshot", why })?; let shown: Option<Vec<(Area, bool)>> = shown.map(|s| s.iter().copied().chain(dark.iter().map(|a| (*a, false))).collect()); let p = picture::cut_to(&p, &all, region, shown.as_deref(), most);
        r["shot"] = json!(base64::engine::general_purpose::STANDARD.encode(picture::jpeg(&p)?)); r["shot_size"] = json!([p.width, p.height]); Ok(())
    }
    /// The whole desktop for a person who takes over. Changes nothing of what the agent has seen.
    fn whole(&mut self, shot: bool) -> Res<Value> {
        let (mut s, all) = (self.see()?, self.desk.area()?); s.region = all; let mut r = json!({"screen": show(&s)}); if shot { self.shot(&mut r, &all, None, &[], 1280.0)?; } Ok(r)
    }

    // ---- reading ----
    fn look(&mut self) -> Res<&Screen<D::Handle>> {
        let mut s = self.see()?; let (hidden, _) = self.guard.look(&s.pieces(), &s.app); s.title_hidden = hidden.contains(&TITLE); for k in hidden { if let Some(i) = s.items.get_mut(k) { i.hidden = true; } } s.stop = self.stop(&s); s.risky = self.risky(&s); if self.guard.came { self.film = None; } s.number = match &self.last { Some(l) if l.print == s.print => l.number, _ => { self.counter += 1; self.counter } }; Ok(self.last.insert(s))
    }
    /// Only that the owner is needed, never the words.
    fn stop(&self, s: &Screen<D::Handle>) -> Option<&'static str> { let l = || s.items.iter().filter(|i| i.hidden); if l().any(|i| i.password) { Some("password") } else if l().any(|i| [&i.text, &i.label, &i.hint].iter().any(|t| self.stops.at(t))) { Some("check") } else { None } }
    /// Something hidden may say that a button beside it sends, pays or deletes.
    fn risky(&self, s: &Screen<D::Handle>) -> bool { s.title_hidden && self.risks.at(&s.title) || s.items.iter().any(|i| i.hidden && [&i.text, &i.label, &i.hint].iter().any(|t| self.risks.at(t))) }
    fn see(&mut self) -> Res<Screen<D::Handle>> {
        let (all, wins, front) = (self.desk.area()?, self.desk.windows()?, self.desk.front()?);
        let Some(f) = front.and_then(|f| wins.iter().position(|w| w.id == f)) else { return Ok(Screen { region: all, windows: wins, print: "nothing".into(), ..Default::default() }) };
        let f = wins[..f].iter().position(|w| PROMPTS.contains(&w.class.as_str())).unwrap_or(f); let (pid, title) = (wins[f].pid, wins[f].title.clone());
        let ours: Vec<&Win> = wins[..=f].iter().enumerate().filter(|(k, w)| *k == f || w.pid == pid).map(|(_, w)| w).collect();
        // Its window shows the person's own talk with the agent, or whatever else they do there. It counts as nothing in front.
        if self.starter(&wins[f]) { return Ok(Screen { region: all, windows: wins, print: "our starter".into(), ..Default::default() }); }
        let region = cross(&all, &ours.iter().fold(wins[f].area, |r, w| join(&r, &w.area))); let ours: Vec<u64> = ours.iter().map(|w| w.id).collect();
        let app = called(&self.apps, &wins[f].class);
        // An app that answers no questions is shown without a list.
        let (got, unread) = match self.desk.nodes(pid) { Ok(n) => (n, String::new()), Err(why) => (Default::default(), if why.is_empty() { "no answer".into() } else { why }) }; let (nodes, cut) = got; let (items, more) = items(&nodes, &region, &wins, pid, &ours);
        let (x, y) = (region[0], region[1]); let moved = |i: &Item<D::Handle>| Item { area: [i.area[0] - x, i.area[1] - y, i.area[2] - x, i.area[3] - y], handle: Default::default(), ..i.clone() }.all();
        let print = items.iter().fold(format!("{app}\n{title}\n{pid} {} {}", region[2] - x, region[3] - y), |p, i| p + "\n" + &moved(i));
        Ok(Screen { number: 0, app, title, region, ours, items, cut: cut || more, windows: wins, print, unread, pid, title_hidden: false, stop: None, risky: false })
    }

    /// Whether this window belongs to the app that plan6 was started from. That is the nearest program above us that has a window: a browser may have started that app by a link, and is an app like any other.
    fn starter(&mut self, w: &Win) -> bool {
        let desk = &mut self.desk; let hosts = self.hosts.get_or_insert_with(|| desk.starters()); if w.pid == 0 || !hosts.contains(&w.pid) || SHELLS.contains(&w.class.to_lowercase().as_str()) { return false; }
        // Without an answer it is better to leave all of them alone.
        let Ok(with) = self.desk.housed() else { return true };
        // It may open its window only later, or close it for a while. Then nothing further away takes its place.
        if let Some(k) = hosts.iter().position(|p| with.contains(p) || *p == w.pid) { hosts.truncate(k + 1); } hosts.last() == Some(&w.pid)
    }

    // ---- waiting ----
    /// True once nothing has changed for a moment; false if that never happens within `ms`.
    fn settle(&mut self, ms: u64) -> Res<bool> {
        let end = Instant::now() + Duration::from_millis(ms); let mut n = self.look()?.number; let mut same = Instant::now();
        while Instant::now() < end { sleep(Duration::from_millis(75)); let now = self.look()?.number; if now != n { n = now; same = Instant::now(); } else if same.elapsed() >= QUIET { return Ok(true); } }
        Ok(false)
    }
    /// Whether a person is at the mouse or keyboard. The system does not say who moved it, but we know when we did.
    fn person(&mut self) -> bool { let since = self.desk.idle(); since < self.quiet && self.ours.is_none_or(|t| since.saturating_add(OURS) < t.elapsed()) }

    // ---- acting ----
    fn item(&self, q: &Value) -> Res<Item<D::Handle>> {
        let Some(l) = self.last.as_ref().filter(|l| q["screen"].as_u64() == Some(l.number)) else { return no("old_screen", "the screen has changed since it was read") };
        let i = number(q, "i")?; l.items.get((i - 1) as usize).cloned().ok_or(Refused { code: "no_element", why: format!("no element {i}") })
    }
    /// Before a shortcut or a menu, which may save.
    fn let_it_save(&mut self) { if self.desk.kind() == "macos" { if let Some(t) = self.typed.take() { sleep(SAVES_ITSELF.saturating_sub(t.elapsed())); } } }
    fn send(&mut self, i: Input) -> Res<()> { if self.copied.is_some() && self.touched() { self.copied = None; } let r = self.desk.input(&i); self.ours = Some(Instant::now()); Ok(r?) }
    /// Refuse to click where another window lies: it would get the click.
    fn free(&self, at: At) -> Res<At> {
        let s = self.last.as_ref().unwrap(); if !inside(&s.region, at) { return no("off_screen", "that is outside the window"); }
        match s.windows.iter().find(|w| inside(&w.area, at)) { Some(w) if s.ours.contains(&w.id) => Ok(at), _ => no("covered", "another window covers that place") }
    }
    fn front_is(&mut self) -> Res<bool> { let f = self.desk.front()?; let s = self.last.as_ref().unwrap(); Ok(f.is_some_and(|f| s.ours.contains(&f)) || s.windows.iter().any(|w| s.ours.contains(&w.id) && PROMPTS.contains(&w.class.as_str()))) }

    fn act(&mut self, q: &Value) -> Res<Value> {
        let kind = text(q, "kind")?; let old = || no("old_screen", "the screen has changed since it was read"); let hold = |s: &'static str| no("old_screen", s);
        if self.last.as_ref().is_none_or(|l| q["screen"].as_u64() != Some(l.number)) { return old(); }
        let want = if q["i"].is_null() { None } else { Some(self.item(q)?) }; let to = if kind == "drag" { let mut t = q.clone(); t["i"] = q["to"].clone(); Some(self.item(&t)?) } else { None };
        if (kind == "keys" && text(q, "keys")?.contains("meta")) || (kind == "tap" && want.as_ref().is_some_and(|i| i.kind == "MenuItem")) { self.let_it_save(); }
        if self.person() { return no("person", "someone is using this computer; waiting until they are done"); }
        let before = self.last.clone().unwrap(); self.look()?; let now = self.last.clone().unwrap(); let number_then = now.number;
        // `exact` is for approved actions: nothing at all may have changed. Otherwise only the target has to be where it was.
        if q["exact"] == true && number_then != before.number { return hold("the screen has changed since it was approved"); }
        if now.app != before.app || (now.title != before.title && kind != "open" && kind != "link" && want.is_none()) { return hold("another window came to the front"); }
        let again = |i: Item<D::Handle>| -> Res<Item<D::Handle>> { let (dx, dy) = (now.region[0] - before.region[0], now.region[1] - before.region[1]); let k = Item { area: [i.area[0] + dx, i.area[1] + dy, i.area[2] + dx, i.area[3] + dy], ..i }.key(); now.items.iter().find(|n| n.key() == k).cloned().ok_or(Refused { code: "old_screen", why: "that element moved or is gone".into() }) };
        let want = want.map(again).transpose()?; let to = to.map(again).transpose()?; let mut typed = None;
        let place = |me: &Self| -> Res<At> { match &want { Some(i) => me.free(center(&i.area)), None => me.free((now.region[0] + number(q, "x")?, now.region[1] + number(q, "y")?)) } };
        // On Windows a text can be promised and only made when somebody asks for it, which counts as a change. So it is asked for before.
        let windows = self.desk.kind() == "windows"; let copies = matches!(kind, "tap" | "double" | "right" | "key" | "keys"); if copies && windows { let _ = self.desk.clip(false); } let held = if copies { self.stamp() } else { None };
        let slow = (kind == "keys" && ["c", "x", "insert"].iter().any(|k| q["keys"].as_str().is_some_and(|t| t.rsplit('+').next() == Some(k)))) || want.as_ref().is_some_and(|i| [&i.text, &i.label, &i.id].iter().any(|t| { let t = t.to_lowercase(); t.contains("copy") || t.contains("salin") }));
        // A step that pastes was allowed for one thing that was copied, and for no other.
        if !q["paste"].is_null() && (held.is_none() || held != q["paste"].as_u64()) { return no(NOT_OURS, "something else was copied meanwhile"); }
        // A step that is not a paste must not bring up what the person copied.
        let came = self.guard.came; let pastes = copies || kind == "drag"; if pastes || kind == "hover" { self.know(); } if (pastes || kind == "hover") && q["paste"].is_null() { self.guard.before(now.pieces(), &now.app); if self.guard.news { let m = self.guard.save(); if !(self.tell)(json!({"marks": m, "wait": true})) { return no("not_kept", "plan6 did not store what has to stay hidden, so nothing was done"); } } } else { self.guard.other(); } // a pointer that rests somewhere can bring up a preview of it
        if let Some(t) = match kind { "type" => q["text"].as_str(), "link" => q["url"].as_str(), _ => None } { self.guard.wrote(t); }
        match kind {
            "tap" => { let p = place(self)?; self.send(Input::Click(p, Button::Left, 1))?; }
            "double" => { let p = place(self)?; self.send(Input::Click(p, Button::Left, 2))?; }
            "right" => { let p = place(self)?; self.send(Input::Click(p, Button::Right, 1))?; }
            "hover" => { let p = place(self)?; self.send(Input::Move(p))?; }
            "drag" => { let (a, b) = (place(self)?, self.free(center(&to.unwrap().area))?); self.send(Input::Drag(a, b))?; }
            "type" => { let r = self.write(want, text(q, "text")?); self.typed = Some(Instant::now()); typed = Some(r?); }
            "scroll" => {
                let (x, y) = match text(q, "dir")? { "down" => (0, NOTCHES), "up" => (0, -NOTCHES), "right" => (NOTCHES, 0), "left" => (-NOTCHES, 0), _ => return no("bad_request", "dir must be up, down, left or right") };
                let main = now.items.iter().filter(|i| i.scroll).max_by_key(|i| space(&i.area)).map_or(now.region, |i| i.area); let p = self.free(center(&want.map_or(main, |i| i.area)))?; self.send(Input::Wheel(p, x, y))?;
            }
            "key" => { if text(q, "key")? != "enter" { return no("bad_request", "key must be enter; `keys` presses the others"); } self.keys("enter")?; }
            "keys" => self.keys(text(q, "keys")?)?,
            "hide_keyboard" => {}
            "open" => self.open(text(q, "app")?, None)?,
            "link" => { let u = text(q, "url")?; if !(u.starts_with("https://") || u.starts_with("http://")) || u.contains(|c: char| c.is_whitespace() || c.is_control() || c == '"') { return no("bad_request", "only http and https links"); } self.open(text(q, "app")?, Some(u))?; }
            _ => return no("bad_request", format!("unknown kind {kind}")),
        }
        // Give the app a moment to react, then wait for it to come to rest.
        let end = Instant::now() + Duration::from_millis(1200); while typed.is_none() && kind != "hide_keyboard" && Instant::now() < end && self.look()?.number == number_then { sleep(Duration::from_millis(60)); }
        let mut settled = self.settle(q["ms"].as_u64().unwrap_or(6000))?;
        // After a rename Thunar puts its list in a new order, but goes on telling the old names of the rows that moved, so a click would hit another file. A fresh list is right.
        let writing = |s: &Screen<D::Handle>| s.items.iter().any(|i| i.edit && i.focused); let after = self.last.as_ref().unwrap();
        if typed.is_none() && now.app == "thunar" && after.app == now.app && writing(&now) && !writing(after) && !self.person() && self.front_is()? { self.keys("ctrl+r")?; sleep(Duration::from_millis(300)); settled = self.settle(q["ms"].as_u64().unwrap_or(6000))?; }
        let (mut copied, mut same) = (None, false); if held.is_some() {
            // A link may have to be fetched before it can be copied.
            let end = Instant::now() + Duration::from_millis(2000); while slow && self.stamp() == held && Instant::now() < end && !self.touched() { sleep(Duration::from_millis(50)); }
            if let Ok((_, by)) = self.desk.stamp().map_err(|_| ()).and_then(|s| if Some(s.0) == held { Err(()) } else { Ok(s) }) {
                // Another program that copied meanwhile is not our step. 0 is one that does not say who it is.
                let known = by.is_some_and(|p| p != 0); self.copied = None;
                // Where nobody says which program copied, the same text as before may be a clipboard manager that took it over from an app that closed.
                let (may, new) = if known { (by == Some(now.pid), true) } else if windows { (false, true) } else { (true, self.desk.clip(true).is_ok_and(|t| !self.guard.was_theirs(&t))) };
                if !self.touched() && may && new { if windows { let _ = self.desk.clip(false); } self.copied = self.stamp(); copied = self.copied; } same = may && !new;
            }
        }
        let fresh = pastes && self.guard.came && !came; let held = if fresh { self.last.as_ref().unwrap().items.iter().filter(|i| i.hidden && i.edit).cloned().collect() } else { vec![] }; let undone = fresh && self.undo(&now)?; let lost = !undone && self.lost(&held, &now); let mut r = self.reply(q)?; if lost { r["screen"]["lost"] = json!(true); } if undone { r["screen"]["undone"] = json!(true); } if let Some(n) = copied { r["copied"] = json!(n); } if same { r["same"] = json!(true); } r["changed"] = json!(self.last.as_ref().unwrap().number != number_then); r["settled"] = json!(settled);
        if let Some(t) = typed { r["typed"] = json!(t); } Ok(r)
    }
    /// Whether one of these text boxes, which it was put into, does not have all of what it held before.
    fn lost(&mut self, held: &[Item<D::Handle>], was: &Screen<D::Handle>) -> bool {
        held.iter().any(|i| { let now = self.desk.read(&i.handle).unwrap_or_else(|_| i.text.clone()); let mut old = was.items.iter().filter(|o| o.edit && !o.password && spot(o) == spot(i)).peekable(); old.peek().is_some() && old.all(|o| { let (a, b) = (even(&o.text).0, even(&now).0); let from = a.iter().zip(&b).take_while(|(x, y)| x == y).count(); let end = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count(); from + end < a.len() }) })
    }
    /// Takes back what a step of ours pasted, if that is certain to change nothing else: only in text boxes whose text before is known. True when they hold that again.
    fn undo(&mut self, was: &Screen<D::Handle>) -> Res<bool> {
        let s = self.last.as_ref().unwrap(); if s.app != was.app || self.touched() || !self.front_is()? { return Ok(false); }
        let s = self.last.as_ref().unwrap(); let bad: Vec<_> = s.items.iter().filter(|i| i.hidden && i.edit).cloned().collect(); let mut old: Vec<_> = bad.iter().filter_map(|i| { let mut l = was.items.iter().filter(|o| o.edit && !o.password && spot(o) == spot(i)); l.next().filter(|_| l.next().is_none()).map(|o| (i.clone(), o.text.clone())) }).collect();
        // A box that holds the same as before was not changed by the step: whatever undo takes back there is the person's own.
        if old.len() != bad.len() { return Ok(false); } old.retain(|(i, t)| !same(&i.text, t)); if old.is_empty() { return Ok(false); } let back = |me: &mut Self| old.iter().all(|(i, t)| me.desk.read(&i.handle).is_ok_and(|n| same(&n, t)));
        let held: Vec<String> = old.iter().map(|(i, _)| self.desk.read(&i.handle).unwrap_or_else(|_| i.text.clone())).collect(); let (now, at): (Vec<_>, Vec<_>) = held.iter().map(|t| even(t)).unzip(); let before: Vec<_> = old.iter().map(|(_, t)| even(t).0).collect();
        let Some(put) = self.guard.put(&before, &now) else { return Ok(false) }; let still = |me: &mut Self, k: usize| me.desk.read(&old[k].0.handle).is_ok_and(|n| n == held[k]);
        // In a longer text only what was put in is taken out, where that works: bold words and pictures stay. Not where it took the place of other words, which would then be missing.
        for (k, (i, t)) in old.iter().enumerate() { let (from, n) = put[k]; if i.kind == "TextArea" && !t.is_empty() && now[k].len() == before[k].len() + n && self.desk.focused(&i.handle) && still(self, k) { self.cut(i, &held[k], t, at[k][from], at[k][from + n])?; } }
        // Some apps take a space away with it. Undo would bring back what was put in, so the old text is written again. Any other change, also of a sign or a capital, is from a person.
        if self.touched() { return Ok(false); } let mut keys = false; for (i, t) in &old { if self.desk.read(&i.handle).is_ok_and(|n| !same(&n, t) && spaced(&n, t)) { let _ = self.desk.write(&i.handle, t); keys = true; } }
        if !keys && !back(self) && old.len() == 1 && self.desk.focused(&old[0].0.handle) { if !still(self, 0) { return Ok(false); } keys = true; self.keys(if self.desk.kind() == "macos" { "meta+z" } else { "ctrl+z" })?; for _ in 0..8 { sleep(Duration::from_millis(60)); if back(self) { break; } } }
        // Undo can take more than it should, or nothing. A text with something new in it is from a person.
        if !back(self) { if self.touched() { return Ok(false); } for (k, (i, t)) in old.iter().enumerate() { if !still(self, k) && !self.desk.read(&i.handle).is_ok_and(|n| same(&n, t) || keys && (spaced(&n, t) || less(&n, t))) { return Ok(false); } let _ = self.desk.write(&i.handle, t); } for _ in 0..8 { if back(self) { break; } sleep(Duration::from_millis(60)); } }
        let ok = back(self); self.settle(1500)?; let s = self.last.as_ref().unwrap();
        if !ok || s.title_hidden && s.title != was.title || s.items.iter().any(|i| i.hidden && !was.items.iter().any(|o| !o.hidden && (o.kind, &o.text, &o.label, &o.hint) == (i.kind, &i.text, &i.label, &i.hint))) { return Ok(false); } self.guard.undone(); self.look()?; Ok(true)
    }
    /// Marks what was put in and deletes it.
    fn cut(&mut self, i: &Item<D::Handle>, now: &str, old: &str, from: u32, to: u32) -> Res<()> {
        let part: Vec<u16> = now.encode_utf16().skip(from as usize).take((to - from) as usize).collect(); let part = String::from_utf16_lossy(&part); let mut tries = 0;
        while !self.desk.mark(&i.handle, from, to).is_ok_and(|m| m == part) { tries += 1; if tries == 4 { return Ok(()); } sleep(Duration::from_millis(50)); }
        self.keys("delete")?; for _ in 0..8 { if self.desk.read(&i.handle).is_ok_and(|n| same(&n, old)) { break; } sleep(Duration::from_millis(60)); } Ok(())
    }
    fn keys(&mut self, k: &str) -> Res<()> { if !self.front_is()? { return no("old_screen", "another window came to the front"); } self.send(Input::Keys(k.into())) }
    /// Puts the text in the box and waits until it is there.
    fn write(&mut self, i: Option<Item<D::Handle>>, text: &str) -> Res<bool> {
        let Some(i) = i.filter(|i| i.edit) else { return no("not_editable", "that element does not take text") }; if i.password { return no("password", "the owner types passwords"); } if i.off { return no("not_editable", "that box is switched off"); }
        // Text that is put straight into a box can go unnoticed: Windows' save window then saves under the old name, and GTK 4 ignores the next click. The keyboard is always noticed.
        let keys_first = self.desk.kind() != "macos" && i.kind != "TextArea" && !text.contains(['\n', '\r', '\t']);
        if keys_first && (self.by_keyboard(&i, text)? || self.person() || !self.front_is()?) { return Ok(self.there(&i.handle, text, 1)); }
        if self.desk.write(&i.handle, text).is_ok() && self.there(&i.handle, text, 12) { return Ok(true); } // web pages in Firefox say yes and do nothing
        if keys_first { Ok(false) } else { self.by_keyboard(&i, text) }
    }
    fn there(&mut self, h: &D::Handle, text: &str, times: u32) -> bool { for _ in 0..times { if self.desk.read(h).is_ok_and(|t| same(&t, text)) { return true; } sleep(Duration::from_millis(60)); } false }
    /// Types only while the cursor is in this box. In a box of one line a line break could send a message.
    fn by_keyboard(&mut self, i: &Item<D::Handle>, text: &str) -> Res<bool> {
        if text.contains(['\n', '\r', '\t']) && i.kind != "TextArea" { return Ok(false); }
        if !self.desk.focused(&i.handle) { let p = self.free(center(&i.area))?; self.send(Input::Click(p, Button::Left, 1))?; for _ in 0..15 { if self.desk.focused(&i.handle) { break; } sleep(Duration::from_millis(60)); } }
        if !self.desk.focused(&i.handle) || !self.front_is()? { return Ok(false); }
        let all = if self.desk.kind() == "macos" { "meta+a" } else { "ctrl+a" }; self.keys(all)?; self.keys("delete")?;
        let signs: Vec<char> = text.chars().collect(); for part in signs.chunks(40) { if self.person() || !self.front_is()? || !self.desk.focused(&i.handle) { return Ok(false); } if self.desk.input(&Input::Text(part.iter().collect())).is_err() { return Ok(false); } self.ours = Some(Instant::now()); }
        Ok(self.there(&i.handle, text, 25))
    }
    /// Brings the app's window to the front, or starts the app.
    fn open(&mut self, name: &str, url: Option<&str>) -> Res<()> {
        let find = |l: &[App]| known(l, name).cloned();
        let app = match find(&self.apps) { Some(a) => Some(a), None => { self.apps = self.desk.apps(); find(&self.apps) } }; let name = app.as_ref().map_or(name.to_string(), |a| a.names[0].clone());
        let is = |me: &Self, w: &Win| called(&me.apps, &w.class).eq_ignore_ascii_case(&name); let mut open = self.desk.windows()?; open.retain(|w| is(self, w)); for w in &open { if self.starter(w) { return no("no_app", format!("plan6 was started from {name}, so it is never read or used")); } }
        // On a slow computer the window can take a minute. Starting the app again meanwhile would only give two of them.
        let what = format!("{name} {}", url.unwrap_or_default()); let coming = self.starting.as_ref().is_some_and(|(n, t)| *n == what && now() - *t < STARTS); let begun = now(); let mut again = None;
        match (open.first(), app, url) {
            (Some(w), a, None) => if self.desk.raise(w).is_err() && !coming { again = a; },
            (_, Some(_), _) if coming => {}
            (_, Some(a), _) => { self.desk.start(&a, url).map_err(|why| Refused { code: "no_app", why })?; self.starting = Some((what.clone(), now())); }
            _ => return no("no_app", format!("{name} is not installed or cannot be opened")),
        }
        self.ours = Some(Instant::now()); let end = now() + OPENS; let mut lift = now() + BEHIND; let mut front = String::new();
        while now() < end {
            let s = self.see()?; if s.app.eq_ignore_ascii_case(&name) { self.starting = None; return Ok(()); } front = s.app;
            if (now() - begun) >= STUBBORN { if let Some(a) = again.take() { if self.desk.start(&a, None).is_ok() { self.starting = Some((what.clone(), now())); } } }
            // The system may open a new window behind the one that was used last. Bring it to the front.
            if now() >= lift { lift = now() + BEHIND; if let Some(w) = self.desk.windows()?.iter().find(|w| is(self, w)) { let _ = self.desk.raise(w); self.ours = Some(Instant::now()); } }
            if self.desk.windows()?.iter().any(|w| PROMPTS.contains(&w.class.as_str())) { self.starting = None; return Ok(()); } nap(Duration::from_millis(100));
        }
        let there = self.desk.windows()?.iter().any(|w| is(self, w)); let front = if front.is_empty() { "nothing".into() } else { front };
        no("not_opened", format!("{name} was started, but {}; {front} is in front", if there { "its window did not come to the front" } else { "it shows no window" }))
    }

    // ---- a person's hands: the whole desktop, no checks ----
    fn hand(&mut self, q: &Value) -> Res<()> { self.copied = None; if self.guard.open() { self.look()?; self.guard.free(); }
        let at = |me: &mut Self| -> Res<At> { let a = me.desk.area()?; let (x, y) = (a[0].saturating_add(number(q, "x")?), a[1].saturating_add(number(q, "y")?)); if inside(&a, (x, y)) { Ok((x, y)) } else { no("off_screen", "outside the screen") } };
        let kind = text(q, "kind")?; if kind == "keys" && text(q, "keys")?.contains("meta") { self.let_it_save(); }
        if matches!(kind, "key" | "keys" | "text") { if let Some(t) = self.clicked.take() { sleep(AFTER_CLICK.saturating_sub(t.elapsed())); } }
        match kind {
            "down" => { self.lift()?; let p = at(self)?; self.send(Input::Move(p))?; let b = button(q); self.held = Some(b); self.send(Input::Down(b)) }
            "move" => { let p = at(self)?; self.send(Input::Move(p)) }
            "up" => { if self.held.is_some() { if let Ok(p) = at(self) { self.send(Input::Move(p))?; } } self.lift() }
            "wheel" => { let p = at(self)?; let n = |v: i32| if v == 0 { 0 } else { (v as f64 / 100.0).round().clamp(-30.0, 30.0) as i32 + if v.abs() < 50 { v.signum() } else { 0 } }; self.send(Input::Wheel(p, n(number(q, "dx")?), n(number(q, "dy")?))) }
            "key" => { let k = text(q, "key")?; self.send(Input::Keys(k.into())).map_err(|_| Refused { code: "bad_request", why: "unknown key".into() }) }
            "keys" => { let k = text(q, "keys")?; self.send(Input::Keys(k.into())).map_err(|_| Refused { code: "bad_request", why: "unknown key".into() }) }
            // never repeats the text, it can be a password
            "text" => { let t = text(q, "text")?; self.typed = Some(Instant::now()); self.send(Input::Text(t.into())).map_err(|_| Refused { code: "not_typed", why: "this text cannot be typed here".into() }) }
            _ => no("bad_request", "unknown kind"),
        }
    }
    fn lift(&mut self) -> Res<()> { match self.held.take() { Some(b) => { self.clicked = Some(Instant::now()); self.send(Input::Up(b)) } None => Ok(()) } }
}

#[cfg(test)]
#[path = "driver_tests.rs"]
mod tests;
