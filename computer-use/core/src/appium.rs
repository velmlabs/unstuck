//! Phones behind an Appium server (UiAutomator2 driver), over the W3C WebDriver protocol. Keeps the promises of our own driver; see android/driver/test/run.py.
use crate::{device::{Act, Acted, Device, DeviceError}, screen::{Element, Screen, Shot}};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde_json::{json, Value};
use std::{thread::sleep, time::{Duration, Instant}};

/// The same limits as our driver.
const CUT: usize = 300;
const MAX_ELEMENTS: usize = 250;
const QUIET: Duration = Duration::from_millis(300);

#[derive(Clone, PartialEq)]
struct Item { /** Where it is in the page source. */ path: String, window: usize, full: String, e: Element }
impl Item {
    /// Same thing in the same place, whatever it says about focus.
    fn same(&self, o: &Item) -> bool { let (a, b) = (&self.e, &o.e); a.kind == b.kind && a.area == b.area && a.id == b.id && a.label == b.label && a.hint == b.hint && (a.edit || self.full == o.full) && self.window == o.window }
}
/// One reading of the screen. Windows are listed from the top down.
#[derive(Clone, Default)]
struct Seen { screen: Screen, items: Vec<Item>, windows: Vec<(String, [i32; 4])>, keyboard: Option<[i32; 4]> }
impl Seen {
    /// Focus does not count as a change.
    fn like(&self, o: &Seen) -> bool { self.screen.app == o.screen.app && self.items.len() == o.items.len() && self.items.iter().zip(&o.items).all(|(a, b)| { let mut f = b.clone(); f.e.focused = a.e.focused; f.path.clone_from(&a.path); *a == f }) }
}
/// Who quotes text before it reaches the phone's shell. Appium itself only does so since December 2026.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Quotes { Appium, Us }

pub struct Appium { http: ureq::Agent, session: String, auth: Option<String>, last: Option<Seen>, count: u64, keyboard: String, quotes: Option<Quotes> }

fn refused(code: &str, why: &str) -> DeviceError { DeviceError::Refused { code: code.into(), why: why.into(), screen: None } }
fn quote(s: &str) -> String { format!("'{}'", s.replace('\'', r"'\''")) }
fn cut(s: &str) -> String { let mut n = 0; s.chars().take_while(|c| { n += c.len_utf16(); n <= CUT }).collect() }
fn area(s: &str) -> Option<[i32; 4]> { let v: Vec<i32> = s.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|x| x.parse().ok()).collect(); v.try_into().ok() }
fn holds(a: &[i32; 4], (x, y): (i32, i32)) -> bool { a[0] <= x && x < a[2] && a[1] <= y && y < a[3] }

/// The words inside a tappable row or card that has no name of its own.
fn inner(n: roxmltree::Node, b: &mut String) {
    for c in n.children().filter(|c| c.is_element() && c.attribute("displayed") != Some("false") && c.attribute("password") != Some("true")) {
        if b.chars().count() >= 120 { break; }
        match [c.attribute("content-desc"), c.attribute("text")].into_iter().flatten().find(|t| !t.is_empty()) { Some(t) => { if !b.is_empty() { *b += ", "; } *b += t; } None => inner(c, b) }
    }
}
fn walk(n: roxmltree::Node, path: &str, window: usize, s: &mut Seen) {
    if n.attribute("displayed") == Some("false") { return; }
    if s.items.len() >= MAX_ELEMENTS { s.screen.cut = true; return; }
    let a = |k| n.attribute(k).unwrap_or_default(); let is = |k| a(k) == "true"; let class = a("class"); let kind = class.rsplit('.').next().unwrap_or_default();
    let (password, hinting) = (is("password"), is("showing-hint")); let edit = kind.ends_with("EditText") || kind.ends_with("AutoCompleteTextView") || a("input-type").parse().is_ok_and(|t: i32| t != 0);
    let full = if password || hinting { "" } else { a("text") }; let hint = if hinting && a("hint").is_empty() { a("text") } else { a("hint") };
    let mut e = Element { kind: kind.into(), text: cut(full), label: cut(a("content-desc")), hint: cut(hint), id: a("resource-id").rsplit('/').next().unwrap_or_default().into(), edit, password, tap: is("clickable") || is("checkable"),
        scroll: is("scrollable"), checked: is("checked"), selected: is("selected"), focused: is("focused"), off: a("enabled") == "false", ..Element::default() };
    let long = full.encode_utf16().count(); if long > CUT { e.length = Some(long); }
    let named = !(e.text.is_empty() && e.label.is_empty() && e.hint.is_empty());
    if e.tap && !edit && !named { let mut b = String::new(); inner(n, &mut b); e.label = b.chars().take(120).collect(); }
    if let Some(b) = area(a("bounds")).filter(|b| b[0] < b[2] && b[1] < b[3]) { if named || edit || e.tap || e.scroll { e.area = b; e.i = s.items.len() + 1; s.items.push(Item { path: path.into(), window, full: full.into(), e }); } }
    for (k, c) in n.children().filter(|c| c.is_element()).enumerate() { walk(c, &format!("{path}/*[{}]", k + 1), window, s); }
}
/// `keyboard` is the package of the on-screen keyboard. Only windows of the app in front are listed, as with our driver.
fn read(xml: &str, app: &str, keyboard: &str) -> Result<Seen, DeviceError> {
    let d = roxmltree::Document::parse(xml).map_err(|e| DeviceError::Lost(format!("unreadable screen: {e}")))?; let r = d.root_element(); let mut s = Seen::default(); s.screen.app = app.into();
    let n = |k| r.attribute(k).and_then(|v| v.parse().ok()).unwrap_or(0); s.screen.size = [n("width"), n("height")];
    for (k, w) in r.children().filter(|c| c.is_element()).enumerate() {
        let (pkg, b) = (w.attribute("package").unwrap_or_default(), area(w.attribute("bounds").unwrap_or_default()).unwrap_or_default()); s.windows.push((pkg.into(), b));
        if pkg == keyboard && !keyboard.is_empty() && pkg != app { s.keyboard = Some(b); s.screen.keyboard = true; } else if pkg == app { walk(w, &format!("/hierarchy/*[{}]", k + 1), k, &mut s); }
    }
    s.screen.elements = s.items.iter().map(|i| i.e.clone()).collect(); Ok(s)
}
/// Models shrink large pictures without saying so, which moves every coordinate. So send one that fits all of them, with its size.
fn picture(png: &str) -> Result<Shot, DeviceError> {
    let bad = |e: String| DeviceError::Lost(format!("unreadable picture: {e}")); let mut p = image::load_from_memory(&B64.decode(png.trim()).map_err(|e| bad(e.to_string()))?).map_err(|e| bad(e.to_string()))?;
    if p.width().max(p.height()) > 1280 { p = p.resize(1280, 1280, image::imageops::FilterType::Triangle); }
    let p = p.to_rgb8(); let mut o = vec![]; image::codecs::jpeg::JpegEncoder::new_with_quality(&mut o, 80).encode_image(&p).map_err(|e| bad(e.to_string()))?;
    Ok(Shot { jpeg: B64.encode(o), size: [p.width() as i32, p.height() as i32] })
}

impl Appium {
    pub fn start(url: &str, capabilities: &serde_json::Map<String, Value>) -> Result<Appium, String> {
        let mut url = crate::models::address(url)?.trim_end_matches('/').to_string(); let mut auth = None;
        if let Some((scheme, rest)) = url.clone().split_once("://") { let host = rest.split('/').next().unwrap_or_default(); if let Some((who, _)) = host.rsplit_once('@') { auth = Some(format!("Basic {}", B64.encode(who))); url = format!("{scheme}://{}", &rest[who.len() + 1..]); } }
        let http = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(60)).redirects(0).try_proxy_from_env(!["://127.0.0.1", "://localhost", "://[::1]"].iter().any(|l| url.contains(l))).build();
        // The owner may take minutes to answer; the session has to outlive that.
        let mut caps = json!({"platformName": "Android", "appium:automationName": "UiAutomator2", "appium:noReset": true, "appium:newCommandTimeout": 3600}); for (k, v) in capabilities { caps[k] = v.clone(); }
        let mut a = Appium { http, session: url, auth, last: None, count: 0, keyboard: String::new(), quotes: None };
        let start = |e: DeviceError| match e { DeviceError::Refused { why, .. } | DeviceError::Lost(why) => format!("Appium: {why}") };
        let s = a.long("POST", "/session", Some(json!({"capabilities": {"alwaysMatch": caps}})), 240).map_err(start)?; let id = s["sessionId"].as_str().filter(|i| i.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))).ok_or("Appium did not start a session")?; a.session += &format!("/session/{id}");
        a.post("/appium/settings", json!({"settings": {"enableMultiWindows": true, "waitForIdleTimeout": 0, "waitForSelectorTimeout": 0, "ignoreUnimportantViews": false}})).map_err(start)?;
        a.keyboard = a.call("GET", "/ime/active_engine", None).map_err(start)?.as_str().unwrap_or_default().split('/').next().unwrap_or_default().into(); Ok(a)
    }
    /// Errors never repeat the address, which can hold a key.
    fn long(&self, how: &str, path: &str, body: Option<Value>, seconds: u64) -> Result<Value, DeviceError> {
        let mut r = self.http.request(how, &format!("{}{path}", self.session)).timeout(Duration::from_secs(seconds)); if let Some(a) = &self.auth { r = r.set("authorization", a); }
        let r = match body { Some(b) => r.send_json(b), None => r.call() };
        let (ok, r) = match r { Ok(r) => (r.status() == 200, r), Err(ureq::Error::Status(_, r)) => (false, r), Err(ureq::Error::Transport(t)) => return Err(DeviceError::Lost(format!("the Appium server does not answer: {}", t.kind()))) };
        let status = r.status(); let mut v: Value = r.into_json().map_err(|_| DeviceError::Lost(format!("the Appium server gave an unreadable answer ({status})")))?; let mut v = v["value"].take(); if ok { return Ok(v); }
        let code = v["error"].as_str().unwrap_or("error").to_string(); let why: String = v["message"].take().as_str().unwrap_or_default().chars().take(600).collect();
        Err(if code == "stale element reference" || code == "no such element" { refused("old_screen", "that element moved or is gone") } else { DeviceError::Lost(format!("{code}: {why}")) })
    }
    fn call(&self, how: &str, path: &str, body: Option<Value>) -> Result<Value, DeviceError> { self.long(how, path, body, 60) }
    fn post(&self, path: &str, body: Value) -> Result<Value, DeviceError> { self.call("POST", path, Some(body)) }
    fn mobile(&self, name: &str, args: Value) -> Result<Value, DeviceError> { self.post("/execute/sync", json!({"script": format!("mobile: {name}"), "args": [args]})) }

    fn see(&mut self) -> Result<Seen, DeviceError> {
        // The app in front and the screen are two questions. If the answers do not fit together, ask again.
        let mut s = Seen::default();
        for _ in 0..3 { let app = self.mobile("getCurrentPackage", json!({}))?; let xml = self.call("GET", "/source", None)?; s = read(xml.as_str().unwrap_or_default(), app.as_str().unwrap_or_default(), &self.keyboard)?; if s.windows.iter().any(|w| w.0 == s.screen.app) { break; } sleep(Duration::from_millis(100)); }
        s.screen.number = match &self.last { Some(l) if l.like(&s) && l.screen.keyboard == s.screen.keyboard => l.screen.number, _ => { self.count += 1; self.count } };
        self.last = Some(s.clone()); Ok(s)
    }
    /// Wait until nothing has changed for a moment.
    fn settle(&mut self, ms: u64) -> Result<Seen, DeviceError> {
        let end = Instant::now() + Duration::from_millis(ms); let (mut s, mut since) = (self.see()?, Instant::now());
        while Instant::now() < end && !crate::stop::came() { sleep(Duration::from_millis(50)); let n = self.see()?; if n.screen.number != s.screen.number { since = Instant::now(); } s = n; if since.elapsed() >= QUIET { break; } } Ok(s)
    }
    fn seen(&self, number: u64) -> Result<&Seen, DeviceError> { self.last.as_ref().filter(|s| s.screen.number == number).ok_or_else(|| refused("old_screen", "the screen has changed since it was read")) }
    fn item(&self, i: usize, number: u64) -> Result<Item, DeviceError> { self.seen(number)?.items.get(i.wrapping_sub(1)).cloned().ok_or_else(|| refused("no_element", &format!("no element {i}"))) }
    /// Finds it again on the phone and makes sure that it is still the same one.
    fn element(&self, i: &Item) -> Result<String, DeviceError> {
        let e = self.post("/element", json!({"using": "xpath", "value": i.path}))?; let id = e.as_object().and_then(|o| o.values().next()).and_then(|v| v.as_str()).ok_or_else(|| refused("old_screen", "that element is gone"))?; let at = format!("/element/{id}");
        let get = |k: &str| self.call("GET", &format!("{at}/attribute/{k}"), None); let same = get("bounds")?.as_str().and_then(area) == Some(i.e.area) && get("class")?.as_str().is_some_and(|c| c.ends_with(&i.e.kind)) && get("password")?.as_str() != Some("true");
        if same { Ok(id.into()) } else { Err(refused("old_screen", "that element moved or is gone")) }
    }
    fn full(&self, id: &str) -> Result<String, DeviceError> { let hinting = self.call("GET", &format!("/element/{id}/attribute/showing-hint"), None).is_ok_and(|v| v == "true"); if hinting { return Ok(String::new()); } Ok(self.call("GET", &format!("/element/{id}/text"), None)?.as_str().unwrap_or_default().into()) }

    fn touch(&self, a: (i32, i32), b: (i32, i32), ms: u64) -> Result<(), DeviceError> { self.finger(a, 0, b, ms, 80) }
    /// Put a finger down, hold it, move it, rest and lift it.
    fn finger(&self, a: (i32, i32), hold: u64, b: (i32, i32), ms: u64, rest: u64) -> Result<(), DeviceError> {
        let to = |(x, y): (i32, i32), ms: u64| json!({"type": "pointerMove", "duration": ms, "x": x, "y": y, "origin": "viewport"}); let pause = |ms: u64| json!({"type": "pause", "duration": ms}); let (down, up) = (json!({"type": "pointerDown", "button": 0}), json!({"type": "pointerUp", "button": 0}));
        let steps = if a == b { vec![to(a, 0), down, pause(ms), up] } else { vec![to(a, 0), down, pause(hold), to(b, ms), pause(rest), up] }; // rest at the end so the list does not fling
        self.post("/actions", json!({"actions": [{"type": "pointer", "id": "finger", "parameters": {"pointerType": "touch"}, "actions": steps}]})).map(drop)
    }
    /// Two fingers on both sides of a point go around it.
    fn turn(&self, (x, y): (i32, i32), far: f64, turn: f64) -> Result<(), DeviceError> {
        const STEPS: i32 = 14; let finger = |id: &str, side: f64| {
            let at = |k: i32, ms: u64| { let a = turn * f64::from(k) / f64::from(STEPS); json!({"type": "pointerMove", "duration": ms, "x": x + (side * far * a.cos()).round() as i32, "y": y + (side * far * a.sin()).round() as i32, "origin": "viewport"}) };
            let mut l = vec![at(0, 0), json!({"type": "pointerDown", "button": 0})]; l.extend((1..=STEPS).map(|k| at(k, 50))); l.push(json!({"type": "pause", "duration": 80})); l.push(json!({"type": "pointerUp", "button": 0}));
            json!({"type": "pointer", "id": id, "parameters": {"pointerType": "touch"}, "actions": l})
        };
        self.post("/actions", json!({"actions": [finger("one", -1.0), finger("two", 1.0)]})).map(drop)
    }
    fn key(&self, code: u32) -> Result<(), DeviceError> { self.mobile("pressKey", json!({"keycode": code})).map(drop) }

    /// Start an app's screen with text or a link from elsewhere. It travels through a shell on the phone, so first see who has to quote it.
    fn intent(&mut self, action: &str, app: &str, more: Value) -> Result<(), DeviceError> {
        const PROBE: &str = "plan6 $((1+1)) 'x' ;probe"; let whole = format!("act={PROBE}");
        // No app answers this. Android then says which action it was asked for: all of it, or what a shell left over.
        let probe = |s: String| match self.mobile("startActivity", json!({"action": s, "package": "plan6.no.such.app"})) { Ok(v) => v.to_string(), Err(DeviceError::Lost(w)) => w, Err(DeviceError::Refused { why, .. }) => why };
        let quotes = match self.quotes { Some(q) => q, None if probe(PROBE.into()).contains(&whole) => Quotes::Appium, None if probe(quote(PROBE)).contains(&whole) => Quotes::Us, None => return Err(refused("not_supported", "this Appium server cannot pass text to an app safely")) }; self.quotes = Some(quotes);
        let q = |s: &str| if quotes == Quotes::Us { quote(s) } else { s.to_string() }; let mut a = json!({"wait": true, "action": action, "package": app});
        if let Some(u) = more["url"].as_str() { a["uri"] = json!(q(u)); }
        if let Some(t) = more["text"].as_str() { a["mimeType"] = json!("text/plain"); a["extras"] = json!([["s", "android.intent.extra.TEXT", q(t)]]); }
        let o = self.mobile("startActivity", a)?; if o.as_str().is_some_and(|o| o.contains("Error")) { return Err(DeviceError::Lost(o.to_string())); } Ok(())
    }
}
/// Refuse to tap something that is under the keyboard or another window: the touch would land on that instead.
fn uncovered(s: &Seen, i: &Item, p: (i32, i32)) -> Result<(), DeviceError> {
    if let Some(k) = s.keyboard { if holds(&k, p) || !i.e.edit && i.e.area[3] >= k[1] - 8 { return Err(refused("covered", "the keyboard covers that element; hide_keyboard first")); } }
    if s.windows[..i.window].iter().any(|w| holds(&w.1, p)) { return Err(refused("covered", "another window covers that element")); } Ok(())
}
fn inside(s: &Screen, a: &[i32; 4]) -> Option<(i32, i32)> { let c = [a[0].max(0), a[1].max(0), a[2].min(s.size[0]), a[3].min(s.size[1])]; (c[0] < c[2] && c[1] < c[3]).then(|| ((c[0] + c[2]) / 2, (c[1] + c[3]) / 2)) }
fn package(p: &str) -> Result<(), DeviceError> { if !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') { Ok(()) } else { Err(refused("bad_request", "bad app name")) } }

impl Appium {
    fn perform(&mut self, act: &Act, number: u64, exact: bool) -> Result<Acted, DeviceError> {
        let before = self.seen(number)?.clone(); let want = match act { Act::Tap { i } | Act::Long { i } | Act::Double { i } | Act::Swipe { i, .. } | Act::Zoom { i: Some(i), .. } | Act::Rotate { i: Some(i), .. } | Act::Drag { i, .. } | Act::Type { i, .. } | Act::Scroll { i: Some(i), .. } => Some(self.item(*i, number)?), _ => None };
        let s = self.see()?; let old = |w| Err(refused("old_screen", w));
        // `exact` is for approved actions: nothing at all may have changed. Otherwise only the target has to be where it was.
        if exact && s.screen.number != number { return old("the screen has changed since it was approved"); }
        if s.screen.app != before.screen.app { return old("another app came to the front"); }
        let want = match want { Some(w) => match s.items.iter().find(|i| i.same(&w)) { Some(i) => Some(i.clone()), None => return old("that element moved or is gone") }, None => None };
        let (number, off) = (s.screen.number, || refused("off_screen", "that is outside the screen")); let mut typed = None;
        match (act, &want) {
            (Act::Tap { .. } | Act::Long { .. }, Some(w)) => { let p = inside(&s.screen, &w.e.area).ok_or_else(off)?; uncovered(&s, w, p)?; self.touch(p, p, if matches!(act, Act::Long { .. }) { 800 } else { 60 })?; }
            (Act::Double { .. }, Some(w)) => { let p = inside(&s.screen, &w.e.area).ok_or_else(off)?; uncovered(&s, w, p)?; self.touch(p, p, 40)?; self.touch(p, p, 40)?; }
            (Act::Swipe { dir, .. }, Some(w)) => {
                let (x, y) = inside(&s.screen, &w.e.area).ok_or_else(off)?; uncovered(&s, w, (x, y))?; let [sw, sh] = s.screen.size; let r = w.e.area; let (dx, dy) = ((r[2] - r[0]).min(sw) * 2 / 5, ((r[3] - r[1]).min(sh) * 2 / 5).max(sh / 5)); let far = dx.max(sw / 5);
                let (a, b) = match dir.as_str() { "left" => ((x + dx, y), (x - far, y)), "right" => ((x - dx, y), (x + far, y)), "up" => ((x, y), (x, y - dy)), "down" => ((x, y), (x, y + dy)), _ => return Err(refused("bad_request", "dir must be up, down, left or right")) }; let on = |(x, y): (i32, i32)| (x.clamp(1, sw - 2), y.clamp(1, sh - 2)); self.touch(on(a), on(b), 250)?;
            }
            (Act::Drag { to, .. }, Some(w)) => {
                let t = self.item(*to, before.screen.number)?; let Some(t) = s.items.iter().find(|i| i.same(&t)) else { return old("the place to drag to moved or is gone") }; let (a, b) = (inside(&s.screen, &w.e.area).ok_or_else(off)?, inside(&s.screen, &t.e.area).ok_or_else(off)?); uncovered(&s, w, a)?; uncovered(&s, t, b)?;
                self.finger(a, 700, b, 800, 300)?; // Appium's own drag gesture holds too shortly: apps take it for a swipe
            }
            (Act::Zoom { out, .. }, _) => {
                let [w, h] = s.screen.size; let r = want.as_ref().map_or([0, h / 5, w, h * 4 / 5], |i| i.e.area); let r = [r[0].max(0), r[1].max(0), r[2].min(w), r[3].min(h)]; if r[0] >= r[2] || r[1] >= r[3] { return Err(off()); }
                self.mobile(if *out { "pinchCloseGesture" } else { "pinchOpenGesture" }, json!({"left": r[0], "top": r[1], "width": r[2] - r[0], "height": r[3] - r[1], "percent": 0.75}))?;
            }
            (Act::Rotate { dir, .. }, _) => {
                let turn = match dir.as_str() { "right" => 1.0, "left" => -1.0, _ => return Err(refused("bad_request", "dir must be left or right")) } * std::f64::consts::FRAC_PI_2;
                let [w, h] = s.screen.size; let r = want.as_ref().map_or([0, h / 5, w, h * 4 / 5], |i| i.e.area); let (x, y) = inside(&s.screen, &r).ok_or_else(off)?; let far = (f64::from((r[2] - r[0]).min(r[3] - r[1])) * 0.4).max(120.0);
                self.turn((x, y), far, turn)?;
            }
            // Appium does not say where a list begins, so go up until nothing moves.
            (Act::Refresh, _) => {
                let [w, h] = s.screen.size; let (x, mut n) = (w / 2, number); for _ in 0..8 { self.touch((x, h * 3 / 10), (x, h * 3 / 4), 150)?; let now = self.settle(1500)?.screen.number; if now == n { break; } n = now; }
                self.touch((x, h / 4), (x, h * 4 / 5), 600)?;
            }
            (Act::TapAt { x, y }, _) => { if !holds(&[0, 0, s.screen.size[0], s.screen.size[1]], (*x, *y)) { return Err(off()); } self.touch((*x, *y), (*x, *y), 60)?; }
            (Act::Type { text, .. }, Some(w)) => {
                if w.e.password { return Err(refused("password", "the owner types passwords")); }
                if !w.e.edit { return Err(refused("not_editable", "that element does not take text")); }
                let id = self.element(w)?; let mut ok = false; // once text is on its way, it is unknown what happened
                let lost = |e| match e { DeviceError::Refused { why, .. } => DeviceError::Lost(why), e => e };
                'go: for _ in 0..2 { self.mobile("replaceElementValue", json!({"elementId": id, "text": text})).map_err(lost)?; let end = Instant::now() + Duration::from_millis(1500); while Instant::now() < end { if self.full(&id).map_err(lost)? == *text { ok = true; break 'go; } sleep(Duration::from_millis(60)); } } typed = Some(ok);
            }
            (Act::Scroll { dir, .. }, _) => {
                let [w, h] = s.screen.size; let r = want.as_ref().map_or([0, h / 5, w, h * 4 / 5], |i| i.e.area); let (x, y) = inside(&s.screen, &r).ok_or_else(off)?; let (dx, dy) = ((r[2] - r[0]) * 3 / 10, (r[3] - r[1]) * 3 / 10);
                let (a, b) = match dir.as_str() { "down" => ((x, y + dy), (x, y - dy)), "up" => ((x, y - dy), (x, y + dy)), "right" => ((x + dx, y), (x - dx, y)), "left" => ((x - dx, y), (x + dx, y)), _ => return Err(refused("bad_request", "dir must be up, down, left or right")) };
                self.touch(a, b, 400)?;
            }
            (Act::Key { key }, _) => self.key(match key.as_str() { "back" => 4, "home" => 3, "enter" => 66, _ => return Err(refused("bad_request", "key must be back, home or enter")) })?,
            (Act::HideKeyboard, _) => if s.screen.keyboard { self.key(4)? },
            (Act::Open { app }, _) => { package(app)?; if self.mobile("queryAppState", json!({"appId": app}))? == 0 { return Err(refused("no_app", &format!("{app} is not installed or cannot be opened"))); } self.mobile("activateApp", json!({"appId": app}))?; }
            (Act::Link { app, url }, _) => { package(app)?; if !(url.starts_with("http://") || url.starts_with("https://")) || url.contains(char::is_whitespace) { return Err(refused("bad_request", "only http and https links")); } self.intent("android.intent.action.VIEW", app, json!({"url": url}))?; }
            (Act::Share { app, text }, _) => { package(app)?; self.intent("android.intent.action.SEND", app, json!({"text": text}))?; }
            _ => return Err(refused("bad_request", "nothing to act on")),
        }
        // Give the app a moment to react, then wait for it to come to rest.
        let after = |e| match e { DeviceError::Refused { why, .. } => DeviceError::Lost(why), e => e };
        let end = Instant::now() + Duration::from_millis(1200); while typed.is_none() && Instant::now() < end && self.see().map_err(after)?.screen.number == number { sleep(Duration::from_millis(40)); }
        let s = self.settle(6000).map_err(after)?; Ok(Acted { changed: s.screen.number != number, screen: s.screen, typed, copied: None, same: false })
    }
}
impl Device for Appium {
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { let s = self.see()?.screen; if !shot { return Ok((s, None)); } let p = self.call("GET", "/screenshot", None).map_err(|e| match e { DeviceError::Lost(w) if w.contains("does not answer") => DeviceError::Lost(w), _ => refused("no_screenshot", "Android gave no screenshot; the app may block them") })?; Ok((s, Some(picture(p.as_str().unwrap_or_default())?))) }
    fn wait(&mut self, ms: u64) -> Result<Screen, DeviceError> { Ok(self.settle(ms)?.screen) }
    fn text(&mut self, i: usize, number: u64) -> Result<String, DeviceError> { let i = self.item(i, number)?; if i.e.password { return Err(refused("password", "passwords are never read")); } Ok(i.full) }
    fn act(&mut self, act: &Act, number: u64, exact: bool) -> Result<Acted, DeviceError> { self.perform(act, number, exact).map_err(|e| match e { DeviceError::Refused { code, why, .. } => DeviceError::Refused { code, why, screen: self.last.as_ref().map(|s| Box::new(s.screen.clone())) }, e => e }) }
}
impl Drop for Appium { fn drop(&mut self) { if self.session.contains("/session/") { let _ = self.long("DELETE", "", None, 15); } } }


#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{BufRead, BufReader, Read, Write}, net::TcpListener, sync::{Arc, Mutex}};
    type Log = Arc<Mutex<Vec<(String, Value)>>>;
    /// An Appium server that answers with `f(method and path, body)`.
    fn server(f: impl Fn(&str, &Value) -> (u16, Value) + Send + 'static) -> (String, Log) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap(); let url = format!("http://user:pass@{}/", l.local_addr().unwrap()); let log = Log::default(); let out = log.clone();
        std::thread::spawn(move || for s in l.incoming() {
            let mut s = s.unwrap(); let mut r = BufReader::new(s.try_clone().unwrap()); let (mut line, mut len, mut auth) = (String::new(), 0, false); if r.read_line(&mut line).unwrap() == 0 { continue; }
            loop { let mut h = String::new(); r.read_line(&mut h).unwrap(); let h = h.to_lowercase(); if h.trim().is_empty() { break; }
                if let Some(n) = h.strip_prefix("content-length:") { len = n.trim().parse().unwrap(); } auth |= h.trim() == "authorization: basic dxnlcjpwyxnz"; } assert!(auth);
            let mut b = vec![0; len]; r.read_exact(&mut b).unwrap(); let b: Value = serde_json::from_slice(&b).unwrap_or_default(); let p = line.split(' ').take(2).collect::<Vec<_>>().join(" "); let (code, v) = f(&p, &b); log.lock().unwrap().push((p, b));
            let v = json!({"value": v}).to_string(); write!(s, "HTTP/1.1 {code} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{v}", v.len()).unwrap();
        }); (url, out)
    }
    fn node(attrs: &str, area: &str, inside: &str) -> String { let shown = if attrs.contains("displayed") { "" } else { r#"displayed="true""# }; format!(r#"<n class="android.widget.X" package="app" {shown} enabled="true" bounds="{area}" {attrs}>{inside}</n>"#) }
    fn page(inside: &str) -> String { format!(r#"<hierarchy width="720" height="1280"><w package="bar" bounds="[0,0][720,48]"/><w package="kb" bounds="[0,700][720,1200]"/>{}</hierarchy>"#, node("", "[0,0][720,1280]", inside)) }
    const BUTTON: &str = r#"clickable="true" text="Share""#;
    /// The usual answers; `f` can give others first.
    fn usual(xml: String, f: impl Fn(&str, &Value) -> Option<(u16, Value)> + Send + 'static) -> impl Fn(&str, &Value) -> (u16, Value) + Send + 'static {
        move |p, b| f(p, b).unwrap_or_else(|| (200, match p.rsplit('/').next().unwrap() { "session" => json!({"sessionId": "s1"}), "active_engine" => json!("kb/.Ime"), "source" => json!(xml), "sync" if b["script"] == "mobile: getCurrentPackage" => json!("app"), _ => Value::Null }))
    }
    fn start(f: impl Fn(&str, &Value) -> (u16, Value) + Send + 'static) -> (Appium, Log) { let (u, l) = server(f); (Appium::start(&u, &serde_json::from_value(json!({"appium:udid": "x"})).unwrap()).unwrap(), l) }
    fn code(r: Result<Acted, DeviceError>) -> String { match r { Err(DeviceError::Refused { code, .. }) => code, Err(DeviceError::Lost(w)) => format!("lost {w}"), Ok(_) => "ok".into() } }

    #[test] fn reads_the_screen() {
        let row = node(r#"clickable="true""#, "[0,200][720,300]", &(node(r#"text="Ana""#, "[0,200][9,220]", "") + &node(r#"text="hunter2" password="true""#, "[0,200][9,220]", "") + &node(r#"content-desc="2 min""#, "[0,220][9,240]", "")));
        let x = page(&(row + &node(r#"text="hunter2" password="true" input-type="225""#, "[0,300][9,320]", "") + &node(r#"text="Caption" showing-hint="true" input-type="1""#, "[0,320][9,340]", "") + &node(r#"text="gone" displayed="false""#, "[0,1][9,9]", "") + &node(&format!(r#"text="{}""#, "é☕🚀".repeat(100)), "[0,340][9,360]", "")));
        let s = read(&x, "app", "kb").unwrap(); let e = &s.screen.elements; assert!(!format!("{:?}{:?}", s.screen, s.items.iter().map(|i| &i.full).collect::<Vec<_>>()).contains("hunter2")); assert_eq!(e[0].label, "Ana, 2 min"); assert!(!e.iter().any(|e| e.text == "gone"));
        assert!(e.iter().any(|e| e.password && e.edit && e.text.is_empty())); assert!(e.iter().any(|e| e.hint == "Caption" && e.text.is_empty() && e.edit)); let l = e.last().unwrap(); assert_eq!((l.length, l.text.encode_utf16().count() <= CUT), (Some(400), true)); assert_eq!((s.screen.keyboard, s.screen.size), (true, [720, 1280]));
        assert_eq!(s.items[1].path, "/hierarchy/*[3]/*[1]/*[1]"); assert!(read("<x", "app", "").is_err());
    }
    #[test] fn a_long_list_is_cut() { let s = read(&page(&node(BUTTON, "[0,1][9,9]", "").repeat(300)), "app", "kb").unwrap(); assert_eq!((s.items.len(), s.screen.cut), (MAX_ELEMENTS, true)); }
    #[test] fn taps_once_and_ends_the_session() {
        let (mut a, log) = start(usual(page(&node(BUTTON, "[100,200][300,240]", "")), |_, _| None)); let s = a.look(false).unwrap().0; let r = a.act(&Act::Tap { i: 1 }, s.number, true).unwrap(); assert!(!r.changed); drop(a); let log = log.lock().unwrap();
        let t: Vec<_> = log.iter().filter(|l| l.0.ends_with("/actions")).collect(); assert_eq!(t.len(), 1); assert_eq!((&t[0].1["actions"][0]["actions"][0]["x"], &t[0].1["actions"][0]["actions"][0]["y"]), (&json!(200), &json!(220))); assert_eq!(log.last().unwrap().0, "DELETE /session/s1"); assert_eq!(log[0].1["capabilities"]["alwaysMatch"]["appium:udid"], "x");
    }
    #[test] fn every_gesture_has_its_own_touches() {
        let x = page(&(node(BUTTON, "[100,200][300,240]", "") + &node(r#"clickable="true" text="Bin""#, "[100,400][300,440]", ""))); let go = |act: Act| { let (mut a, log) = start(usual(x.clone(), |_, _| None)); let n = a.look(false).unwrap().0.number; let r = code(a.act(&act, n, true)); drop(a); let l = log.lock().unwrap().clone(); (r, l) };
        let touches = |l: &[(String, Value)]| l.iter().filter(|l| l.0.ends_with("/actions")).map(|l| { let s = l.1["actions"][0]["actions"].as_array().unwrap().clone(); let m: Vec<_> = s.iter().filter(|s| s["type"] == "pointerMove").map(|s| (s["x"].as_i64().unwrap(), s["y"].as_i64().unwrap())).collect(); (m[0], *m.last().unwrap()) }).collect::<Vec<_>>();
        let mobile = |l: &[(String, Value)], w: &str| l.iter().find(|l| l.1["script"] == format!("mobile: {w}")).map(|l| l.1["args"][0].clone());
        let (r, l) = go(Act::Double { i: 1 }); assert_eq!((r.as_str(), touches(&l)), ("ok", vec![((200, 220), (200, 220)); 2]));
        for (dir, f) in [("left", (|a, b| b < a && a > (0, 0)) as fn((i64, i64), (i64, i64)) -> bool), ("right", |a, b| b.0 > a.0 && a.1 == b.1), ("up", |a, b| b.1 < a.1 && a.0 == b.0), ("down", |a, b| b.1 > a.1 && a.0 == b.0)] { let (r, l) = go(Act::Swipe { i: 1, dir: dir.into() }); let t = touches(&l); assert!(r == "ok" && t.len() == 1 && f(t[0].0, t[0].1), "{dir} {r} {t:?}"); }
        assert_eq!(go(Act::Swipe { i: 1, dir: "in".into() }).0, "bad_request"); let (r, l) = go(Act::Drag { i: 1, to: 2 }); assert_eq!((r.as_str(), touches(&l)), ("ok", vec![((200, 220), (200, 420))])); let held = l.iter().find(|l| l.0.ends_with("/actions")).unwrap().1["actions"][0]["actions"][2].clone(); assert_eq!(held, json!({"type": "pause", "duration": 700}), "held before it moves"); assert_eq!(go(Act::Drag { i: 1, to: 9 }).0, "no_element");
        let (_, l) = go(Act::Zoom { i: Some(1), out: false }); assert_eq!(mobile(&l, "pinchOpenGesture").unwrap(), json!({"left": 100, "top": 200, "width": 200, "height": 40, "percent": 0.75})); let (_, l) = go(Act::Zoom { i: None, out: true }); assert!(mobile(&l, "pinchCloseGesture").is_some());
        for (dir, end) in [("right", (200, 540)), ("left", (200, 300))] {
            let (r, l) = go(Act::Rotate { i: Some(2), dir: dir.into() }); let b = l.iter().find(|l| l.0.ends_with("/actions")).unwrap().1.clone(); assert_eq!((r.as_str(), b["actions"].as_array().unwrap().len()), ("ok", 2)); let two = b["actions"][1]["actions"].as_array().unwrap();
            assert_eq!((&two[0]["x"], &two[0]["y"]), (&json!(320), &json!(420))); let last = two.iter().rfind(|s| s["type"] == "pointerMove").unwrap(); assert_eq!((&last["x"], &last["y"]), (&json!(end.0), &json!(end.1)), "{dir}");
        } assert_eq!(go(Act::Rotate { i: None, dir: "up".into() }).0, "bad_request");
        let (r, l) = go(Act::Refresh); let t = touches(&l); assert!(r == "ok" && t.len() == 2 && t.iter().all(|t| t.1.1 > t.0.1), "once to see that it is at the top, then the pull: {t:?}");
    }
    #[test] fn nothing_is_touched_when_it_should_not_be() {
        let x = page(&(node(BUTTON, "[0,650][99,760]", "") + &node(r#"clickable="true" text="under the bar""#, "[0,0][99,40]", "") + &node(r#"text="p" password="true" input-type="9""#, "[0,100][99,140]", ""))); let (mut a, log) = start(usual(x, |_, _| None)); let n = a.look(false).unwrap().0.number;
        for (act, want) in [(Act::Tap { i: 1 }, "covered"), (Act::Tap { i: 2 }, "covered"), (Act::Type { i: 3, text: "x".into() }, "password"), (Act::Type { i: 1, text: "x".into() }, "not_editable"), (Act::Tap { i: 9 }, "no_element"), (Act::Tap { i: 0 }, "no_element"), (Act::TapAt { x: 720, y: 5 }, "off_screen"), (Act::Key { key: "power".into() }, "bad_request"), (Act::Open { app: "a;b".into() }, "bad_request"), (Act::Link { app: "app".into(), url: "file:///x".into() }, "bad_request")] { assert_eq!(code(a.act(&act, n, true)), want, "{act:?}"); }
        assert_eq!(code(a.act(&Act::Tap { i: 1 }, n + 1, false)), "old_screen"); assert!(matches!(a.text(3, n), Err(DeviceError::Refused { code, .. }) if code == "password")); assert!(!log.lock().unwrap().iter().any(|l| l.0.ends_with("/actions") || l.0.ends_with("/element") || l.1["script"] == "mobile: pressKey"));
    }
    #[test] fn a_failure_after_the_touch_is_never_called_safe() { let (mut a, _l) = start(usual(page(&node(BUTTON, "[0,200][99,240]", "")), |p, _| p.ends_with("/actions").then(|| (500, json!({"error": "unknown error", "message": "socket hang up"}))))); let n = a.look(false).unwrap().0.number; assert!(code(a.act(&Act::Tap { i: 1 }, n, true)).starts_with("lost unknown error")); }
    /// A phone shell: what it makes of an action that arrives as `s`.
    fn am(quoted: bool, s: &str) -> (u16, Value) { let got = if quoted { s.to_string() } else if s.starts_with('\'') { s[1..s.len() - 1].replace(r"'\''", "'") } else { s.split(' ').next().unwrap().into() }; (500, json!({"error": "unknown error", "message": format!("ran am -a '{s}': unable to resolve Intent {{ act={got} pkg=plan6.no.such.app }}")})) }
    #[test] fn text_is_quoted_exactly_once() {
        for quoted in [true, false] {
            let (mut a, log) = start(usual(page(""), move |_, b| { let x = &b["args"][0]; (b["script"] == "mobile: startActivity" && x["package"] == "plan6.no.such.app").then(|| am(quoted, x["action"].as_str().unwrap())) })); let n = a.look(false).unwrap().0.number;
            assert_eq!(code(a.act(&Act::Share { app: "app".into(), text: "it's; rm".into() }, n, false)), "ok"); let l = log.lock().unwrap(); let x = &l.iter().rfind(|l| l.1["script"] == "mobile: startActivity").unwrap().1["args"][0]; assert_eq!(x["extras"][0][2], if quoted { "it's; rm" } else { r"'it'\''s; rm'" });
        }
        let (mut a, log) = start(usual(page(""), |_, b| (b["script"] == "mobile: startActivity").then(|| (500, json!({"error": "unknown error", "message": "no"}))))); let n = a.look(false).unwrap().0.number; assert_eq!(code(a.act(&Act::Share { app: "app".into(), text: "x".into() }, n, false)), "not_supported"); assert!(!log.lock().unwrap().iter().any(|l| l.1["args"][0]["extras"].is_array()));
    }
    #[test] fn pictures_fit() { let mut o = std::io::Cursor::new(vec![]); image::RgbaImage::new(1440, 3200).write_to(&mut o, image::ImageFormat::Png).unwrap(); let p = picture(&B64.encode(o.into_inner())).unwrap(); assert_eq!(p.size, [576, 1280]); assert!(B64.decode(p.jpeg).unwrap().starts_with(&[255, 216, 255])); assert!(picture("AAAA").is_err()); }
    #[test] fn a_missing_server_is_reported_without_its_address() { let e = Appium::start("http://key:secret@127.0.0.1:1", &Default::default()).err().unwrap(); assert!(e.contains("does not answer") && !e.contains("secret"), "{e}"); }
}
