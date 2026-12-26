use super::*;
use crate::{config::UnstuckConfig, device::{Act, Hand}, models::{Do, Planner, Situation, Step}, screen::Element};
use std::{cell::RefCell, io::PipeWriter, net::TcpListener, rc::Rc, sync::mpsc::{channel, Receiver, Sender}};

/// A phone with a button that needs a yes, and a picture that is never the same twice.
#[derive(Default)] struct Phone { acts: usize, hands: Vec<String>, views: u64, lost: bool, starts: usize, sent: bool, no_apps: bool }
type P = Arc<Mutex<Phone>>;
struct Fake(P);
impl Fake { fn screen(&self) -> Screen { let e = |i: usize, t: &str| Element { i, kind: "Button".into(), text: t.into(), tap: true, area: [0, i as i32 * 50, 100, i as i32 * 50 + 40], ..Default::default() }; let sent = self.0.lock().unwrap().sent; Screen { number: 7 + sent as u64, app: "app".into(), size: [100, 200], elements: if sent { vec![e(1, "Sent")] } else { vec![e(1, "Next"), e(2, "Publish")] }, ..Default::default() } } }
impl Device for Fake {
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { Ok((self.screen(), shot.then(|| Shot { jpeg: "TE9PSw==".into(), size: [50, 100] }))) }
    fn view(&mut self, _: bool) -> Result<(Screen, Option<Shot>), DeviceError> { use base64::Engine; { let mut p = self.0.lock().unwrap(); if p.lost { return Err(DeviceError::Lost("cable".into())); } p.views += 1; } let n = self.0.lock().unwrap().views; Ok((self.screen(), Some(Shot { jpeg: base64::engine::general_purpose::STANDARD.encode(format!("VIEW{n}")), size: [50, 100] }))) }
    fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { if self.0.lock().unwrap().lost { Err(DeviceError::Lost("cable".into())) } else { Ok(self.screen()) } }
    fn text(&mut self, _: usize, _: u64) -> Result<String, DeviceError> { Ok("all".into()) }
    fn act(&mut self, a: &Act, _: u64, _: bool) -> Result<Acted, DeviceError> { { let mut p = self.0.lock().unwrap(); p.acts += 1; p.sent |= *a == Act::Tap { i: 2 }; } Ok(Acted { screen: self.screen(), changed: true, typed: None }) }
    fn apps(&mut self) -> Result<Vec<String>, DeviceError> { let p = self.0.lock().unwrap(); if p.lost { Err(DeviceError::Lost("cable".into())) } else if p.no_apps { Err(DeviceError::Refused { code: "x".into(), why: "no list".into(), screen: None }) } else { Ok(vec!["app".into(), "bank".into()]) } }
    fn hand(&mut self, h: &Hand) -> Result<(), DeviceError> { self.0.lock().unwrap().hands.push(match h { Hand::Text { text } => text.clone(), h => format!("{h:?}").split(' ').next().unwrap().into() }); Ok(()) }
}
struct Plan;
impl Planner for Plan {
    fn plan(&mut self, s: &Situation) -> Result<Vec<Step>, String> {
        let st = |what, element, text: &str| Step { what, element, text: text.into(), target: text.into(), ..Default::default() };
        Ok(match s.goal { "publish" if s.why.contains("start") => vec![st(Do::Tap, Some(2), "Publish"), st(Do::Done, None, "posted")], "ask" if s.why.contains("start") => vec![st(Do::Ask, None, "Which colour?"), st(Do::GiveUp, None, "")], "ask" => vec![st(Do::GiveUp, None, "asked")], "forever" => { sleep(Duration::from_millis(20)); vec![st(Do::Wait, None, "")] } "slow" => { THINKING.store(true, SeqCst); sleep(Duration::from_secs(30)); vec![] } "done" | "publish" => vec![st(Do::Done, None, "all \u{1b}good")], _ => vec![st(Do::GiveUp, None, "cannot")] })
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
#[derive(Default)] struct Setup { lost: bool, no_model: bool, unstuck: Option<String> }
fn start(name: &str, s: Setup) -> App {
    let dir = std::env::temp_dir().join(format!("plan6-host-{name}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&dir); let phone: P = Arc::new(Mutex::new(Phone { lost: s.lost, ..Default::default() }));
    let ((r, w), (tx, rx), (otx, over), (ktx, killed)) = (std::io::pipe().unwrap(), channel(), channel(), channel()); let (d, p) = (dir.clone(), phone.clone());
    spawn(move || {
        let mut cfg = Config::parse(include_str!("../../plan6.example.toml")).unwrap(); cfg.rules.apps = vec!["app".into()]; let mut files = Files::new(&d, 0.5).unwrap(); let kept = Rc::new(RefCell::new(vec![])); let k = kept.clone();
        if let Some(relay) = s.unstuck { let mut u: UnstuckConfig = serde_json::from_value(json!({"key_env": "X"})).unwrap(); u.relay = relay; files.unstuck = Some((u, "key".into())); }
        let connect: Connect = Box::new(move || { let mut q = p.lock().unwrap(); q.starts += 1; if q.lost { Err("switch on the phone".into()) } else { Ok(Box::new(Fake(p.clone()))) } });
        let host = Host { cfg: &cfg, files, connect, models: Box::new(move |_| if s.no_model { Err("no key".into()) } else { Ok((Some(Box::new(Plan)), None)) }), log: Box::new(move |v| k.borrow_mut().push(v)) };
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
#[test] fn boxes_are_told_to_whoever_watches() { let mut a = on("fields"); a.say(json!({"t": "watch", "on": true})); assert_eq!(a.t("fields")["fields"], json!([])); }
#[test] fn apps_with_what_is_allowed() { let mut a = on("apps"); a.say(json!({"t": "apps"})); assert_eq!(a.t("apps")["apps"], json!([{"name": "app", "allowed": true, "commands": false}, {"name": "bank", "allowed": false, "commands": false}])); a.phone().no_apps = true; a.say(json!({"t": "apps"})); assert_eq!(a.error("failed"), "no list"); a.phone().lost = true; a.say(json!({"t": "apps"})); assert_eq!(a.error("device"), "cable"); a.state("offline"); }
#[test] fn a_device_that_is_away_is_tried_again() {
    let mut a = start("away", Setup { lost: true, ..Default::default() }); assert_eq!(a.error("device"), "switch on the phone"); a.say(json!({"t": "goal", "goal": "done"})); a.error("device"); assert!(a.t("result")["ok"] == false); a.phone().lost = false; a.say(json!({"t": "watch", "on": true})); a.state("ready"); assert_eq!(a.phone().starts, 3);
    a.phone().lost = true; assert_eq!(a.error("device"), "cable"); a.state("offline"); a.phone().lost = false; a.say(json!({"t": "goal", "goal": "done"})); assert_eq!(a.t("result")["ok"], true); a.phone().lost = true; a.say(json!({"t": "watch", "on": false})); a.quiet(200); a.say(json!({"t": "goal", "goal": "done"})); a.t("result"); a.state("offline");
}
#[test] fn whoever_got_the_answer_can_ask_again_at_once() {
    // Whether the work still counts as going on while its answer is written.
    struct Watching(Link, Sender<bool>); impl Write for Watching { fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { if b.starts_with(b"{") { let n = self.0.now(); let _ = self.1.send(n.busy || n.goal.is_some()); } Ok(b.len()) } fn flush(&mut self) -> std::io::Result<()> { Ok(()) } }
    let (l, _rx) = link(); let (tx, rx) = channel(); { let mut n = l.now(); (n.busy, n.goal) = (true, Some("x".into())); } let w = Link { out: Arc::new(Mutex::new(Box::new(Watching(l.clone(), tx)))), ..l.clone() }; w.say(&json!({"t": "x"})); w.finish(&json!({"t": "result"})); assert_eq!(rx.try_iter().collect::<Vec<_>>(), [true, false]);
    // the same after an error
    let mut a = on("again2"); for _ in 0..30 { a.phone().no_apps = true; a.say(json!({"t": "apps"})); a.error("failed"); a.phone().lost = true; a.say(json!({"t": "apps"})); a.error("device"); a.phone().lost = false; a.phone().no_apps = false; a.say(json!({"t": "goal", "goal": "done"})); assert_eq!(a.t("result")["ok"], true); }
    let mut a = on("again"); for k in 0..40 { a.say(if k % 2 == 0 { json!({"t": "goal", "goal": "done"}) } else { json!({"t": "apps"}) }); if k % 2 == 0 { assert_eq!(a.t("result")["ok"], true, "{k}"); } else { a.t("apps"); } } assert!(!a.seen.iter().any(|v| v["t"] == "error"), "{:?}", a.seen);
}
#[test] fn a_missing_key_is_told() { let mut a = start("key", Setup { no_model: true, ..Default::default() }); a.state("ready"); a.say(json!({"t": "goal", "goal": "x"})); assert_eq!(a.error("models"), "no key"); assert_eq!(a.t("result")["text"], "no key"); a.state("ready"); }
#[test] fn nonsense_is_refused_and_survived() {
    let mut a = on("bad"); for l in ["nonsense", "[1]", "{\"t\":\"fly\"}", "{\"t\":\"goal\"}", "{\"t\":\"goal\",\"goal\":\"  \"}", "{\"t\":\"approve\"}", "\u{1}"] { a.raw(format!("{l}\n").as_bytes()); a.error("bad_message"); }
    a.raw(b"  \n"); let long = format!("{{\"t\":\"goal\",\"goal\":\"{}\"}}\n", "x".repeat(3 * LINE)); a.raw(long.as_bytes()); assert!(a.error("bad_message").contains("long")); a.say(json!({"t": "goal", "goal": "done"})); assert_eq!(a.t("result")["ok"], true);
}
#[test] fn goodbye_ends_it_at_once() { for (n, quit) in [("quit", true), ("eof", false)] { let mut a = on(n); a.say(json!({"t": "pause"})); a.say(json!({"t": "goal", "goal": "forever"})); a.get("hold", |v| v["takeover"] == true); if quit { a.say(json!({"t": "quit"})); } else { a.to = None; } a.over.recv_timeout(Duration::from_secs(2)).expect(n); assert!(Files::new(&a.dir, 1.0).unwrap().lock().is_ok()); } }
/// The pretend model has begun to think about the goal "slow".
static THINKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[test] fn goodbye_does_not_wait_for_a_slow_model() { let mut a = on("slow"); a.say(json!({"t": "goal", "goal": "slow"})); a.state("agent"); let t = Instant::now(); while !THINKING.load(SeqCst) { assert!(t.elapsed() < Duration::from_secs(5)); sleep(Duration::from_millis(5)); } a.say(json!({"t": "quit"})); assert!(a.over.recv_timeout(Duration::from_secs(1)).is_err()); a.killed.recv_timeout(Duration::from_secs(5)).unwrap(); }
#[test] fn an_app_that_is_gone_ends_the_work() { let mut a = on("gone"); a.say(json!({"t": "goal", "goal": "forever"})); a.state("agent"); let App { from, over, to, .. } = a; drop(from); over.recv_timeout(Duration::from_secs(4)).unwrap(); drop(to); }

fn link() -> (Link, Receiver<Value>) { let (tx, rx) = channel(); (Link { out: Arc::new(Mutex::new(Box::new(Lines(tx, vec![])))), now: Default::default(), stop: Default::default(), paused: "/nowhere/paused".into(), kind: Kind::Macos }, rx) }
#[test] fn a_picture_that_is_too_big_is_left_out() { let (l, rx) = link(); let page = Page::Question { text: "Allow?".into(), details: "d".into(), choices: vec!["a".into(), "b".into()] }; let q = l.ask(&page, Some(&Shot { jpeg: "x".repeat(LINE), size: [1, 1] }), Duration::from_secs(5)); let v = rx.recv().unwrap(); assert!(v["picture"].is_null() && v["text"] == "Allow?"); drop(q); let l: Vec<Value> = rx.try_iter().collect(); assert!(l.iter().any(|v| v["how"] == "cancelled"), "a question that is dropped is taken back: {l:?}"); }
#[test] fn a_pause_that_fails_is_told() { let (l, rx) = link(); l.take(b"{\"t\":\"pause\"}"); assert_eq!(rx.recv().unwrap()["error"], "failed"); }
#[test] fn the_link_itself_ends_without_a_word() { let (l, rx) = link(); Box::new(l).end("resolved", None); assert!(rx.try_recv().is_err()); }
#[test] fn the_log_in_words() {
    for (v, w) in [(json!({"plan": [1]}), "Planned 1 step"), (json!({"not_done": "x"}), "Not done: x"), (json!({"replan": "x"}), "Planning again: x"), (json!({"owner_needed": "x"}), "Needs you: x"), (json!({"asking_owner": "x"}), "Asks you: x"), (json!({"approval_void": "x"}), "The approval no longer counts: x"), (json!({"waiting": "x"}), "Waiting: x"), (json!({"back_to_app": "x"}), "x"), (json!({"stopped": "x"}), "Stopped: x")] { assert_eq!(words(&v).as_deref(), Some(w)); }
    assert_eq!(words(&json!({"check": "x", "sure": 1})), None);
}
#[test] fn what_the_agent_does_passes_through() {
    let (l, _rx) = link(); let p: P = Default::default(); let (mut f, mut h) = (Fake(p.clone()), Hands::default()); let mut s = Seen { inner: &mut f, link: l, hands: &mut h };
    assert_eq!(s.kind(), Kind::Android); assert_eq!(s.look(true).unwrap().0.number, 7); assert_eq!(s.wait(1).unwrap().number, 7); assert_eq!(p.lock().unwrap().views, 0, "nobody watches"); s.view(true).unwrap(); assert_eq!(s.text(1, 7).unwrap(), "all"); assert!(s.act(&Act::Tap { i: 1 }, 7, true).unwrap().changed); assert_eq!(s.apps().unwrap().len(), 2); s.hand(&Hand::Text { text: "x".into() }).unwrap(); assert_eq!(p.lock().unwrap().hands, ["x"]);
}
