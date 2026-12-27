use super::*;
use crate::{device::{Act, Acted}, screen::{Screen, Shot}};
#[derive(Default)]
struct Fake(Vec<String>, bool, Kind);
impl Device for Fake {
    fn kind(&self) -> Kind { self.2 }
    fn look(&mut self, _: bool) -> Result<(Screen, Option<Shot>), DeviceError> { Ok((Screen { number: 1, app: "bank".into(), size: [720, 1280], ..Default::default() }, None)) }
    fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { unreachable!() }
    fn text(&mut self, _: usize, _: u64) -> Result<String, DeviceError> { panic!("nobody reads texts here") }
    fn act(&mut self, _: &Act, _: u64, _: bool) -> Result<Acted, DeviceError> { panic!("only what the person does") }
    fn hand(&mut self, h: &Hand) -> Result<(), DeviceError> {
        if self.1 { return Err(DeviceError::Refused { code: "x".into(), why: "x".into(), screen: None }); }
        self.0.push(match h { Hand::Down { x, y, button } => format!("{}down {x} {y}", button.clone().map_or(String::new(), |b| b + " ")), Hand::Move { x, y } => format!("move {x} {y}"), Hand::Up { x, y, button } => format!("{}up {x} {y}", button.clone().map_or(String::new(), |b| b + " ")), Hand::Wheel { x, y, dx, dy } => format!("wheel {x} {y} {dx} {dy}"), Hand::Keys { keys } => format!("keys {keys}"), Hand::Key { key } => format!("key {key}"), Hand::Text { text } => format!("text {text}") }); Ok(())
    }
}
fn all(v: Value) -> Vec<String> { on(Kind::Android, v) }
fn on(k: Kind, v: Value) -> Vec<String> { let (mut p, mut h) = (Fake(vec![], false, k), Hands::default()); for i in v.as_array().unwrap() { h.input(&mut p, serde_json::from_value(i.clone()).unwrap()).unwrap(); } h.lift(&mut p).unwrap(); p.0 }
fn mouse(a: &str, x: f64, y: f64) -> Value { json!({"t": "mouse", "action": a, "x": x, "y": y, "button": "left", "clickCount": 1, "modifiers": 0}) }
fn wheel(x: f64, y: f64, dx: f64, dy: f64) -> Value { json!({"t": "wheel", "x": x, "y": y, "dx": dx, "dy": dy}) }
fn press(k: &str, text: Option<&str>, m: i32) -> Value { let mut v = json!({"t": "key", "action": "down", "key": k, "code": k, "modifiers": m}); if let Some(t) = text { v["text"] = json!(t); } v }

#[test] fn taps_and_drags_reach_every_part_of_the_screen() { assert_eq!(all(json!([mouse("move", 1.0, 1.0), mouse("down", 100.4, 2.0), mouse("up", 100.4, 2.0), mouse("down", 300.0, 5.0), mouse("move", 300.0, 500.0), mouse("up", 300.0, 5000.0)])), ["down 100 2", "up 100 2", "down 300 5", "move 300 500", "up 300 1279"]); }
#[test] fn scrolling_is_one_long_movement_with_room() {
    assert_eq!(all(json!([wheel(300.0, 600.0, 0.0, 40.0), wheel(300.0, 600.0, 0.0, 40.0)])), ["down 300 600", "move 300 560", "move 300 520", "up 300 520"]);
    let l = all(json!([wheel(300.0, 600.0, 0.0, 900.0)])); assert!(l.len() > 8 && l[0] == "down 300 1053", "{l:?}"); assert_eq!(all(json!([wheel(300.0, 1200.0, 0.0, -40.0)]))[0], "down 300 1086", "away from the edge");
}
#[test] fn a_swipe_from_an_edge_stays_there() {
    assert_eq!(all(json!([wheel(300.0, 20.0, 0.0, -40.0), wheel(300.0, 60.0, 0.0, -40.0)])), ["down 300 0", "move 300 40", "move 300 80", "up 300 80"]); // notifications
    assert_eq!(all(json!([wheel(300.0, 1270.0, 0.0, 40.0)]))[0], "down 300 1279"); assert_eq!(all(json!([wheel(5.0, 600.0, -40.0, 0.0)])), ["down 0 600", "move 40 600", "up 40 600"]); // home, back
}
#[test] fn typing_keys_and_shortcuts() {
    assert_eq!(all(json!([{"t": "text", "text": "héllo"}, press("a", Some("a"), 0), press("Enter", Some("\r"), 0), press("Backspace", None, 0), press("Escape", None, 0), press("v", Some("v"), 2), press("a", None, 4), press("q", Some("q"), 4), press("F5", None, 0), {"t": "key", "action": "up", "key": "a", "code": "a", "modifiers": 0}])),
        ["text héllo", "text a", "key enter", "key backspace", "key back", "key ctrl_v", "key ctrl_a"]);
}
#[test] fn a_desktop_gets_the_mouse_as_it_is() {
    let b = |a: &str, x: f64, button: &str| { let mut m = mouse(a, x, 9.0); m["button"] = json!(button); m };
    assert_eq!(on(Kind::Linux, json!([b("move", 1.0, "none"), b("down", 5.0, "right"), b("up", 5.0, "right"), b("down", 5.0, "left"), b("move", 9999.0, "left"), wheel(3.0, 4.0, 0.0, -120.0)])),
        ["move 1 9", "right down 5 9", "right up 5 9", "left down 5 9", "move 719 9", "wheel 3 4 0 -120", "left up 719 9"], "a held button is let go at the end");
    assert_eq!(on(Kind::Linux, json!([b("up", 5.0, "left"), b("spin", 5.0, "left"), wheel(1.0, 1.0, 0.0, 1e9)])), ["wheel 1 1 0 5000"]);
}
#[test] fn a_desktop_gets_shortcuts_as_they_are() {
    let keys = json!([press("a", Some("a"), 0), press("A", Some("A"), 8), press("s", None, 2), press("c", None, 4), press("ArrowLeft", None, 9), press("Enter", Some("\r"), 0), press("F5", None, 0), press("@", Some("@"), 3), press("ArrowLeft", None, 4), press("Dead", None, 0), press(" ", Some(" "), 0), {"t": "key", "action": "up", "key": "a", "code": "a", "modifiers": 0}, {"t": "text", "text": "héllo"}, {"t": "text", "text": ""}]);
    let l = on(Kind::Windows, keys.clone()); assert_eq!(l, ["text a", "text A", "keys ctrl+s", "keys ctrl+c", "keys alt+shift+left", "keys enter", "keys f5", "text @", "keys meta+left", "text  ", "text héllo"]);
    assert_eq!(on(Kind::Macos, keys)[3], "keys meta+c");
}
#[test] fn a_refused_touch_does_not_end_the_takeover() { let mut p = Fake(vec![], true, Kind::Android); let mut h = Hands::default(); for a in ["down", "move", "up"] { h.input(&mut p, serde_json::from_value(mouse(a, 5.0, 5.0)).unwrap()).unwrap(); } }
#[test] fn boxes_are_described_without_their_text() {
    let f = field(&Element { text: "SECRET".into(), hint: "Email".into(), edit: true, area: [10, 100, 710, 180], ..Default::default() }); assert_eq!(f, json!({"x": 10, "y": 100, "w": 700, "h": 80, "kind": "email"})); assert_eq!(field(&Element { password: true, ..Default::default() })["kind"], "password");
}

#[test] fn letters_that_wait_go_in_one_and_all_else_keeps_its_place() {
    let k = |key: &str, m: f64| [Event::Input(Input::Key { action: "down".into(), key: key.into(), text: (key.chars().count() == 1).then(|| key.into()), modifiers: m }), Event::Input(Input::Key { action: "up".into(), key: key.into(), text: None, modifiers: m })];
    let tap = || Event::Input(Input::Mouse { action: "down".into(), x: 1.0, y: 1.0, button: "left".into() }); let mut row: VecDeque<Event> = VecDeque::new();
    for w in ["a", "Shift", "B", " "] { row.extend(k(w, if w == "B" { 8.0 } else { 0.0 })); } row.push_back(tap()); row.extend(k("c", 0.0)); row.extend(k("Backspace", 0.0)); row.extend(k("d", 0.0)); row.extend(k("a", 2.0)); row.extend(k("e", 0.0)); row.extend(k("é", 0.0)); row.extend(k("f", 0.0)); row.push_back(Event::Input(Input::Text { text: "gh".into() })); row.push_back(Event::Done); row.extend(k("x", 0.0));
    let mut out = vec![]; while let Some(e) = next(&mut row) { out.push(match e { Event::Input(Input::Text { text }) => format!("'{text}'"), Event::Input(Input::Mouse { .. }) => "tap".into(), Event::Input(Input::Key { action, key, modifiers, .. }) => { if action != "down" { continue; } format!("{key}{modifiers}") } Event::Done => "done".into(), _ => panic!() }); }
    assert_eq!(out, ["'aB '", "tap", "'c'", "Backspace0", "'d'", "a2", "'e'", "é0", "'fgh'", "done", "'x'"]);
    let mut row: VecDeque<Event> = (0..450).map(|_| Event::Input(Input::Text { text: "y".into() })).collect(); let mut n = vec![]; while let Some(Event::Input(Input::Text { text })) = next(&mut row) { n.push(text.len()); } assert_eq!(n, [200, 200, 50]);
}
