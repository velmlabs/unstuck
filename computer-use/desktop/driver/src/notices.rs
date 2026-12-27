//! What apps told the person in small messages at the edge of the screen. They are gone soon, so they are noted down as they pass on the session bus.
use crate::desk::{May, Note};
use std::{collections::{HashSet, VecDeque}, sync::{Arc, Mutex}, time::{Duration, Instant}};
use zbus::{blocking::{Connection, MessageIterator}, message::Type, zvariant::OwnedValue};

/// So many are kept, and so much of each text.
const MOST: usize = 100; const LONG: usize = 2000;
/// How long a message shows on the separate desktop, at most.
const STAYS: Duration = Duration::from_secs(8);
type Hints = std::collections::HashMap<String, OwnedValue>;
/// What is known.
#[derive(Default)] struct Book { /** The last number. */ last: u64, /** Those of allowed apps, with number and time. */ notes: VecDeque<(u64, Note, Instant)>, /** How many of other apps came. */ others: usize, /** When the latest of all came. */ times: VecDeque<Instant>, may: Option<May> }
type Kept = Arc<Mutex<Book>>;
#[derive(Default)] pub struct Notices { kept: Kept, bus: Option<Connection>, /** Where they pass. */ ear: Option<Connection>, /** When this began, in seconds since the computer started. */ since: f64, /** What dunst named already. */ old: Mutex<HashSet<i32>> }
fn say(e: impl std::fmt::Display) -> String { format!("the notifications of this desktop cannot be read: {e}") }
/// Some desktops allow <b> and the like in the text.
fn bare(s: &str) -> String {
    let mut o = String::new(); let mut rest = s;
    while let Some(k) = rest.find('<') { o += &rest[..k]; let t = &rest[k + 1..]; match t.find('>').filter(|_| t.starts_with(|c: char| c == '/' || c.is_ascii_alphabetic())) { Some(e) => { if t.starts_with("br") { o.push('\n'); } rest = &t[e + 1..]; } None => { o.push('<'); rest = t; } } }
    o += rest; for (a, b) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&amp;", "&")] { o = o.replace(a, b); } o.trim().chars().take(LONG).collect()
}
impl Notices {
    /// Starts to listen, until this is dropped. Those from before are not known, except on a desktop with dunst, which can still name them.
    pub fn start(may: May) -> Result<Notices, String> {
        let mut me = Notices::default(); (me.bus, me.since) = (Some(Connection::session().map_err(say)?), uptime()); me.kept.lock().unwrap().may = Some(may); let bus = Connection::session().map_err(say)?;
        bus.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus.Monitoring"), "BecomeMonitor", &(vec!["type='method_call',interface='org.freedesktop.Notifications',member='Notify'", "type='method_call',interface='org.gtk.Notifications',member='AddNotification'"], 0u32)).map_err(say)?;
        me.ear = Some(bus.clone()); let to = me.kept.clone(); std::thread::spawn(move || for m in MessageIterator::from(bus) { let Ok(m) = m else { return }; if let Some(n) = read(&m) { add(&to, n, Duration::ZERO); } }); Ok(me)
    }
    /// Those that still show when we start are named only once they are gone, so this is asked again each time.
    fn before(&self) {
        let Some(bus) = &self.bus else { return };
        let ask = |of: &str, what: &str, more: Option<&str>| match more { Some(m) => bus.call_method(Some("org.freedesktop.Notifications"), "/org/freedesktop/Notifications", Some(of), what, &("org.dunstproject.cmd0", m)), None => bus.call_method(Some("org.freedesktop.Notifications"), "/org/freedesktop/Notifications", Some(of), what, &()) };
        // How many show, and how many of these passed us by.
        let shown = || ask("org.freedesktop.DBus.Properties", "Get", Some("displayedLength")).ok().and_then(|r| r.body().deserialize::<OwnedValue>().ok()?.downcast_ref::<u32>().ok()).unwrap_or(0) as usize; let heard = || { self.kept.lock().unwrap().times.iter().filter(|t| t.elapsed() < STAYS).count() };
        let end = Instant::now() + STAYS; while uptime() - self.since < 30.0 && shown() > heard() && Instant::now() < end { std::thread::sleep(Duration::from_millis(200)); }
        let Ok(r) = ask("org.dunstproject.cmd0", "NotificationListHistory", None) else { return }; let Ok(l) = r.body().deserialize::<Vec<Hints>>() else { return };
        let up = uptime(); let number = |h: &Hints, k: &str| h.get(k).and_then(|v| v.downcast_ref::<i64>().ok().or_else(|| v.downcast_ref::<i32>().ok().map(i64::from))).unwrap_or(0); let text = |h: &Hints, k: &str| h.get(k).and_then(|v| v.downcast_ref::<&str>().ok()).unwrap_or_default().to_string();
        let mut l: Vec<(f64, Note)> = l.iter().filter(|h| (number(h, "timestamp") as f64) / 1e6 < self.since && self.old.lock().unwrap().insert(number(h, "id") as i32)).map(|h| (up - number(h, "timestamp") as f64 / 1e6, Note { from: vec![text(h, "desktop_entry"), text(h, "appname")], title: bare(&text(h, "summary")), text: bare(&text(h, "body")) })).collect();
        l.sort_by(|a, b| b.0.total_cmp(&a.0)); for (ago, n) in l { add(&self.kept, n, Duration::try_from_secs_f64(ago).unwrap_or_default()); }
    }
    /// The newest first: its number, what it says, and how long ago. Then how many came from other apps.
    pub fn list(&self, may: May) -> (Vec<(u64, Note, Duration)>, usize) {
        { let mut b = self.kept.lock().unwrap(); let n = b.notes.len(); b.notes.retain(|n| may(&n.1.from)); b.others += n - b.notes.len(); b.may = Some(may); } self.before();
        let now = Instant::now(); let b = self.kept.lock().unwrap(); let mut l: Vec<_> = b.notes.iter().map(|(k, n, t)| (*k, n.clone(), now.saturating_duration_since(*t))).collect(); l.sort_by_key(|x| (x.2, std::cmp::Reverse(x.0))); (l, b.others)
    }
}
impl Drop for Notices { fn drop(&mut self) { self.kept.lock().unwrap().may = None; if let Some(b) = self.ear.take() { let _ = b.close(); } } }
fn uptime() -> f64 { std::fs::read_to_string("/proc/uptime").ok().and_then(|t| t.split(' ').next()?.parse().ok()).unwrap_or(0.0) }
/// What may not be kept is only counted.
fn add(to: &Kept, mut n: Note, ago: Duration) {
    n.from.retain(|f| !f.is_empty()); if n.title.is_empty() && n.text.is_empty() { return; } let mut b = to.lock().unwrap(); let Some(may) = b.may.clone() else { return }; let at = Instant::now().checked_sub(ago).unwrap_or_else(Instant::now); b.times.push_back(at); if b.times.len() > MOST { b.times.pop_front(); }
    if !may(&n.from) { b.others += 1; return; } b.last += 1; let k = b.last; b.notes.push_back((k, n, at)); if b.notes.len() > MOST { b.notes.pop_front(); }
}
fn read(m: &zbus::Message) -> Option<Note> {
    if m.message_type() != Type::MethodCall { return None; } let b = m.body(); let text = |h: &Hints, k: &str| h.get(k).and_then(|v| v.downcast_ref::<&str>().ok()).unwrap_or_default().to_string();
    match m.header().member()?.as_str() {
        "Notify" => { let (app, _, _, title, body, _, hints, _) = b.deserialize::<(String, u32, String, String, String, Vec<String>, Hints, i32)>().ok()?; Some(Note { from: vec![text(&hints, "desktop-entry"), app], title: bare(&title), text: bare(&body) }) }
        "AddNotification" => { let (app, _, n) = b.deserialize::<(String, String, Hints)>().ok()?; Some(Note { from: vec![app], title: bare(&text(&n, "title")), text: bare(&text(&n, "body")) }) }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;
    #[test] fn signs_for_looks_are_left_out() { assert_eq!(bare("<b>Rina</b>: 1 &lt; 2 &amp;amp; <3<br/>ok "), "Rina: 1 < 2 &amp; <3\nok"); assert_eq!(bare("a < b"), "a < b"); assert_eq!(bare(&"x".repeat(5000)).len(), LONG); }
    #[test] fn both_kinds_are_understood_and_nothing_else() {
        let call = |i: &str, name: &str| zbus::Message::method_call("/x", name.to_string()).unwrap().interface(i.to_string()).unwrap(); let hints = |k: &'static str, v: &'static str| [(k, Value::from(v))].into_iter().collect::<std::collections::HashMap<_, _>>();
        let m = call("org.freedesktop.Notifications", "Notify").build(&("Firefox", 0u32, "", "Rina", "<i>hi</i>", Vec::<&str>::new(), hints("desktop-entry", "firefox-esr"), -1i32)).unwrap(); let n = read(&m).unwrap(); assert_eq!((n.from, n.title, n.text), (vec!["firefox-esr".to_string(), "Firefox".into()], "Rina".into(), "hi".into()));
        let m = call("org.gtk.Notifications", "AddNotification").build(&("org.gnome.Calendar", "id", hints("title", "Dentist"))).unwrap(); let n = read(&m).unwrap(); assert_eq!((n.from[0].as_str(), n.title.as_str(), n.text.as_str()), ("org.gnome.Calendar", "Dentist", ""));
        assert!(read(&call("a.b", "Other").build(&()).unwrap()).is_none()); assert!(read(&call("org.freedesktop.Notifications", "Notify").build(&("too", "short")).unwrap()).is_none());
    }
    fn all() -> May { Arc::new(|_| true) }
    fn note(app: &str, t: &str) -> Note { Note { from: vec![app.into()], title: t.into(), text: String::new() } }
    #[test] fn what_may_not_be_read_is_never_kept() {
        let only = |a: &'static str| -> May { Arc::new(move |f: &[String]| f.iter().any(|f| f == a)) }; let l = Notices::default(); l.kept.lock().unwrap().may = Some(only("chat")); for (a, t) in [("chat", "1"), ("bank", "code 1234"), ("chat", "2")] { add(&l.kept, note(a, t), Duration::ZERO); }
        { let b = l.kept.lock().unwrap(); assert_eq!((b.notes.len(), b.others, b.times.len()), (2, 1, 3)); } let (n, others) = l.list(only("chat")); assert_eq!((n.len(), others), (2, 1));
        let (n, others) = l.list(only("mail")); assert_eq!((n.len(), others), (0, 3), "what is not allowed any more is forgotten"); let k = l.kept.clone(); drop(l); add(&k, note("mail", "x"), Duration::ZERO); assert!(k.lock().unwrap().notes.is_empty(), "nor is anything kept afterwards");
    }
    #[test] fn only_so_many_are_kept_and_the_newest_comes_first() { let l = Notices::default(); l.kept.lock().unwrap().may = Some(all()); for k in 0..150 { add(&l.kept, Note { from: vec![String::new(), "a".into()], title: k.to_string(), text: String::new() }, Duration::from_secs(60)); } add(&l.kept, Note::default(), Duration::ZERO); let (l, _) = l.list(all()); assert_eq!((l.len(), l[0].0, l[0].1.title.as_str(), l[0].1.from.len()), (100, 150, "149", 1)); assert!(l[0].2 >= Duration::from_secs(59)); }
}
