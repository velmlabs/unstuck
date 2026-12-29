//! The owner: approves, signs in, answers and pauses. Runs in a separate program that no model can reach.
use crate::{config::UnstuckConfig, hands::Hands, host::Link, permit::{Always, Permits}, device::{Device, DeviceError}, screen::Shot, stop::Stop, unstuck::{Event, Far, Page, Session}};
use serde_json::json;
use serde::{Deserialize, Serialize};
use std::{io, path::{Path, PathBuf}, sync::{atomic::AtomicBool, Arc}, thread::sleep, time::{Duration, Instant}};

/// What the owner sees before saying yes.
#[derive(Clone, Debug, Default)]
pub struct Approval { pub action: String, pub app: String, pub reasons: Vec<String>, /** Every text box on screen, in full. */ pub texts: Vec<String>, pub warnings: Vec<String>, pub shot: Option<Shot>, /** What "always" would permit. None when this has to be asked each time. */ pub always: Option<Always>, /** Minutes, when waiting as long as for others is not worth it. */ pub within: Option<f64> }
pub trait Owner {
    fn approve(&mut self, a: &Approval) -> bool;
    /// The last question got no answer at all.
    fn unanswered(&self) -> bool { false }
    /// Ask the owner to do something on the device themselves. True when they say it is done, an error when the device is lost.
    fn hand_over(&mut self, why: &str, phone: &mut dyn Device) -> Result<bool, String>;
    fn ask(&mut self, question: &str) -> Option<String>;
    /// Blocks while the owner has paused the agent. They may use the device meanwhile. True when it was paused, an error when it is lost.
    fn pause_point(&mut self, _: &mut dyn Device) -> Result<bool, String> { Ok(false) }
    /// The one who gave the task has cancelled it.
    fn stopped(&self) -> bool { false }
    /// The same, for whatever waits meanwhile.
    fn stop(&self) -> Option<Stop> { None }
}

/// Talks to the owner's program through files in a private folder.
pub struct Files { pub dir: PathBuf, pub minutes: f64, /** Set when the task is cancelled. */ pub stop: Arc<AtomicBool>, /** Asks on the owner's own device too. */ pub unstuck: Option<(UnstuckConfig, String)>, /** The app that started us shows the questions too. */ pub host: Option<Link>, silent: bool, /** The last yes was an "always", for so many times a day. */ keep: Option<usize> }
/// A question of the agent. `kind` is approve, hand_over or ask.
#[derive(Clone, Serialize, Deserialize)]
pub struct Question { pub id: String, pub kind: String, pub text: String }
impl Question {
    /// The one that waits for an answer.
    pub fn open(dir: &Path) -> Option<Question> { get(&dir.join("ask.json")) }
    pub fn answer(&self, dir: &Path, text: &str) -> io::Result<()> { put(&dir.join("answer.json"), &serde_json::to_vec(&Answer { id: self.id.clone(), text: text.into() })?) }
}
/// Ends what an agent with this folder works on, before its next step.
pub fn stop(dir: &Path) -> io::Result<()> { std::fs::write(dir.join("stop"), "") }
#[derive(Serialize, Deserialize)]
struct Answer { id: String, text: String }

/// Appears complete or not at all.
fn put(p: &Path, b: &[u8]) -> io::Result<()> { let t = p.with_extension("new"); std::fs::write(&t, b)?; std::fs::rename(t, p) }
fn get<T: for<'a> Deserialize<'a>>(p: &Path) -> Option<T> { serde_json::from_slice(&std::fs::read(p).ok()?).ok() }
fn now() -> u128 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()) }

/// Given back at once. Closing the file is not enough: a program that is being started just then has it open too, for a moment.
#[derive(Debug)] pub struct Lock(std::fs::File);
impl Drop for Lock { fn drop(&mut self) { let _ = self.0.unlock(); } }

impl Files {
    pub fn new(dir: &Path, minutes: f64) -> io::Result<Files> {
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?; }
        Ok(Files { dir: dir.into(), minutes, stop: Default::default(), unstuck: None, host: None, silent: false, keep: None })
    }
    /// Held while an agent works, because approvals and the device cannot be shared.
    pub fn lock(&self) -> Result<Lock, String> { let f = std::fs::File::create(self.dir.join("lock")).map_err(|e| e.to_string())?; f.try_lock().map_err(|_| "another agent is already using this device".to_string())?; self.fresh(); self.forget(); Ok(Lock(f)) }
    /// What was asked says what was on the screen. After a kill it is still there.
    fn forget(&self) { for n in ["ask.json", "ask.jpg", "answer.json", "ask.new", "answer.new"] { let _ = std::fs::remove_file(self.dir.join(n)); } }
    fn stop(&self) -> Stop { Stop { flag: self.stop.clone(), file: Some(self.dir.join("stop")) } }
    /// A stop was for the work before.
    pub fn fresh(&self) { let _ = std::fs::remove_file(self.dir.join("stop")); }
    /// Sends a page to the owner's phones, open for this long. The note says so when no alert went out.
    pub fn page(&self, page: Page, time: Duration) -> Result<(Box<dyn Far>, String), String> {
        let (cfg, key) = self.unstuck.as_ref().ok_or("there is no [unstuck] block")?; let mut s = Session::open(cfg, key, page, time)?;
        let how = match s.alert() { Ok(_) => String::new(), Err(e) => format!("no alert could be sent: {e}. Open this on any device, whoever has it can answer: {}", s.link()) }; Ok((Box::new(s), how))
    }
    /// Opens a link and sends it to the owner's phones. The note is for the window where `plan6 owner` runs, never for the agent's own output: whoever has the link can answer.
    fn send(&self, page: Page) -> (Option<Session>, String) {
        let Some((cfg, key)) = &self.unstuck else { return (None, String::new()) };
        match Session::open(cfg, key, page, Duration::from_secs_f64(self.minutes * 60.0)) {
            Err(e) => { eprintln!("Unstuck: {e}"); (None, format!("\nThis could not be sent to your phone: {e}\n")) }
            Ok(mut s) => match s.alert() {
                Ok(n) => { eprintln!("Sent to {n} phone(s) through Unstuck."); (Some(s), format!("\nAlso sent to {n} phone(s) through Unstuck.\n")) }
                Err(e) => { let l = s.link(); (Some(s), format!("\nOr open this link on any device ({e}). Whoever has it can answer:\n  {l}\n")) }
            },
        }
    }
    /// Asks here and on the owner's own device; the first answer counts. None when nobody answers in time or the folder does not work.
    fn question(&mut self, kind: &str, text: String, page: Page, shot: Option<&Shot>, always: Option<&str>, mut phone: Option<&mut dyn Device>) -> Result<Option<String>, String> {
        self.silent = false; self.keep = None; if self.stopped() { return Ok(None); }
        let choices = match &page { Page::Question { choices, .. } => choices.clone(), _ => vec![] }; let time = Duration::from_secs_f64(self.minutes * 60.0); let mut far: Vec<(Box<dyn Far>, Hands)> = vec![]; let mut gone = None;
        if let Some(h) = &self.host { far.push((Box::new(h.ask(&page, shot, time, always)), Hands::default())); } let (s, note) = self.send(page); if let Some(s) = s { far.push((Box::new(s), Hands::default())); }
        let q = Question { id: format!("{}-{}", now(), std::process::id()), kind: kind.into(), text: text + &note }; let (ask, answer) = (self.dir.join("ask.json"), self.dir.join("answer.json"));
        let _ = std::fs::remove_file(&answer); let Some(()) = serde_json::to_vec(&q).ok().and_then(|b| put(&ask, &b).ok()) else { return Ok(None) };
        eprintln!("Waiting for you, at most {} minutes: answer in the window where `plan6 owner` runs{}.", self.minutes, if !far.is_empty() { " or on your own device" } else { "" });
        let end = Instant::now() + time; let mut got = None; let mut how = ("cancelled", None);
        'ask: while Instant::now() < end && !self.stopped() && got.is_none() {
            if let Some(a) = get::<Answer>(&answer).filter(|a| a.id == q.id) { if a.text == "done" { how.0 = "resolved"; } got = Some(a.text); break; }
            if far.is_empty() { sleep(Duration::from_millis(100)); }
            let mut over = None;
            for (n, (s, hands)) in far.iter_mut().enumerate() { match s.poll(Duration::from_millis(20)) {
                Some(Event::Choice(i)) => { how = ("answered", Some(json!({"choice": i, "label": choices[i]}))); got = Some(if i == 0 { "yes" } else { "no" }.into()); }
                Some(Event::Always(n)) => { how = ("answered", Some(json!({"choice": 0, "label": choices[0]}))); got = Some("yes".into()); self.keep = Some(n); }
                Some(Event::Text(t)) => { how = ("answered", Some(json!({"text": t}))); got = Some(t); }
                Some(Event::Done) => { how.0 = "resolved"; got = Some("done".into()); }
                Some(Event::CannotSolve) => got = Some("the person could not do it".into()),
                Some(Event::Over(w)) => { eprintln!("Unstuck: {w}. You can still answer in the `plan6 owner` window."); over = Some(n); }
                Some(Event::Input(i)) => if let Some(p) = &mut phone { if let Err(e) = hands.input(&mut **p, i) { gone = Some(e); break 'ask; } },
                None => if let Some(p) = &mut phone { if let Err(e) = hands.tick(&mut **p, &mut **s) { gone = Some(e); break 'ask; } },
            } if got.is_some() { break; } }
            if let Some(n) = over { far.remove(n); }
        }
        if got.is_none() && Instant::now() >= end { how.0 = "timed_out"; }
        for (mut s, mut hands) in far { if let Some(p) = &mut phone { if gone.is_none() { gone = hands.lift(&mut **p).err(); } } hands.last(&mut *s); s.end(how.0, how.1.clone()); }
        self.forget(); self.silent = got.is_none();
        gone.filter(|e| !e.is_cancelled()).map_or(Ok(got), |e| Err(words(e)))
    }
}
fn words(e: DeviceError) -> String { match e { DeviceError::Lost(e) => crate::told::device(&e).into(), DeviceError::Refused { why, code, .. } => crate::told::refusal(&code, &why) } }
/// The buttons of an approval. The first one allows.
const ALLOW: [&str; 2] = ["Allow once", "No"];
impl Owner for Files {
    fn approve(&mut self, a: &Approval) -> bool {
        let list = |t: &str, v: &[String]| if v.is_empty() { String::new() } else { format!("\n{t}\n{}\n", v.iter().map(|x| format!("  {}", x.replace('\n', "\n  "))).collect::<Vec<_>>().join("\n")) };
        let pic = a.shot.as_ref().and_then(|s| { use base64::Engine; let p = self.dir.join("ask.jpg"); put(&p, &base64::engine::general_purpose::STANDARD.decode(&s.jpeg).ok()?).ok()?; Some(format!("\nPicture of the screen: {}\n", p.display())) }).unwrap_or("\nThere is no picture of this screen.\n".into());
        // On the phone the warnings come first, so that a long text cannot push them out of sight. The whole text is there, above the buttons.
        let (why, texts, warn) = (list("Why you are asked:", &a.reasons), list(if a.reasons.iter().any(|r| r == crate::run::THEIRS) { "What was copied, and other text:" } else { "Text on the screen:" }, &a.texts), list("WARNING:", &a.warnings)); let what = format!("The agent wants to {}\nin {}\n", a.action, a.app);
        let page = Page::Question { text: plain(&format!("Allow plan6 to {}?", a.action)).chars().take(200).collect(), details: plain(&format!("{what}{warn}{why}{texts}")), choices: ALLOW.map(String::from).to_vec() };
        let all = self.minutes; self.minutes = a.within.map_or(all, |m| m.min(all));
        let yes = self.question("approve", format!("{what}{why}{texts}{warn}{pic}"), page, a.shot.as_ref(), a.always.as_ref().map(|x| x.text.as_str()), None).ok().flatten().as_deref() == Some("yes"); self.minutes = all;
        // Kept before the step. When that fails it is an ordinary yes, and the app hears why.
        if let (true, Some(n), Some(x)) = (yes && !self.stopped(), self.keep.take(), &a.always) { if let (Err(e), Some(h)) = (Permits::new(&self.dir).give(x, n), &self.host) { h.failed(&format!("allowed this once, but not for good: {e}")); } } yes
    }
    fn hand_over(&mut self, why: &str, phone: &mut dyn Device) -> Result<bool, String> { let page = Page::Live { reason: plain(why).chars().take(300).collect(), kind: phone.kind() }; Ok(self.question("hand_over", format!("The {} needs you: do this on it yourself.\n{why}\n", phone.kind().word()), page, None, None, Some(phone))?.as_deref() == Some("done")) }
    fn ask(&mut self, q: &str) -> Option<String> { let page = Page::Question { text: plain(q), details: String::new(), choices: vec![] }; self.question("ask", format!("The agent asks: {q}\n"), page, None, None, None).ok().flatten().filter(|a| !a.is_empty()) }
    fn pause_point(&mut self, phone: &mut dyn Device) -> Result<bool, String> {
        let paused = |me: &Self| me.dir.join("paused").exists() && !me.stopped(); if !paused(self) { return Ok(false); }
        let Some(mut far) = self.host.as_ref().map(|h| h.hold()) else { while paused(self) { sleep(Duration::from_millis(100)); } return Ok(true) }; let mut hands = Hands::default();
        let mut r = Ok(()); while r.is_ok() && paused(self) { r = match far.poll(Duration::from_millis(50)) { Some(Event::Input(i)) => hands.input(phone, i), _ => hands.tick(phone, &mut far) }; }
        let r = r.and_then(|_| hands.lift(phone)); hands.last(&mut far); r.map(|_| true).map_err(words)
    }
    fn unanswered(&self) -> bool { self.silent }
    fn stopped(&self) -> bool { Files::stop(self).came() }
    fn stop(&self) -> Option<Stop> { Some(Files::stop(self)) }
}

/// Screen text made safe to print: no terminal commands, no invisible or direction-changing characters.
pub fn plain(s: &str) -> String { s.chars().map(|c| if (c.is_control() && c != '\n') || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}') { '□' } else { c }).collect() }

/// One question from the agent, if there is one waiting. `read` gets one line from the owner.
pub fn serve_once(dir: &Path, out: &mut dyn io::Write, read: &mut dyn FnMut() -> Option<String>) -> io::Result<bool> {
    let ask = dir.join("ask.json"); let Some(q) = get::<Question>(&ask) else { return Ok(false) };
    let how = match q.kind.as_str() { "approve" => "Type yes to allow it once. Anything else means no: ", "hand_over" => "Type done when finished. Anything else stops the agent: ", _ => "Your answer: " };
    write!(out, "\n----------------------------------------\n{}\n{how}", plain(&q.text))?; out.flush()?;
    let text = read().unwrap_or_default().trim().to_string();
    if get::<Question>(&ask).is_none_or(|n| n.id != q.id) { writeln!(out, "too late: the agent has stopped waiting")?; return Ok(true); }
    q.answer(dir, &text)?;
    // wait until it is taken, so the same question is not shown twice
    for _ in 0..50 { if get::<Question>(&ask).is_none_or(|n| n.id != q.id) { break; } sleep(Duration::from_millis(100)); }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::SeqCst;
    use std::thread;
    struct NoPhone;
    impl Device for NoPhone {
        fn look(&mut self, _: bool) -> Result<(crate::screen::Screen, Option<Shot>), DeviceError> { unreachable!() }
        fn wait(&mut self, _: u64) -> Result<crate::screen::Screen, DeviceError> { unreachable!() }
        fn text(&mut self, _: usize, _: u64) -> Result<String, DeviceError> { unreachable!() }
        fn act(&mut self, _: &crate::device::Act, _: u64, _: bool) -> Result<crate::device::Acted, DeviceError> { unreachable!() }
    }
    fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("plan6-owner-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); d }
    /// Runs `ask` against an owner who types `line`. Gives back the answer and what the owner saw.
    fn with<T: Send + 'static>(n: &str, line: &str, ask: impl FnOnce(&mut Files) -> T + Send + 'static) -> (T, String) {
        let d = dir(n); let mut f = Files::new(&d, 0.1).unwrap(); let h = thread::spawn(move || ask(&mut f)); let mut out = vec![]; let end = Instant::now() + Duration::from_secs(5);
        while !serve_once(&d, &mut out, &mut || Some(line.into())).unwrap() { if Instant::now() > end || h.is_finished() { break; } thread::sleep(Duration::from_millis(20)); }
        (h.join().unwrap(), String::from_utf8(out).unwrap())
    }
    fn a() -> Approval { Approval { action: "tap \"Publish\"".into(), app: "app".into(), reasons: vec!["REASON".into()], texts: vec!["Body: line one\nline two \u{1b}[2Jend".into()], warnings: vec!["WARN".into()], shot: Some(Shot { jpeg: "QUJD".into(), size: [1, 1] }), always: None, within: None } }
    #[test] fn yes_is_yes_and_the_owner_sees_everything() {
        let (ok, seen) = with("yes", "yes", |f| f.approve(&a())); assert!(ok); for w in ["Publish", "app", "REASON", "line two", "WARN", ".jpg"] { assert!(seen.contains(w), "{w}: {seen}"); } assert!(!seen.contains('\u{1b}'));
    }
    #[test] fn anything_else_is_no() { for (k, l) in ["", "y", "no", "yes please", "maybe"].iter().enumerate() { assert!(!with(&format!("no{k}"), l, |f| f.approve(&a())).0, "{l}"); } }
    #[test] fn no_answer_in_time_is_no() { let d = dir("late"); let mut f = Files::new(&d, 0.005).unwrap(); assert!(!f.approve(&a())); assert!(f.unanswered()); let mut out = vec![]; assert!(!serve_once(&d, &mut out, &mut || Some("yes".into())).unwrap(), "the old question is gone"); }
    #[test] fn an_answer_to_an_earlier_question_does_not_count() {
        let d = dir("old"); let mut f = Files::new(&d, 0.005).unwrap(); std::fs::write(d.join("answer.json"), r#"{"id":"1","text":"yes"}"#).unwrap(); assert!(!f.approve(&a()));
        let mut f = Files::new(&d, 0.02).unwrap(); let h = thread::spawn(move || f.approve(&a())); thread::sleep(Duration::from_millis(300)); let mut out = vec![];
        // the owner answers after the question ran out
        serve_once(&d, &mut out, &mut || { thread::sleep(Duration::from_millis(1500)); Some("yes".into()) }).unwrap(); assert!(!h.join().unwrap()); assert!(String::from_utf8(out).unwrap().contains("too late"));
    }
    #[test] fn questions_and_hand_over() { assert_eq!(with("ask", "blue", |f| f.ask("COLOUR?")).0, Some("blue".into())); let (ok, seen) = with("hand", "done", |f| f.hand_over("PASSWORD", &mut NoPhone).unwrap()); assert!(ok && seen.contains("PASSWORD")); assert!(!with("hand2", "stop", |f| f.hand_over("x", &mut NoPhone).unwrap()).0); }
    #[test] fn a_cancelled_question_is_taken_back_at_once() { let d = dir("cancel"); let mut f = Files::new(&d, 1.0).unwrap(); let stop = f.stop.clone(); let h = thread::spawn(move || f.approve(&a())); thread::sleep(Duration::from_millis(300)); assert!(d.join("ask.json").exists()); stop.store(true, SeqCst); let t = Instant::now(); assert!(!h.join().unwrap()); assert!(t.elapsed() < Duration::from_secs(1) && !d.join("ask.json").exists()); }
    /// An engine that was killed while it asked leaves what was on the screen. The next one takes it away before it does anything.
    #[test] fn a_question_of_a_killed_engine_does_not_stay() {
        const LEFT: [&str; 5] = ["ask.json", "ask.jpg", "answer.json", "ask.new", "answer.new"]; let d = dir("killed"); let f = Files::new(&d, 1.0).unwrap(); let write = || for n in LEFT { std::fs::write(d.join(n), "private").unwrap(); }; let left = || LEFT.iter().filter(|n| d.join(n).exists()).count();
        write(); std::fs::write(d.join("log.jsonl"), "x").unwrap(); let one = f.lock().unwrap(); assert_eq!(left(), 0); write(); assert!(f.lock().is_err()); assert_eq!(left(), 5, "the question of an agent that works"); drop(one); assert!(d.join("log.jsonl").exists());
        let (ok, seen) = with("shown", "yes", |f| f.approve(&a())); assert!(ok && seen.contains("ask.jpg")); assert_eq!(LEFT.iter().filter(|n| std::env::temp_dir().join(format!("plan6-owner-shown-{}", std::process::id())).join(n).exists()).count(), 0, "nor the picture after an answer");
    }
    #[test] fn a_small_question_waits_less_and_never_longer_than_the_owner_said() {
        let d = dir("within"); for (all, within) in [(1.0, 0.005), (0.005, 1.0)] { let mut f = Files::new(&d, all).unwrap(); let t = Instant::now(); assert!(!f.approve(&Approval { within: Some(within), ..a() }) && f.unanswered()); assert!(t.elapsed() < Duration::from_secs(5), "{all} {within}"); assert_eq!(f.minutes, all, "the next question has its own time"); }
    }
    /// A program that is just being started has a copy of all open files for a moment, and with it the lock.
    #[test] fn a_lock_that_was_given_back_can_be_taken_at_once() {
        let d = dir("again"); let f = Files::new(&d, 1.0).unwrap(); let end = Arc::new(AtomicBool::new(false)); let l: Vec<_> = (0..3).map(|_| { let e = end.clone(); thread::spawn(move || while !e.load(SeqCst) { let _ = std::process::Command::new("true").current_dir("/").status(); }) }).collect();
        let bad = (0..20_000).filter(|_| f.lock().is_err()).count(); end.store(true, SeqCst); for h in l { h.join().unwrap(); } assert_eq!(bad, 0, "of 20000");
    }
    #[test] fn one_agent_at_a_time() { let d = dir("lock"); let f = Files::new(&d, 1.0).unwrap(); let one = f.lock().unwrap(); assert!(f.lock().unwrap_err().contains("already")); drop(one); assert!(f.lock().is_ok()); }
    #[cfg(unix)] #[test] fn only_the_owner_can_read_the_folder() { use std::os::unix::fs::PermissionsExt; let d = dir("mode"); Files::new(&d, 1.0).unwrap(); assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700); }
    #[test] fn pausing_holds_the_agent() { let d = dir("pause"); let mut f = Files::new(&d, 1.0).unwrap(); std::fs::write(d.join("paused"), "").unwrap(); let d2 = d.clone(); thread::spawn(move || { thread::sleep(Duration::from_millis(400)); std::fs::remove_file(d2.join("paused")).unwrap(); }); let t = Instant::now(); f.pause_point(&mut NoPhone).unwrap(); assert!(t.elapsed() >= Duration::from_millis(350)); }
    #[test] fn hidden_characters_are_shown_as_boxes() { assert_eq!(plain("a\u{1b}b\u{202e}c\u{200b}d\ne é ☕"), "a□b□c□d\ne é ☕"); }
}
