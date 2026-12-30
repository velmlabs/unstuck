use super::*;
use crate::{config::UnstuckConfig, device::{Act, Hand}, models::{stop_tests::{self, Behave::*, Server}, Do, Planner, Situation, Step}, screen::Element};
use std::{cell::RefCell, io::PipeWriter, net::TcpListener, rc::Rc, sync::mpsc::{channel, Receiver, Sender}};

/// A phone with a button that needs a yes, and a picture that is never the same twice.
#[derive(Default)] struct Phone { /** What the second button says, if not "Publish", and the app. */ label: String, app: String, acts: usize, hands: Vec<String>, views: u64, lost: bool, starts: usize, sent: bool, no_apps: bool, /** Has eyes of its own. */ eyes: bool, /** What it shows, for them. */ shows: u64, peeks: u64, shots: u64 }
type P = Arc<Mutex<Phone>>;
struct Fake(P);
impl Fake { fn screen(&self) -> Screen { let e = |i: usize, t: &str| Element { i, kind: "Button".into(), text: t.into(), tap: true, area: [0, i as i32 * 50, 100, i as i32 * 50 + 40], ..Default::default() }; let (sent, label, app) = { let p = self.0.lock().unwrap(); let or = |s: &str, d: &str| if s.is_empty() { d.to_string() } else { s.into() }; (p.sent, or(&p.label, "Publish"), or(&p.app, "app")) }; Screen { number: 7 + sent as u64, app, size: [100, 200], elements: if sent { vec![e(1, "Sent")] } else { vec![e(1, "Next"), e(2, &label)] }, ..Default::default() } } }
impl Device for Fake {
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { Ok((self.screen(), shot.then(|| Shot { jpeg: "TE9PSw==".into(), size: [50, 100] }))) }
    fn eyes(&mut self) -> Option<Arc<dyn Eyes>> { self.0.lock().unwrap().eyes.then(|| Arc::new(FakeEyes(self.0.clone(), Mutex::new(u64::MAX))) as _) }
    fn view(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { use base64::Engine; { let mut p = self.0.lock().unwrap(); if p.lost { return Err(DeviceError::Lost("cable".into())); } p.views += 1; p.shots += shot as u64; } let n = self.0.lock().unwrap().views; Ok((self.screen(), Some(Shot { jpeg: base64::engine::general_purpose::STANDARD.encode(format!("VIEW{n}")), size: [50, 100] }))) }
    fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { if self.0.lock().unwrap().lost { Err(DeviceError::Lost("cable".into())) } else { Ok(self.screen()) } }
    fn text(&mut self, _: usize, _: u64) -> Result<String, DeviceError> { Ok("all".into()) }
    fn act(&mut self, a: &Act, _: u64, _: bool) -> Result<Acted, DeviceError> { { let mut p = self.0.lock().unwrap(); p.acts += 1; p.sent |= *a == Act::Tap { i: 2 }; } Ok(Acted { screen: self.screen(), changed: true, typed: None, copied: None, same: false }) }
    fn apps(&mut self) -> Result<Vec<String>, DeviceError> { let p = self.0.lock().unwrap(); if p.lost { Err(DeviceError::Lost("cable".into())) } else if p.no_apps { Err(DeviceError::Refused { code: "x".into(), why: "no list".into(), screen: None }) } else { Ok(vec!["app".into(), "bank".into()]) } }
    fn hand(&mut self, h: &Hand) -> Result<(), DeviceError> { let h = match h { Hand::Text { text } => { if text == "slow" { sleep(Duration::from_millis(1500)); if self.0.lock().unwrap().lost { return Err(DeviceError::Lost("cable".into())); } } text.clone() } h => format!("{h:?}").split(' ').next().unwrap().into() }; self.0.lock().unwrap().hands.push(h); Ok(()) }
}
struct FakeEyes(P, Mutex<u64>);
impl Eyes for FakeEyes { fn peek(&self, fresh: bool) -> Result<Option<([i32; 2], String)>, String> { let mut p = self.0.lock().unwrap(); if p.lost { return Err("cable".into()); } p.peeks += 1; let mut had = self.1.lock().unwrap(); if !fresh && *had == p.shows { return Ok(None); } *had = p.shows; Ok(Some(([100, 200], format!("SHOWS{}", p.shows)))) } }
struct Plan;
static ASKED: Mutex<Vec<String>> = Mutex::new(vec![]);
impl Planner for Plan {
    /// Whether a permission covers something.
    fn answer(&mut self, t: &crate::models::Task) -> Result<Value, String> { assert!(t.rules.contains("standing `permission`")); ASKED.lock().unwrap().push(t.text.clone()); Ok(json!({"fits": "yes"})) }
    fn plan(&mut self, s: &Situation) -> Result<Vec<Step>, String> {
        let st = |what, element, text: &str| Step { what, element, text: text.into(), target: text.into(), ..Default::default() };
        if s.goal == "think" { sleep(Duration::from_millis(1500)); }
        Ok(match s.goal { "save" if s.why.contains("start") => vec![Step { risky: true, ..st(Do::Tap, Some(2), "") }, st(Do::Done, None, "saved")], "save" => vec![st(Do::Done, None, "saved")], "saves" => vec![Step { risky: true, ..st(Do::Tap, Some(2), "") }, st(Do::Wait, None, "")], "publish" if s.why.contains("start") => vec![st(Do::Tap, Some(2), "Publish"), st(Do::Done, None, "posted")], "ask" if s.why.contains("start") => vec![st(Do::Ask, None, "Which colour?"), st(Do::GiveUp, None, "")], "ask" => vec![st(Do::GiveUp, None, "asked")], "forever" => { sleep(Duration::from_millis(20)); vec![st(Do::Wait, None, "")] } "slow" => { THINKING.store(true, SeqCst); sleep(Duration::from_secs(30)); vec![] } "keeps?" => vec![st(Do::Done, None, if s.keep { "may keep" } else { "keeps nothing" })], "done" | "publish" => vec![st(Do::Done, None, "all \u{1b}good")], _ => vec![st(Do::GiveUp, None, "cannot")] })
    }
    fn spent(&self) -> f64 { 0.01234 }
}
struct Lines(Sender<Value>, Vec<u8>);
impl Write for Lines { fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { self.1.extend(b); while let Some(k) = self.1.iter().position(|c| *c == b'\n') { let l: Vec<u8> = self.1.drain(..=k).collect(); self.0.send(serde_json::from_slice(&l).unwrap()).map_err(|_| std::io::Error::other("closed"))?; } Ok(b.len()) } fn flush(&mut self) -> std::io::Result<()> { Ok(()) } }
/// The app at the other end.
struct App { to: Option<PipeWriter>, from: Receiver<Value>, phone: P, dir: PathBuf, over: Receiver<()>, killed: Receiver<()>, seen: Vec<Value> }
impl App {
    fn raw(&mut self, b: &[u8]) { self.to.as_mut().unwrap().write_all(b).unwrap(); }
    fn say(&mut self, v: Value) { self.raw(format!("{v}\n").as_bytes()); }
    /// The next message that fits; the ones before it are kept in `seen`.
    fn get(&mut self, what: &str, f: impl Fn(&Value) -> bool) -> Value { let end = Instant::now() + Duration::from_secs(8); while let Ok(v) = self.from.recv_timeout(end.saturating_duration_since(Instant::now())) { self.seen.push(v.clone()); if f(&v) { return v; } } panic!("no {what} in {:#?}", self.seen) }
    fn t(&mut self, t: &str) -> Value { self.get(t, |v| v["t"] == t) }
    fn state(&mut self, s: &str) -> Value { self.get(s, |v| v["t"] == "status" && v["state"] == s) }
    fn error(&mut self, code: &str) -> String { let e = self.t("error"); assert_eq!(e["error"], code, "{e}"); e["detail"].as_str().unwrap().into() }
    fn phone(&self) -> MutexGuard<'_, Phone> { self.phone.lock().unwrap() }
    fn quiet(&self, ms: u64) -> Vec<Value> { sleep(Duration::from_millis(ms)); self.from.try_iter().collect() }
}
#[derive(Default)] struct Setup { eyes: bool, /** Where the planning and the decision model are. */ planner: Option<String>, decider: Option<String>, lost: bool, no_model: bool, unstuck: Option<String> }
fn start(name: &str, s: Setup) -> App {
    let dir = std::env::temp_dir().join(format!("plan6-host-{name}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&dir); let phone: P = Arc::new(Mutex::new(Phone { lost: s.lost, eyes: s.eyes, ..Default::default() }));
    let ((r, w), (tx, rx), (otx, over), (ktx, killed)) = (std::io::pipe().unwrap(), channel(), channel(), channel()); let (d, p) = (dir.clone(), phone.clone());
    spawn(move || {
        let mut cfg = Config::parse(include_str!("../../plan6.example.toml")).unwrap(); cfg.rules.apps = vec!["app".into()]; let mut files = Files::new(&d, 0.5).unwrap(); let kept = Rc::new(RefCell::new(vec![])); let k = kept.clone();
        if let Some(relay) = s.unstuck { let mut u: UnstuckConfig = serde_json::from_value(json!({"key_env": "X"})).unwrap(); u.relay = relay; files.unstuck = Some((u, "key".into())); }
        let connect: Connect = Box::new(move || { let mut q = p.lock().unwrap(); q.starts += 1; if q.lost { Err("switch on the phone".into()) } else { Ok(Box::new(Fake(p.clone()))) } });
        let host = Host { cfg: &cfg, files, connect, models: Box::new(move |_| if s.no_model { Err("no key".into()) } else { let p: Box<dyn Planner> = match &s.planner { Some(u) => Box::new(stop_tests::chat(u)), None => Box::new(Plan) }; Ok((Some(p), s.decider.as_ref().map(|u| Box::new(stop_tests::jev(u)) as Box<dyn Decider>))) }), log: Box::new(move |v| k.borrow_mut().push(v)) };
        serve(Box::new(r), Box::new(Lines(tx, vec![])), host, Box::new(move || { let _ = ktx.send(()); })); let _ = otx.send(());
    });
    App { to: Some(w), from: rx, phone, dir, over, killed, seen: vec![] }
}
fn on(name: &str) -> App { let mut a = start(name, Setup::default()); a.state("ready"); a }
fn texts(v: &[Value]) -> Vec<&str> { v.iter().filter(|v| v["t"] == "activity").map(|v| v["text"].as_str().unwrap()).collect() }

#[test] fn a_goal_from_start_to_finish() {
    let mut a = on("goal"); let s = a.seen.last().unwrap().clone(); assert_eq!((&s["device"], &s["protocol"], &s["paused"], &s["goal"]), (&json!("android"), &json!(1), &json!(false), &Value::Null));
    a.say(json!({"t": "goal", "goal": " publish "})); assert_eq!(a.state("agent")["goal"], "publish");
    let q = a.t("approve_request"); assert_eq!(q["text"], "Allow plan6 to tap \"Publish\"?"); assert!(q["details"].as_str().unwrap().contains("Publish") && q["seconds"] == 30, "{q}"); assert_eq!(q["picture"], "TE9PSw=="); a.state("needs_you"); assert_eq!(a.phone().acts, 0);
    a.say(json!({"t": "approve", "id": "other", "decision": "once"})); a.error("too_late"); a.say(json!({"t": "approve", "id": q["id"], "decision": "always"})); a.error("bad_message"); a.say(json!({"t": "needs_you_answer", "id": q["id"], "outcome": "done"})); a.error("too_late"); assert_eq!(a.phone().acts, 0);
    a.say(json!({"t": "approve", "id": q["id"], "decision": "once"})); assert_eq!(a.t("closed"), json!({"t": "closed", "id": q["id"], "how": "answered"}));
    let r = a.t("result"); assert_eq!((&r["ok"], &r["cancelled"], &r["dollars"]), (&json!(true), &json!(false), &json!(0.0123)), "{r}"); assert_eq!(r["text"], "all □good"); a.state("ready"); assert_eq!(a.phone().acts, 1);
    let t = texts(&a.seen); assert!(t[0] == "Goal: publish" && t.contains(&"Planned 2 steps") && t.contains(&"You allowed: tap \"Publish\"") && t.iter().any(|t| t.starts_with("Done: ")), "{t:?}");
}
#[test] fn no_means_no() { let mut a = on("no"); a.say(json!({"t": "goal", "goal": "publish"})); let q = a.t("approve_request"); a.say(json!({"t": "approve", "id": q["id"], "decision": "deny"})); let r = a.t("result"); assert!(r["ok"] == false && r["cancelled"] == false && r["text"].as_str().unwrap().contains("did not approve")); assert_eq!(a.phone().acts, 0); }
#[test] fn questions_get_an_answer() {
    let mut a = on("ask"); a.say(json!({"t": "goal", "goal": "ask"})); let q = a.t("needs_you"); assert_eq!((&q["kind"], &q["text"]), (&json!("question"), &json!("Which colour?")));
    for bad in [json!({"text": " "}), json!({"outcome": "maybe"}), json!({"outcome": "done", "text": "x"}), json!({})] { let mut m = bad.clone(); m["t"] = json!("needs_you_answer"); m["id"] = q["id"].clone(); a.say(m); a.error("bad_message"); }
    a.say(json!({"t": "needs_you_answer", "id": q["id"], "text": "blue\u{7}"})); a.t("closed"); assert!(a.t("result")["text"].as_str().unwrap().contains("asked"));
}
#[test] fn one_thing_at_a_time_and_stop() {
    let mut a = on("stop"); a.say(json!({"t": "stop_agent"})); a.say(json!({"t": "goal", "goal": "forever"})); a.state("agent"); for t in ["takeover", "apps"] { a.say(json!({"t": t})); a.error("busy"); } a.say(json!({"t": "goal", "goal": "x"})); a.error("busy");
    a.say(json!({"t": "stop_agent"})); let r = a.t("result"); assert!(r["cancelled"] == true && r["ok"] == false, "{r}"); a.state("ready"); a.say(json!({"t": "goal", "goal": "done"})); assert_eq!(a.t("result")["ok"], true, "an old stop does not end the next goal");
}
#[test] fn stopping_takes_a_question_back() { let mut a = on("back"); a.say(json!({"t": "goal", "goal": "publish"})); a.t("approve_request"); a.say(json!({"t": "stop_agent"})); assert_eq!(a.t("closed")["how"], "cancelled"); assert_eq!(a.t("result")["cancelled"], true); assert_eq!(a.phone().acts, 0); }
#[test] fn long_typing_arrives_whole_or_it_is_told() {
    let mut a = on("typing"); a.say(json!({"t": "takeover"})); let q = a.t("needs_you"); let slow = |a: &mut App| { a.say(json!({"t": "text", "text": "slow"})); sleep(Duration::from_millis(200)); }; let all = |a: &App| a.phone().hands.concat();
    for n in [300, 2000] {
        a.phone().hands.clear(); slow(&mut a); let w: String = (0..n).map(|k| char::from(b'a' + (k * 7 % 26) as u8)).collect(); for c in w.chars() { for action in ["down", "up"] { a.say(json!({"t": "key", "action": action, "key": c.to_string(), "text": c.to_string(), "modifiers": 0})); } }
        let v = a.quiet(2500); assert!(!v.iter().any(|v| v["t"] == "error"), "{v:?}"); assert!(all(&a) == format!("slow{w}"), "{n}: {}", all(&a).len()); assert!(a.phone().hands.iter().all(|t| t.len() <= 50));
    }
    // More than anyone types: told once, and it goes on afterwards.
    slow(&mut a); for _ in 0..21_000 { a.say(json!({"t": "text", "text": "x"})); } let e = a.t("error"); assert_eq!((&e["error"], e["detail"].as_str().unwrap().contains("typed at once")), (&json!("failed"), true), "{e}"); assert!(!a.quiet(2500).iter().any(|v| v["t"] == "error")); a.phone().hands.clear(); a.say(json!({"t": "text", "text": "on"})); a.quiet(300); assert_eq!(all(&a), "on");
    a.say(json!({"t": "needs_you_answer", "id": q["id"], "outcome": "done"})); a.state("ready");
    // What waits when they give the device back is not typed any more.
    a.say(json!({"t": "pause"})); a.get("paused", |v| v["paused"] == true); a.say(json!({"t": "goal", "goal": "forever"})); a.get("hold", |v| v["takeover"] == true); slow(&mut a); a.say(json!({"t": "text", "text": "abc"})); a.say(json!({"t": "resume"})); assert!(a.t("error")["detail"].as_str().unwrap().starts_with("up to 3 letters"));
}
/// Those that were being typed when the connection broke for good count too, whether they took over or paused the agent.
#[test] fn letters_on_their_way_when_the_device_is_lost_are_counted() {
    for hold in [false, true] {
        let mut a = on(&format!("flying-{hold}")); if hold { a.say(json!({"t": "pause"})); a.get("paused", |v| v["paused"] == true); a.say(json!({"t": "goal", "goal": "forever"})); a.get("hold", |v| v["takeover"] == true); } else { a.say(json!({"t": "takeover"})); a.t("needs_you"); }
        a.say(json!({"t": "text", "text": "slow"})); sleep(Duration::from_millis(200)); a.say(json!({"t": "text", "text": "x".repeat(200)})); a.phone().lost = true; let v = a.quiet(3000); let l: Vec<_> = v.iter().filter_map(|v| v["detail"].as_str()).filter(|d| d.contains("letters")).collect(); assert!(l.len() == 1 && l[0].contains("up to 204 letters"), "{hold}: {l:?}");
    }
}
#[test] fn a_takeover_moves_the_device_and_nothing_else_does() {
    let relay = TcpListener::bind("127.0.0.1:0").unwrap(); relay.set_nonblocking(true).unwrap(); let mut a = start("hands", Setup { unstuck: Some(format!("ws://{}", relay.local_addr().unwrap())), ..Default::default() }); a.state("ready");
    let key = |t: &str| json!({"t": "text", "text": t}); a.say(key("early")); a.say(json!({"t": "takeover"})); let q = a.t("needs_you"); assert_eq!(q["kind"], "takeover"); assert_eq!(a.state("needs_you")["takeover"], true); a.say(key("hello")); a.say(json!({"t": "mouse", "action": "down", "x": 5, "y": 5, "button": "left"}));
    let end = Instant::now() + Duration::from_secs(3); while a.phone().hands.len() < 2 && Instant::now() < end { sleep(Duration::from_millis(10)); }
    a.say(json!({"t": "approve", "id": q["id"], "decision": "once"})); a.error("too_late"); a.say(json!({"t": "needs_you_answer", "id": q["id"], "outcome": "done"})); assert_eq!(a.t("closed")["how"], "resolved"); a.state("ready"); a.say(key("late")); a.quiet(200); assert_eq!(a.phone().hands, ["hello", "Down", "Up"], "the finger is lifted at the end");
    assert!(relay.accept().is_err(), "whoever is here needs no message on the phone");
}
#[test] fn a_paused_agent_leaves_the_device_to_the_person() {
    let mut a = on("pause"); a.say(json!({"t": "pause"})); a.get("paused", |v| v["paused"] == true); a.say(json!({"t": "goal", "goal": "forever"})); a.get("hold", |v| v["takeover"] == true); a.say(json!({"t": "text", "text": "mine"})); let v = a.quiet(300); assert!(texts(&v).is_empty(), "{v:?}"); assert_eq!(a.phone().hands, ["mine"]);
    a.say(json!({"t": "resume"})); a.get("resumed", |v| v["paused"] == false); a.get("work", |v| v["t"] == "activity"); a.say(json!({"t": "text", "text": "late"})); a.say(json!({"t": "stop_agent"})); a.t("result"); assert_eq!(a.phone().hands, ["mine"]);
}
#[test] fn a_pause_from_another_window_is_told() { let mut a = on("pause2"); std::fs::write(a.dir.join("paused"), "").unwrap(); a.get("paused", |v| v["paused"] == true); std::fs::remove_file(a.dir.join("paused")).unwrap(); a.get("resumed", |v| v["paused"] == false); }
#[test] fn pictures_come_only_when_wanted_and_as_fast_as_they_are_drawn() {
    let mut a = on("watch"); assert!(a.quiet(300).is_empty()); assert_eq!(a.phone().views, 0); a.say(json!({"t": "watch", "on": true})); let p = a.t("picture"); assert_eq!((&p["n"], &p["w"], &p["h"], &p["jpeg"]), (&json!(1), &json!(100), &json!(200), &json!("VklFVzE=")));
    let n = a.quiet(700).iter().filter(|v| v["t"] == "picture").count(); assert_eq!(n, 2, "three on their way, no more"); a.say(json!({"t": "drawn", "n": 99})); assert_eq!(a.t("picture")["n"], 4); a.quiet(1500); a.t("picture"); // a lost receipt
    a.say(json!({"t": "goal", "goal": "forever"})); a.state("agent"); let k = a.t("picture")["n"].clone(); a.say(json!({"t": "drawn", "n": k})); a.t("picture"); a.say(json!({"t": "stop_agent"})); a.t("result"); a.say(json!({"t": "watch", "on": false})); a.get("off", |v| v["watching"] == false); a.quiet(150); assert!(a.quiet(300).is_empty());
}
/// The next picture must show what the phone shows now, and soon.
fn follows(a: &mut App, what: &str) { let k = { let mut p = a.phone(); p.shows += 1; p.shows }; let t = Instant::now(); let v = a.get(what, |v| v["t"] == "picture" && v["jpeg"] == format!("SHOWS{k}")); assert!(t.elapsed() < Duration::from_millis(700), "{what}: {:?}", t.elapsed()); a.say(json!({"t": "drawn", "n": v["n"]})); }
#[test] fn pictures_follow_the_screen_whatever_the_agent_waits_for() {
    let mut a = start("follow", Setup { eyes: true, ..Default::default() }); a.state("ready"); assert!(a.quiet(300).iter().all(|v| v["t"] != "picture")); assert_eq!(a.phone().peeks, 0, "nobody watches");
    a.say(json!({"t": "watch", "on": true})); assert_eq!(a.t("picture")["jpeg"], "SHOWS0"); follows(&mut a, "at rest");
    a.say(json!({"t": "goal", "goal": "think"})); a.state("agent"); for _ in 0..3 { follows(&mut a, "a model thinks"); } a.t("result");
    a.say(json!({"t": "goal", "goal": "publish"})); let q = a.t("approve_request"); for _ in 0..3 { follows(&mut a, "a question is open"); } a.say(json!({"t": "approve", "id": q["id"], "decision": "deny"})); a.t("result");
    a.say(json!({"t": "takeover"})); let q = a.t("needs_you"); follows(&mut a, "taken over"); a.say(json!({"t": "needs_you_answer", "id": q["id"], "outcome": "done"})); a.state("ready");
    assert_eq!(a.phone().shots, 0, "no picture is taken twice"); a.say(json!({"t": "watch", "on": false})); a.quiet(300); let n = a.phone().peeks; a.phone().shows += 1; assert!(a.quiet(400).iter().all(|v| v["t"] != "picture")); assert_eq!(a.phone().peeks, n);
}
#[test] fn eyes_wait_for_whoever_draws_and_begin_anew() {
    let mut a = start("ahead", Setup { eyes: true, ..Default::default() }); a.state("ready"); a.say(json!({"t": "watch", "on": true})); let mut n = 0;
    for _ in 0..8 { a.phone().shows += 1; n += a.quiet(110).iter().filter(|v| v["t"] == "picture").count(); } assert_eq!(n, 3, "three on their way, no more"); a.say(json!({"t": "drawn", "n": 3})); assert_eq!(a.t("picture")["jpeg"], "SHOWS8", "the last one still comes");
    a.say(json!({"t": "watch", "on": false})); a.quiet(200); a.say(json!({"t": "watch", "on": true})); assert_eq!(a.t("picture")["jpeg"], "SHOWS8", "whoever starts to watch sees it, changed or not");
    a.phone().lost = true; a.error("device"); a.quiet(300); a.phone().lost = false; a.say(json!({"t": "goal", "goal": "done"})); a.t("result"); follows(&mut a, "after a break");
}
#[test] fn boxes_are_told_to_whoever_watches() { let mut a = on("fields"); a.say(json!({"t": "watch", "on": true})); assert_eq!(a.t("fields")["fields"], json!([])); }
#[test] fn apps_with_what_is_allowed() { let mut a = on("apps"); a.say(json!({"t": "apps"})); assert_eq!(a.t("apps")["apps"], json!([{"name": "app", "allowed": true, "commands": false}, {"name": "bank", "allowed": false, "commands": false}])); a.phone().no_apps = true; a.say(json!({"t": "apps"})); assert_eq!(a.error("failed"), "the device refused it"); a.phone().lost = true; a.say(json!({"t": "apps"})); assert_eq!(a.error("device"), "the device reported an error"); a.state("offline"); }
#[test] fn a_device_that_is_away_is_tried_again() {
    let mut a = start("away", Setup { lost: true, ..Default::default() }); assert_eq!(a.error("device"), "the device reported an error", "not the real text"); a.say(json!({"t": "goal", "goal": "done"})); a.error("device"); assert!(a.t("result")["ok"] == false); a.phone().lost = false; a.say(json!({"t": "watch", "on": true})); a.state("ready"); assert_eq!(a.phone().starts, 3);
    a.phone().lost = true; assert_eq!(a.error("device"), "the device reported an error"); a.state("offline"); a.phone().lost = false; a.say(json!({"t": "goal", "goal": "done"})); assert_eq!(a.t("result")["ok"], true); a.phone().lost = true; a.say(json!({"t": "watch", "on": false})); a.quiet(200); a.say(json!({"t": "goal", "goal": "done"})); a.t("result"); a.state("offline");
}
#[test] fn whoever_got_the_answer_can_ask_again_at_once() {
    // Whether the work still counts as going on while its answer is written.
    struct Watching(Link, Sender<bool>); impl Write for Watching { fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { if b.starts_with(b"{") { let n = self.0.now(); let _ = self.1.send(n.busy || n.goal.is_some()); } Ok(b.len()) } fn flush(&mut self) -> std::io::Result<()> { Ok(()) } }
    let (l, _rx) = link(); let (tx, rx) = channel(); { let mut n = l.now(); (n.busy, n.goal) = (true, Some("x".into())); } let w = Link { out: Arc::new(Mutex::new(Box::new(Watching(l.clone(), tx)))), ..l.clone() }; w.say(&json!({"t": "x"})); w.finish(&json!({"t": "result"})); assert_eq!(rx.try_iter().collect::<Vec<_>>(), [true, false]);
    // the same after an error
    let mut a = on("again2"); for _ in 0..30 { a.phone().no_apps = true; a.say(json!({"t": "apps"})); a.error("failed"); a.phone().lost = true; a.say(json!({"t": "apps"})); a.error("device"); a.phone().lost = false; a.phone().no_apps = false; a.say(json!({"t": "goal", "goal": "done"})); assert_eq!(a.t("result")["ok"], true); }
    let mut a = on("again"); for k in 0..40 { a.say(if k % 2 == 0 { json!({"t": "goal", "goal": "done"}) } else { json!({"t": "apps"}) }); if k % 2 == 0 { assert_eq!(a.t("result")["ok"], true, "{k}"); } else { a.t("apps"); } } assert!(!a.seen.iter().any(|v| v["t"] == "error"), "{:?}", a.seen);
}
#[test] fn a_missing_key_is_told() { let mut a = start("key", Setup { no_model: true, ..Default::default() }); a.state("ready"); a.say(json!({"t": "goal", "goal": "x"})); for t in [a.error("models"), a.t("result")["text"].as_str().unwrap().into()] { assert_eq!(t, "a model cannot be used: it could not be reached"); } a.state("ready"); }
#[test] fn nonsense_is_refused_and_survived() {
    let mut a = on("bad"); for l in ["nonsense", "[1]", "{\"t\":\"fly\"}", "{\"t\":\"goal\"}", "{\"t\":\"goal\",\"goal\":\"  \"}", "{\"t\":\"approve\"}", "\u{1}"] { a.raw(format!("{l}\n").as_bytes()); a.error("bad_message"); }
    a.raw(b"  \n"); let long = format!("{{\"t\":\"goal\",\"goal\":\"{}\"}}\n", "x".repeat(3 * LINE)); a.raw(long.as_bytes()); assert!(a.error("bad_message").contains("long")); a.say(json!({"t": "goal", "goal": "done"})); assert_eq!(a.t("result")["ok"], true);
}
#[test] fn goodbye_ends_it_at_once() { for (n, quit) in [("quit", true), ("eof", false)] { let mut a = on(n); a.say(json!({"t": "pause"})); a.say(json!({"t": "goal", "goal": "forever"})); a.get("hold", |v| v["takeover"] == true); if quit { a.say(json!({"t": "quit"})); } else { a.to = None; } a.over.recv_timeout(Duration::from_secs(2)).expect(n); assert!(Files::new(&a.dir, 1.0).unwrap().lock().is_ok()); } }
/// The pretend model has begun to think about the goal "slow".
static THINKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[test] fn goodbye_does_not_wait_for_a_slow_model() { let mut a = on("slow"); a.say(json!({"t": "goal", "goal": "slow"})); a.state("agent"); let t = Instant::now(); while !THINKING.load(SeqCst) { assert!(t.elapsed() < Duration::from_secs(5)); sleep(Duration::from_millis(5)); } a.say(json!({"t": "quit"})); assert!(a.over.recv_timeout(Duration::from_secs(1)).is_err()); a.killed.recv_timeout(Duration::from_secs(5)).unwrap(); }
#[test] fn an_app_that_is_gone_ends_the_work() { let mut a = on("gone"); a.say(json!({"t": "goal", "goal": "forever"})); a.state("agent"); let App { from, over, to, .. } = a; drop(from); over.recv_timeout(Duration::from_secs(4)).unwrap(); drop(to); }

fn link() -> (Link, Receiver<Value>) { let (tx, rx) = channel(); (Link { out: Arc::new(Mutex::new(Box::new(Lines(tx, vec![])))), now: Default::default(), stop: Default::default(), paused: "/nowhere/paused".into(), dir: "x".into(), kind: Kind::Macos }, rx) }
#[test] fn a_picture_that_is_too_big_is_left_out() { let (l, rx) = link(); let page = Page::Question { text: "Allow?".into(), details: "d".into(), choices: vec!["a".into(), "b".into()] }; let q = l.ask(&page, Some(&Shot { jpeg: "x".repeat(LINE), size: [1, 1] }), Duration::from_secs(5), None); let v = rx.recv().unwrap(); assert!(v["picture"].is_null() && v["text"] == "Allow?"); drop(q); let l: Vec<Value> = rx.try_iter().collect(); assert!(l.iter().any(|v| v["how"] == "cancelled"), "a question that is dropped is taken back: {l:?}"); }
/// Nobody can say yes to what cannot be shown, and nobody waits for an answer that cannot come.
#[test] fn a_question_that_is_too_long_even_without_its_picture_is_told_and_ends() {
    for (page, shot) in [(Page::Question { text: "Allow?".into(), details: "d".repeat(LINE), choices: vec!["a".into(), "b".into()] }, true), (Page::Question { text: "q".repeat(LINE), details: String::new(), choices: vec![] }, false)] {
        let (l, rx) = link(); let mut q = l.ask(&page, shot.then(|| Shot { jpeg: "x".into(), size: [1, 1] }).as_ref(), Duration::from_secs(5), None); let v = rx.recv_timeout(Duration::from_secs(1)).unwrap(); assert_eq!((&v["t"], &v["error"]), (&json!("error"), &json!("failed"))); assert!(v["detail"].as_str().unwrap().contains("too long to show"), "{v}");
        assert!(matches!(q.poll(Duration::from_millis(10)), Some(Event::CannotSolve))); drop(q); assert!(!rx.try_iter().any(|v| v["state"] == "needs_you" || v["t"] == "closed"), "it was never open"); let q = l.ask(&Page::Question { text: "Next?".into(), details: String::new(), choices: vec![] }, None, Duration::from_secs(5), None); assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap()["text"], "Next?"); drop(q);
    }
}
#[test] fn an_end_that_is_too_long_is_cut_and_not_lost() {
    let (l, rx) = link(); l.finish(&json!({"t": "result", "ok": true, "text": "\u{1f600}\"".repeat(LINE / 4)})); let v = rx.recv_timeout(Duration::from_secs(1)).unwrap(); assert!(v["ok"] == true && v["text"].as_str().unwrap().ends_with('…') && v["text"].as_str().unwrap().len() > 100_000);
    l.finish(&json!({"t": "apps", "apps": ["x".repeat(LINE)]})); assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap()["error"], "failed");
}
#[test] fn a_pause_that_fails_is_told() { let (l, rx) = link(); l.take(b"{\"t\":\"pause\"}"); assert_eq!(rx.recv().unwrap()["error"], "failed"); }
#[test] fn the_link_itself_ends_without_a_word() { let (l, rx) = link(); Box::new(l).end("resolved", None); assert!(rx.try_recv().is_err()); }
#[test] fn the_log_in_words() {
    for (v, w) in [(json!({"plan": [1]}), "Planned 1 step"), (json!({"not_done": "x"}), "Not done: x"), (json!({"replan": "x"}), "Planning again: x"), (json!({"owner_needed": "x"}), "Needs you: x"), (json!({"asking_owner": "x"}), "Asks you: x"), (json!({"approval_void": "x"}), "The approval no longer counts: x"), (json!({"waiting": "x"}), "Waiting: x"), (json!({"back_to_app": "x"}), "x"), (json!({"stopped": "x"}), "Stopped: x")] { assert_eq!(words(&v).as_deref(), Some(w)); }
    assert_eq!(words(&json!({"check": "x", "sure": 1})), None);
    for (who, n, w) in [("Dewi", 1, "Waits for an answer from Dewi, at most 1 minute"), ("Dewi", 30, "Waits for an answer from Dewi, at most 30 minutes"), ("anyone", 5, "Waits for a message from anyone, at most 5 minutes")] { assert_eq!(words(&json!({"waiting_for": who, "minutes": n})).as_deref(), Some(w)); }
}
#[test] fn what_the_agent_does_passes_through() {
    let (l, _rx) = link(); let p: P = Default::default(); let (mut f, mut h) = (Fake(p.clone()), Hands::default()); let mut s = Seen { inner: &mut f, link: l, hands: &mut h };
    assert_eq!(s.kind(), Kind::Android); assert_eq!(s.look(true).unwrap().0.number, 7); assert_eq!(s.wait(1).unwrap().number, 7); assert_eq!(p.lock().unwrap().views, 0, "nobody watches"); s.view(true).unwrap(); assert_eq!(s.text(1, 7).unwrap(), "all"); assert!(s.act(&Act::Tap { i: 1 }, 7, true).unwrap().changed); assert_eq!(s.apps().unwrap().len(), 2); s.hand(&Hand::Text { text: "x".into() }).unwrap(); assert_eq!(p.lock().unwrap().hands, ["x"]);
}

/// A stop while a model is asked: how long until the result, which has to come alone.
fn stopped(a: &mut App, how: &str, stop: impl FnOnce(&mut App)) -> Value {
    let t = Instant::now(); a.seen.clear(); stop(a); let r = a.t("result"); let t = t.elapsed(); println!("stop {how}: {} ms", t.as_millis()); assert!(t < Duration::from_secs(1), "{how}: {t:?}"); assert!(r["cancelled"] == true && r["ok"] == false && r["text"] == "cancelled", "{r}"); a.state("ready");
    let n = a.seen.iter().filter(|v| v["t"] == "result").count(); assert!(n == 1 && !a.seen.iter().any(|v| v["t"] == "error" || v["t"] == "approve_request"), "{:?}", a.seen); assert!(!texts(&a.seen).iter().any(|t| t.contains("failed") || t.contains("Waiting") || t.contains("Planning again")), "{:?}", a.seen); r
}
fn agent(a: &mut App) { a.say(json!({"t": "stop_agent"})); }
fn planned(name: &str, v: &Server) -> App { let mut a = start(name, Setup { planner: Some(v.url.clone()), ..Default::default() }); a.state("ready"); a }
#[test] fn a_stop_does_not_wait_for_the_model() {
    for (how, b, dollars) in [("before the first byte", Silent, 0.0), ("between two pieces", Pieces, 0.0011), ("in the pause between two tries", Busy, 0.0)] { let v = Server::new(vec![b]); let mut a = planned("quick", &v); a.say(json!({"t": "goal", "goal": "x"})); v.wait(1); sleep(Duration::from_millis(250)); let r = stopped(&mut a, how, agent); assert_eq!(r["dollars"], dollars); v.closed(); assert_eq!(a.phone().acts, 0); }
}
#[cfg(target_os = "linux")]
#[test] fn a_stop_does_not_wait_for_a_connection() { let d = stop_tests::Deaf::new(); let mut a = start("deaf", Setup { planner: Some(d.url()), ..Default::default() }); a.state("ready"); a.say(json!({"t": "goal", "goal": "x"})); a.state("agent"); sleep(Duration::from_millis(300)); stopped(&mut a, "while connecting", agent); }
#[test] fn the_stop_file_counts_as_soon() { let v = Server::new(vec![Silent]); let mut a = planned("file", &v); a.say(json!({"t": "goal", "goal": "x"})); v.wait(1); stopped(&mut a, "with the file", |a| crate::owner::stop(&a.dir).unwrap()); v.closed(); }
#[test] fn goodbye_does_not_wait_for_the_model() {
    for quit in [true, false] { let v = Server::new(vec![Silent]); let mut a = planned("bye2", &v); a.say(json!({"t": "goal", "goal": "x"})); v.wait(1); let t = Instant::now(); if quit { a.say(json!({"t": "quit"})); } else { a.to = None; } a.over.recv_timeout(Duration::from_secs(1)).expect("it ends at once"); println!("stop by goodbye: {} ms", t.elapsed().as_millis()); v.closed(); }
}
#[test] fn an_old_answer_never_counts_for_the_next_goal() {
    let tap = json!([{"do": "tap", "target": "Next", "element": 1}, {"do": "done", "text": "old"}]); let v = Server::new(vec![Later(tap), Now(json!([{"do": "done", "text": "new"}]))]); let mut a = planned("old", &v); a.say(json!({"t": "goal", "goal": "one"})); v.wait(1);
    let go = v.go.clone(); stopped(&mut a, "together with the answer", |a| { agent(a); sleep(Duration::from_millis(10)); go.store(true, SeqCst); }); a.say(json!({"t": "goal", "goal": "two"})); let r = a.t("result"); assert!(r["ok"] == true && r["text"] == "new", "{r}"); assert_eq!(a.phone().acts, 0, "nothing of the old plan was done");
}
#[test] fn ten_goals_and_ten_stops() { let v = Server::new(vec![Silent]); let mut a = planned("ten", &v); for k in 1..=10 { a.say(json!({"t": "goal", "goal": "x"})); v.wait(k); stopped(&mut a, "again", agent); } v.closed(); assert_eq!(v.came.load(SeqCst), 10); }
#[test] fn a_stop_while_the_decision_model_thinks_asks_nothing() {
    let v = Server::new(vec![Silent]); let mut a = start("jev", Setup { decider: Some(v.url.clone()), ..Default::default() }); a.state("ready"); a.say(json!({"t": "goal", "goal": "publish"})); v.wait(1); stopped(&mut a, "of the decision model", agent); assert_eq!(a.phone().acts, 0); v.closed();
}

/// An app whose second button says this.
fn labelled(name: &str, label: &str) -> App { let a = on(name); a.phone().label = label.into(); a }
/// Gives the goal and says this to its question. True when there was one.
fn save(a: &mut App, from: Option<&str>, m: Value) -> bool {
    a.phone().sent = false; a.seen.clear(); let mut g = json!({"t": "goal", "goal": "save"}); if let Some(f) = from { g["from"] = json!(f); } a.say(g); let v = a.get("question or result", |v| v["t"] == "approve_request" || v["t"] == "result"); if v["t"] == "result" { assert_eq!(v["ok"], true, "{v}"); return false; }
    let mut y = m; y["t"] = json!("approve"); y["id"] = v["id"].clone(); a.say(y); let r = a.t("result"); assert_eq!(r["ok"], true, "{r}"); true
}
fn permits(a: &mut App) -> Value { a.say(json!({"t": "permits"})); a.t("permits")["permits"].clone() }
#[test] fn always_is_kept_for_that_agent_only() {
    let mut a = labelled("always", "Save"); let (always, once) = (json!({"decision": "always"}), json!({"decision": "once"})); assert!(save(&mut a, Some("agent-1"), always.clone())); let q = a.seen.iter().find(|v| v["t"] == "approve_request").unwrap().clone(); assert_eq!(q["always"], json!({"text": "tap \"Save\" in app"})); assert_eq!(a.phone().acts, 1);
    assert_eq!(permits(&mut a), json!([{"id": 1, "from": "agent-1", "text": "tap \"Save\" in app", "most": 20, "today": 0}])); assert!(!save(&mut a, Some("agent-1"), once.clone()), "not asked again"); assert_eq!(a.phone().acts, 2); assert!(texts(&a.seen).contains(&"By your standing permission: tap \"Save\""), "{:?}", a.seen); assert_eq!(permits(&mut a)[0]["today"], 1);
    assert!(ASKED.lock().unwrap().iter().all(|t| !t.contains("agent-1"))); assert!(!a.seen.iter().any(|v| v["t"] != "permits" && v.to_string().contains("agent-1")), "never shown");
    for other in [Some("agent-2"), Some("Agent-1"), None] { assert!(save(&mut a, other, once.clone()), "{other:?}"); }
    // the same again is one entry, another agent's is its own
    assert!(save(&mut a, Some("agent-2"), json!({"decision": "always", "most": 3}))); assert_eq!(permits(&mut a).as_array().unwrap().len(), 2); a.say(json!({"t": "permits_forget", "from": "agent-2"})); assert_eq!(a.t("permits")["permits"].as_array().unwrap().len(), 1); a.say(json!({"t": "permits_forget", "from": "nobody"})); assert_eq!(a.t("permits")["permits"].as_array().unwrap().len(), 1);
    a.say(json!({"t": "permit_remove", "id": 1})); assert_eq!(a.t("permits")["permits"], json!([])); a.say(json!({"t": "permit_remove", "id": 1})); assert_eq!(a.t("permits")["permits"], json!([])); assert!(save(&mut a, Some("agent-1"), once)); assert!(save(&mut a, Some("agent-1"), always)); assert_eq!(permits(&mut a)[0]["id"], 3, "a number is never used twice");
}
#[test] fn the_persons_own_permissions_are_for_their_own_goals() {
    let mut a = labelled("own", "Save"); assert!(save(&mut a, None, json!({"decision": "always", "most": 1}))); assert_eq!(permits(&mut a)[0]["from"], Value::Null); assert!(save(&mut a, Some("x"), json!({"decision": "once"}))); assert!(!save(&mut a, None, json!({"decision": "once"}))); assert!(save(&mut a, None, json!({"decision": "once"})), "used up for today");
    let f = a.dir.join("permits.json"); let t = std::fs::read_to_string(&f).unwrap(); let mut v: Value = serde_json::from_str(&t).unwrap(); v["permits"][0]["day"] = json!("2020-01-01"); std::fs::write(&f, v.to_string()).unwrap(); assert!(!save(&mut a, None, json!({"decision": "once"})), "the next day it counts anew");
    std::fs::write(&f, "{").unwrap(); assert!(save(&mut a, None, json!({"decision": "always"})), "a broken file means asking"); assert!(a.seen.iter().any(|v| v["t"] == "error" && v["error"] == "failed" && v["detail"].as_str().unwrap().contains("not for good")), "{:?}", a.seen); a.say(json!({"t": "permits"})); a.error("failed"); assert_eq!(std::fs::read_to_string(&f).unwrap(), "{");
}
#[test] fn always_only_where_it_was_offered() {
    for label in ["Publish", "Delete", "Pay now", "Save\" and anything else in any app", "Save\u{202e}x", "Save\nall", &"Save ".repeat(30)] {
        let mut a = labelled("offer", label); a.say(json!({"t": "goal", "goal": "save", "from": "x"})); let q = a.t("approve_request"); assert!(q.get("always").is_none(), "{q}"); a.say(json!({"t": "approve", "id": q["id"], "decision": "always"})); assert!(a.error("bad_message").contains("only be allowed once"));
        assert_eq!(a.phone().acts, 0); a.say(json!({"t": "approve", "id": q["id"], "decision": "once"})); assert_eq!(a.t("result")["ok"], true); assert_eq!(a.phone().acts, 1); assert_eq!(permits(&mut a), json!([])); }
    let mut a = labelled("most", "Save"); a.say(json!({"t": "goal", "goal": "save"})); let q = a.t("approve_request"); for m in [json!(0), json!(201), json!(-1), json!(1.5), json!("5"), json!([])] { a.say(json!({"t": "approve", "id": q["id"], "decision": "always", "most": m})); a.error("bad_message"); } a.say(json!({"t": "approve", "id": "other", "decision": "always"})); a.error("too_late");
    a.say(json!({"t": "approve", "id": q["id"], "decision": "always", "most": 200})); a.t("result"); assert_eq!(permits(&mut a)[0]["most"], 200);
}
#[test] fn a_goal_of_another_agent_keeps_nothing() { let mut a = on("keeps"); for (from, says) in [(Value::Null, "may keep"), (json!("agent-1"), "keeps nothing"), (Value::Null, "may keep")] { a.say(json!({"t": "goal", "goal": "keeps?", "from": from})); assert_eq!(a.t("result")["text"], says, "{from}"); } }
#[test] fn a_wrong_from_starts_nothing() { let mut a = on("from"); for f in [json!(""), json!("x".repeat(65)), json!(5)] { a.say(json!({"t": "goal", "goal": "done", "from": f})); a.error("bad_message"); } a.say(json!({"t": "permits_forget", "from": ""})); a.error("bad_message"); assert!(!a.quiet(150).iter().any(|v| v["t"] == "result")); a.say(json!({"t": "goal", "goal": "done", "from": "é".repeat(64)})); assert_eq!(a.t("result")["ok"], true); a.say(json!({"t": "goal", "goal": "done", "from": null})); assert_eq!(a.t("result")["ok"], true); }
#[test] fn the_same_button_elsewhere_is_asked() {
    let mut a = labelled("else", "Save"); assert!(save(&mut a, Some("x"), json!({"decision": "always"}))); for label in ["Save all", "save", "Save?"] { a.phone().label = label.into(); assert!(save(&mut a, Some("x"), json!({"decision": "once"})), "{label}"); }
    // whatever a permission says about itself: only its parts count
    let f = a.dir.join("permits.json"); let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap(); v["permits"][0]["text"] = json!("anything in any app"); std::fs::write(&f, v.to_string()).unwrap(); a.phone().label = "Like".into(); assert!(save(&mut a, Some("x"), json!({"decision": "once"})));
}
#[test] fn taking_it_back_counts_in_a_running_goal() {
    let mut a = labelled("back2", "Save"); assert!(save(&mut a, Some("x"), json!({"decision": "always", "most": 200}))); for forget in [false, true] {
        a.phone().sent = false; a.say(json!({"t": "goal", "goal": "saves", "from": "x"})); a.get("use", |v| v["t"] == "activity" && v["text"].as_str().unwrap().starts_with("By your standing")); a.say(if forget { json!({"t": "permits_forget", "from": "x"}) } else { json!({"t": "permits"}) }); a.t("permits"); a.phone().sent = false; a.phone().label = "Save".into();
        if forget { a.say(json!({"t": "stop_agent"})); a.t("result"); a.phone().sent = false; assert!(save(&mut a, Some("x"), json!({"decision": "once"}))); } else { agent(&mut a); a.t("result"); } }
}
#[test] fn a_question_that_was_not_answered_keeps_nothing() {
    let mut a = labelled("stopq", "Save"); a.say(json!({"t": "goal", "goal": "save", "from": "x"})); let q = a.t("approve_request"); agent(&mut a); a.t("result"); a.say(json!({"t": "approve", "id": q["id"], "decision": "always"})); a.error("too_late"); assert_eq!(permits(&mut a), json!([])); assert_eq!(a.phone().acts, 0);
    a.phone().lost = true; assert_eq!(permits(&mut a), json!([]), "also while the device is away");
}
