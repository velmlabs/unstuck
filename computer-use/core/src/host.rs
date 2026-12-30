//! For an app that lets a person control plan6, such as Unstuck Desktop: one JSON message per line on standard input and output, each with its type in `t`. See docs/unstuck-desktop.md.
use crate::{config::Config, device::*, ears::{Ears, Omni}, hands::{self, Hands}, memory::Memory, models::Decider, owner::{plain, Files, Owner}, permit::{Permits, DAILY, MOST}, run::{Agent, Outcome}, screen::{Kind, Screen, Shot}, tools::{Connect, Models}, unstuck::{line, Event, Far, Input, Page}, told};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::VecDeque, io::{BufRead, BufReader, Read, Write}, path::PathBuf, sync::{atomic::{AtomicBool, Ordering::SeqCst}, Arc, Condvar, Mutex, MutexGuard}, thread::{sleep, spawn}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

/// Longer lines are not taken, and never sent.
pub const LINE: usize = 1 << 20;
/// Pictures on their way that the app has not drawn yet.
const AHEAD: u64 = 3;
/// The same picture is sent again after this long, for an app that lost one.
const AGAIN: Duration = Duration::from_secs(5);
/// Whoever says goodbye waits no longer than this, even for a model that is thinking.
const GOODBYE: Duration = Duration::from_secs(4);

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum In {
    Goal { goal: String, /** Whose goal it is, when not the person's own. */ from: Option<Value> }, Takeover, Apps,
    Approve { id: String, decision: String, /** How often a day, for "always". */ most: Option<Value> }, Permits, PermitRemove { id: Value }, PermitsForget { from: Value }, NeedsYouAnswer { id: String, outcome: Option<String>, text: Option<String> },
    Pause, Resume, StopAgent, Watch { on: bool }, Drawn { n: u64 }, Quit,
}
#[derive(Clone, Debug, PartialEq)]
enum Job { Goal(String, /** Whose. */ Option<String>), Takeover, Apps, /** Somebody wants to see it. */ Connect }
/// So many touches and keys may wait for the device.
const WAITING: usize = 20_000;
#[derive(Clone, Copy, PartialEq)]
enum Wants { Choice, Text, Hands }
#[derive(Default)]
struct Now { /** Gives pictures at any time. */ eyes: Option<Arc<dyn Eyes>>, job: Option<Job>, /** Of the goal under way. */ goal: Option<String>, busy: bool, there: bool, quit: bool, watch: bool, sent: u64, drawn: u64, last: Option<Instant>, open: Option<(String, Wants)>, /** That question can be answered with "always". */ always: bool, asked: u64, /** The person may use the device although nobody asked. */ held: bool, events: VecDeque<Event>, /** More was typed than fits there, and they were told. */ full: bool, told: Value }
/// The app at the other end.
#[derive(Clone)]
pub struct Link { out: Arc<Mutex<Box<dyn Write + Send>>>, now: Arc<(Mutex<Now>, Condvar)>, stop: Arc<AtomicBool>, paused: PathBuf, /** Where the standing permissions are. */ dir: PathBuf, kind: Kind }
/// Whose goals: a name that the app chose. Never shown, and no model sees it.
fn whose(v: &Value) -> Result<String, String> { v.as_str().filter(|s| (1..=64).contains(&s.chars().count())).map(String::from).ok_or("from must have 1 to 64 characters".into()) }

impl Link {
    fn now(&self) -> MutexGuard<'_, Now> { self.now.0.lock().unwrap() }
    /// False when it was too long. An app that is gone ends the work.
    /// Says the last word about the work. It is over before that is heard, so that the app can go on at once.
    fn finish(&self, v: &Value) {
        self.free(); if self.say(v) { return; }
        // The app has to hear that it is over, so a text is cut. In JSON a letter can take six times its room.
        if let Some(t) = v["text"].as_str() { let mut v = v.clone(); v["text"] = json!(t.chars().take(LINE / 8).chain(['…']).collect::<String>()); if self.say(&v) { return; } }
        self.error("failed", "the answer is too long to show");
    }
    /// The work is over, unless the next came already.
    fn free(&self) { let mut n = self.now(); if n.job.is_none() { (n.busy, n.goal) = (false, None); } }
    fn say(&self, v: &Value) -> bool {
        let l = format!("{v}\n"); if l.len() > LINE { return false; }
        let gone = { let mut o = self.out.lock().unwrap(); o.write_all(l.as_bytes()).and_then(|_| o.flush()).is_err() }; if gone { self.leave(); } true
    }
    fn error(&self, code: &str, detail: &str) { self.say(&json!({"t": "error", "error": code, "detail": plain(detail)})); }
    /// The device cannot be reached.
    fn away(&self) { let mut n = self.now(); (n.there, n.eyes) = (false, None); }
    fn leave(&self) { self.now().quit = true; self.stop.store(true, SeqCst); self.now.1.notify_all(); }
    /// Tells how things are, when that has changed.
    fn status(&self) {
        let v = { let mut n = self.now(); let state = if n.open.is_some() { "needs_you" } else if n.goal.is_some() { "agent" } else if n.there { "ready" } else { "offline" };
            let v = json!({"t": "status", "protocol": 1, "state": state, "device": self.kind, "goal": n.goal, "paused": self.paused.exists(), "watching": n.watch, "takeover": n.held || n.open.as_ref().is_some_and(|o| o.1 == Wants::Hands)}); if v == n.told { return; } n.told = v.clone(); v };
        self.say(&v);
    }
    fn begin(&self, j: Job) {
        { let mut n = self.now(); if n.busy || n.job.is_some() { drop(n); return self.error("busy", "something else is still going on"); } n.busy = true; self.stop.store(false, SeqCst); n.job = Some(j); } self.now.1.notify_all();
    }
    fn answer(&self, id: &str, wants: &[Wants], e: Event) {
        { let mut n = self.now(); if n.open.as_ref().is_some_and(|o| o.0 == id && wants.contains(&o.1)) { n.events.push_back(e); drop(n); self.now.1.notify_all(); return; } } self.error("too_late", "that question is not open");
    }
    fn take(&self, l: &[u8]) {
        let Ok(v) = serde_json::from_slice::<Value>(l) else { return self.error("bad_message", "that is not JSON") };
        if let Ok(i) = serde_json::from_value::<Input>(v.clone()) { let mut n = self.now(); if !n.held && n.open.as_ref().is_none_or(|o| o.1 != Wants::Hands) { return; }
            if n.events.len() < WAITING { n.events.push_back(Event::Input(i)); drop(n); self.now.1.notify_all(); } else if !std::mem::replace(&mut n.full, true) { drop(n); self.error("failed", told::FLOOD); } return; }
        let Ok(m) = serde_json::from_value::<In>(v) else { return self.error("bad_message", "unknown or incomplete message") };
        match m {
            In::Goal { goal, from } => match from.as_ref().map(whose).transpose() { Err(e) => self.error("bad_message", &e), Ok(_) if goal.trim().is_empty() => self.error("bad_message", "the goal is empty"), Ok(from) => self.begin(Job::Goal(goal.trim().into(), from)) },
            In::Takeover => self.begin(Job::Takeover), In::Apps => self.begin(Job::Apps),
            In::Permits => self.permits(|_| Ok(())),
            In::PermitRemove { id } => self.permits(|p| p.drop(|x| id.as_u64() == Some(x.id) || id.as_str() == Some(&x.id.to_string()))),
            In::PermitsForget { from } => match whose(&from) { Ok(f) => self.permits(|p| p.drop(|x| x.from.as_ref() == Some(&f))), Err(e) => self.error("bad_message", &e) },
            In::Approve { id, decision, most } if decision == "always" => {
                let (here, offered) = { let n = self.now(); (n.open.as_ref().is_some_and(|o| o.0 == id && o.1 == Wants::Choice), n.always) };
                match most.map_or(Some(DAILY as u64), |m| m.as_u64()).filter(|m| (1..=MOST as u64).contains(m)) { _ if !here => self.error("too_late", "that question is not open"), _ if !offered => self.error("bad_message", "this can only be allowed once"), None => self.error("bad_message", &format!("most must be a whole number from 1 to {MOST}")), Some(m) => self.answer(&id, &[Wants::Choice], Event::Always(m as usize)) }
            }
            In::Approve { id, decision, .. } => match decision.as_str() { "once" => self.answer(&id, &[Wants::Choice], Event::Choice(0)), "deny" => self.answer(&id, &[Wants::Choice], Event::Choice(1)), _ => self.error("bad_message", "decision must be once, always or deny") },
            In::NeedsYouAnswer { id, outcome, text } => match (outcome.as_deref(), text.map(|t| line(&t)).filter(|t| !t.is_empty())) {
                (Some("done"), None) => self.answer(&id, &[Wants::Hands], Event::Done), (Some("cant_solve"), None) => self.answer(&id, &[Wants::Hands, Wants::Text], Event::CannotSolve), (None, Some(t)) => self.answer(&id, &[Wants::Text], Event::Text(t)),
                _ => self.error("bad_message", "outcome must be done or cant_solve, or text must be given"),
            },
            In::Pause => { if let Err(e) = std::fs::write(&self.paused, "") { self.error("failed", &format!("it could not be paused: {e}")); } }
            In::Resume => { let _ = std::fs::remove_file(&self.paused); }
            In::StopAgent => if self.now().busy { self.stop.store(true, SeqCst); },
            In::Watch { on } => { let start = { let mut n = self.now(); n.watch = on; (n.sent, n.drawn, n.last) = (0, 0, None); on && !n.there && !n.busy && n.job.is_none() }; if start { self.begin(Job::Connect); } }
            In::Drawn { n } => { let mut s = self.now(); s.drawn = s.drawn.max(n.min(s.sent)); }
            In::Quit => self.leave(),
        }
        self.status();
    }
    /// Changes the standing permissions and tells how they are then.
    fn permits(&self, f: impl FnOnce(&Permits) -> Result<(), String>) { let p = Permits::new(&self.dir); match f(&p).and_then(|_| p.table()) { Ok(l) => if !self.say(&json!({"t": "permits", "permits": l})) { self.error("failed", "there are too many permissions to show"); }, Err(e) => self.error("failed", &e) } }
    pub(crate) fn failed(&self, why: &str) { self.error("failed", why); }
    fn read(&self, input: impl Read) {
        let mut r = BufReader::new(input); let mut l = vec![];
        while !self.now().quit {
            l.clear(); match (&mut r).take(LINE as u64 + 1).read_until(b'\n', &mut l) { Ok(0) | Err(_) => break, Ok(_) => {} }
            if l.len() > LINE { while !l.ends_with(b"\n") { l.clear(); if !matches!((&mut r).take(LINE as u64).read_until(b'\n', &mut l), Ok(n) if n > 0) { break; } } self.error("bad_message", "that line is too long"); continue; }
            if !l.iter().all(|b| b.is_ascii_whitespace()) { self.take(&l); }
        }
        self.leave();
    }
    fn draw(&self, size: [i32; 2], jpeg: &str) { let k = { let mut n = self.now(); if !n.watch { return; } n.sent += 1; n.last = Some(Instant::now()); n.sent }; self.say(&json!({"t": "picture", "n": k, "w": size[0], "h": size[1], "jpeg": jpeg})); }
    /// Shows whatever changes on the device, also while a model thinks, a step is being done or a question is open.
    fn paint(&self) {
        loop {
            let (eyes, fresh) = { let n = self.now(); if n.quit { return; } (n.eyes.clone().filter(|_| n.watch), n.sent == 0 || n.last.is_none_or(|t| t.elapsed() > AGAIN)) };
            let Some(eyes) = eyes.filter(|_| self.ready()) else { sleep(Duration::from_millis(50)); continue }; let t = Instant::now();
            match eyes.peek(fresh) { Ok(Some((size, jpeg))) => self.draw(size, &jpeg), Ok(None) => {} Err(_) => sleep(Duration::from_millis(500)) } // a break is noticed by whoever works with the device
            sleep((t.elapsed() * 2).clamp(Duration::from_millis(50), Duration::from_millis(400))); // most of the time is left to the device itself
        }
    }
    /// The next event, if one comes in time.
    fn event(&self, wait: Duration) -> Option<Event> { let n = self.now(); let mut n = self.now.1.wait_timeout_while(n, wait, |n| n.events.is_empty() && !n.quit).unwrap().0; n.full &= !n.events.is_empty(); hands::next(&mut n.events) }

    /// Puts a question to the person. Dropping it takes it back.
    pub fn ask(&self, page: &Page, shot: Option<&Shot>, time: Duration, always: Option<&str>) -> Asked {
        let (wants, mut v) = match page {
            Page::Question { text, details, choices } if !choices.is_empty() => (Wants::Choice, json!({"t": "approve_request", "text": text, "details": details})),
            Page::Question { text, .. } => (Wants::Text, json!({"t": "needs_you", "kind": "question", "text": text})), Page::Live { reason, .. } => (Wants::Hands, json!({"t": "needs_you", "kind": "takeover", "text": reason})),
        };
        let id = { let mut n = self.now(); n.asked += 1; let id = format!("{}-{}", std::process::id(), n.asked); n.events.clear(); n.open = Some((id.clone(), wants)); n.always = always.is_some(); id }; if let Some(t) = always { v["always"] = json!({"text": t}); } v["id"] = json!(id); v["seconds"] = json!(time.as_secs());
        let bare = v.clone(); if let Some(s) = shot { v["picture"] = json!(s.jpeg); }
        // Nobody can answer what was not shown in full, so it ends like a question that the person could not answer.
        if !self.say(&v) && !self.say(&bare) { { let mut n = self.now(); n.open = None; n.events.push_back(Event::CannotSolve); } self.error("failed", "a question was too long to show, so it counts as not allowed"); return Asked { link: self.clone(), id: None }; }
        self.status(); Asked { link: self.clone(), id: Some(id) }
    }
    /// While the agent is paused the person can use the device.
    pub fn hold(&self) -> Asked { { let mut n = self.now(); n.held = true; n.events.clear(); } self.status(); Asked { link: self.clone(), id: None } }
    /// Shows a line of the log.
    fn activity(&self, v: &Value) { if let Some(t) = words(v) { self.say(&json!({"t": "activity", "at": SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64), "text": plain(&t).chars().take(400).collect::<String>()})); } }
}
/// The live picture, whether something was asked or not.
impl Far for Link {
    fn poll(&mut self, wait: Duration) -> Option<Event> { self.event(wait) }
    fn watched(&self) -> bool { self.now().watch }
    /// A lost receipt must not stop the pictures for good.
    fn painted(&self) -> bool { self.now().eyes.is_some() }
    fn ready(&self) -> bool { let n = self.now(); n.sent - n.drawn < AHEAD || n.last.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) }
    fn picture(&mut self, size: [i32; 2], jpeg: &[u8]) { use base64::Engine; self.draw(size, &base64::engine::general_purpose::STANDARD.encode(jpeg)); }
    fn show(&mut self, v: Value) { self.say(&v); }
    fn unwritten(&mut self) -> usize { let mut n = self.now(); let k = hands::unwritten(&n.events); n.events.clear(); k }
    fn end(self: Box<Self>, _: &str, _: Option<Value>) {}
}
/// A question that is open, or a pause.
pub struct Asked { link: Link, id: Option<String> }
impl Asked {
    fn close(&mut self, how: &str) { let left = { let mut n = self.link.now(); if self.id.is_none() { n.held = false; } else { n.open = None; }
            let left = hands::unwritten(&n.events); n.events.clear(); left }; if left > 0 { self.link.error("failed", &told::letters(left)); }
        if let Some(id) = self.id.take() { self.link.say(&json!({"t": "closed", "id": id, "how": how})); } self.link.status(); }
}
impl Far for Asked {
    fn poll(&mut self, wait: Duration) -> Option<Event> { self.link.poll(wait) }
    fn watched(&self) -> bool { self.link.watched() }
    fn ready(&self) -> bool { self.link.ready() }
    fn painted(&self) -> bool { self.link.painted() }
    fn picture(&mut self, size: [i32; 2], jpeg: &[u8]) { self.link.picture(size, jpeg) }
    fn show(&mut self, v: Value) { self.link.show(v) }
    fn unwritten(&mut self) -> usize { self.link.unwritten() }
    fn end(mut self: Box<Self>, how: &str, _: Option<Value>) { self.close(how); }
}
impl Drop for Asked { fn drop(&mut self) { if self.id.is_some() || self.link.now().held { self.close("cancelled"); } } }

/// A line of the log in words. None for what only helps to find mistakes.
pub(crate) fn words(v: &Value) -> Option<String> {
    let s = |k: &str| v[k].as_str().map(String::from);
    if let Some(p) = v["plan"].as_array() { return Some(format!("Planned {} step{}", p.len(), if p.len() == 1 { "" } else { "s" })); }
    if v["post"].is_object() { return Some(format!("Watched: {} — {}", v["post"]["author"].as_str().unwrap_or(""), v["post"]["about"].as_str().unwrap_or(""))); }
    if let Some(w) = s("waiting_for") { let n = v["minutes"].as_u64().unwrap_or(1); return Some(format!("Waits for {} from {w}, at most {n} minute{}", if w == "anyone" { "a message" } else { "an answer" }, if n == 1 { "" } else { "s" })); }
    for (k, before) in [("goal", "Goal: "), ("did", "Did: "), ("not_done", "Not done: "), ("replan", "Planning again: "), ("owner_needed", "Needs you: "), ("asking_owner", "Asks you: "), ("permitted", "By your standing permission: "), ("approved", "You allowed: "), ("approval_void", "The approval no longer counts: "), ("waiting", "Waiting: "), ("back_to_app", ""), ("decider_failed", "The decision model failed: "), ("done", "Done: "), ("stopped", "Stopped: ")] { if let Some(t) = s(k) { return Some(format!("{before}{}", if k == "decider_failed" { told::model(&t).into() } else { t })); } }
    None
}

/// Tells the person where the text boxes are, just before the agent looks itself. Not after: the agent has to act on the screen it knows. A device without eyes of its own can only show its pictures then too.
struct Seen<'a> { inner: &'a mut dyn Device, link: Link, hands: &'a mut Hands }
impl Seen<'_> { fn show(&mut self) { let _ = self.hands.tick(self.inner, &mut self.link); } } // when the device is lost, the agent's own next call says so
impl Device for Seen<'_> {
    fn kind(&self) -> Kind { self.inner.kind() }
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { self.show(); self.inner.look(shot) }
    fn view(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { self.inner.view(shot) }
    fn wait(&mut self, ms: u64) -> Result<Screen, DeviceError> { self.show(); self.inner.wait(ms) }
    fn text(&mut self, i: usize, number: u64) -> Result<String, DeviceError> { self.inner.text(i, number) }
    fn act(&mut self, act: &Act, number: u64, exact: bool) -> Result<Acted, DeviceError> { self.inner.act(act, number, exact) }
    fn apps(&mut self) -> Result<Vec<String>, DeviceError> { self.inner.apps() }
    fn notices(&mut self, apps: &[String]) -> Result<(Vec<Notice>, usize), DeviceError> { self.show(); self.inner.notices(apps) }
    fn open_notice(&mut self, apps: &[String], key: &str) -> Result<Screen, DeviceError> { self.show(); self.inner.open_notice(apps, key) }
    fn clip(&mut self, own: Option<u64>) -> Result<Clip, DeviceError> { self.inner.clip(own) }
    fn ours(&mut self, own: u64) -> Result<(), DeviceError> { self.inner.ours(own) }
    fn lend(&mut self, number: u64) -> Result<(), DeviceError> { self.inner.lend(number) }
    fn unsure(&mut self) -> Result<Unsure, DeviceError> { self.inner.unsure() }
    fn settle(&mut self, ids: &str, yes: bool, texts: &str) -> Result<(), DeviceError> { self.inner.settle(ids, yes, texts) }
    fn whose(&mut self, own: bool) -> Result<(), DeviceError> { self.inner.whose(own) }
    fn forget_clip(&mut self) -> Result<(), DeviceError> { self.inner.forget_clip() }
    fn paste(&mut self, act: &Act, number: u64, exact: bool, clip: u64) -> Result<Acted, DeviceError> { self.inner.paste(act, number, exact, clip) }
    fn quick(&mut self) -> Result<Vec<Tile>, DeviceError> { self.show(); self.inner.quick() }
    fn switch(&mut self, name: &str, on: bool) -> Result<(Screen, bool), DeviceError> { self.show(); self.inner.switch(name, on) }
    fn listen(&mut self, ms: u64) -> Result<Sound, DeviceError> { self.show(); self.inner.listen(ms) }
    fn camera(&mut self, file: &str) -> Result<(), DeviceError> { self.show(); self.inner.camera(file) }
    fn hear(&mut self, i: usize, number: u64, ms: u64) -> Result<Sound, DeviceError> { self.show(); self.inner.hear(i, number, ms) }
    fn film(&mut self, ms: u64, every: u64, sound: bool) -> Result<Film, DeviceError> { self.show(); self.inner.film(ms, every, sound) }
    fn tape(&mut self, ms: u64, sound: bool) -> Result<(), DeviceError> { self.inner.tape(ms, sound) }
    fn unheard(&mut self) { self.inner.unheard() }
    fn taped(&mut self) -> Result<Tape, DeviceError> { self.inner.taped() }
    fn untape(&mut self) { self.inner.untape() }
    fn snap(&mut self) -> Result<(Screen, Option<Shot>), DeviceError> { self.inner.snap() }
    fn hand(&mut self, h: &Hand) -> Result<(), DeviceError> { self.inner.hand(h) }
}

pub struct Host<'a> { pub cfg: &'a Config, pub files: Files, pub connect: Connect<'a>, pub models: Models<'a>, pub log: Box<dyn FnMut(Value) + 'a> }
/// Works until the app says goodbye or is gone. `leave` is called if that takes too long.
pub fn serve(input: Box<dyn Read + Send>, out: Box<dyn Write + Send>, mut host: Host, leave: Box<dyn FnOnce() + Send>) {
    let link = Link { out: Arc::new(Mutex::new(out)), now: Default::default(), stop: host.files.stop.clone(), paused: host.files.dir.join("paused"), dir: host.files.dir.clone(), kind: host.cfg.kind() }; host.files.host = Some(link.clone());
    { let mut n = link.now(); (n.busy, n.job) = (true, Some(Job::Connect)); }
    { let l = link.clone(); spawn(move || { l.read(input); sleep(GOODBYE); leave(); }); } { let l = link.clone(); spawn(move || l.paint()); }
    let mut device: Option<(Box<dyn Device>, crate::owner::Lock)> = None; let mut hands = Hands::default();
    loop {
        let job = { let n = link.now(); let mut n = link.now.1.wait_timeout_while(n, Duration::from_millis(100), |n| n.job.is_none() && !n.quit).unwrap().0; if n.quit { return; } n.job.take() };
        let Some(job) = job else {
            // the pause can come from another window
            link.status(); if let Some((d, _)) = &mut device { if let Err(DeviceError::Lost(e)) = hands.tick(d.as_mut(), &mut link.clone()) { device = None; link.away(); host.gone(&link, &e); link.status(); } } continue
        };
        if device.is_none() { match host.files.lock().and_then(|l| Ok(((host.connect)()?, l))) { Ok(d) => { device = Some(d); { let mut n = link.now(); n.there = true; n.eyes = device.as_mut().and_then(|(d, _)| d.eyes()); } } Err(e) => { link.away(); if !matches!(job, Job::Goal(..)) { link.free(); } host.gone(&link, &e); } } } // a goal still gets its result
        if let Some((d, _)) = &mut device { if let Err(e) = host.work(job, d.as_mut(), &link, &mut hands) { device = None; link.away(); link.free(); host.gone(&link, &e); } }
        else if let Job::Goal(..) = job { link.finish(&json!({"t": "result", "ok": false, "confirmed": false, "cancelled": host.files.stopped(), "text": "the device cannot be reached", "seconds": 0, "dollars": 0})); }
        link.free(); link.status();
    }
}
impl Host<'_> {
    /// An error means that the device is lost.
    fn work(&mut self, job: Job, device: &mut dyn Device, link: &Link, hands: &mut Hands) -> Result<(), String> {
        match job {
            Job::Connect => Ok(()),
            Job::Apps => match device.apps() { Ok(l) => { link.finish(&json!({"t": "apps", "apps": l.iter().map(|a| json!({"name": a, "allowed": self.cfg.rules.allows(a), "commands": self.cfg.rules.commands(a)})).collect::<Vec<_>>()})); Ok(()) } Err(DeviceError::Refused { why, code, .. }) => { link.free(); link.error("failed", &told::refusal(&code, &why)); Ok(()) } Err(DeviceError::Lost(e)) => Err(e) },
            // They are here already, so their other devices stay quiet.
            Job::Takeover => { let phones = self.files.unstuck.take(); let r = self.files.hand_over("You asked for it.", device); self.files.unstuck = phones; r.map(|_| ()) }
            Job::Goal(goal, from) => {
                let mut rules = self.cfg.rules.clone(); (rules.permits, rules.from) = (Some(self.files.dir.clone()), from); if rules.from.is_some() { rules.for_others(); }
                self.files.fresh(); link.now().goal = Some(goal.clone()); link.status(); let start = Instant::now();
                let (planner, mut decider) = match (self.models)(true) { Ok((Some(p), d)) => (p, d), Ok((None, _)) => return self.failed(link, "there is no planning model"), Err(e) => return self.failed(link, &told::unusable(&e)) }; let mut planner = planner; let mut ears = match Omni::of(self.cfg) { Ok(e) => e, Err(e) => return self.failed(link, &told::unusable(&e)) };
                let mut memory = match Memory::of(self.cfg) { Ok(m) => m, Err(e) => return self.failed(link, told::memory(&e)) }; let log = &mut self.log; let mut note = |v: Value| { link.activity(&v); log(v); }; let mut seen = Seen { inner: device, link: link.clone(), hands };
                let o = Agent { rules: &rules, device: &mut seen, planner: planner.as_mut(), decider: decider.as_mut().map(|d| d.as_mut() as &mut dyn Decider), ears: ears.as_mut().map(|e| e as &mut dyn Ears), owner: &mut self.files, log: &mut note, memory: memory.as_mut(), job: None, pause: Duration::from_secs(1) }.run(&goal);
                let dollars = planner.spent() + decider.map_or(0.0, |d| d.spent()) + ears.map_or(0.0, |e| e.spent()); let (ok, confirmed, text) = match o { Outcome::Done { summary, confirmed } => (true, confirmed, summary), Outcome::Stopped(w) => (false, false, w) };
                let lost = text.contains("lost the connection"); if lost { link.away(); }
                link.finish(&json!({"t": "result", "ok": ok, "confirmed": confirmed, "cancelled": !ok && self.files.stopped(), "text": plain(&text), "seconds": start.elapsed().as_secs(), "dollars": (dollars * 1e4).round() / 1e4}));
                if lost { Err(text) } else { Ok(()) }
            }
        }
    }
    /// Unstuck may show it to an agent, so it gets one of our own sentences. The real one is in the log.
    fn gone(&mut self, link: &Link, why: &str) { if why.contains(crate::marks::BROKEN) { eprintln!("plan6: {why}"); } link.error("device", told::device(why)); self.write(); }
    fn write(&mut self) { for e in told::real() { (self.log)(json!({"real_error": e})); } }
    fn failed(&mut self, link: &Link, why: &str) -> Result<(), String> { self.write(); link.error("models", why); link.finish(&json!({"t": "result", "ok": false, "confirmed": false, "cancelled": false, "text": plain(why), "seconds": 0, "dollars": 0})); Ok(()) }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
