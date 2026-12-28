//! A person's hands on the device from elsewhere: their touches, clicks and keys go in, pictures come out. The whole device, not only the agent's apps.
use crate::{device::{Hand, Device, DeviceError, BROKE}, screen::{Element, Kind}, unstuck::{Event, Far, Input}};
use base64::Engine;
use serde_json::{json, Value};
use std::{collections::VecDeque, time::{Duration, Instant}};

/// Fingers stay down this long after the last bit of scrolling, so that the next bit goes on with the same movement.
pub const REST: Duration = Duration::from_millis(140);
#[derive(Default)]
pub struct Hands { finger: Option<Finger>, size: [i32; 2], looked: Option<Instant>, picture: String, shown: Option<Instant>, fields: Value, focus: Value, tell_focus: bool, /** So many letters did not arrive, and nobody knows yet. */ lost: usize, /** The same for keys and for taps, when the connection broke. */ broke: [usize; 2] }
struct Finger { x: f64, y: f64, scroll: Option<Instant>, /** It began at the edge of the screen: notifications, home and back are opened from there. */ edge: bool, /** The mouse button that is held, on a desktop. */ button: Option<String> }
type Res = Result<(), DeviceError>;

impl Hands {
    pub fn input(&mut self, phone: &mut dyn Device, i: Input) -> Res {
        let kind = match &i { Input::Key { .. } => Some(0), Input::Mouse { .. } => Some(1), _ => None };
        match self.pass(phone, i) { Err(DeviceError::Refused { code, .. }) => { if let Some(k) = kind.filter(|_| code == BROKE) { self.broke[k] += 1; } Ok(()) } r => r } // the person sees that nothing happened
    }
    fn pass(&mut self, phone: &mut dyn Device, i: Input) -> Res {
        if self.size[0] == 0 { self.size = phone.view(false)?.0.size; }
        if phone.kind().desktop() { return self.computer(phone, i); }
        match i {
            Input::Mouse { action, x, y, button } => { self.tell_focus |= action == "up"; self.mouse(phone, &action, (x, y), button == "left") }
            Input::Wheel { x, y, dx, dy } => self.wheel(phone, (x, y), (dx, dy)),
            Input::Text { text } => self.write(phone, text),
            Input::Key { action, key, text, modifiers } => {
                if action != "down" { return Ok(()); }
                let name = match key.as_str() { "Enter" => "enter", "Backspace" => "backspace", "Delete" => "delete", "Tab" => "tab", "Escape" | "BrowserBack" => "back", "BrowserHome" => "home", "ContextMenu" => "recents", "ArrowLeft" => "left", "ArrowRight" => "right", "ArrowUp" => "up", "ArrowDown" => "down", "Home" => "line_start", "End" => "line_end", "PageUp" => "page_up", "PageDown" => "page_down", _ => "" };
                let shortcut = modifiers as i64 & 6 != 0; // Ctrl or Cmd
                if !name.is_empty() { phone.hand(&Hand::Key { key: name.into() }) }
                else if shortcut { match key.to_lowercase().as_str() { k @ ("a" | "c" | "v" | "x" | "z") => phone.hand(&Hand::Key { key: format!("ctrl_{k}") }), _ => Ok(()) } }
                else { self.write(phone, text.unwrap_or_default()) }
            }
        }
    }
    /// Remembers how much of it did not arrive.
    fn write(&mut self, to: &mut dyn Device, text: String) -> Res {
        if text.is_empty() { return Ok(()); } let n = text.chars().count();
        match to.hand(&Hand::Text { text }) { Err(DeviceError::Refused { code, why, .. }) => { let known = if code == "part_typed" { why.split(' ').next().and_then(|w| w.parse().ok()) } else { None }; self.lost += known.unwrap_or(n); Ok(()) } Err(e) => { self.lost += n; Err(e) } r => r }
    }
    /// At the end: also what they typed that is not typed any more, in one number.
    pub fn last(&mut self, to: &mut dyn Far) { self.lost += to.unwritten(); self.tell(to); }
    /// Tells the person when letters, keys or taps did not arrive.
    pub fn tell(&mut self, to: &mut dyn Far) { let (n, k) = (std::mem::take(&mut self.lost), std::mem::take(&mut self.broke)); if n + k[0] + k[1] > 0 { to.show(json!({"t": "error", "error": "failed", "detail": if k == [0, 0] { crate::told::letters(n) } else { crate::told::broke(n, k) }})); } }
    /// A desktop takes the mouse, the wheel and shortcuts as they are.
    fn computer(&mut self, desk: &mut dyn Device, i: Input) -> Res {
        match i {
            Input::Mouse { action, x, y, button } => {
                self.tell_focus |= action == "up"; let (x, y) = self.inside((x, y)); let at = (x as i32, y as i32); let button = if matches!(button.as_str(), "right" | "middle") { button } else { "left".into() };
                match action.as_str() {
                    "down" => { self.lift(desk)?; desk.hand(&Hand::Down { x: at.0, y: at.1, button: Some(button.clone()) })?; self.finger = Some(Finger { x, y, scroll: None, edge: false, button: Some(button) }); }
                    "move" => { if let Some(f) = &mut self.finger { (f.x, f.y) = (x, y); } desk.hand(&Hand::Move { x: at.0, y: at.1 })?; }
                    "up" => { if let Some(f) = &mut self.finger { (f.x, f.y) = (x, y); } self.lift(desk)?; }
                    _ => {}
                }
                Ok(())
            }
            Input::Wheel { x, y, dx, dy } => { if !dx.is_finite() || !dy.is_finite() { return Ok(()); } let (x, y) = self.inside((x, y)); let far = |v: f64| v.clamp(-5000.0, 5000.0) as i32; desk.hand(&Hand::Wheel { x: x as i32, y: y as i32, dx: far(dx), dy: far(dy) }) }
            Input::Text { text } => self.write(desk, text),
            Input::Key { action, key, text, modifiers } => {
                if action != "down" { return Ok(()); }
                let m = modifiers as i64; let sign = key.chars().count() == 1; let mac = desk.kind() == Kind::Macos;
                if sign && m & 7 == 0 { return self.write(desk, text.filter(|t| !t.is_empty()).unwrap_or(key)); }
                if sign && m & 3 == 3 { if let Some(t) = text.filter(|t| !t.is_empty()) { return self.write(desk, t); } } // AltGr writes signs
                let held = [(2, "ctrl"), (1, "alt"), (8, "shift"), (4, if sign && !mac { "ctrl" } else { "meta" })]; // cmd+c on the person's Mac means ctrl+c here
                let key = match key.as_str() { " " => "space", "BrowserBack" => "escape", k => k };
                match crate::rules::shortcut(&held.iter().filter(|h| m & h.0 != 0).map(|h| h.1).chain([key]).collect::<Vec<_>>().join("+")) { Some(keys) => desk.hand(&Hand::Keys { keys }), None => Ok(()) }
            }
        }
    }
    fn inside(&self, (x, y): (f64, f64)) -> (f64, f64) { let f = |v: f64, n: i32| if v.is_finite() { v.clamp(0.0, (n - 1).max(0) as f64) } else { 0.0 }; (f(x, self.size[0]), f(y, self.size[1])) }
    fn mouse(&mut self, phone: &mut dyn Device, action: &str, at: (f64, f64), left: bool) -> Res {
        let (x, y) = self.inside(at);
        match action {
            "down" if left => { self.lift(phone)?; phone.hand(&Hand::Down { x: x as i32, y: y as i32, button: None })?; self.finger = Some(Finger { x, y, scroll: None, edge: false, button: None }); }
            "move" => if let Some(f) = self.finger.as_mut().filter(|f| f.scroll.is_none()) { (f.x, f.y) = (x, y); phone.hand(&Hand::Move { x: x as i32, y: y as i32 })?; },
            "up" => if let Some(f) = self.finger.as_mut().filter(|f| f.scroll.is_none()) { (f.x, f.y) = (x, y); self.lift(phone)?; },
            _ => {}
        }
        Ok(())
    }
    fn wheel(&mut self, phone: &mut dyn Device, at: (f64, f64), by: (f64, f64)) -> Res {
        if !by.0.is_finite() || !by.1.is_finite() || self.finger.as_ref().is_some_and(|f| f.scroll.is_none()) { return Ok(()); }
        let (w, h) = (self.size[0] as f64, self.size[1] as f64); let (edge, margin) = (w * 0.06, h * 0.12); // the edges have gestures of their own, so only a movement that begins there uses them
        let fits = |f: &Finger| if f.edge { (0.0..w).contains(&(f.x - by.0)) && (0.0..h).contains(&(f.y - by.1)) } else { f.x - by.0 >= edge && f.x - by.0 < w - edge && f.y - by.1 >= margin && f.y - by.1 < h - margin };
        if !self.finger.as_ref().is_some_and(fits) {
            self.lift(phone)?; let (x, y) = self.inside(at);
            let from_edge = (y < h * 0.05 && -by.1 > by.0.abs()) || (y > h * 0.97 && by.1 > by.0.abs()) || (x < w * 0.04 && -by.0 > by.1.abs()) || (x > w * 0.96 && by.0 > by.1.abs());
            // Start where there is room for the movement.
            let room = |v: f64, by: f64, lo: f64, hi: f64| if v - by < lo { (lo + by).min(hi) } else if v - by > hi { (hi + by).max(lo) } else { v.clamp(lo, hi) };
            let (x, y) = if from_edge { (if x < w * 0.04 { 0.0 } else if x > w * 0.96 { w - 1.0 } else { x }, if y < h * 0.05 { 0.0 } else if y > h * 0.97 { h - 1.0 } else { y }) } else { (room(x, by.0, edge, w - edge), room(y, by.1, margin, h - margin)) };
            phone.hand(&Hand::Down { x: x as i32, y: y as i32, button: None })?; self.finger = Some(Finger { x, y, scroll: Some(Instant::now()), edge: from_edge, button: None });
        }
        let f = self.finger.as_ref().unwrap(); let from = (f.x, f.y); let to = self.inside((from.0 - by.0, from.1 - by.1));
        let steps = ((to.0 - from.0).abs().max((to.1 - from.1).abs()) / 40.0).ceil().clamp(1.0, 12.0) as i32; // a jump would not count as scrolling
        for k in 1..=steps { let part = k as f64 / steps as f64; phone.hand(&Hand::Move { x: (from.0 + (to.0 - from.0) * part) as i32, y: (from.1 + (to.1 - from.1) * part) as i32 })?; }
        let f = self.finger.as_mut().unwrap(); (f.x, f.y, f.scroll) = (to.0, to.1, Some(Instant::now())); Ok(())
    }
    /// Takes the finger off the screen or lets the mouse button go, if one is down.
    pub fn lift(&mut self, phone: &mut dyn Device) -> Res { match self.finger.take() { None => Ok(()), Some(f) => match phone.hand(&Hand::Up { x: f.x as i32, y: f.y as i32, button: f.button }) { Err(DeviceError::Refused { code, .. }) => { if code == BROKE && f.scroll.is_none() { self.broke[1] += 1; } Ok(()) } r => r } } }

    /// Call often: ends a scroll that has come to rest, and shows the person what changed.
    pub fn tick(&mut self, phone: &mut dyn Device, to: &mut dyn Far) -> Res {
        self.tell(to);
        if self.finger.as_ref().and_then(|f| f.scroll).is_some_and(|t| t.elapsed() >= REST) { self.lift(phone)?; }
        if !to.watched() { self.picture.clear(); self.fields = Value::Null; self.looked = None; return Ok(()); }
        let painted = to.painted(); if !painted && !to.ready() || self.looked.is_some_and(|t| t.elapsed() < Duration::from_millis(if painted { 250 } else { 80 })) { return Ok(()); }
        let (s, shot) = if painted { (phone.view(false)?.0, None) } else { match phone.view(true) { Err(DeviceError::Refused { .. }) => phone.view(false)?, r => r? } }; self.size = s.size; self.looked = Some(Instant::now());
        if let Some(p) = shot.filter(|p| p.jpeg != self.picture || self.shown.is_none_or(|t| t.elapsed() > Duration::from_secs(5))) {
            if let Ok(j) = base64::engine::general_purpose::STANDARD.decode(&p.jpeg) { to.picture(s.size, &j); } self.picture = p.jpeg; self.shown = self.looked;
        }
        let fields = json!(s.elements.iter().filter(|e| e.edit && !e.off).take(30).map(field).collect::<Vec<_>>()); if fields != self.fields { to.show(json!({"t": "fields", "fields": fields})); self.fields = fields; }
        let f = s.elements.iter().find(|e| e.edit && e.focused).map_or(Value::Null, field);
        if self.tell_focus || f != self.focus { self.tell_focus = false; to.show(if f.is_null() { json!({"t": "focus", "kind": null}) } else { json!({"t": "focus", "kind": f["kind"], "field": f}) }); self.focus = f; }
        Ok(())
    }
}
/// So many letters are typed in one go. An app can take as few as 15 a second, and until they are all there nothing else happens.
const GO: usize = 50;
/// What waits in the row, the next first. Letters that wait together are typed in one go. Only plain ones: a sign that no keyboard has is entered in another way, and would take the letters around it along.
pub fn next(row: &mut VecDeque<Event>) -> Option<Event> {
    let first = row.pop_front()?; let Some(mut all) = letters(&first).filter(|t| !t.is_empty()).map(String::from) else { return Some(first) };
    while all.len() < GO { match row.front().and_then(letters) { Some(t) => all += t, None => break } row.pop_front(); }
    if all.len() > GO { row.push_front(Event::Input(Input::Text { text: all.split_off(GO) })); } // plain letters are one byte each
    Some(Event::Input(Input::Text { text: all }))
}
/// How many letters still wait there.
pub fn unwritten(row: &VecDeque<Event>) -> usize { row.iter().map(|e| match e { Event::Input(Input::Text { text }) => text.chars().count(), e => letters(e).map_or(0, |t| t.chars().count()) }).sum() }
/// Of a key that writes something, what it writes. Letting go of a key does nothing here, nor does shift alone.
fn letters(e: &Event) -> Option<&str> {
    let plain = |t: &str| t.chars().all(|c| matches!(c, ' '..='~')); let Event::Input(i) = e else { return None };
    match i {
        Input::Text { text } => Some(text.as_str()).filter(|t| plain(t)), Input::Key { action, .. } if action != "down" => Some(""), Input::Key { key, .. } if key == "Shift" => Some(""),
        Input::Key { key, text: Some(t), modifiers, .. } if key.chars().count() == 1 && *modifiers as i64 & 7 == 0 && !t.is_empty() => Some(t.as_str()).filter(|t| plain(t)), _ => None,
    }
}
/// Where a text box is and which keyboard it needs. Never what it holds.
fn field(e: &Element) -> Value {
    let [l, t, r, b] = e.area; let id = format!("{} {} {}", e.id, e.hint, e.label).to_lowercase(); let has = |w: &[&str]| w.iter().any(|w| id.contains(w));
    json!({"x": l, "y": t, "w": r - l, "h": b - t, "kind": if e.password { "password" } else if has(&["otp", "code", "kode"]) { "otp" } else if has(&["email"]) { "email" } else { "text" }})
}

#[cfg(test)]
#[path = "hands_tests.rs"]
mod tests;
