//! Reads the front window, clicks and types. Knows no operating system: that is `Desk`.
use crate::{desk::*, picture};
use base64::Engine;
use serde_json::{json, Value};
use std::{io::{BufRead, Write}, thread::sleep, time::{Duration, Instant}};

/// Longest text put in a list entry; `text` requests return the rest.
const CUT: usize = 300;
const MAX_ELEMENTS: usize = 250;
const QUIET: Duration = Duration::from_millis(300);
/// How long after an input of ours the system may still count it as new.
const OURS: Duration = Duration::from_millis(150);
/// One turn of the wheel for a scroll.
const NOTCHES: i32 = 5;
/// Programs of the system that ask for permission in a window over the app, which stays the front one.
const PROMPTS: [&str; 5] = ["UserNotificationCenter", "SecurityAgent", "CoreServicesUIAgent", "universalAccessAuthWarn", "CredentialUIBroker"];
/// How long an app may take to show its window, and after what time a window behind another one is raised.
const OPENS: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 60 });
/// A slow computer needs this long at most; an app is not started a second time before.
const STARTS: Duration = Duration::from_secs(180);
/// After what time an app whose window cannot be raised is started once more, which usually shows it.
const STUBBORN: Duration = Duration::from_millis(if cfg!(test) { 600 } else { 10_000 });
const BEHIND: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 800 });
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
struct Item<H> { handle: H, area: Area, kind: &'static str, text: String, label: String, hint: String, id: String, edit: bool, tap: bool, scroll: bool, password: bool, checked: bool, selected: bool, focused: bool, off: bool }
impl<H> Item<H> {
    /// Same thing in the same place, whatever it says about focus.
    fn key(&self) -> String { format!("{}|{}|{}|{}|{}|{:?}", self.kind, if self.edit { "" } else { &self.text }, self.label, self.hint, self.id, self.area) }
    fn all(&self) -> String { format!("{}|{}|{}{}{}", self.key(), self.text, self.checked, self.selected, self.off) }
    fn named(&self) -> bool { !self.text.is_empty() || !self.label.is_empty() || !self.hint.is_empty() }
}
#[derive(Clone, Default)]
struct Screen<H> { number: u64, app: String, title: String, /** Positions of items count from its corner. */ region: Area, /** Our windows, by id. */ ours: Vec<u64>, items: Vec<Item<H>>, cut: bool, windows: Vec<Win>, print: String, /** Why the app in front has no list. */ unread: String, pid: u32 }

/// A busy app takes a moment to move the cursor to where a person clicked. Keys that come sooner go to the wrong place.
/// How long to wait for an app that does not say what it shows.
const BUSY: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
const AFTER_CLICK: Duration = Duration::from_millis(300);
/// On macOS 26 an app freezes for good when it is told to save while it still saves by itself what was just typed. Seen in 9 of 16 tries at once and still in 1 of 21 after this long, so it is rare, not gone.
const SAVES_ITSELF: Duration = Duration::from_millis(if cfg!(test) { 600 } else { 4000 });
pub struct Driver<D: Desk> { desk: D, quiet: Duration, last: Option<Screen<D::Handle>>, counter: u64, /** When we last used the mouse or keyboard. */ ours: Option<Instant>, held: Option<Button>, /** When a person last clicked through us. */ clicked: Option<Instant>, /** When text was last typed. */ typed: Option<Instant>, apps: Vec<App>, /** An app that never said what it shows, so nobody waits for it again. */ mute: Option<u32>, /** What was started and has not come to the front yet. */ starting: Option<(String, Instant)> }

/// Answers until the input ends. False when the desktop cannot be used.
pub fn serve<D: Desk>(desk: D, quiet: Duration, input: impl BufRead, out: &mut impl Write) -> bool {
    let mut d = Driver { desk, quiet, last: None, counter: 0, ours: None, held: None, clicked: None, typed: None, apps: vec![], mute: None, starting: None }; let mut say = |v: Value| { let _ = writeln!(out, "{v}"); let _ = out.flush(); };
    if let Err(why) = d.desk.check() { say(json!({"ready": false, "protocol": 1, "why": why})); return false; }
    d.apps = d.desk.apps(); say(json!({"ready": true, "protocol": 1, "device": d.desk.kind()}));
    for line in input.lines() {
        let Ok(line) = line else { break }; if line.trim().is_empty() { continue; }
        let q: Value = match serde_json::from_str(&line) { Ok(q) => q, Err(e) => { say(json!({"id": null, "error": "failed", "why": e.to_string()})); continue; } };
        let mut r = d.handle(&q).unwrap_or_else(|e| { let mut r = json!({"error": e.code, "why": e.why}); if let Some(s) = &d.last { r["screen"] = show(s); } r });
        r["id"] = q["id"].clone(); say(r);
    }
    let _ = d.lift(); true // never leave a button pressed
}
fn text<'a>(q: &'a Value, k: &str) -> Res<&'a str> { q[k].as_str().ok_or(Refused { code: "bad_request", why: format!("{k} is missing") }) }
fn number(q: &Value, k: &str) -> Res<i32> { q[k].as_i64().and_then(|n| i32::try_from(n).ok()).ok_or(Refused { code: "bad_request", why: format!("{k} is missing") }) }
fn same(a: &str, b: &str) -> bool { let f = |s: &str| s.replace("\r\n", "\n").replace(['\r', '\u{2029}'], "\n").replace('\u{a0}', " ").trim_end_matches('\n').to_string(); f(a) == f(b) }
fn button(q: &Value) -> Button { match q["button"].as_str() { Some("right") => Button::Right, Some("middle") => Button::Middle, _ => Button::Left } }

fn show<H>(s: &Screen<H>) -> Value {
    let e: Vec<Value> = s.items.iter().enumerate().map(|(k, i)| {
        let a = i.area; let (x, y) = (s.region[0], s.region[1]); let mut o = json!({"i": k + 1, "kind": i.kind, "box": [a[0] - x, a[1] - y, a[2] - x, a[3] - y]});
        for (k, v) in [("text", &i.text), ("label", &i.label), ("hint", &i.hint), ("ref", &i.id)] { if !v.is_empty() { o[k] = json!(v.chars().take(CUT).collect::<String>()); } }
        let n = i.text.chars().count(); if n > CUT { o["length"] = json!(n); }
        for (k, v) in [("edit", i.edit), ("tap", i.tap), ("scroll", i.scroll), ("password", i.password), ("checked", i.checked), ("selected", i.selected), ("focused", i.focused), ("off", i.off)] { if v { o[k] = json!(true); } } o
    }).collect();
    let mut r = json!({"number": s.number, "app": s.app, "title": s.title.chars().take(CUT).collect::<String>(), "keyboard": false, "cut": s.cut, "size": [s.region[2] - s.region[0], s.region[3] - s.region[1]], "elements": e});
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
fn called(apps: &[App], class: &str) -> String { let c = class.trim(); known(apps, c).map_or_else(|| c.to_string(), |a| a.names[0].clone()) }

impl<D: Desk> Driver<D> {
    fn handle(&mut self, q: &Value) -> Res<Value> {
        match q["cmd"].as_str().unwrap_or_default() {
            "look" if q["whole"] == true => self.whole(q["shot"] == true),
            "look" => { self.look()?; self.reply(q) }
            "wait" => { let ok = self.settle(q["ms"].as_u64().unwrap_or(6000))?; let mut r = self.reply(q)?; r["settled"] = json!(ok); Ok(r) }
            "text" => { let i = self.item(q)?; if i.password { return no("password", "passwords are never read"); } Ok(json!({"text": if i.edit { self.desk.read(&i.handle)? } else { i.text }})) }
            "act" => self.act(q),
            "apps" => { self.apps = self.desk.apps(); let mut l: Vec<String> = self.apps.iter().map(|a| a.names[0].clone()).collect(); for w in self.desk.windows()? { l.push(called(&self.apps, &w.class)); } l.retain(|n| !n.is_empty()); l.sort_by_key(|n| n.to_lowercase()); l.dedup(); Ok(json!({"apps": l})) }
            "clip" => match self.desk.clip() { Ok(t) if t.is_empty() => no("no_clip", "nothing was copied, or it is not text"), Ok(t) => Ok(json!({"text": t})), Err(w) if w == "secret" => no("password", "what was copied is marked as secret"), Err(w) => no("no_clip", w) },
            "hand" => { self.hand(q)?; Ok(json!({"ok": true})) }
            _ => no("bad_request", "unknown cmd"),
        }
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
    fn reply(&mut self, q: &Value) -> Res<Value> {
        self.patient()?;
        let s = self.last.as_ref().unwrap(); let mut r = json!({"screen": show(s)});
        if q["shot"] == true {
            let shown: Vec<_> = s.windows.iter().rev().map(|w| (w.area, s.ours.contains(&w.id))).collect(); let region = s.region; self.shot(&mut r, &region, Some(&shown))?;
        }
        Ok(r)
    }
    fn shot(&mut self, r: &mut Value, region: &Area, shown: Option<&[(Area, bool)]>) -> Res<()> {
        let all = self.desk.area()?; let p = self.desk.picture().map_err(|why| Refused { code: "no_screenshot", why })?; let p = picture::cut(&p, &all, region, shown);
        r["shot"] = json!(base64::engine::general_purpose::STANDARD.encode(picture::jpeg(&p)?)); r["shot_size"] = json!([p.width, p.height]); Ok(())
    }
    /// The whole desktop for a person who takes over. Changes nothing of what the agent has seen.
    fn whole(&mut self, shot: bool) -> Res<Value> {
        let (mut s, all) = (self.see()?, self.desk.area()?); s.region = all; let mut r = json!({"screen": show(&s)}); if shot { self.shot(&mut r, &all, None)?; } Ok(r)
    }

    // ---- reading ----
    fn look(&mut self) -> Res<&Screen<D::Handle>> {
        let mut s = self.see()?; s.number = match &self.last { Some(l) if l.print == s.print => l.number, _ => { self.counter += 1; self.counter } }; Ok(self.last.insert(s))
    }
    fn see(&mut self) -> Res<Screen<D::Handle>> {
        let (all, wins, front) = (self.desk.area()?, self.desk.windows()?, self.desk.front()?);
        let Some(f) = front.and_then(|f| wins.iter().position(|w| w.id == f)) else { return Ok(Screen { region: all, windows: wins, print: "nothing".into(), ..Default::default() }) };
        let f = wins[..f].iter().position(|w| PROMPTS.contains(&w.class.as_str())).unwrap_or(f); let (pid, title) = (wins[f].pid, wins[f].title.clone());
        let ours: Vec<&Win> = wins[..=f].iter().enumerate().filter(|(k, w)| *k == f || w.pid == pid).map(|(_, w)| w).collect();
        let region = cross(&all, &ours.iter().fold(wins[f].area, |r, w| join(&r, &w.area))); let ours: Vec<u64> = ours.iter().map(|w| w.id).collect();
        let app = called(&self.apps, &wins[f].class);
        // An app that answers no questions is shown without a list.
        let (got, unread) = match self.desk.nodes(pid) { Ok(n) => (n, String::new()), Err(why) => (Default::default(), if why.is_empty() { "no answer".into() } else { why }) }; let (nodes, cut) = got; let (items, more) = items(&nodes, &region, &wins, pid, &ours);
        let (x, y) = (region[0], region[1]); let moved = |i: &Item<D::Handle>| Item { area: [i.area[0] - x, i.area[1] - y, i.area[2] - x, i.area[3] - y], handle: Default::default(), ..i.clone() }.all();
        let print = items.iter().fold(format!("{app}\n{title}\n{pid} {} {}", region[2] - x, region[3] - y), |p, i| p + "\n" + &moved(i));
        Ok(Screen { number: 0, app, title, region, ours, items, cut: cut || more, windows: wins, print, unread, pid })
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
    fn send(&mut self, i: Input) -> Res<()> { let r = self.desk.input(&i); self.ours = Some(Instant::now()); Ok(r?) }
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
        let mut r = self.reply(q)?; r["changed"] = json!(self.last.as_ref().unwrap().number != number_then); r["settled"] = json!(settled);
        if let Some(t) = typed { r["typed"] = json!(t); } Ok(r)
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
        let is = |me: &Self, w: &Win| called(&me.apps, &w.class).eq_ignore_ascii_case(&name); let mut open = self.desk.windows()?; open.retain(|w| is(self, w));
        // On a slow computer the window can take a minute. Starting the app again meanwhile would only give two of them.
        let what = format!("{name} {}", url.unwrap_or_default()); let coming = self.starting.as_ref().is_some_and(|(n, t)| *n == what && t.elapsed() < STARTS); let begun = Instant::now(); let mut again = None;
        match (open.first(), app, url) {
            (Some(w), a, None) => if self.desk.raise(w).is_err() && !coming { again = a; },
            (_, Some(_), _) if coming => {}
            (_, Some(a), _) => { self.desk.start(&a, url).map_err(|why| Refused { code: "no_app", why })?; self.starting = Some((what.clone(), Instant::now())); }
            _ => return no("no_app", format!("{name} is not installed or cannot be opened")),
        }
        self.ours = Some(Instant::now()); let end = Instant::now() + OPENS; let mut lift = Instant::now() + BEHIND; let mut front = String::new();
        while Instant::now() < end {
            let s = self.see()?; if s.app.eq_ignore_ascii_case(&name) { self.starting = None; return Ok(()); } front = s.app;
            if begun.elapsed() >= STUBBORN { if let Some(a) = again.take() { if self.desk.start(&a, None).is_ok() { self.starting = Some((what.clone(), Instant::now())); } } }
            // The system may open a new window behind the one that was used last. Bring it to the front.
            if Instant::now() >= lift { lift = Instant::now() + BEHIND; if let Some(w) = self.desk.windows()?.iter().find(|w| is(self, w)) { let _ = self.desk.raise(w); self.ours = Some(Instant::now()); } }
            if self.desk.windows()?.iter().any(|w| PROMPTS.contains(&w.class.as_str())) { self.starting = None; return Ok(()); } sleep(Duration::from_millis(100));
        }
        let there = self.desk.windows()?.iter().any(|w| is(self, w)); let front = if front.is_empty() { "nothing".into() } else { front };
        no("not_opened", format!("{name} was started, but {}; {front} is in front", if there { "its window did not come to the front" } else { "it shows no window" }))
    }

    // ---- a person's hands: the whole desktop, no checks ----
    fn hand(&mut self, q: &Value) -> Res<()> {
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
