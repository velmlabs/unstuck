use super::*;
use std::{cell::RefCell, rc::Rc};

/// What a person makes of a text.
type Hand = fn(&str) -> String;
/// A pretend desktop. A handle is the number of a node.
#[derive(Default)]
struct World { /** How long this computer needs to list its windows. */ lag: Duration, /** What the next click pastes: the text and into which node. The bool: that node is a box. */ pasting: Option<(String, usize, bool)>, /** Scrolling brings it up too. */ slow_paste: bool, /** What ctrl+z brings back. */ back: Option<(usize, String)>, /** Undo does nothing. */ firm: bool, /** What a person makes of the text after this key of ours, and whether the computer notices that they typed. */ helper: Option<(&'static str, Hand, bool)>, /** Its letters that the paste replaces; without it the paste comes at the end. */ spot: Option<(usize, usize)>, /** What is marked, and in which node. */ marked: Option<(usize, u32, u32)>, /** Nothing can be marked there. */ smooth: bool, /** Undo takes back more than the last thing. */ far: bool, /** Deleting takes so many letters before it as well, as some apps do with a space. */ neat: usize, /** The programs that started us. */ hosts: Vec<u32>, /** Programs whose windows are minimized or hidden. */ away: Vec<u32>, /** What was recorded: where, how long, and whether it still runs. */ filmed: Vec<(Area, u64, bool)>, hears: Option<Vec<i16>>, /** The last recording has sound. */ loud: bool, notes: Option<Vec<(u64, Note, Duration)>>, clip: Option<Result<String, String>>, /** How often something was copied, and by which program. */ copies: u64, by: Option<u32>, /** What the next click or shortcut copies. */ copying: Option<&'static str>, /** The same, but only after a while. */ late: Option<(&'static str, Duration)>, /** Someone moves the mouse all the time. */ restless: bool, wins: Vec<Win>, front: Option<u64>, nodes: Vec<Node<usize>>, done: Vec<Input>, wrote: Vec<(usize, String)>, started: Vec<(String, Option<String>)>, raised: Vec<u64>, idle: Option<Duration>, used: Option<Instant>, takes: bool, /** What the keyboard writes into. */ cursor: Option<usize>, sick: Option<&'static str>, steal: usize, /** Enter leaves the box. */ closes: bool, kind: &'static str, /** How often it is too busy to say what it shows. */ busy: usize, /** New windows open behind the front one, or not at all. */ behind: bool, windowless: bool, /** How often raising fails. */ stiff: usize }
#[derive(Clone, Default)] struct Fake(Rc<RefCell<World>>);
impl Desk for Fake {
    type Handle = usize;
    fn check(&mut self) -> Result<(), String> { match self.0.borrow().sick { Some("check") => Err("give permission".into()), _ => Ok(()) } }
    fn kind(&self) -> &'static str { let k = self.0.borrow().kind; if k.is_empty() { "linux" } else { k } }
    fn area(&mut self) -> Result<Area, String> { Ok([0, 0, 1000, 800]) }
    fn windows(&mut self) -> Result<Vec<Win>, String> { nap(self.0.borrow().lag); Ok(self.0.borrow().wins.clone()) }
    fn front(&mut self) -> Result<Option<u64>, String> { Ok(self.0.borrow().front) }
    fn starters(&mut self) -> Vec<u32> { self.0.borrow().hosts.clone() }
    fn housed(&mut self) -> Result<Vec<u32>, String> { let w = self.0.borrow(); if w.sick == Some("housed") { return Err("no list".into()); } Ok(w.wins.iter().map(|w| w.pid).chain(w.away.clone()).collect()) }
    fn nodes(&mut self, _: u32) -> Result<(Vec<Node<usize>>, bool), String> { let mut w = self.0.borrow_mut(); if w.busy > 0 { w.busy -= 1; return Err("busy".into()); } if w.sick == Some("nodes") { return Err("no answer".into()); } Ok((w.nodes.clone(), false)) }
    fn read(&mut self, h: &usize) -> Result<String, String> { Ok(self.0.borrow().nodes[*h].value.clone()) }
    fn write(&mut self, h: &usize, t: &str) -> Result<(), String> { let mut w = self.0.borrow_mut(); w.wrote.push((*h, t.into())); if !w.takes { return Err("cannot".into()); } w.nodes[*h].value = t.into(); Ok(()) }
    fn mark(&mut self, h: &usize, from: u32, to: u32) -> Result<String, String> { let mut w = self.0.borrow_mut(); if w.smooth { return Err("no".into()); } w.marked = Some((*h, from, to)); let u: Vec<u16> = w.nodes[*h].value.encode_utf16().collect(); String::from_utf16(&u[from as usize..to as usize]).map_err(|e| e.to_string()) }
    fn focused(&mut self, h: &usize) -> bool { self.0.borrow().cursor == Some(*h) }
    fn input(&mut self, i: &Input) -> Result<(), String> {
        let mut w = self.0.borrow_mut(); if w.sick == Some("input") { return Err("SECRET not typed".into()); } w.done.push(i.clone()); w.used = Some(Instant::now()); if let (Some(t), false) = (w.copying, matches!(i, Input::Text(_))) { w.clip = Some(Ok(t.into())); w.copies += 1; }
        if let (Some((t, k, edit)), false) = (w.pasting.clone(), matches!(i, Input::Text(_)) || matches!(i, Input::Keys(k) if k == "delete") || matches!(i, Input::Wheel(..)) && !w.slow_paste) { if matches!(i, Input::Keys(k) if k == "ctrl+z") { if !w.firm { if let Some((k, t)) = w.back.take() { w.nodes[k].value = t; } } } else if edit { w.back = Some((k, if w.far { String::new() } else { w.nodes[k].value.clone() })); let mut l: Vec<char> = w.nodes[k].value.chars().collect(); let (a, b) = w.spot.unwrap_or((l.len(), l.len())); l.splice(a..b, t.chars()); w.nodes[k].value = l.into_iter().collect(); } else { w.nodes[k].name = t; } }
        match i { Input::Click(p, ..) => { let p = *p; w.cursor = w.nodes.iter().position(|n| n.editable && n.area.is_some_and(|a| inside(&a, p))).or(w.cursor); } Input::Text(t) => { if let Some(c) = w.cursor { w.nodes[c].value += t; } if w.steal > 0 { w.steal -= 1; if w.steal == 0 { w.cursor = None; } } } Input::Keys(k) if k == "enter" && w.closes => w.nodes[2].focused = false, Input::Keys(k) if k == "delete" && w.marked.is_some() => { let (k, a, b) = w.marked.take().unwrap(); let mut u: Vec<u16> = w.nodes[k].value.encode_utf16().collect(); u.drain((a as usize - w.neat)..b as usize); w.nodes[k].value = String::from_utf16(&u).unwrap(); } Input::Keys(k) if k == "delete" => if let Some(c) = w.cursor { w.nodes[c].value.clear(); }, _ => {} }
        if let (Input::Keys(k), Some((h, change, seen))) = (i, w.helper) { if k == h { w.helper = None; w.nodes[2].value = change(&w.nodes[2].value); if seen { w.idle = Some(Duration::ZERO); } } } Ok(())
    }
    fn picture(&mut self) -> Result<Image, String> { if self.0.borrow().sick == Some("picture") { return Err("no picture".into()); } Ok(Image { width: 1000, height: 800, rgba: vec![255; 1000 * 800 * 4] }) }
    fn apps(&mut self) -> Vec<App> { vec![App { names: vec!["app".into(), "The App".into()], start: vec!["app".into()] }, App { names: vec!["other".into()], start: vec!["other".into()] }, App { names: vec!["dead".into()], start: vec![] }] }
    fn start(&mut self, a: &App, u: Option<&str>) -> Result<(), String> { let mut w = self.0.borrow_mut(); if a.start.is_empty() { return Err("no such file".into()); } w.started.push((a.names[0].clone(), u.map(String::from))); if w.windowless { return Ok(()); } let n = win(50, 9, [0, 0, 100, 100], &a.names[0]); if w.behind { w.wins.push(n); } else { w.wins.insert(0, n); w.front = Some(50); } Ok(()) }
    fn raise(&mut self, x: &Win) -> Result<(), String> { let mut w = self.0.borrow_mut(); if w.stiff > 0 { w.stiff -= 1; return Err("not allowed".into()); } w.raised.push(x.id); w.front = Some(x.id); let k = w.wins.iter().position(|y| y.id == x.id).unwrap(); let x = w.wins.remove(k); w.wins.insert(0, x); Ok(()) }
    fn film(&mut self, a: &Area, ms: u64, sound: bool) -> Result<Box<dyn Film>, String> { if self.0.borrow().sick == Some("film") { return Err("no ffmpeg".into()); } self.0.borrow_mut().filmed.push((*a, ms, true)); self.0.borrow_mut().loud = sound; Ok(Box::new(Roll(self.0.clone()))) }
    fn ear(&mut self) -> Result<crate::ear::Ear, String> { let (tx, sound) = std::sync::mpsc::channel(); tx.send(self.0.borrow().hears.clone().ok_or("deaf")?).unwrap(); Ok(crate::ear::Ear { sound, stop: None }) }
    fn notices(&mut self, may: May) -> Result<Told, String> { let l = self.0.borrow().notes.clone().ok_or("no bus")?; let n = l.len(); let l: Vec<_> = l.into_iter().filter(|n| may(&n.1.from)).collect(); let o = n - l.len(); Ok((l, o)) }
    fn unheard(&mut self) { self.0.borrow_mut().notes = None; }
    fn clip(&mut self, all: bool) -> Result<String, String> { match self.0.borrow().clip.clone().unwrap_or(Ok(String::new())) { Ok(t) => Ok(t.strip_prefix("secret:").map_or(Ok(t.clone()), |s| if all { Ok(s.to_string()) } else { Err("secret".to_string()) })?), e => e } }
    fn stamp(&mut self) -> Result<(u64, Option<u32>), String> { let mut w = self.0.borrow_mut(); if w.sick == Some("stamp") { return Err("no number".into()); } if let Some((t, d)) = w.late { if !w.done.is_empty() && w.used.is_some_and(|u| u.elapsed() > d) { w.late = None; w.clip = Some(Ok(t.into())); w.copies += 1; } } Ok((w.copies, w.by)) }
    fn copy(&mut self) -> Option<u64> { Some(self.0.borrow().copies + 1000) }
    fn idle(&mut self) -> Duration { let w = self.0.borrow(); let ours = w.used.map_or(Duration::MAX, |t| t.elapsed()); if w.restless { return Duration::ZERO; } w.idle.map_or(ours, |i| i.min(ours)) }
}
fn win(id: u64, pid: u32, area: Area, class: &str) -> Win { Win { id, pid, area, title: format!("w{id}"), class: class.into() } }
fn n(h: usize, parent: usize, role: &'static str, name: &str, area: Area) -> Node<usize> { Node { handle: h, parent: Some(parent), role, name: name.into(), area: Some(area), visible: true, enabled: true, ..Default::default() } }
fn window(h: usize, name: &str, area: Area) -> Node<usize> { n(h, 0, "Window", name, area) }
fn root() -> Node<usize> { Node { role: "Application", visible: true, ..Default::default() } }
fn field(h: usize, p: usize, name: &str, area: Area) -> Node<usize> { Node { editable: true, ..n(h, p, "TextField", name, area) } }
/// The app's window at 100, 100 with a box, a button and a text, and the other app behind it.
fn world() -> Fake { let f = Fake::default(); { let mut w = f.0.borrow_mut(); w.wins = vec![win(1, 7, [100, 100, 500, 400], "App"), win(2, 8, [300, 300, 900, 700], "other")]; w.front = Some(1); w.takes = true; w.nodes = vec![root(), window(1, "w1", [100, 100, 500, 400]), field(2, 1, "Title", [110, 110, 300, 130]), n(3, 1, "Button", "Send", [110, 200, 200, 230]), n(4, 1, "StaticText", "Hello", [110, 250, 200, 270])]; } f }
fn on(f: &Fake) -> Driver<'static, Fake> { let mut d = Driver { desk: f.clone(), tell: Box::new(|_| true), quiet: Duration::from_millis(400), last: None, mute: None, hosts: None, starting: None, tape: None, film: None, typed: None, copied: None, guard: Default::default(), stops: Default::default(), risks: Default::default(), counter: 0, ours: None, held: None, clicked: None, apps: vec![] }; d.apps = d.desk.apps(); d }
fn go(d: &mut Driver<'_, Fake>, q: Value) -> Result<Value, &'static str> { d.handle(&q).map_err(|e| e.code) }
fn act(d: &mut Driver<'_, Fake>, mut q: Value) -> Result<Value, &'static str> { if q["screen"].is_null() { q["screen"] = go(d, json!({"cmd": "look"})).unwrap()["screen"]["number"].clone(); } q["cmd"] = json!("act"); q["ms"] = json!(400); go(d, q) }
fn names(r: &Value) -> Vec<String> { r["screen"]["elements"].as_array().unwrap().iter().map(|e| ["text", "label", "hint"].iter().find_map(|k| e[*k].as_str()).unwrap_or("").to_string()).collect() }
fn list(nodes: Vec<Node<usize>>) -> Vec<Item<usize>> { items(&nodes, &[0, 0, 500, 500], &[win(1, 7, [0, 0, 500, 500], "app")], 7, &[1]).0 }

#[test] fn positions_count_from_the_corner_of_the_window() {
    let f = world(); let mut d = on(&f); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); let s = &r["screen"]; assert_eq!((&s["app"], &s["title"], &s["size"]), (&json!("app"), &json!("w1"), &json!([400, 300]))); assert_eq!(s["elements"][1], json!({"i": 2, "kind": "Button", "box": [10, 100, 100, 130], "text": "Send", "tap": true})); assert_eq!(names(&r), ["Title", "Send", "Hello"]);
    act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); act(&mut d, json!({"kind": "tap", "x": 20, "y": 30})).unwrap(); assert_eq!(f.0.borrow().done, [Input::Click((155, 215), Button::Left, 1), Input::Click((120, 130), Button::Left, 1)]);
}
#[test] fn the_whole_desktop_is_only_for_a_person() {
    let f = world(); let mut d = on(&f); let a = go(&mut d, json!({"cmd": "look"})).unwrap(); let r = go(&mut d, json!({"cmd": "look", "whole": true, "shot": true})).unwrap(); assert_eq!(r["screen"]["size"], json!([1000, 800])); assert_eq!(r["screen"]["elements"][1]["box"], json!([110, 200, 200, 230])); assert_eq!(r["shot_size"], json!([1000, 800]));
    assert_eq!(go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["number"], a["screen"]["number"], "the agent's own numbers stay");
}
#[test] fn windows_behind_are_left_out() {
    // two windows of the same app, one behind the other, and a menu on top
    let f = world(); { let mut w = f.0.borrow_mut(); w.wins = vec![win(3, 7, [100, 400, 200, 500], "App"), win(1, 7, [100, 100, 500, 400], "App"), win(4, 7, [120, 120, 480, 390], "App")]; w.nodes.extend([window(5, "w4", [120, 120, 480, 390]), n(6, 5, "Button", "Behind", [130, 130, 200, 150]), n(7, 0, "Menu", "", [100, 400, 200, 500]), n(8, 7, "MenuItem", "Copy", [100, 400, 200, 420])]); }
    let mut d = on(&f); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert_eq!(names(&r), ["Title", "Send", "Hello", "Copy"]); assert_eq!(r["screen"]["size"], json!([400, 400]), "the menu is part of it");
}
#[test] fn a_menu_that_reaches_out_of_its_window_is_listed() {
    let wins = [win(2, 7, [0, 20, 80, 200], "a"), win(1, 7, [0, 0, 100, 100], "a")]; let n = |menu: Area| vec![root(), window(1, "w1", [0, 0, 100, 100]), n(2, 1, "MenuItem", "File", [0, 0, 40, 20]), n(3, 2, "Menu", "", menu), n(4, 3, "MenuItem", "Quit", [0, 180, 80, 200])];
    let l = |menu| items(&n(menu), &[0, 0, 100, 200], &wins, 7, &[2, 1]).0.iter().map(|i| i.text.clone()).collect::<Vec<_>>(); assert_eq!(l([0, 20, 80, 200]), ["File", "Quit"]); assert_eq!(l([0, 20, 8, 25]), ["File"], "a menu without a window is closed");
}
#[test] fn of_two_equal_windows_the_active_one_counts() {
    let wins = [Win { title: "Doc".into(), ..win(1, 7, [0, 0, 100, 100], "a") }, Win { title: "Doc".into(), ..win(2, 7, [0, 0, 100, 100], "a") }]; let mk = |active| vec![root(), window(1, "Doc", [0, 0, 100, 100]), n(2, 1, "Button", "Behind", [0, 0, 50, 50]), Node { active, ..window(3, "Doc", [0, 0, 100, 100]) }, n(4, 3, "Button", "Front", [0, 0, 50, 50])];
    let l = items(&mk(true), &[0, 0, 100, 100], &wins, 7, &[1]).0; assert_eq!(l.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), ["Front"]);
}
#[test] fn what_belongs_to_a_button_is_the_button() {
    let l = list(vec![root(), window(1, "w1", [0, 0, 500, 500]), n(2, 1, "Button", "Save file", [0, 0, 90, 20]), n(3, 2, "StaticText", "Save file", [0, 0, 90, 20]), n(4, 2, "Image", "", [0, 0, 9, 9]), n(5, 1, "ListItem", "", [0, 50, 90, 70]), n(6, 5, "Group", "", [0, 50, 90, 70]), n(7, 6, "StaticText", "Anna", [0, 50, 40, 70]), n(8, 6, "StaticText", "Hi there", [40, 50, 90, 70]), n(9, 1, "Heading", "Files", [0, 80, 90, 99])]);
    assert_eq!(l.iter().map(|i| (i.kind, i.text.as_str(), i.label.as_str(), i.tap)).collect::<Vec<_>>(), [("Button", "Save file", "", true), ("ListItem", "", "Anna, Hi there", true), ("Heading", "Files", "", false)]);
}
#[test] fn hidden_and_scrolled_away_things_are_left_out() {
    let l = list(vec![root(), window(1, "w1", [0, 0, 500, 500]), n(2, 1, "List", "", [0, 0, 100, 100]), n(3, 2, "ListItem", "seen", [0, 80, 100, 110]), n(4, 2, "ListItem", "sliver", [0, 98, 100, 130]), n(5, 2, "ListItem", "below", [0, 130, 100, 160]), Node { visible: false, ..n(6, 1, "Menu", "closed", [0, 0, 100, 100]) }, n(7, 6, "MenuItem", "inside", [0, 0, 100, 20]), Node { area: None, ..n(8, 1, "Button", "nowhere", [0; 4]) }, n(9, 1, "Button", "outside", [600, 0, 700, 20])]);
    assert_eq!(l.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), ["", "seen"]); assert_eq!(l[1].area, [0, 80, 100, 100], "only the part that shows");
}
#[test] fn boxes_and_their_words() {
    let l = list(vec![root(), window(1, "w1", [0, 0, 500, 500]), Node { value: "typed".into(), hint: "Name".into(), ..field(2, 1, "Your name", [0, 0, 90, 20]) }, Node { password: true, value: "secret".into(), ..field(3, 1, "Password", [0, 30, 90, 50]) }, Node { editable: true, ..n(4, 1, "Group", "Message", [0, 60, 90, 99]) }, Node { editable: true, ..n(5, 4, "Group", "line one", [0, 60, 90, 70]) }, Node { value: "42".into(), ..n(6, 1, "Slider", "Volume", [0, 100, 90, 110]) }, Node { help: "Close".into(), ..n(7, 1, "Button", "", [0, 120, 20, 140]) }, Node { editable: true, ..n(8, 1, "TableCell", "cell", [0, 150, 90, 170]) }]);
    assert_eq!(l.iter().map(|i| (i.text.as_str(), i.label.as_str(), i.hint.as_str(), i.edit, i.tap)).collect::<Vec<_>>(), [("typed", "Your name", "Name", true, false), ("", "Password", "", true, false), ("", "Message", "", true, false), ("Volume", "42", "", false, true), ("", "Close", "", false, true), ("cell", "", "", false, true)]);
}
#[test] fn very_full_windows_are_cut() { let mut v = vec![root(), window(1, "w1", [0, 0, 500, 500])]; v.extend((0..300).map(|k| n(k + 2, 1, "Button", &format!("b{k}"), [0, k as i32, 9, k as i32 + 9]))); let (l, more) = items(&v, &[0, 0, 500, 500], &[win(1, 7, [0, 0, 500, 500], "a")], 7, &[1]); assert_eq!(l.len(), MAX_ELEMENTS); assert!(more); }
#[test] fn a_permission_window_over_the_app_is_the_front_one() {
    let f = world(); { let mut w = f.0.borrow_mut(); w.wins.insert(0, win(9, 77, [200, 200, 300, 300], "UserNotificationCenter")); w.nodes = vec![root(), window(1, "w9", [200, 200, 300, 300]), n(2, 1, "Button", "Allow", [210, 210, 250, 230])]; }
    let mut d = on(&f); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert_eq!(r["screen"]["app"], "UserNotificationCenter"); assert_eq!(names(&r), ["Allow"]); act(&mut d, json!({"kind": "tap", "i": 1})).unwrap(); act(&mut d, json!({"kind": "keys", "keys": "escape"})).unwrap();
}
#[test] fn a_busy_app_is_waited_for_and_a_silent_one_only_once() {
    let f = world(); let mut d = on(&f); let look = |d: &mut Driver<'_, Fake>| go(d, json!({"cmd": "look"})).unwrap(); f.0.borrow_mut().busy = 3; let r = look(&mut d); assert!(!names(&r).is_empty() && r["screen"].get("unread").is_none(), "{r}");
    f.0.borrow_mut().sick = Some("nodes"); let t = Instant::now(); let r = look(&mut d); assert!(t.elapsed() >= BUSY && r["screen"]["unread"] == "no answer", "{r}"); let t = Instant::now(); look(&mut d); assert!(t.elapsed() < BUSY / 2);
    f.0.borrow_mut().sick = None; assert!(!names(&look(&mut d)).is_empty()); f.0.borrow_mut().busy = 3; assert!(!names(&look(&mut d)).is_empty(), "waits again");
}
#[test] fn an_app_without_a_list_is_still_named() { let f = world(); f.0.borrow_mut().sick = Some("nodes"); let r = go(&mut on(&f), json!({"cmd": "look", "shot": true})).unwrap(); assert_eq!(r["screen"]["app"], "app"); assert!(names(&r).is_empty() && r["shot"].is_string()); }
#[test] fn nothing_in_front() { let f = world(); f.0.borrow_mut().front = None; let mut d = on(&f); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert_eq!((&r["screen"]["app"], names(&r).len()), (&json!(""), 0)); assert_eq!(act(&mut d, json!({"kind": "tap", "x": 5, "y": 5})), Err("covered")); assert_eq!(act(&mut d, json!({"kind": "keys", "keys": "a"})), Err("old_screen")); }
#[test] fn no_picture_is_a_refusal() { let f = world(); f.0.borrow_mut().sick = Some("picture"); assert_eq!(go(&mut on(&f), json!({"cmd": "look", "shot": true})), Err("no_screenshot")); }

#[test] fn text_is_set_and_seen() { let f = world(); let mut d = on(&f); assert_eq!(act(&mut d, json!({"kind": "type", "i": 1, "text": "Hi\nyou"})).unwrap()["typed"], true); let w = f.0.borrow(); assert_eq!(w.wrote, [(2, "Hi\nyou".to_string())]); assert!(w.done.is_empty(), "no key was pressed"); }
#[test] fn text_is_typed_when_it_cannot_be_set() {
    let f = world(); { let mut w = f.0.borrow_mut(); w.takes = false; w.nodes[2].value = "old".into(); } let mut d = on(&f); let long = "abcdefghij".repeat(9); assert_eq!(act(&mut d, json!({"kind": "type", "i": 1, "text": long})).unwrap()["typed"], true);
    { let w = f.0.borrow(); assert_eq!(w.nodes[2].value, long); assert_eq!(w.done[..3], [Input::Click((205, 120), Button::Left, 1), Input::Keys("ctrl+a".into()), Input::Keys("delete".into())]); assert_eq!(w.done.len(), 6); }
    f.0.borrow_mut().kind = "macos"; act(&mut d, json!({"kind": "type", "i": 1, "text": "x"})).unwrap(); assert!(f.0.borrow().done.contains(&Input::Keys("meta+a".into())));
}
#[test] fn windows_gets_the_keyboard_first() {
    let f = world(); { let mut w = f.0.borrow_mut(); w.kind = "windows"; w.nodes[2].value = "old".into(); } let mut d = on(&f); assert_eq!(act(&mut d, json!({"kind": "type", "i": 1, "text": "list.txt"})).unwrap()["typed"], true);
    { let w = f.0.borrow(); assert!(w.wrote.is_empty() && w.done.contains(&Input::Text("list.txt".into()))); assert_eq!(w.nodes[2].value, "list.txt"); }
    // Where the keyboard does not get through, the text is put in as elsewhere.
    { let mut w = f.0.borrow_mut(); w.steal = 1; } assert_eq!(act(&mut d, json!({"kind": "type", "i": 1, "text": "y".repeat(60)})).unwrap()["typed"], true); assert_eq!(f.0.borrow().wrote.len(), 1);
}
#[test] fn a_line_break_is_never_a_key_in_a_single_line() { let f = world(); f.0.borrow_mut().takes = false; assert_eq!(act(&mut on(&f), json!({"kind": "type", "i": 1, "text": "a\nb"})).unwrap()["typed"], false); assert!(f.0.borrow().done.is_empty()); }
#[test] fn typing_stops_when_the_cursor_leaves() { let f = world(); { let mut w = f.0.borrow_mut(); w.takes = false; w.steal = 1; } assert_eq!(act(&mut on(&f), json!({"kind": "type", "i": 1, "text": "x".repeat(100)})).unwrap()["typed"], false); assert_eq!(f.0.borrow().done.iter().filter(|i| matches!(i, Input::Text(_))).count(), 1); }
#[test] fn what_cannot_be_written_in() {
    let f = world(); { let mut w = f.0.borrow_mut(); w.nodes[2].password = true; let e = field(5, 1, "Off", [110, 300, 200, 320]); w.nodes.push(Node { enabled: false, ..e }); } let mut d = on(&f);
    assert_eq!(act(&mut d, json!({"kind": "type", "i": 1, "text": "x"})), Err("password")); assert_eq!(act(&mut d, json!({"kind": "type", "i": 2, "text": "x"})), Err("not_editable")); assert_eq!(act(&mut d, json!({"kind": "type", "i": 4, "text": "x"})), Err("not_editable")); assert_eq!(act(&mut d, json!({"kind": "type", "i": 1})), Err("bad_request")); assert!(f.0.borrow().wrote.is_empty());
    let s = go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["number"].clone(); assert_eq!(go(&mut d, json!({"cmd": "text", "i": 1, "screen": s})), Err("password")); assert_eq!(go(&mut d, json!({"cmd": "text", "i": 3, "screen": s})).unwrap()["text"], "Hello");
}

#[test] fn a_change_between_looking_and_clicking_stops_it() {
    let f = world(); let mut d = on(&f); let s = go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["number"].clone(); let tap = |exact: bool, i: usize| json!({"cmd": "act", "kind": "tap", "i": i, "screen": s, "exact": exact, "ms": 300});
    f.0.borrow_mut().nodes[4].name = "Changed".into(); assert_eq!(go(&mut d, tap(true, 2)), Err("old_screen")); assert_eq!(go(&mut d, tap(false, 2)), Err("old_screen"), "that number is old now");
    let s = go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["number"].clone(); f.0.borrow_mut().nodes[4].name = "Again".into(); assert!(go(&mut d, json!({"cmd": "act", "kind": "tap", "i": 2, "screen": s, "ms": 300})).is_ok(), "the button itself is where it was");
    let s = go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["number"].clone(); f.0.borrow_mut().nodes[3].area = Some([110, 260, 200, 290]); assert_eq!(go(&mut d, json!({"cmd": "act", "kind": "tap", "i": 2, "screen": s})), Err("old_screen"));
    let s = go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["number"].clone(); f.0.borrow_mut().front = Some(2); f.0.borrow_mut().wins.reverse(); assert_eq!(go(&mut d, json!({"cmd": "act", "kind": "keys", "keys": "enter", "screen": s})), Err("old_screen")); assert_eq!(f.0.borrow().done.len(), 1);
}
#[test] fn a_window_that_moved_is_clicked_where_it_is() {
    let f = world(); let mut d = on(&f); let s = go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["number"].clone(); { let mut w = f.0.borrow_mut(); fn by(a: Area) -> Area { [a[0] + 50, a[1] + 20, a[2] + 50, a[3] + 20] } w.wins[0].area = by(w.wins[0].area); for n in w.nodes.iter_mut().skip(1) { n.area = n.area.map(by); } }
    go(&mut d, json!({"cmd": "act", "kind": "tap", "i": 2, "screen": s, "exact": true, "ms": 300})).unwrap(); assert_eq!(f.0.borrow().done, [Input::Click((205, 235), Button::Left, 1)]);
}
#[test] fn another_window_on_top_is_not_clicked() { let f = world(); f.0.borrow_mut().wins.insert(0, win(3, 8, [110, 190, 210, 240], "other")); let mut d = on(&f); assert_eq!(act(&mut d, json!({"kind": "tap", "i": 2})), Err("covered")); assert_eq!(act(&mut d, json!({"kind": "drag", "i": 3, "to": 2})), Err("covered")); assert!(act(&mut d, json!({"kind": "tap", "i": 3})).is_ok()); assert_eq!(act(&mut d, json!({"kind": "tap", "x": 900, "y": 5})), Err("off_screen")); }
#[test] fn every_kind_of_action() {
    let f = world(); let mut d = on(&f); for q in [json!({"kind": "double", "i": 2}), json!({"kind": "right", "i": 2}), json!({"kind": "hover", "i": 2}), json!({"kind": "drag", "i": 3, "to": 2}), json!({"kind": "key", "key": "enter"}), json!({"kind": "keys", "keys": "ctrl+s"}), json!({"kind": "scroll", "dir": "down"}), json!({"kind": "scroll", "i": 3, "dir": "left"}), json!({"kind": "hide_keyboard"})] { act(&mut d, q.clone()).unwrap_or_else(|e| panic!("{q} {e}")); }
    let (b, t) = ((155, 215), (155, 260)); assert_eq!(f.0.borrow().done, [Input::Click(b, Button::Left, 2), Input::Click(b, Button::Right, 1), Input::Move(b), Input::Drag(t, b), Input::Keys("enter".into()), Input::Keys("ctrl+s".into()), Input::Wheel((300, 250), 0, 5), Input::Wheel(t, -5, 0)]);
    for q in [json!({"kind": "drag", "i": 3}), json!({"kind": "key", "key": "back"}), json!({"kind": "scroll", "dir": "in"}), json!({"kind": "fly"}), json!({"kind": "tap"}), json!({"kind": "link", "app": "app", "url": "file:///x"}), json!({"kind": "link", "app": "app", "url": "https://a\"b"})] { assert_eq!(act(&mut d, q.clone()), Err("bad_request"), "{q}"); }
}
#[test] fn an_app_that_opens_behind_another_window_is_brought_to_the_front() {
    let f = world(); { let mut w = f.0.borrow_mut(); w.wins.retain(|w| w.class != "other"); w.behind = true; w.stiff = 2; } let mut d = on(&f); let r = act(&mut d, json!({"kind": "open", "app": "other"})).unwrap(); assert_eq!(r["screen"]["app"], "other"); assert_eq!((f.0.borrow().raised.clone(), f.0.borrow().started.len()), (vec![50], 1));
    let f = world(); { let mut w = f.0.borrow_mut(); w.wins.retain(|w| w.class != "other"); w.behind = true; w.stiff = usize::MAX; } let mut d = on(&f); go(&mut d, json!({"cmd": "look"})).unwrap(); let Err(e) = d.open("other", None) else { panic!() }; assert_eq!((e.code, e.why.as_str()), ("not_opened", "other was started, but its window did not come to the front; app is in front"));
    let f = world(); f.0.borrow_mut().windowless = true; f.0.borrow_mut().wins.retain(|w| w.class != "other"); let mut d = on(&f); let Err(e) = d.open("other", None) else { panic!() }; assert!(e.why.contains("it shows no window"), "{}", e.why);
}
#[test] fn an_app_opens_on_a_slow_computer_too() {
    let f = world(); { let mut w = f.0.borrow_mut(); w.wins.retain(|w| w.class != "other"); w.behind = true; w.stiff = 2; w.lag = Duration::from_secs(2); } assert_eq!(act(&mut on(&f), json!({"kind": "open", "app": "other"})).unwrap()["screen"]["app"], "other"); assert_eq!((f.0.borrow().raised.clone(), f.0.borrow().started.len()), (vec![50], 1));
}
#[test] fn a_slow_app_is_started_only_once() {
    // no window yet, however often it is asked for
    let f = world(); { let mut w = f.0.borrow_mut(); w.windowless = true; w.wins.retain(|w| w.class != "other"); } let mut d = on(&f); let open = json!({"kind": "open", "app": "other"});
    for _ in 0..2 { assert_eq!(act(&mut d, open.clone()), Err("not_opened")); } assert_eq!(f.0.borrow().started.len(), 1);
    f.0.borrow_mut().wins.push(win(50, 9, [0, 0, 100, 100], "other")); act(&mut d, open.clone()).unwrap(); assert_eq!((f.0.borrow().started.len(), f.0.borrow().raised.clone()), (1, vec![50]));
    // closed since then: it may be started again
    { let mut w = f.0.borrow_mut(); w.windowless = false; w.wins.retain(|w| w.class != "other"); w.front = Some(1); } act(&mut d, open).unwrap(); assert_eq!(f.0.borrow().started.len(), 2);
    // a window that is only slow to come to the front
    let f = world(); f.0.borrow_mut().stiff = 1; act(&mut on(&f), json!({"kind": "open", "app": "other"})).unwrap(); assert!(f.0.borrow().started.is_empty());
}
#[test] fn an_app_that_cannot_be_raised_is_started_again() {
    let f = world(); f.0.borrow_mut().stiff = usize::MAX; let mut d = on(&f); act(&mut d, json!({"kind": "open", "app": "other"})).unwrap(); assert_eq!(f.0.borrow().started.len(), 1);
    let f = world(); { let mut w = f.0.borrow_mut(); w.stiff = usize::MAX; w.wins[1].class = "dead".into(); } let mut d = on(&f); assert_eq!(act(&mut d, json!({"kind": "open", "app": "dead"})), Err("not_opened"));
}
#[test] fn apps_are_raised_or_started() {
    let f = world(); let mut d = on(&f); act(&mut d, json!({"kind": "open", "app": "OTHER"})).unwrap(); assert_eq!((f.0.borrow().raised.clone(), f.0.borrow().started.len()), (vec![2], 0)); act(&mut d, json!({"kind": "open", "app": "The App"})).unwrap(); assert_eq!(f.0.borrow().raised, [2, 1]);
    act(&mut d, json!({"kind": "link", "app": "app", "url": "https://x.y/z"})).unwrap(); assert_eq!(f.0.borrow().started, [("app".to_string(), Some("https://x.y/z".to_string()))]); assert_eq!(act(&mut d, json!({"kind": "open", "app": "none"})), Err("no_app")); assert_eq!(act(&mut d, json!({"kind": "open", "app": "dead"})), Err("no_app"));
    f.0.borrow_mut().wins.retain(|w| w.class != "other"); act(&mut d, json!({"kind": "open", "app": "other"})).unwrap(); assert_eq!(f.0.borrow().started.len(), 2); let l = go(&mut d, json!({"cmd": "apps"})).unwrap(); assert_eq!(l["apps"], json!(["app", "dead", "other"]));
}
#[test] fn a_person_is_told_from_ourselves() {
    let f = world(); let mut d = on(&f); f.0.borrow_mut().idle = Some(Duration::from_millis(100)); assert_eq!(act(&mut d, json!({"kind": "tap", "i": 2})), Err("person")); assert!(f.0.borrow().done.is_empty());
    f.0.borrow_mut().idle = Some(Duration::from_secs(9)); for _ in 0..3 { act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); } // our own clicks are not a person
    f.0.borrow_mut().idle = Some(Duration::ZERO); assert_eq!(act(&mut d, json!({"kind": "type", "i": 1, "text": "x"})), Err("person")); d.quiet = Duration::ZERO; assert!(act(&mut d, json!({"kind": "tap", "i": 2})).is_ok(), "quiet 0 switches it off");
}
#[test] fn keys_right_after_a_click_wait_for_the_app() {
    for q in [json!({"kind": "text", "text": "a"}), json!({"kind": "key", "key": "a"}), json!({"kind": "keys", "keys": "ctrl+a"})] {
        let f = world(); let mut d = on(&f); let mut h = |q: &Value| { let mut q = q.clone(); q["cmd"] = json!("hand"); let t = Instant::now(); go(&mut d, q).unwrap(); t.elapsed() };
        assert!(h(&q) < AFTER_CLICK / 2, "nothing to wait for"); h(&json!({"kind": "down", "x": 5, "y": 5})); assert!(h(&json!({"kind": "up", "x": 5, "y": 5})) < AFTER_CLICK / 2); assert!(h(&q) > AFTER_CLICK * 2 / 3, "{q}"); assert!(h(&q) < AFTER_CLICK / 2, "only once");
    }
}
#[test] fn hands_do_what_they_are_told() {
    let f = world(); let mut d = on(&f); let mut h = |q: Value| { let mut q = q; q["cmd"] = json!("hand"); go(&mut d, q) };
    for q in [json!({"kind": "down", "x": 5, "y": 6, "button": "right"}), json!({"kind": "move", "x": 7, "y": 8}), json!({"kind": "up", "x": 9, "y": 9}), json!({"kind": "up", "x": 9, "y": 9}), json!({"kind": "wheel", "x": 1, "y": 1, "dx": -3, "dy": 260}), json!({"kind": "key", "key": "enter"}), json!({"kind": "keys", "keys": "ctrl+c"}), json!({"kind": "text", "text": "pw"})] { h(q.clone()).unwrap_or_else(|e| panic!("{q} {e}")); }
    assert_eq!(f.0.borrow().done, [Input::Move((5, 6)), Input::Down(Button::Right), Input::Move((7, 8)), Input::Move((9, 9)), Input::Up(Button::Right), Input::Wheel((1, 1), -1, 3), Input::Keys("enter".into()), Input::Keys("ctrl+c".into()), Input::Text("pw".into())]);
    assert_eq!(h(json!({"kind": "move", "x": 5000, "y": 1})), Err("off_screen")); assert_eq!(h(json!({"kind": "fly"})), Err("bad_request")); f.0.borrow_mut().sick = Some("input"); let e = d.handle(&json!({"cmd": "hand", "kind": "text", "text": "pw"})).err().unwrap(); assert!(e.code == "not_typed" && !e.why.contains("SECRET"));
}
type Peek = Box<dyn FnMut() -> Result<(Area, Image), String>>;
fn none() -> Peek { Box::new(|| Err("no picture".into())) }
#[test] fn a_peek_does_not_wait_for_what_is_being_done() {
    let (r, mut w) = std::io::pipe().unwrap(); let (back, mut out) = std::io::pipe().unwrap(); let mut k = 0;
    let eyes = move || { let e: Peek = Box::new(move || { k += 1; if k == 4 { return Err("blocked".into()); } Ok(([0, 0, 100, 80], Image { width: 200, height: 160, rgba: vec![if k > 2 { 9 } else { 0 }; 200 * 160 * 4] })) }); e };
    let h = std::thread::spawn(move || { let f = world(); f.0.borrow_mut().busy = 4; assert!(serve(f, eyes, Duration::from_millis(100), std::io::BufReader::new(r), &mut out)); });
    let mut l = std::io::BufReader::new(back).lines().map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap()); assert_eq!(l.next().unwrap()["eyes"], true);
    writeln!(w, "{}", json!({"id": 1, "cmd": "wait", "ms": 1500})).unwrap(); for n in 1..=4 { writeln!(w, "{}", json!({"cmd": "peek", "peek": n, "fresh": n == 1})).unwrap(); }
    let r: Vec<Value> = (0..5).map(|_| l.next().unwrap()).collect(); let p: Vec<&Value> = r.iter().filter(|v| !v["peek"].is_null()).collect(); assert_eq!(p.iter().map(|v| v["peek"].as_u64().unwrap()).collect::<Vec<_>>(), [1, 2, 3, 4]); assert_eq!(r.last().unwrap()["id"], 1, "it did not wait");
    assert_eq!((&p[0]["size"], &p[0]["shot_size"]), (&json!([100, 80]), &json!([100, 80]))); assert!(p[0]["shot"].as_str().unwrap().starts_with("/9j/")); assert_eq!(p[1]["same"], true); assert!(p[2]["shot"].is_string()); assert_eq!((&p[3]["error"], &p[3]["why"]), (&json!("no_screenshot"), &json!("blocked"))); drop(w); h.join().unwrap();
}
#[test] fn it_talks_in_lines_until_the_end() {
    let f = world(); let mut out = vec![]; let q = "{\"id\":1,\"cmd\":\"look\"}\n\nnot json\n{\"id\":\"b\",\"cmd\":\"hand\",\"kind\":\"down\",\"x\":1,\"y\":1}\n{\"id\":3,\"cmd\":\"act\",\"kind\":\"tap\",\"i\":1,\"screen\":99}\n"; assert!(serve(f.clone(), none, Duration::ZERO, q.as_bytes(), &mut out));
    let l: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect(); assert_eq!(l[0], json!({"ready": true, "protocol": 1, "eyes": true, "hides": 6, "device": "linux"})); assert_eq!((&l[1]["id"], &l[2]["error"], &l[3]["id"], &l[4]["error"]), (&json!(1), &json!("failed"), &json!("b"), &json!("old_screen"))); assert!(l[4]["screen"]["number"].is_u64());
    assert_eq!(f.0.borrow().done.last(), Some(&Input::Up(Button::Left)), "no button stays pressed"); let mut out = vec![]; f.0.borrow_mut().sick = Some("check"); assert!(!serve(f, none, Duration::ZERO, "".as_bytes(), &mut out)); assert!(String::from_utf8(out).unwrap().contains("give permission"));
}
#[test] fn an_app_s_own_name_comes_first() { let a = |n: &[&str]| App { names: n.iter().map(|s| s.to_string()).collect(), start: vec![] }; let l = [a(&["files-settings", "files"]), a(&["files", "File Manager"])]; assert_eq!(known(&l, "Files").unwrap().names[0], "files"); assert_eq!(known(&l, "file manager").unwrap().names[0], "files"); assert_eq!((called(&l, " FILES "), called(&l, "Else")), ("files".to_string(), "Else".to_string())); assert!(known(&l, "x").is_none()); }
#[test] fn a_mac_app_may_save_by_itself_after_typing() {
    for (kind, role, next, waits) in [("macos", "Button", json!({"kind": "keys", "keys": "meta+s"}), true), ("macos", "MenuItem", json!({"kind": "tap", "i": 2}), true), ("macos", "Button", json!({"kind": "tap", "i": 2}), false), ("macos", "Button", json!({"kind": "keys", "keys": "tab"}), false), ("linux", "Button", json!({"kind": "keys", "keys": "meta+s"}), false)] {
        let f = world(); { let mut w = f.0.borrow_mut(); w.kind = kind; w.nodes[3].role = role; } let mut d = on(&f);
        let act = |d: &mut Driver<_>, mut q: Value| { let s = go(d, json!({"cmd": "look"})).unwrap()["screen"]["number"].clone(); q["cmd"] = json!("act"); q["screen"] = s; q["ms"] = json!(1); go(d, q.clone()).unwrap_or_else(|e| panic!("{q} {e}")); };
        act(&mut d, json!({"kind": "type", "i": 1, "text": "Milk"})); let typed = d.typed.expect("it knows when it typed"); act(&mut d, next.clone());
        // Once waited for, it is forgotten, so nothing waits twice. A slow computer can't be told from a pause by the clock alone.
        assert_eq!(d.typed.is_none(), waits, "{kind} {role} {next}"); if waits { assert!(typed.elapsed() >= SAVES_ITSELF); }
    }
    let f = world(); f.0.borrow_mut().kind = "macos"; let mut d = on(&f); go(&mut d, json!({"cmd": "hand", "kind": "text", "text": "a"})).unwrap(); let t = Instant::now(); go(&mut d, json!({"cmd": "hand", "kind": "keys", "keys": "meta+s"})).unwrap(); assert!(t.elapsed() > SAVES_ITSELF / 2, "a person's too");
}
#[test] fn waiting_ends_when_nothing_changes() { let f = world(); let mut d = on(&f); let t = Instant::now(); assert_eq!(go(&mut d, json!({"cmd": "wait", "ms": 3000})).unwrap()["settled"], true); assert!(t.elapsed() < Duration::from_secs(1)); assert_eq!(go(&mut d, json!({"cmd": "wait", "ms": 1})).unwrap()["settled"], false); }
#[test] fn line_ends_and_spaces_do_not_matter_when_comparing() { assert!(same("a\r\nb\u{a0}c\n", "a\nb c") && !same("a", "b") && !same("a b", "ab")); }
#[test] fn a_save_window_that_is_listed_in_the_window_behind_it() {
    // as on a Mac: the sheet is a window in front, but the app lists it inside its document
    let wins = [win(2, 7, [20, 40, 380, 260], ""), win(1, 7, [50, 10, 300, 300], "Untitled")]; let l = [root(), window(1, "Untitled", [50, 10, 300, 300]), n(2, 1, "Button", "Bold", [60, 12, 80, 30]), n(3, 1, "TextArea", "Body", [50, 50, 300, 300]), n(4, 1, "Dialog", "save", [20, 40, 380, 260]), n(5, 4, "Button", "Save", [320, 230, 370, 250]), n(6, 4, "Button", "Desktop", [25, 60, 45, 70])];
    let names = |i: &[Item<usize>]| i.iter().map(|i| i.text.clone()).collect::<Vec<_>>(); let i = items(&l, &[20, 40, 380, 260], &wins, 7, &[2]).0; assert_eq!(names(&i), ["save", "Save", "Desktop"]); assert!(!i[0].tap); assert_eq!(i[1].area, [320, 230, 370, 250]);
    let mut far = l.clone(); far[4].area = Some([400, 40, 700, 260]); assert!(names(&items(&far, &[20, 40, 380, 260], &wins, 7, &[2]).0).is_empty(), "a dialog that is no window in front stays out");
}
#[test] fn nothing_but_the_menu_can_be_used_while_it_is_open() {
    let wins = [win(2, 7, [0, 20, 80, 200], "a"), win(1, 7, [0, 0, 100, 300], "a")]; let l = |ours: &[u64]| items(&[root(), window(1, "w1", [0, 0, 100, 300]), n(2, 1, "MenuItem", "File", [0, 0, 40, 20]), n(3, 2, "Menu", "", [0, 20, 80, 200]), n(4, 3, "MenuItem", "Quit", [0, 180, 80, 200]), n(5, 1, "Button", "Save", [0, 250, 50, 280])], &[0, 0, 100, 300], &wins[2 - ours.len()..], 7, ours).0.iter().map(|i| (i.text.clone(), i.off)).collect::<Vec<_>>();
    assert_eq!(l(&[2, 1]), [("File".to_string(), false), ("Quit".into(), false), ("Save".into(), true)]); assert!(l(&[1]).contains(&("Save".into(), false)), "no menu is open");
}
#[test] fn the_list_of_files_is_fresh_after_a_rename() {
    let keys = |app: &str, left: bool| { let f = world(); { let mut w = f.0.borrow_mut(); w.wins[0].class = app.into(); w.nodes[2].focused = true; w.closes = left; } let mut d = on(&f); act(&mut d, json!({"kind": "key", "key": "enter"})).unwrap(); let k: Vec<_> = f.0.borrow().done.iter().filter_map(|i| if let Input::Keys(k) = i { Some(k.clone()) } else { None }).collect(); k };
    assert_eq!(keys("thunar", true), ["enter", "ctrl+r"]); assert_eq!(keys("thunar", false), ["enter"], "still writing"); assert_eq!(keys("App", true), ["enter"], "only there");
}
#[test] fn a_name_inside_its_own_cell_is_listed_once() {
    let wins = [win(1, 7, [0, 0, 100, 100], "a")]; let v = [root(), window(1, "w1", [0, 0, 100, 100]), n(2, 1, "Table", "", [0, 0, 100, 90]), n(3, 2, "TableCell", "", [0, 0, 50, 20]), n(4, 3, "TableCell", "", [0, 0, 20, 20]), n(5, 3, "TableCell", "beach.png", [20, 0, 50, 20]), n(6, 2, "TableCell", "3 bytes", [50, 0, 90, 20])];
    let l: Vec<_> = items(&v, &[0, 0, 100, 100], &wins, 7, &[1]).0.iter().filter(|i| i.kind == "TableCell").map(|i| (i.text.clone(), i.label.clone())).collect();
    assert_eq!(l, [("".to_string(), "beach.png".to_string()), ("".into(), "".into()), ("3 bytes".into(), "".into())]); // the picture stays: it could be a box to tick
}
#[test] fn the_only_cell_of_a_row_is_the_row() {
    let wins = [win(1, 7, [0, 0, 100, 100], "a")]; let l = |two: bool| { let mut v = vec![root(), window(1, "w1", [0, 0, 100, 100]), n(2, 1, "TableRow", "", [0, 0, 100, 20]), n(3, 2, "TableCell", "", [0, 0, 50, 20]), n(4, 3, "StaticText", "Meeting", [0, 0, 40, 20])]; if two { v.extend([n(5, 2, "TableCell", "", [50, 0, 100, 20]), n(6, 5, "StaticText", "Monday", [50, 0, 90, 20])]); } items(&v, &[0, 0, 100, 100], &wins, 7, &[1]).0.iter().map(|i| format!("{} {}", i.kind, i.label)).collect::<Vec<_>>() };
    assert_eq!(l(false), ["TableRow Meeting"]); assert_eq!(l(true), ["TableRow Meeting, Monday", "TableCell Meeting", "TableCell Monday"]);
}
#[test] fn what_was_copied_is_told_unless_it_is_secret() {
    let f = world(); let mut d = on(&f); let mut ask = |c: Result<&str, &str>| { f.0.borrow_mut().clip = Some(c.map(String::from).map_err(String::from)); go(&mut d, json!({"cmd": "clip"})) };
    assert_eq!(ask(Ok("https://x.y\nZ")).unwrap()["text"], "https://x.y\nZ"); assert_eq!(ask(Ok("")), Err("no_clip")); assert_eq!(ask(Err("secret")), Err("password")); assert_eq!(ask(Err("too long")), Err("no_clip"));
}

#[test] fn an_app_is_known_by_its_short_name_too() { let a = |n: &str| App { names: vec![n.into()], start: vec![] }; let l = [a("firefox-esr"), a("thunar"), a("mail-one"), a("mail-two")]; assert_eq!(edition(&l, "Firefox").unwrap().names[0], "firefox-esr"); for n in ["mail", "fire", "", "thunar"] { assert!(edition(&l, n).is_none(), "{n}"); } }
#[test] fn only_messages_of_allowed_apps_are_told() {
    let f = world(); let mut d = on(&f); let ask = |d: &mut Driver<'_, Fake>, open: Value| go(d, json!({"cmd": "notices", "apps": ["App", "other"], "open": open})); assert_eq!(ask(&mut d, Value::Null), Err("no_notices"));
    let n = |k: u64, from: &[&str], t: &str, s: u64| (k, Note { from: from.iter().map(|f| f.to_string()).collect(), title: t.into(), text: "x".into() }, Duration::from_secs(s)); f.0.borrow_mut().notes = Some(vec![n(3, &["other"], "New", 10), n(2, &["?", "The App"], "Rina", 190), n(1, &["bank"], "Code 1234", 200)]);
    assert_eq!(ask(&mut d, Value::Null).unwrap(), json!({"others": 1, "notices": [{"key": "3", "app": "other", "title": "New", "text": "x", "minutes": 0}, {"key": "2", "app": "app", "title": "Rina", "text": "x", "minutes": 3}]}));
    assert_eq!(ask(&mut d, json!("3")).unwrap()["screen"]["app"], "other"); assert_eq!(f.0.borrow().raised, [2]); assert_eq!(ask(&mut d, json!("1")), Err("gone"), "not of an allowed app"); assert_eq!(ask(&mut d, json!("9")), Err("gone"));
    go(&mut d, json!({"cmd": "notices", "stop": true})).unwrap(); assert!(f.0.borrow().notes.is_none(), "it listens no longer");
}
#[test] fn a_recording_has_sound_only_when_it_was_asked_for() { let f = world(); let mut d = on(&f); for (q, loud) in [(json!({"cmd": "tape", "ms": 5000}), false), (json!({"cmd": "tape", "ms": 5000, "sound": true}), true), (json!({"cmd": "tape", "ms": 5000, "sound": false}), false)] { go(&mut d, q).unwrap(); assert_eq!(f.0.borrow().loud, loud); } }
#[test] fn it_listens_after_a_click_or_alongside() {
    let f = world(); let mut d = on(&f); assert_eq!(go(&mut d, json!({"cmd": "listen", "ms": 500})), Err("no_sound")); f.0.borrow_mut().hears = Some(vec![9000; 8000]); assert!(go(&mut d, json!({"cmd": "listen", "ms": 500})).unwrap()["peak"].as_f64().unwrap() > 0.2); assert!(f.0.borrow().done.is_empty());
    let n = go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["number"].clone(); assert!(go(&mut d, json!({"cmd": "listen", "i": 2, "screen": n, "ms": 500})).unwrap()["wav"].is_string()); assert_eq!(f.0.borrow().done, [Input::Click((155, 215), Button::Left, 1)]); assert_eq!(go(&mut d, json!({"cmd": "listen", "i": 2, "screen": 99, "ms": 500})), Err("old_screen"));
    assert_eq!(go(&mut d, json!({"cmd": "listen", "tape": false})), Err("no_sound")); go(&mut d, json!({"cmd": "listen", "tape": true})).unwrap(); go(&mut d, json!({"cmd": "look"})).unwrap(); assert!(go(&mut d, json!({"cmd": "listen", "tape": false})).unwrap()["peak"].as_f64().unwrap() > 0.2);
}
#[test] fn a_control_is_called_by_its_name_and_not_by_what_it_holds() {
    let f = world(); f.0.borrow_mut().nodes.extend([Node { value: "42".into(), ..n(5, 1, "Slider", "Volume", [110, 280, 200, 300]) }, Node { value: "Play".into(), ..n(6, 1, "Button", "Play Night Train", [110, 310, 200, 330]) }]); let r = go(&mut on(&f), json!({"cmd": "look"})).unwrap(); let e = &r["screen"]["elements"];
    assert_eq!((&e[3]["label"], &e[3]["text"], &e[4]["label"], &e[4]["text"]), (&json!("Volume"), &json!("42"), &json!("Play Night Train"), &json!("Play"))); assert_eq!((&e[0]["label"], &e[1]["text"], e[1].get("label")), (&json!("Title"), &json!("Send"), None));
}

/// Someone else copies this.
fn copies(f: &Fake, t: &str) { let mut w = f.0.borrow_mut(); w.clip = Some(Ok(t.into())); w.copies += 1; }
fn own(d: &mut Driver<'_, Fake>, n: &Value) -> Result<String, &'static str> { go(d, json!({"cmd": "clip", "own": n})).map(|v| v["text"].as_str().unwrap().to_string()) }
#[test] fn only_what_our_own_step_copied_is_ours() {
    for q in [json!({"kind": "tap", "i": 2}), json!({"kind": "keys", "keys": "ctrl+c"})] {
        let f = world(); let mut d = on(&f); copies(&f, "PIN 1234"); let r = act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); assert!(r["copied"].is_null(), "nothing was copied by it"); assert_eq!(own(&mut d, &json!(1)), Err("not_yours"), "the number alone is not enough");
        // The very same text as before counts only where the system says which program copied.
        f.0.borrow_mut().by = Some(7); f.0.borrow_mut().copying = Some("PIN 1234"); let r = act(&mut d, q).unwrap(); let n = r["copied"].clone(); assert_eq!(n, json!(2)); f.0.borrow_mut().copying = None; assert_eq!(own(&mut d, &n).unwrap(), "PIN 1234"); assert_eq!(own(&mut d, &json!(1)), Err("not_yours")); assert_eq!(own(&mut d, &json!("2")), Err("not_yours"));
        act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); assert!(own(&mut d, &n).is_ok(), "later steps do not matter"); copies(&f, "PIN 1234"); assert_eq!(own(&mut d, &n), Err("not_yours"));
    }
}
#[test] fn a_person_or_a_pause_ends_it() {
    let ends: [fn(&Fake, &mut Driver<'_, Fake>); 3] = [|f, _| { sleep(Duration::from_millis(400)); f.0.borrow_mut().idle = Some(Duration::ZERO); }, |_, d| { go(d, json!({"cmd": "hand", "kind": "key", "key": "tab"})).unwrap(); }, |_, d| { go(d, json!({"cmd": "forget"})).unwrap(); }];
    for (k, end) in ends.iter().enumerate() { let f = world(); let mut d = on(&f); f.0.borrow_mut().copying = Some("x"); let n = act(&mut d, json!({"kind": "tap", "i": 2})).unwrap()["copied"].clone(); f.0.borrow_mut().copying = None; assert!(own(&mut d, &n).is_ok()); end(&f, &mut d); assert_eq!(own(&mut d, &n), Err("not_yours"), "{k}"); f.0.borrow_mut().idle = None; assert_eq!(own(&mut d, &n), Err("not_yours"), "{k}: for good"); }
    // Somebody uses the mouse during the step itself: nobody knows who copied.
    let f = world(); let mut d = on(&f); d.quiet = Duration::ZERO; { let mut w = f.0.borrow_mut(); w.copying = Some("x"); } let look = go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["number"].clone(); f.0.borrow_mut().restless = true; let r = act(&mut d, json!({"kind": "tap", "i": 2, "screen": look})).unwrap(); assert!(r["copied"].is_null());
}
#[test] fn another_program_that_copies_during_the_step_does_not_count() {
    for (kind, by, counts) in [("linux", None, true), ("linux", Some(7), true), ("linux", Some(0), true), ("linux", Some(8), false), ("macos", None, true), ("windows", Some(7), true), ("windows", Some(0), false), ("windows", None, false), ("windows", Some(8), false)] { let f = world(); f.0.borrow_mut().kind = kind; let mut d = on(&f); { let mut w = f.0.borrow_mut(); w.by = by; w.copying = Some("x"); } let r = act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); assert_eq!(!r["copied"].is_null(), counts, "{kind} {by:?}"); assert!(r["same"].is_null()); }
    // An app closes, and a clipboard manager takes over what it held: what the person copied, now or before.
    for t in ["PIN 1234", "first"] { let f = world(); let mut d = on(&f); copies(&f, "first"); act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); copies(&f, "PIN 1234"); f.0.borrow_mut().copying = Some(t); let r = act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); assert!(r["copied"].is_null()); assert_eq!(r["same"], true); assert_eq!(own(&mut d, &json!(3)), Err("not_yours")); }
    let f = world(); let mut d = on(&f); { let mut w = f.0.borrow_mut(); w.sick = Some("stamp"); w.copying = Some("x"); } assert!(act(&mut d, json!({"kind": "tap", "i": 2})).unwrap()["copied"].is_null(), "without a number nothing is ours"); assert_eq!(own(&mut d, &json!(1)), Err("not_yours"));
}
#[test] fn a_button_that_copies_a_little_later_still_counts() {
    let f = world(); f.0.borrow_mut().nodes[3].name = "Copy link".into(); let mut d = on(&f); f.0.borrow_mut().late = Some(("https://x.y", Duration::from_millis(900)));
    let r = act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); assert_eq!(own(&mut d, &r["copied"]).unwrap(), "https://x.y");
}
#[test] fn a_step_that_pastes_does_so_only_with_what_was_allowed() {
    let f = world(); let mut d = on(&f); copies(&f, "mine"); let keys = |d: &mut Driver<'_, Fake>, n: Value| act(d, json!({"kind": "keys", "keys": "ctrl+v", "paste": n})); keys(&mut d, json!(1)).unwrap(); let n = f.0.borrow().done.len();
    copies(&f, "SECRET"); assert_eq!(keys(&mut d, json!(1)), Err("not_yours")); assert_eq!(keys(&mut d, json!(0)), Err("not_yours")); f.0.borrow_mut().sick = Some("stamp"); assert_eq!(keys(&mut d, json!(2)), Err("not_yours")); assert_eq!(f.0.borrow().done.len(), n, "nothing was pressed");
}
#[test] fn whether_it_is_ours_is_told_without_reading_it() {
    let f = world(); let mut d = on(&f); f.0.borrow_mut().copying = Some("x"); let n = act(&mut d, json!({"kind": "tap", "i": 2})).unwrap()["copied"].clone(); f.0.borrow_mut().clip = Some(Err("secret".into()));
    let r = go(&mut d, json!({"cmd": "clip", "own": n, "check": true})).unwrap(); assert!(r["text"].is_null()); assert_eq!(r["number"], n); assert_eq!(own(&mut d, &n), Err("password"));
}
/// The last entry of `filmed` runs until this is gone.
struct Roll(Rc<RefCell<World>>); impl Drop for Roll { fn drop(&mut self) { self.0.borrow_mut().filmed.last_mut().unwrap().2 = false; } }
impl Film for Roll { fn end(self: Box<Self>) -> Result<(String, f64, Option<String>), String> { Ok(("/x.mp4".into(), 0.5, None)) } }
#[test] fn the_window_is_recorded_while_other_things_go_on() {
    let f = world(); let mut d = on(&f); let tape = |d: &mut _, k: &str| go(d, json!({"cmd": "tape", k: true, "ms": 5000})); assert_eq!(tape(&mut d, "stop"), Err("no_recording")); tape(&mut d, "x").unwrap(); let a = f.0.borrow().wins[0].area; assert_eq!(f.0.borrow().filmed, [(a, 5000, true)]);
    act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); let r = tape(&mut d, "stop").unwrap(); assert_eq!((&r["file"], &r["covered"], r["no_sound"].is_null()), (&json!("/x.mp4"), &json!(false), true)); assert_eq!(tape(&mut d, "stop"), Err("no_recording"));
    // A message of another app over it, a takeover, and someone else at the desktop.
    tape(&mut d, "x").unwrap(); f.0.borrow_mut().wins.insert(0, win(77, 99, a, "dunst")); let _ = go(&mut d, json!({"cmd": "apps"})); f.0.borrow_mut().wins.remove(0); assert_eq!(tape(&mut d, "stop").unwrap()["covered"], true);
    for q in [json!({"cmd": "forget"}), json!({"cmd": "tape", "drop": true}), json!({"cmd": "hand", "kind": "key", "key": "a"})] { tape(&mut d, "x").unwrap(); let _ = go(&mut d, q); assert!(!f.0.borrow().filmed.last().unwrap().2, "nothing runs on"); assert_eq!(tape(&mut d, "stop"), Err("no_recording")); }
    f.0.borrow_mut().sick = Some("film"); assert_eq!(tape(&mut d, "x"), Err("no_recording"));
}

/// A click pastes what the person copied: into the box, or somewhere else.
fn pasted(t: &str, edit: bool, change: impl Fn(&mut World)) -> (Fake, Driver<'static, Fake>, Result<Value, &'static str>) { let f = world(); let mut d = on(&f); copies(&f, t); { let mut w = f.0.borrow_mut(); w.nodes[2].value = "Dear Ana ".into(); w.pasting = Some((t.trim_start_matches("secret:").into(), if edit { 2 } else { 4 }, edit)); change(&mut w); } let r = act(&mut d, json!({"kind": "tap", "i": 2})); (f, d, r) }
#[test] fn only_what_this_step_changed_is_taken_back() {
    let undos = |f: &Fake| f.0.borrow().done.iter().filter(|i| matches!(i, Input::Keys(k) if k == "ctrl+z")).count();
    // They copied it from the box where the cursor is, and the step brought it up elsewhere.
    let (f, _, r) = pasted("the PIN is 4711", false, |w| { w.cursor = Some(2); w.nodes[2].value = "the PIN is 4711".into(); }); let r = r.unwrap(); assert!(r["screen"]["theirs"] == true && r["screen"]["undone"].is_null(), "{r}"); assert_eq!((undos(&f), f.0.borrow().nodes[2].value.as_str(), f.0.borrow().wrote.len()), (0, "the PIN is 4711", 0));
    // It could not be taken back in an earlier step. The next steps change nothing, or only what the agent means to.
    let (f, mut d, _) = pasted("the PIN is 4711", true, |w| { w.cursor = Some(2); w.firm = true; w.takes = false; w.smooth = true; w.nodes[2].role = "TextArea"; }); assert_eq!(undos(&f), 1); let held = f.0.borrow().nodes[2].value.clone(); { let mut w = f.0.borrow_mut(); w.firm = false; w.takes = true; w.pasting = None; w.nodes[2].value = held.clone() + " and their own words"; }
    for i in [2, 1] { let r = act(&mut d, json!({"kind": "tap", "i": i})).unwrap(); assert!(r["screen"]["theirs"] == true && r["screen"]["undone"].is_null()); } act(&mut d, json!({"kind": "type", "i": 1, "text": "mine"})).unwrap(); assert_eq!((undos(&f), f.0.borrow().nodes[2].value.as_str()), (1, "mine"));
    // Undo went further than the paste: their text comes back, even where that could lose its look.
    let (f, _, r) = pasted("the PIN is 4711", true, |w| { w.cursor = Some(2); w.far = true; w.smooth = true; w.nodes[2].role = "TextArea"; }); assert_eq!((r.unwrap()["screen"]["undone"] == true, f.0.borrow().nodes[2].value.as_str()), (true, "Dear Ana "));
}
#[test] fn a_long_draft_is_put_back_as_it_was() {
    let d = "Dear Ana 👍,\r\nthanks for the beans.\n"; let go = |t: &str, spot, change: &dyn Fn(&mut World)| { let (f, _, r) = pasted(t, true, |w| { w.nodes[2].role = "TextArea"; w.nodes[2].value = d.into(); w.cursor = Some(2); w.firm = true; w.spot = spot; change(w); }); let r = r.unwrap(); assert!(!r.to_string().contains("4711"), "{r}"); let w = f.0.borrow(); (r["screen"]["undone"] == true, w.nodes[2].value.clone(), w.wrote.len()) };
    // Only what came is taken out, so bold words stay: at the end, in the middle, and next to the same letters.
    for spot in [None, Some((5, 5)), Some((13, 13)), Some((0, 0))] { assert_eq!(go("the PIN is 4711", spot, &|_| {}), (true, d.into(), 0), "{spot:?}"); } assert_eq!(go("D4711D", Some((1, 1)), &|_| {}), (true, d.into(), 0));
    // It took the place of marked words, or the cursor is elsewhere, or nothing can be marked: then the old text is put in again.
    assert_eq!(go("the PIN is 4711", Some((5, 8)), &|_| {}), (true, d.into(), 1)); assert_eq!(go("the PIN is 4711", Some((0, 30)), &|_| {}), (true, d.into(), 1)); assert_eq!(go("the PIN is 4711", None, &|w| w.cursor = None), (true, d.into(), 1)); assert_eq!(go("the PIN is 4711", None, &|w| w.smooth = true), (true, d.into(), 1));
    // The marked words have letters in common with it, or the app writes it another way, or the box is full.
    for (old, spot, copied, put) in [("Dear Paul", (5, 9), "PIN 4711", "PIN 4711"), ("Dear Bea", (5, 8), "4711 for Ana", "4711 for Ana"), ("Dear Paul", (5, 9), "PIN 4711 is it, Pal", "PIN 4711 is it, Pal"), ("Dear Ana ", (9, 9), "it's \"4711\"", "it’s “4711”"), ("Dear tom", (5, 8), "the PIN is 4711 7", "the PIN is 4711")] {
        for role in ["TextArea", "TextField"] { let at = |w: &mut World| { w.nodes[2].role = role; w.nodes[2].value = old.into(); w.spot = Some(spot); w.pasting = Some((put.into(), 2, true)); }; assert_eq!(go(&format!("secret:{copied}"), None, &at), (true, old.into(), if spot.0 == spot.1 && role == "TextArea" { 0 } else { 1 }), "{put} over {old}"); }
    }
    // The app takes the space away with it, or more than that, which nobody can tell from a person's hand.
    assert_eq!(go("the PIN is 4711", Some((5, 5)), &|w| w.neat = 1), (true, d.into(), 1)); let (_, _, r) = pasted("the PIN is 4711", true, |w| { w.nodes[2].role = "TextArea"; w.nodes[2].value = d.into(); w.cursor = Some(2); w.spot = Some((5, 5)); w.neat = 3; }); let r = r.unwrap(); assert!(r["screen"]["undone"].is_null() && r["screen"]["lost"] == true, "{r}");
    // What a person changes meanwhile stays as they made it, also when it is only a sign or a capital.
    for (key, change, seen) in [("delete", (|t| t.replace("beans.", "beans!")) as Hand, false), ("delete", |t| t.replace("thanks", "Thanks"), false), ("delete", |t| t.replace("Ana 👍,", "Ana 👍"), false), ("delete", |t| t.replace("the beans", "the red beans"), false), ("ctrl+z", |t| t.replace("the PIN is 4711", "").replace("beans.", "beans!"), false), ("ctrl+z", |t| t.replace("the PIN is 4711", "").replace("thanks", "Thanks"), false), ("ctrl+z", |t| t.replace("the PIN is 4711", "").replace("the beans", "the red beans"), false), ("ctrl+z", |t| t.replace("the PIN is 4711", "").replace("thanks ", ""), true)] {
        let got = go("the PIN is 4711", None, &|w| { w.smooth = key == "ctrl+z"; w.helper = Some((key, change, seen)); }); assert_eq!(got, (false, change(d), 0), "after {key}");
    }
    // Something else came with it, which may be from the person.
    let (undone, held, wrote) = go("secret:the PIN is 4711", None, &|w| w.pasting = Some(("the PIN is 4711 and my own words".into(), 2, true))); assert_eq!((undone, wrote, held.ends_with("4711 and my own words")), (false, 0, true));
    // Then it is said whether words of theirs may be missing.
    for (spot, lost) in [(None, false), (Some((0, 0)), false), (Some((5, 8)), true), (Some((0, 30)), true)] { let (_, _, r) = pasted("secret:the PIN is 4711", true, |w| { w.nodes[2].role = "TextArea"; w.nodes[2].value = d.into(); w.spot = spot; w.pasting = Some(("the PIN is 4711 and my own words".into(), 2, true)); }); let r = r.unwrap(); assert_eq!((r["screen"]["undone"].is_null(), r["screen"]["lost"] == true), (true, lost), "{spot:?} {r}"); }
}
#[test] fn what_comes_late_or_by_hovering_or_before_a_restart_is_hidden_too() {
    let keys = |f: &Fake| f.0.borrow().done.iter().filter(|i| matches!(i, Input::Keys(_))).count();
    // It comes up only while the next step scrolls. That step has nothing to take back.
    let (f, mut d, r) = pasted("the PIN is 4711", false, |w| w.pasting = None); assert!(r.unwrap()["screen"]["theirs"].is_null()); let n = go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["number"].clone(); f.0.borrow_mut().pasting = Some(("the PIN is 4711".into(), 2, true)); f.0.borrow_mut().slow_paste = true;
    let r = act(&mut d, json!({"kind": "scroll", "dir": "down", "screen": n})).unwrap(); assert!(r["screen"]["theirs"] == true && r["screen"]["undone"].is_null() && !r.to_string().contains("4711"), "{r}"); assert_eq!(keys(&f), 0);
    let f = world(); let mut d = on(&f); copies(&f, "the PIN is 4711"); f.0.borrow_mut().pasting = Some(("the PIN is 4711".into(), 4, false)); let r = act(&mut d, json!({"kind": "hover", "i": 2})).unwrap(); assert!(r["screen"]["theirs"] == true && !r.to_string().contains("4711"), "{r}"); assert_eq!(keys(&f), 0);
    let f = world(); f.0.borrow_mut().nodes[4].name = "the PIN is 4711".into(); copies(&f, "the PIN is 4711"); let mut d = on(&f); assert!(go(&mut d, json!({"cmd": "look"})).unwrap().to_string().contains("4711"), "what they copied it from can be read");
}
/// What the driver says of its own is kept as plan6 does, and given to the next one.
#[test] fn the_next_driver_goes_on_hiding() {
    let key = "00112233445566778899aabbccddeeff"; let told: Rc<RefCell<Vec<(Value, usize)>>> = Default::default(); let mut last = Value::Null;
    let f = world(); copies(&f, "the PIN is 4711"); f.0.borrow_mut().pasting = Some(("the PIN is 4711".into(), 4, false)); let mut d = on(&f); let (to, w) = (told.clone(), f.clone()); d.tell = Box::new(move |v| { to.borrow_mut().push((v, w.0.borrow().done.len())); true }); 
    assert_eq!(go(&mut d, json!({"cmd": "marks", "key": "x"})).unwrap_err(), "bad_marks"); go(&mut d, json!({"cmd": "marks", "key": key})).unwrap(); let r = act(&mut d, json!({"kind": "tap", "i": 1})).unwrap(); assert!(r["screen"]["theirs"] == true && !r.to_string().contains("4711"), "{r}"); assert_eq!(told.borrow()[0].1, 0, "before the step, not after it"); go(&mut d, json!({"cmd": "forget"})).unwrap();
    told.borrow_mut().push((json!({"marks": d.guard.save()}), 0)); let late = told.borrow()[0].0.clone(); for (v, _) in told.borrow().iter() { last = v["marks"].clone(); } assert!(!last.to_string().contains("PIN"));
    // Its end is known, or only that the step was made; and by now they copied something else.
    for m in [last, late["marks"].clone()] { copies(&f, "other words"); let mut d = on(&f); go(&mut d, json!({"cmd": "marks", "key": key, "marks": m})).unwrap(); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert!(!r.to_string().contains("4711") && r.to_string().contains("(hidden)") && r["screen"]["theirs"].is_null(), "{r}"); }
}
/// The driver says that it only guesses, but not in the screen what it hides. That is for the owner alone.
#[test] fn the_owner_can_settle_what_is_only_a_guess() {
    let key = "00112233445566778899aabbccddeeff"; let f = world(); copies(&f, "the PIN is 4711"); f.0.borrow_mut().pasting = Some(("the PIN is 4711".into(), 4, false)); let mut d = on(&f); go(&mut d, json!({"cmd": "marks", "key": key})).unwrap(); let r = act(&mut d, json!({"kind": "tap", "i": 1})).unwrap(); assert!(r["screen"]["unsure"].is_null()); let m = d.guard.save();
    for yes in [false, true] {
        copies(&f, "other words"); let mut d = on(&f); go(&mut d, json!({"cmd": "marks", "key": key, "marks": m})).unwrap(); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert!(r["screen"]["unsure"] == true && !r.to_string().contains("4711"), "{r}");
        let q = go(&mut d, json!({"cmd": "unsure"})).unwrap(); assert_eq!(q["texts"].as_array().unwrap().len(), 1, "{q}"); assert!(q["texts"][0].as_str().unwrap().contains("the PIN is 4711"), "{q}"); assert_eq!(go(&mut d, json!({"cmd": "settle", "ids": "x", "yes": true})).unwrap_err(), "bad_request");
        assert_eq!(q["keys"].as_array().unwrap().len(), 1, "one for each text: {q}"); assert_eq!(go(&mut d, json!({"cmd": "settle", "ids": q["ids"], "yes": true})).unwrap_err(), "bad_request", "a yes to which texts?");
        go(&mut d, json!({"cmd": "settle", "ids": q["ids"], "yes": true, "texts": ""})).unwrap(); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert!(r["screen"]["unsure"] == true && !r.to_string().contains("4711"), "a yes to none of them: {r}");
        go(&mut d, json!({"cmd": "settle", "ids": q["ids"], "yes": yes, "texts": q["keys"][0]})).unwrap(); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert!(r["screen"]["unsure"].is_null()); assert_eq!(r.to_string().contains("4711"), yes, "{r}"); assert_eq!(go(&mut d, json!({"cmd": "unsure"})).unwrap()["texts"], json!([])); for own in [false, true] { go(&mut d, json!({"cmd": "whose", "own": own})).unwrap(); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert_eq!(r.to_string().contains("4711"), yes && own, "own: {own}, {r}"); } assert!(!d.guard.save().to_string().contains("4711"));
    }
}
/// Hiding a text must not hide from plan6 that the owner is needed. It hears that, and never the text.
#[test] fn what_is_hidden_is_searched_for_a_security_check() {
    let key = "00112233445566778899aabbccddeeff"; let f = world(); copies(&f, "our secret blue doors"); f.0.borrow_mut().pasting = Some(("our secret blue doors".into(), 4, false)); let mut d = on(&f); go(&mut d, json!({"cmd": "marks", "key": key})).unwrap(); act(&mut d, json!({"kind": "tap", "i": 1})).unwrap(); let m = d.guard.save(); copies(&f, "other words");
    let stops = json!({"cmd": "stops", "words": ["verify your identity", "captcha"], "risky": ["delete", "post"], "harmless": ["post office"]});
    for (text, pass, told, want) in [("Verify your identity", false, true, json!("check")), ("verify_your_identity", false, true, json!("check")), ("Your orders are ready", false, true, Value::Null), ("Your orders are ready", false, false, json!("check")), ("Your orders are ready", true, true, json!("password")), ("Delete all my orders", false, true, Value::Null), ("The post office opened", false, true, Value::Null)] {
        { let mut w = f.0.borrow_mut(); w.nodes[4].name = text.into(); w.nodes[4].password = pass; } let mut d = on(&f); go(&mut d, json!({"cmd": "marks", "key": key, "marks": m})).unwrap(); if told { go(&mut d, stops.clone()).unwrap(); }
        let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert!(r.to_string().contains("(hidden)") && !r.to_string().contains(text), "{r}"); assert_eq!(r["screen"]["stop"], want, "{text} {pass} {told}"); let risky = if !told || text.starts_with("Delete") { json!(true) } else { Value::Null }; assert_eq!(r["screen"]["risky"], risky, "{text} {told}");
        // It holds after a no, for every goal, and also when a step is refused.
        let q = go(&mut d, json!({"cmd": "unsure"})).unwrap(); go(&mut d, json!({"cmd": "settle", "ids": q["ids"], "yes": false})).unwrap(); for own in [true, false] { go(&mut d, json!({"cmd": "whose", "own": own})).unwrap(); assert_eq!(go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["stop"], want, "{text} after a no"); }
    }
    // What is shown is left to plan6, and wrong words are refused.
    let f = world(); f.0.borrow_mut().nodes[4].name = "Verify your identity".into(); let mut d = on(&f); assert!(go(&mut d, json!({"cmd": "look"})).unwrap()["screen"]["stop"].is_null()); for w in [json!(null), json!("captcha"), json!([1])] { for k in ["words", "risky", "harmless"] { let mut q = stops.clone(); q[k] = w.clone(); assert_eq!(go(&mut d, q).unwrap_err(), "bad_request"); } }
}
/// Nobody can say yes to a text that is too long to show, so its box stays hidden. A yes to its name would change nothing, and is not asked for.
#[test] fn a_place_with_a_text_too_long_to_show_is_not_in_the_question() {
    let key = "00112233445566778899aabbccddeeff"; let f = world(); copies(&f, "the PIN is 4711"); f.0.borrow_mut().pasting = Some(("the PIN is 4711".into(), 2, true)); { let mut w = f.0.borrow_mut(); (w.firm, w.takes) = (true, false); } let mut d = on(&f); go(&mut d, json!({"cmd": "marks", "key": key})).unwrap(); act(&mut d, json!({"kind": "tap", "i": 1})).unwrap(); let m = d.guard.save(); copies(&f, "other words");
    for (n, asked) in [(10_000, true), (10_001, false)] { f.0.borrow_mut().nodes[2].value = "\u{e4}".repeat(n); let mut d = on(&f); go(&mut d, json!({"cmd": "marks", "key": key, "marks": m})).unwrap(); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert!(r.to_string().contains("(hidden)") && !r.to_string().contains("\u{e4}"), "{n} {}", r.to_string().chars().take(500).collect::<String>());
        let q = go(&mut d, json!({"cmd": "unsure"})).unwrap(); assert_eq!((r["screen"]["unsure"] == true, q["texts"].as_array().unwrap().is_empty(), &q["long"]), (asked, !asked, &json!(!asked as usize)), "{n}");
        go(&mut d, json!({"cmd": "settle", "ids": q["ids"], "yes": true, "texts": q["keys"].as_array().unwrap().iter().map(|k| k.as_str().unwrap()).collect::<String>()})).unwrap(); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert_eq!((r.to_string().contains("(hidden)"), r["screen"]["unsure"] == true), (!asked, false), "after a yes nothing is left to ask, {n}"); }
}
/// It stands outside of the text boxes, and after the break the first look finds another page, where it says more.
#[test] fn the_first_look_after_a_break_knows_what_is_in_the_clipboard() {
    let key = "00112233445566778899aabbccddeeff"; let f = world(); copies(&f, "the PIN is 4711"); f.0.borrow_mut().pasting = Some(("the PIN is 4711".into(), 4, false)); let mut d = on(&f); go(&mut d, json!({"cmd": "marks", "key": key})).unwrap(); act(&mut d, json!({"kind": "tap", "i": 1})).unwrap(); let m = d.guard.save();
    for (k, n) in f.0.borrow_mut().nodes.iter_mut().enumerate() { if k == 4 { n.name = "You wrote: the PIN is 4711, ok?".into(); } else if !n.name.is_empty() { n.name = format!("other {k}"); } }
    let mut d = on(&f); go(&mut d, json!({"cmd": "marks", "key": key, "marks": m})).unwrap(); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert!(!r.to_string().contains("4711") && r.to_string().contains("(hidden)"), "{r}");
}
/// Windows and the Mac only count the copies. After logging out the count can begin anew, and another copy gets the number of an old one.
#[test] fn only_linux_can_say_that_it_is_still_the_same_copy() {
    let key = "00112233445566778899aabbccddeeff"; for (kind, known) in [("linux", true), ("windows", false), ("macos", false)] {
        let f = world(); f.0.borrow_mut().kind = kind; copies(&f, "the PIN is 4711"); f.0.borrow_mut().pasting = Some(("the PIN is 4711".into(), 4, false)); let mut d = on(&f); go(&mut d, json!({"cmd": "marks", "key": key})).unwrap(); act(&mut d, json!({"kind": "tap", "i": 1})).unwrap(); let m = d.guard.save();
        // Another text of the same length, under the number that the first one had.
        copies(&f, "the tea is cold"); let n = f.0.borrow().copies; f.0.borrow_mut().copies = n - 1; let mut d = on(&f); go(&mut d, json!({"cmd": "marks", "key": key, "marks": m})).unwrap(); let r = go(&mut d, json!({"cmd": "look"})).unwrap();
        assert_eq!(r.to_string().contains("4711"), known, "{kind}: the system's word counts only where it can be trusted: {r}"); assert_eq!(r["screen"]["unsure"] == true, !known, "{kind}");
    }
}
#[test] fn the_app_that_started_us_is_never_read_or_used() {
    let f = world(); f.0.borrow_mut().hosts = vec![3, 7]; let mut d = on(&f); let r = go(&mut d, json!({"cmd": "look", "shot": true})).unwrap(); let s = &r["screen"]; assert_eq!((s["app"].as_str(), s["title"].as_str(), s["elements"].as_array().unwrap().len()), (Some(""), Some(""), 0)); assert!(!s.to_string().contains("Hello") && !s.to_string().contains("w1"));
    let grey = picture::cut_to(&Image { width: 1000, height: 800, rgba: vec![255; 1000 * 800 * 4] }, &d.desk.area().unwrap(), &d.desk.area().unwrap(), Some(&[([300, 300, 900, 700], false), ([100, 100, 500, 400], false)]), 1280.0); assert_eq!(r["shot"], json!(base64::engine::general_purpose::STANDARD.encode(picture::jpeg(&grey).unwrap())), "nor in the picture");
    let n = s["number"].clone(); assert!(act(&mut d, json!({"kind": "keys", "keys": "ctrl+s", "screen": n})).is_err() && f.0.borrow().done.is_empty()); assert_eq!(act(&mut d, json!({"kind": "open", "app": "app"})).unwrap_err(), "no_app"); assert!(f.0.borrow().raised.is_empty());
    assert_eq!(act(&mut d, json!({"kind": "open", "app": "other"})).unwrap()["screen"]["app"], "other");
    // The desktop itself starts everything, and is no such app.
    let f = world(); { let mut w = f.0.borrow_mut(); w.hosts = vec![7]; w.wins[0].class = "Explorer".into(); } assert_eq!(names(&go(&mut on(&f), json!({"cmd": "look"})).unwrap()).len(), 3);
}
#[test] fn only_the_nearest_app_above_us_is_the_one_that_started_us() {
    // The browser (7) opened a link that started the app (20), which started us over a shell (3).
    let app = |w: &mut World| w.wins.push(win(60, 20, [600, 100, 900, 400], "starter")); let front = |f: &Fake, id| f.0.borrow_mut().front = Some(id); let seen = |d: &mut Driver<'_, Fake>| go(d, json!({"cmd": "look"})).unwrap()["screen"]["app"].as_str().unwrap().to_string();
    let f = world(); { let mut w = f.0.borrow_mut(); w.hosts = vec![3, 20, 7]; app(&mut w); } let mut d = on(&f); assert_eq!(seen(&mut d), "app", "the browser can be used"); front(&f, 60); assert_eq!(seen(&mut d), ""); assert_eq!(act(&mut d, json!({"kind": "open", "app": "app"})).unwrap()["screen"]["app"], "app"); front(&f, 60); assert_eq!(act(&mut d, json!({"kind": "open", "app": "starter"})).unwrap_err(), "no_app");
    // It is minimized or hidden when we look first.
    let f = world(); { let mut w = f.0.borrow_mut(); w.hosts = vec![3, 20, 7]; w.away = vec![20]; } let mut d = on(&f); assert_eq!(seen(&mut d), "app"); { let mut w = f.0.borrow_mut(); w.away.clear(); app(&mut w); } front(&f, 60); assert_eq!(seen(&mut d), "");
    // It gets its window only later, and closes it again: then the browser is not taken for it either.
    let f = world(); f.0.borrow_mut().hosts = vec![3, 20, 7]; let mut d = on(&f); assert_eq!(seen(&mut d), ""); app(&mut f.0.borrow_mut()); assert_eq!(seen(&mut d), "app"); f.0.borrow_mut().wins.retain(|w| w.pid != 20); assert_eq!(seen(&mut d), "app");
    // The desktop is the nearest one: what is above it did not start us.
    let f = world(); { let mut w = f.0.borrow_mut(); w.hosts = vec![20, 7]; app(&mut w); w.wins.last_mut().unwrap().class = "Explorer".into(); } let mut d = on(&f); assert_eq!(seen(&mut d), "app"); front(&f, 60); assert_eq!(seen(&mut d), "Explorer");
    // Nothing is known about the windows: rather none of them.
    let f = world(); { let mut w = f.0.borrow_mut(); w.hosts = vec![3, 20, 7]; w.sick = Some("housed"); } assert_eq!(seen(&mut on(&f)), "");
}
#[test] fn what_the_person_copied_never_leaves_when_a_step_pasted_it() {
    for (t, edit) in [("the PIN is 4711", true), ("the PIN is 4711", false), ("secret:hunter2 and more", true), ("7", true)] {
        let (f, _, r) = pasted(t, edit, |_| {}); let r = r.unwrap(); assert_eq!(r["screen"]["theirs"], true, "{t}"); assert_eq!(r["screen"]["undone"] == true, edit); let s = r.to_string(); assert!(!s.contains("4711") && !s.contains("hunter2") && !s.contains("Ana 7"), "{s}"); assert_eq!(f.0.borrow().nodes[2].value, "Dear Ana ", "taken back");
        assert_eq!(names(&r)[if edit { 0 } else { 2 }], if edit { "Dear Ana " } else { HIDDEN });
    }
    // Undo does nothing here, so the text is put back.
    let (f, _, r) = pasted("the PIN is 4711", true, |w| w.firm = true); assert_eq!((r.unwrap()["screen"]["undone"] == true, f.0.borrow().nodes[2].value.as_str()), (true, "Dear Ana "));
    let (f, mut d, r) = pasted("the PIN is 4711", true, |w| { w.firm = true; w.takes = false; w.smooth = true; w.nodes[2].role = "TextArea"; w.wins[0].title = "the PIN is 4711 - Notes".into(); }); let r = r.unwrap(); assert!(r["screen"]["undone"].is_null() && f.0.borrow().nodes[2].value.contains("4711")); assert!(!r.to_string().contains("4711"));
    assert_eq!(HIDDEN, "(hidden)", "an outside agent must not learn what it is"); let l = go(&mut d, json!({"cmd": "look", "shot": true})).unwrap(); assert_eq!((&l["screen"]["title"], l["screen"]["theirs"] == true), (&json!(HIDDEN), true), "until somebody dealt with it"); assert_eq!(go(&mut d, json!({"cmd": "text", "i": 1, "screen": l["screen"]["number"]})), Err("theirs")); go(&mut d, json!({"cmd": "forget"})).unwrap();
    let l = go(&mut d, json!({"cmd": "look"})).unwrap(); assert!(!l.to_string().contains("4711") && l["screen"]["theirs"].is_null(), "the next goal does not see it either");
}
#[test] fn a_picture_hides_it_too() {
    let (_, mut d, r) = pasted("the PIN is 4711", false, |_| {}); r.unwrap(); let dark = |d: &mut Driver<'_, Fake>| { let r = go(d, json!({"cmd": "look", "shot": true})).unwrap(); r["shot"].as_str().unwrap().len() };
    let a = dark(&mut d); let n = d.stamp(); go(&mut d, json!({"cmd": "lend", "number": n})).unwrap(); assert_ne!(a, dark(&mut d), "a black field is gone");
}
#[test] fn after_a_yes_it_is_shown_and_no_other_text_is() {
    let (f, mut d, _) = pasted("the PIN is 4711", false, |_| {}); assert_eq!(go(&mut d, json!({"cmd": "lend", "number": 7})), Err("not_yours")); assert_eq!(go(&mut d, json!({"cmd": "lend"})), Err("not_yours")); go(&mut d, json!({"cmd": "lend", "number": 1})).unwrap(); let r = go(&mut d, json!({"cmd": "look"})).unwrap(); assert!(r.to_string().contains("4711") && r["screen"]["theirs"].is_null());
    f.0.borrow_mut().nodes[4].name = "x".into(); let r = act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); assert!(r["screen"]["theirs"].is_null()); copies(&f, "another secret text"); f.0.borrow_mut().pasting = Some(("another secret text".into(), 4, false)); assert_eq!(act(&mut d, json!({"kind": "tap", "i": 2})).unwrap()["screen"]["theirs"], true);
}
#[test] fn a_paste_that_was_allowed_or_is_the_agents_own_is_shown() {
    let (_, _, r) = pasted("the PIN is 4711", true, |w| w.pasting = None); assert!(r.unwrap()["screen"]["theirs"].is_null());
    let f = world(); let mut d = on(&f); copies(&f, "the PIN is 4711"); f.0.borrow_mut().pasting = Some(("the PIN is 4711".into(), 2, true)); assert!(act(&mut d, json!({"kind": "keys", "keys": "ctrl+v", "paste": 1})).unwrap()["screen"]["theirs"].is_null());
    let f = world(); let mut d = on(&f); f.0.borrow_mut().copying = Some("https://x.y/post"); act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); { let mut w = f.0.borrow_mut(); w.copying = None; w.pasting = Some(("https://x.y/post".into(), 2, true)); } assert!(act(&mut d, json!({"kind": "tap", "i": 2})).unwrap()["screen"]["theirs"].is_null());
}
#[test] fn without_a_number_nothing_is_given_out_and_a_paste_is_still_found() { let f = world(); let mut d = on(&f); f.0.borrow_mut().sick = Some("stamp"); f.0.borrow_mut().clip = Some(Ok("the PIN is 4711".into())); assert_eq!(go(&mut d, json!({"cmd": "clip"})), Err("no_clip")); f.0.borrow_mut().pasting = Some(("the PIN is 4711".into(), 4, false)); let r = act(&mut d, json!({"kind": "tap", "i": 2})).unwrap(); assert_eq!(r["screen"]["theirs"], true); }
