use super::*;
use crate::ears::Heard;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

fn b(i: usize, text: &str) -> Element { Element { i, kind: "Button".into(), text: text.into(), tap: true, area: [0, i as i32 * 100, 200, i as i32 * 100 + 50], ..Default::default() } }
fn field(i: usize, hint: &str, text: &str) -> Element { Element { hint: hint.into(), edit: true, ..b(i, text) } }

/// A tiny pretend app: a form with Publish, then a list of posts. What it did is in `acts` and `posts`.
#[derive(Default)]
struct App { page: String, title: String, body: String, posts: Vec<(String, String)>, acts: Vec<Act>, n: u64, last: String, exact: Vec<bool>,
    /// What to do wrong: "lost" loses the connection on Publish, "silent" posts without changing the screen, "ignored" does nothing on Publish, "moves" changes the screen while the owner decides, "drops" loses typed text, "doubts" keeps it but says it did not
    fault: &'static str, keyboard: bool, /** A desktop, and how often a person is still at its mouse. */ desk: bool, busy: usize,
    /// What each recording brings: how loud it is, or why there is none.
    sounds: VecDeque<Result<f64, DeviceError>> }
#[derive(Clone)]
struct Fake(Rc<RefCell<App>>);
impl App {
    fn screen(&mut self) -> Screen {
        let e = match self.page.as_str() {
            "form" => vec![field(1, "Title", &self.title), field(2, "Body", &self.body), b(3, "Publish"), b(4, "Next")],
            "editor" => vec![Element { kind: "TextArea".into(), hint: "page".into(), ..field(1, "page", &self.title) }, b(4, "New tab")],
            "long" => vec![b(1, &format!("row {}", self.body.len())), b(2, if self.body.len() == 5 { "About" } else { "other" })],
            "feed" => { let w = if self.fault == "small" { 90 } else { 700 }; let mut v = vec![Element { scroll: true, area: [0, 0, 720, 1200], ..b(1, "list") }, b(3, &format!("row {}", self.body.len()))]; if self.body.len() >= 3 { v.push(Element { area: [0, 200, w, 260], ..b(2, "About") }); } v }
            "two" => vec![Element { scroll: true, area: [0, 0, 700, 900], ..b(1, "page") }, Element { scroll: true, area: [0, 0, 700, 800], ..b(3, "inside it") }, Element { scroll: true, area: [0, 900, 200, 1200], ..b(4, "notes") }, b(2, if self.body.len() == 3 { "About" } else { "other" }), b(5, &format!("row {}", self.body.len()))],
            "list" => self.posts.iter().enumerate().map(|(k, p)| b(k + 1, &p.0)).collect(),
            "system" => vec![field(1, "Title", &self.title), b(4, "Next")],
            "login" => vec![Element { password: true, ..field(1, "Password", "") }, b(2, "Next")],
            "code" => vec![b(1, "Enter the code we sent"), b(2, "Next")],
            "notify" | "photos" => vec![b(1, if self.page == "notify" { "Allow App to send you notifications?" } else { "Allow App to access photos?" }), Element { id: "permission_allow_button".into(), ..b(2, "Allow") }, Element { id: "permission_deny_button".into(), ..b(5, "Don’t allow") }],
            "offer" => vec![b(1, "Save your login info?"), b(2, "Save"), b(5, "Not now")],
            "story" => vec![b(1, "The first…"), b(2, "more")],
            "story, all" => vec![Element { length: Some(41), ..b(1, "The first line") }],
            "story, end" => vec![b(1, "and its end."), b(2, "more"), b(3, "The second story is here")],
            "rows" => vec![Element { kind: "ListItem".into(), selected: self.body == "selected", ..b(1, "Meeting") }, b(2, "Next")],
            "bank" => vec![b(1, "Next")], "shade" => vec![b(1, "rudi posted a photo")],
            _ => vec![],
        };
        let app = match self.page.as_str() { "home" => "launcher", "frozen" => "", "bank" => "bank", "shade" => "com.android.systemui", "system" | "notify" | "photos" => "com.android.permissioncontroller", _ => "app" };
        let mut s = Screen { kind: if self.desk { Kind::Linux } else { Kind::Android }, title: if self.desk { "SECRET title".into() } else { String::new() }, number: 0, app: app.into(), keyboard: self.keyboard, size: [720, 1280], elements: e, locked: self.fault == "locked", ..Default::default() };
        let p = format!("{s:?}"); if p != self.last { self.n += 1; self.last = p; } s.number = self.n; s
    }
}
impl Device for Fake {
    fn kind(&self) -> Kind { self.0.borrow_mut().screen().kind }
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { Ok((self.0.borrow_mut().screen(), shot.then(|| Shot { jpeg: "x".into(), size: [360, 640] }))) }
    fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { let mut a = self.0.borrow_mut(); if a.fault == "thaw" { a.fault = ""; } else if a.page == "frozen" { a.page = "form".into(); } Ok(a.screen()) }
    fn apps(&mut self) -> Result<Vec<String>, DeviceError> { Ok(vec!["app".into(), "bank".into()]) }
    fn listen(&mut self, ms: u64) -> Result<Sound, DeviceError> { assert_eq!(ms, 10_000); self.0.borrow_mut().sounds.pop_front().unwrap_or(Ok(0.5)).map(|peak| Sound { wav: "WAV".into(), peak }) }
    fn text(&mut self, i: usize, _: u64) -> Result<String, DeviceError> { let a = self.0.borrow(); if a.page == "story, all" { return Ok(STORY.into()); } Ok(if i == 1 { a.title.clone() } else { a.body.clone() }) }
    fn act(&mut self, act: &Act, number: u64, exact: bool) -> Result<Acted, DeviceError> {
        let mut a = self.0.borrow_mut(); let before = a.screen();
        let refuse = |code: &str, s: Screen| Err(DeviceError::Refused { code: code.into(), why: code.into(), screen: Some(Box::new(s)) });
        if a.busy > 0 { a.busy -= 1; return refuse(PERSON, before); }
        if before.number != number { return refuse("old_screen", before); }
        if a.keyboard && matches!(act, Act::Tap { i: 3 }) { return refuse("covered", before); }
        a.acts.push(act.clone()); a.exact.push(exact); let mut typed = None;
        match act {
            Act::Type { i: 1, .. } if a.fault == "breaks" => { a.fault = ""; return Err(DeviceError::Lost("gone".into())); }
            Act::Open { .. } if a.fault == "hidden" => { a.fault = ""; return Err(DeviceError::Refused { code: "not_opened".into(), why: "no window came".into(), screen: None }); }
            Act::Tap { i: 4 } if a.fault == "circle" => a.title = if a.title.is_empty() { "other side".into() } else { String::new() },
            Act::Type { i: 2, text } if matches!(a.fault, "shade" | "emptied") => { a.body = text.clone(); typed = Some(true); if a.fault == "shade" { a.page = "shade".into(); } else { a.title.clear(); } a.fault = ""; }
            Act::Key { key } if a.page == "shade" && key == "back" => a.page = "form".into(),
            Act::Open { .. } if a.fault == "gone" && a.page == "home" => { a.fault = ""; a.page = "form".into(); }
            Act::Tap { i: 4 } if matches!(a.fault, "crash" | "loop") => { if a.fault == "crash" { a.fault = ""; } a.page = "bank".into(); }
            Act::Tap { i: 3 } if a.fault == "crash_post" => { a.fault = ""; a.page = "bank".into(); }
            Act::Tap { i: 4 } if a.fault == "freeze" => { a.fault = "thaw"; a.page = "frozen".into(); a.n += 3; }
            Act::Open { .. } => if a.page == "home" || a.page == "bank" { a.page = if matches!(a.fault, "notify" | "photos" | "offer") { a.fault } else { "form" }.into() },
            Act::Tap { i: 5 } if a.fault != "stubborn" => a.page = "form".into(),
            Act::Tap { i: 2 } if a.page == "photos" => a.page = "form".into(),
            Act::Type { i, text } => { let t = if a.fault == "drops" { String::new() } else { text.clone() }; typed = Some(t == *text && a.fault != "doubts"); if *i == 1 { a.title = t } else { a.body = t } }
            Act::Tap { i: 1 } if a.page == "rows" => a.body = "selected".into(), Act::Double { .. } if a.page == "rows" => a.page = "form".into(),
            Act::Tap { i: 2 } if a.page == "story" => a.page = "story, all".into(),
            Act::Scroll { .. } if a.page == "story, all" => a.page = "story, end".into(),
            Act::Scroll { .. } if matches!(a.page.as_str(), "long" | "feed") => if a.body.len() < a.title.len() { a.body += "."; },
            Act::Scroll { i: Some(4), .. } if a.page == "two" => if a.body.len() < 5 { a.body += "."; },
            Act::HideKeyboard => a.keyboard = false,
            Act::Tap { i: 3 } if a.page == "form" && a.fault == "menu" => { a.fault = ""; return Err(DeviceError::Lost("gone".into())); }
            Act::Tap { i: 3 } if a.page == "form" && a.fault != "ignored" => { let p = (a.title.clone(), a.body.clone()); a.posts.push(p); if a.fault == "lost" { return Err(DeviceError::Lost("gone".into())); }
                if a.fault != "silent" { a.page = "list".into(); } }
            _ => {}
        }
        let s = a.screen(); Ok(Acted { changed: s.number != number, screen: s, typed })
    }
}
/// Hands out plans in order and keeps what it was told.
#[derive(Default)] struct Plans { next: VecDeque<Vec<Step>>, why: Vec<String>, cost: f64, /** Errors to give first. */ down: Vec<&'static str> }
impl Planner for Plans { fn plan(&mut self, s: &Situation) -> Result<Vec<Step>, String> {
    if let Some(e) = self.down.pop() { return Err(e.into()); }
    // a script that has ended stands by its "done", without having looked
    if self.next.is_empty() && s.why.contains("You said it is done") { return Ok(vec![step(Do::Wait, "", ""), step(Do::Done, "", "posted")]); }
    self.why.push(format!("{} | {}", s.why, s.done.join("; "))); self.cost += 0.01; self.next.pop_front().ok_or("no more plans".into()) } fn spent(&self) -> f64 { self.cost } }
/// Picks the element whose name is the target.
struct Picks { confidence: f64, trick: f64, fail: bool, found: Result<Found, String>, asked: usize, close: Option<(usize, f64)>, /** What the picture says about any fact. */ picture: Option<Result<f64, String>>, /** Answers to `judge`, then None. */ says: VecDeque<f64>, asks: Vec<serde_json::Value>, /** The same for "is it too early?", then no. */ early: VecDeque<f64>, held: Vec<serde_json::Value> }
impl Decider for Picks {
    fn pick(&mut self, _: &str, step: &Step, s: &Screen, from: &[usize]) -> Result<Pick, String> { if self.fail { return Err("down".into()); } Ok(Pick { choice: s.elements.iter().find(|e| from.contains(&e.i) && (e.hint == step.target || e.text == step.target)).map(|e| e.i), confidence: self.confidence, trick: self.trick, close: self.close.filter(|c| s.get(c.0).is_some()), ..Default::default() }) }
    fn find(&mut self, _: &Step, _: &Screen, _: &[usize], _: &Shot) -> Result<Found, String> { self.asked += 1; self.found.clone() }
    fn judge(&mut self, state: serde_json::Value, _: &str) -> Option<Result<f64, String>> { if !state["next step"].is_null() { self.held.push(state); return Some(Ok(self.early.pop_front().unwrap_or(0.0))); } self.asks.push(state); self.says.pop_front().map(Ok) }
    fn check(&mut self, fact: &str, s: &Screen, shot: Option<&Shot>) -> Result<f64, String> { if let (Some(r), Some(_)) = (&self.picture, shot) { return r.clone(); } let fact = fact.strip_prefix("This can be seen: ").unwrap_or(fact); Ok(if s.elements.iter().any(|e| e.text == fact) { 1.0 } else { 0.0 }) }
}
/// Gives its scores in order. `asked` holds the themes.
struct Fan { theme: String, scores: VecDeque<Result<f64, String>>, asked: Vec<String> }
impl Ears for Fan {
    fn theme(&self) -> &str { &self.theme } fn long(&self) -> u64 { 10_000 } fn enough(&self) -> f64 { 0.6 } fn spent(&self) -> f64 { self.asked.len() as f64 * 0.001 }
    fn hear(&mut self, wav: &str, theme: &str) -> Result<Heard, String> { assert_eq!(wav, "WAV"); self.asked.push(theme.into()); self.scores.pop_front().expect("one score too few").map(|fits| Heard { fits, singing: 0.1 }) }
}
struct Boss { app: Fake, yes: bool, seen: Vec<Approval>, handed: usize, quit: bool }
impl Owner for Boss {
    fn approve(&mut self, a: &Approval) -> bool { self.seen.push(a.clone()); let mut p = self.app.0.borrow_mut(); if p.fault == "moves" { p.fault = ""; p.body = "changed by someone".into(); }
        // the owner answers in a window of the same desktop, which is then in front
        if p.fault.starts_with("elsewhere") { p.page = "bank".into(); if p.fault == "elsewhere, moves" { p.body = "changed by someone".into(); } p.fault = ""; }
        if p.fault == "cancel" { self.quit = true; } self.yes }
    fn hand_over(&mut self, _: &str, _: &mut dyn Device) -> Result<bool, String> { self.handed += 1; if self.quit { return Ok(false); } let mut p = self.app.0.borrow_mut(); if p.fault == "locked" { p.fault = ""; return Ok(true); }
        if p.fault != "stuck" { p.page = "form".into(); } Ok(true) }
    fn ask(&mut self, _: &str) -> Option<String> { Some("blue".into()) }
    fn stopped(&self) -> bool { self.quit }
}
fn step(what: Do, target: &str, text: &str) -> Step { Step { what, target: target.into(), text: text.into(), ..Default::default() } }
fn open() -> Step { Step { what: Do::Open, app: "app".into(), ..Default::default() } }
fn post() -> Vec<Step> { vec![open(), step(Do::Type, "Title", "Kopi"), step(Do::Type, "Body", "Halo"), step(Do::Tap, "Publish", ""), step(Do::Check, "Kopi", ""), step(Do::Done, "", "posted")] }
struct T { app: Fake, plans: Plans, picks: Option<Picks>, ears: Option<Fan>, boss: Boss, rules: Rules, log: Vec<serde_json::Value> }
fn t(page: &str, plans: Vec<Vec<Step>>) -> T {
    let app = Fake(Rc::new(RefCell::new(App { page: page.into(), ..Default::default() })));
    T { boss: Boss { app: app.clone(), yes: true, seen: vec![], handed: 0, quit: false }, app, plans: Plans { next: plans.into(), ..Default::default() }, picks: Some(Picks { confidence: 0.99, trick: 0.0, fail: false, found: Ok(Found::Nothing), asked: 0, close: None, picture: None, says: VecDeque::new(), asks: vec![], early: VecDeque::new(), held: vec![] }), ears: None, rules: Rules { apps: vec!["app".into()], ..Default::default() }, log: vec![] }
}
impl T {
    fn quit(mut self) -> Self { self.boss.quit = true; self }
    fn agent<R>(&mut self, f: impl FnOnce(&mut Agent) -> R) -> R { let mut phone = self.app.clone(); let log = &mut self.log; f(&mut Agent { rules: &self.rules, device: &mut phone, planner: &mut self.plans, decider: self.picks.as_mut().map(|p| p as &mut dyn Decider), ears: self.ears.as_mut().map(|e| e as &mut dyn Ears), owner: &mut self.boss, log: &mut |v| log.push(v), pause: Default::default() }) }
    fn go(&mut self) -> Outcome { let mut phone = self.app.clone(); let log = &mut self.log; Agent { rules: &self.rules, device: &mut phone, planner: &mut self.plans, decider: self.picks.as_mut().map(|p| p as &mut dyn Decider), ears: self.ears.as_mut().map(|e| e as &mut dyn Ears), owner: &mut self.boss, log: &mut |v| log.push(v), pause: Default::default() }.run("post it") }
    fn posts(&self) -> usize { self.app.0.borrow().posts.len() }
    fn fault(mut self, f: &'static str) -> Self { self.app.0.borrow_mut().fault = f; self.boss.yes = true; self }
}
fn stopped(o: &Outcome, has: &str) -> bool { matches!(o, Outcome::Stopped(w) if w.contains(has)) }
fn done(confirmed: bool) -> Outcome { Outcome::Done { summary: "posted".into(), confirmed } }

#[test] fn posts_once_with_one_plan_and_one_approval() {
    let mut t = t("home", vec![post()]); assert_eq!(t.go(), done(true)); assert_eq!(t.app.0.borrow().posts, [("Kopi".to_string(), "Halo".to_string())]);
    assert_eq!((t.plans.why.len(), t.boss.seen.len()), (1, 1)); let a = &t.boss.seen[0]; assert!(a.action.contains("Publish") && a.shot.is_some() && !a.reasons.is_empty());
    assert!(a.texts.iter().any(|x| x.contains("Kopi")) && a.texts.iter().any(|x| x.contains("Halo")) && a.warnings.is_empty(), "{a:?}");
    let p = t.app.0.borrow(); assert_eq!(p.exact.iter().filter(|e| **e).count(), 1, "only the approved tap is exact");
}
#[test] fn owner_says_no() { let mut t = t("home", vec![post()]); t.boss.yes = false; assert!(stopped(&t.go(), "owner")); assert_eq!(t.posts(), 0); }
#[test] fn screen_changed_while_deciding_voids_the_approval() {
    let mut t = t("home", vec![post(), vec![step(Do::Type, "Body", "Halo"), step(Do::Tap, "Publish", ""), step(Do::Check, "Kopi", ""), step(Do::Done, "", "posted")]]).fault("moves");
    assert_eq!(t.go(), done(true)); assert_eq!(t.app.0.borrow().posts, [("Kopi".to_string(), "Halo".to_string())]); assert_eq!(t.boss.seen.len(), 2);
}
#[test] fn lost_connection_during_an_approved_action_is_never_retried() {
    let mut t = t("home", vec![post(), post()]).fault("lost"); t.go(); assert_eq!((t.posts(), t.boss.seen.len()), (1, 1)); assert!(t.plans.why[1].contains("may or may not") && t.plans.why[1].contains("Never do it again"), "{:?}", t.plans.why);
}
#[test] fn a_break_during_a_harmless_approved_button_lets_the_owner_allow_it_again() {
    let press = || vec![open(), step(Do::Tap, "Publish", "")]; let mut t = t("home", vec![press(), press(), vec![step(Do::Done, "", "ok")]]).fault("menu"); t.go();
    assert_eq!((t.posts(), t.boss.seen.len()), (1, 2), "{:?}", t.plans.why); assert!(t.boss.seen[0].warnings.is_empty()); assert!(t.boss.seen[1].warnings[0].contains("may have happened already"), "{:?}", t.boss.seen[1].warnings); assert!(!t.plans.why[1].contains("do not repeat"), "{:?}", t.plans.why);
}
#[test] fn after_a_break_during_a_harmless_step_the_screen_is_looked_at_again() {
    let mut t = t("home", vec![post(), post()[1..].to_vec()]).fault("breaks"); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.boss.seen.len()), (1, 1)); assert!(t.plans.why[1].contains("unknown whether"), "{:?}", t.plans.why);
}
#[test] fn an_app_that_does_not_open_at_once_is_opened_another_time() { let mut t = t("home", vec![post(), post()]).fault("hidden"); assert_eq!(t.go(), done(true)); assert!(t.plans.why[1].contains("Could not open app: no window"), "{:?}", t.plans.why); }
#[test] fn trouble_that_repeats_is_left_before_the_owner_is_asked() {
    let no = || vec![step(Do::Tap, "Nowhere", "")]; for d in [false, true] {
        let mut t = t("form", vec![no(), no(), no(), no(), post()[1..].to_vec()]); t.app.0.borrow_mut().desk = d; assert_eq!(t.go(), done(true)); assert_eq!(t.boss.handed, 0); let a = t.app.0.borrow().acts.clone();
        assert_eq!(a[0], if d { Act::Keys { keys: "escape".into() } } else { Act::Key { key: "back".into() } }); assert_eq!(a[1], Act::Open { app: "app".into() }); assert!(t.plans.why.iter().any(|w| w.contains("did not work three times") && w.contains("app was opened again")), "{:?}", t.plans.why);
    }
    let mut t = t("bank", (0..12).map(|_| no()).collect()); t.go(); assert!(!t.app.0.borrow().acts.contains(&Act::Key { key: "back".into() }), "nothing is pressed in an app that is not allowed");
}
#[test] fn going_round_in_circles_is_noticed() {
    let mut t = t("form", vec![vec![step(Do::Tap, "Next", ""); 8], vec![]]).fault("circle"); t.go(); let a = t.app.0.borrow(); assert_eq!(a.acts.iter().filter(|a| **a == Act::Tap { i: 4 }).count(), 3 + 3, "three times on each of the two screens"); assert!(t.plans.why.iter().any(|w| w.contains("round in circles")), "{:?}", t.plans.why);
}
#[test] fn an_outside_agent_may_go_in_circles() { let mut t = t("form", vec![]).fault("circle"); let mut st = Session::default(); for _ in 0..10 { let n = t.agent(|a| a.look(&mut st, false)).unwrap().0.number; t.agent(|a| a.one(&mut st, el(4, step(Do::Tap, "", "")), Some(n))).unwrap(); } }
#[test] fn a_planner_that_is_away_for_a_moment_is_asked_again() {
    let down = "planning model: the server answered 503: busy"; let mut t = t("home", vec![post()]); t.plans.down = vec![down; 4]; assert_eq!(t.go(), done(true)); assert_eq!(t.log.iter().filter(|l| l["waiting"].is_string()).count(), 4);
    let mut t = self::t("home", vec![post()]); t.plans.down = vec![down; 5]; assert!(stopped(&t.go(), "503"));
    for (e, again) in [("planning model: the server answered 401: no", false), ("planning model: the server answered 429: slow down", true), ("planning model: the environment variable X is not set", false), ("planning model: model addresses must start with https://", false), ("planning model: timed out", true), ("the planning model gave no usable plan: x", true), ("something else", false)] { assert_eq!(passes(e), again, "{e}"); }
}
#[test] fn no_visible_result_is_looked_into_not_repeated() {
    for f in ["silent", "ignored"] {
        let again = vec![step(Do::Tap, "Publish", ""), step(Do::Done, "", "posted")];
        let mut t = t("home", vec![post(), again.clone(), again]).fault(f); let o = t.go(); assert!(stopped(&o, ""), "{f} {o:?}");
        assert_eq!(t.app.0.borrow().acts.iter().filter(|a| matches!(a, Act::Tap { i: 3 })).count(), 1, "{f}"); assert_eq!(t.boss.seen.len(), 1, "{f}"); assert!(t.plans.why[1].contains("do not repeat"), "{:?}", t.plans.why);
    }
}
#[test] fn done_without_a_passed_check_is_not_confirmed() { let mut p = post(); p.remove(4); let mut t = t("home", vec![p]); assert_eq!(t.go(), done(false)); }
#[test] fn old_draft_is_shown_as_a_warning() {
    let mut p = post(); p.remove(2); let mut t = t("home", vec![p]); t.app.0.borrow_mut().body = "old words".into(); t.go();
    let a = &t.boss.seen[0]; assert!(a.warnings.iter().any(|w| w.contains("old words")), "{a:?}");
}
#[test] fn text_that_did_not_stick_stops_before_publishing() { let mut t = t("home", vec![post(), post()]).fault("drops"); assert!(stopped(&t.go(), "")); assert_eq!((t.posts(), t.boss.seen.len()), (0, 0)); assert!(t.plans.why[1].contains("did not keep the text")); }
#[test] fn text_that_stuck_after_all_is_known_as_the_agents() {
    let p = vec![vec![step(Do::Open, "", "app"), step(Do::Type, "Title", "Kopi")], vec![step(Do::Tap, "Publish", ""), step(Do::Done, "", "posted")]];
    for (fault, foreign) in [("doubts", false), ("drops", true)] { let mut t = t("form", p.clone()).fault(fault); if foreign { t.app.0.borrow_mut().title = "Kopi".into(); t.app.0.borrow_mut().body = "someone else's".into(); } t.go(); assert!(t.plans.why[1].contains("did not keep the text")); let a = t.boss.seen.last().unwrap(); assert_eq!(a.warnings.iter().any(|w| w.contains("not written by the agent")), foreign, "{a:?}"); }
}
#[test] fn an_allowed_app_may_be_written_in_capitals() { let mut t = t("home", vec![vec![Step { app: "APP".into(), ..step(Do::Open, "", "") }], vec![step(Do::GiveUp, "", "end")]]); t.go(); assert!(!t.plans.why.iter().any(|w| w.contains("not an allowed app")), "{:?}", t.plans.why); let mut t = self::t("home", vec![vec![Step { app: "APPS".into(), ..step(Do::Open, "", "") }], vec![step(Do::GiveUp, "", "end")]]); t.go(); assert!(t.plans.why[1].contains("APPS is not an allowed app")); }
#[test] fn the_only_text_area_is_used_when_it_is_empty() {
    let write = |sure: f64, old: &str, what: &str| { let mut t = t("editor", vec![vec![step(Do::Type, what, "milk")]]); t.picks.as_mut().unwrap().confidence = sure; t.app.0.borrow_mut().title = old.into(); t.go(); let a = t.app.0.borrow().title.clone(); a };
    assert_eq!(write(0.7, "", "page"), "milk"); // not sure which, but there is only one
    assert_eq!(write(0.7, "my diary", "page"), "my diary"); // never over somebody's text
    assert_eq!((write(0.3, "", "page"), write(0.7, "", "the search box")), (String::new(), String::new()));
}
#[test] fn the_decider_says_where_to_drop_when_the_name_is_not_clear() {
    for (sure, trick, goes) in [(0.9, 0.0, true), (0.6, 0.0, false), (0.9, 0.7, false)] {
        let mut t = desk("form", vec![vec![Step { element: Some(3), to: "Title".into(), ..step(Do::Drag, "Publish", "") }]]); { let p = t.picks.as_mut().unwrap(); p.confidence = sure; p.trick = trick; } t.app.0.borrow_mut().title = "Title".into();
        t.app.0.borrow_mut().body = "Title".into(); t.go(); assert_eq!(t.app.0.borrow().acts.contains(&Act::Drag { i: 3, to: 1 }), goes, "{sure} {trick}");
    }
}
#[test] fn scrolling_goes_on_until_the_thing_shows() {
    let go = |rows: usize, plan: Vec<Step>, sure: f64| { let mut t = t("long", vec![plan]); t.app.0.borrow_mut().title = "x".repeat(rows); t.picks.as_mut().unwrap().confidence = sure; t.go(); let a = t.app.0.borrow(); (a.acts.iter().filter(|a| matches!(a, Act::Scroll { .. })).count(), a.acts.contains(&Act::Tap { i: 2 }), t.plans.why.get(1).cloned().unwrap_or_default()) };
    let (scroll, about) = (step(Do::Scroll, "", ""), step(Do::Tap, "About", ""));
    let r = go(9, vec![scroll.clone(), about.clone()], 0.99); assert_eq!((r.0, r.1), (5, true), "{}", r.2);
    let r = go(3, vec![scroll.clone(), about.clone()], 0.99); assert_eq!((r.0, r.1), (4, false)); assert!(r.2.contains("scrolling down to the end"), "{}", r.2);
    let r = go(90, vec![scroll.clone(), step(Do::Tap, "Nowhere", "")], 0.99); assert_eq!((r.0, r.1), (1 + SEEK, false)); assert!(r.2.contains("still more to scroll"), "{}", r.2);
    assert_eq!(go(9, vec![about.clone()], 0.99).0, 0, "not when nobody was scrolling"); assert_eq!(go(9, vec![scroll.clone(), step(Do::Tap, "other", ""), about.clone()], 0.99).0, 1, "something else was done since");
    assert_eq!(go(9, vec![scroll.clone(), step(Do::Tap, "other", "")], 0.7).0, 1, "it may be here"); assert_eq!(go(9, vec![scroll, step(Do::Tap, "", "")], 0.99).0, 1, "nothing to look for");
}
#[test] fn it_scrolls_without_a_plan_for_it_and_only_takes_a_row() {
    let go = |fault, rows: usize, plan: Vec<Step>| { let mut t = t("feed", vec![plan]).fault(fault); t.app.0.borrow_mut().title = "x".repeat(rows); t.go(); let a = t.app.0.borrow(); (a.acts.iter().filter(|a| matches!(a, Act::Scroll { .. })).count(), a.acts.contains(&Act::Tap { i: 2 }), t.plans.why.get(1).cloned().unwrap_or_default()) };
    let about = step(Do::Tap, "About", "");
    let r = go("", 9, vec![about.clone()]); assert_eq!((r.0, r.1), (3, true), "{}", r.2);
    let r = go("small", 9, vec![about.clone()]); assert_eq!((r.0, r.1), (3, false), "a small button may belong to another post"); assert!(r.2.contains("may belong to something else"), "{}", r.2);
    let r = go("small", 9, vec![step(Do::Scroll, "", ""), about]); assert_eq!((r.0, r.1), (3, true), "the plan asked for the scrolling: {}", r.2);
    let r = go("", 90, vec![step(Do::Tap, "Nowhere", "")]); assert_eq!((r.0, r.1), (PEEK, false)); assert!(r.2.contains("still more to scroll"), "{}", r.2);
    assert_eq!(go("", 2, vec![step(Do::Tap, "Nowhere", "")]).0, 3, "to the end of the list");
}
#[test] fn a_scroll_that_says_what_for_goes_on_until_it_shows() {
    let go = |rows: usize, target: &str, decider: bool| { let mut t = t("feed", vec![vec![step(Do::Scroll, target, "")]]); t.app.0.borrow_mut().title = "x".repeat(rows); if !decider { t.picks = None; } t.go(); let n = t.app.0.borrow().acts.len(); n };
    assert_eq!(go(9, "About", true), 3); assert_eq!(go(90, "Nowhere", true), 1 + SEEK); assert_eq!(go(2, "Nowhere", true), 3, "to the end of the list");
    assert_eq!(go(9, "row 0", true), 1, "in sight already, so it is one plain scroll"); assert_eq!(go(9, "", true), 1); assert_eq!(go(9, "About", false), 1, "nobody can say what is in sight");
}
#[test] fn an_answer_that_the_screen_shows_needs_no_second_question() {
    let go = |says: Vec<f64>, plan: Vec<Step>| { let mut t = t("form", vec![plan]); t.picks.as_mut().unwrap().says = says.into(); let o = t.go(); (matches!(o, Outcome::Done { confirmed: true, .. }), t.plans.why.len(), t.picks.unwrap().asks) };
    let done = step(Do::Done, "", "The form is open"); let r = go(vec![0.9], vec![done.clone()]); assert_eq!((r.0, r.1), (true, 1)); assert_eq!((&r.2[0]["goal"], &r.2[0]["answer"]), (&"post it".into(), &"The form is open".into())); assert!(r.2[0]["screen"].as_str().unwrap().contains("Publish"));
    assert!(!go(vec![0.5], vec![done.clone()]).0, "not sure enough"); assert!(!go(vec![], vec![done]).0, "nobody to compare them");
    let mut p = post(); p.remove(4); let r = go(vec![1.0; 9], p); assert!(!r.0 && r.2.iter().all(|a| a.get("goal").is_none()), "what was sent has to be checked: {:?}", r.2);
}
#[test] fn an_answer_that_the_screen_speaks_against_is_not_believed() {
    let go = |says: Vec<f64>, last: Vec<Vec<Step>>| { let mut t = t("home", [vec![post()], last].concat()); t.picks.as_mut().unwrap().says = says.into(); let o = t.go(); (o, t.plans.why, t.picks.unwrap().asks) };
    let done = || vec![step(Do::Done, "", "posted")]; let r = go(vec![0.1], vec![]); assert_eq!(r.0, self::done(true)); assert_eq!((r.1.len(), &r.2[0]["answer"]), (1, &"posted".into())); assert!(r.2[0]["screen"].as_str().unwrap().contains("Kopi"));
    let r = go(vec![0.9], vec![vec![step(Do::GiveUp, "", "it did not work")]; 2]); assert!(stopped(&r.0, "did not work"), "{:?}", r.0); assert!(r.1[1].contains("not true"), "{:?}", r.1);
    let r = go(vec![0.9, 0.9], vec![done()]); assert_eq!(r.0, self::done(false), "it never says so twice as if it were sure");
    let mut t = t("form", vec![vec![step(Do::Check, "Publish", ""), done()[0].clone()]]); t.picks.as_mut().unwrap().says = vec![0.9].into(); assert_eq!(t.go(), self::done(true)); assert!(t.picks.unwrap().asks.is_empty(), "nothing was sent or changed");
}
#[test] fn a_later_step_with_only_a_number_keeps_its_name() {
    let n = |i| Step { element: Some(i), ..step(Do::Tap, "", "") }; let mut t = t("long", vec![vec![n(1), n(2)]]); t.go(); let a = t.app.0.borrow(); assert_eq!(a.acts, [Act::Tap { i: 1 }, Act::Tap { i: 2 }], "{:?}", t.plans.why);
}
#[test] fn when_nothing_moves_the_other_list_is_scrolled() {
    let ways = |plan: Vec<Step>| { let mut t = t("two", vec![plan]); t.go(); let a = t.app.0.borrow(); (a.acts.iter().filter_map(|a| if let Act::Scroll { i, .. } = a { Some(*i) } else { None }).collect::<Vec<_>>(), a.acts.contains(&Act::Tap { i: 2 }), t.plans.why.get(1).cloned().unwrap_or_default()) };
    let scroll = step(Do::Scroll, "", ""); let r = ways(vec![scroll.clone(), step(Do::Tap, "About", "")]); assert_eq!((r.0, r.1), (vec![None, Some(4), Some(4), Some(4)], true), "the right one is remembered, and nothing is scrolled twice: {}", r.2);
    let r = ways(vec![scroll, step(Do::Tap, "Nowhere", "")]); assert_eq!(r.0.len(), 8, "{:?}", r.0); assert!(r.2.contains("to the end"), "{}", r.2);
}
#[test] fn the_edge_of_a_row_is_not_taken_for_a_button() {
    let list = Element { scroll: true, area: [0, 100, 720, 1184], ..b(1, "list") }; let row = |area, text: &str| Element { area, text: text.into(), ..b(2, "") };
    for (e, cut) in [(row([0, 1151, 720, 1184], ""), true), (row([0, 100, 720, 130], ""), true), (row([0, 1151, 720, 1184], "Sound"), false), (row([0, 1000, 720, 1184], ""), false), (row([0, 600, 720, 633], ""), false), (row([600, 1100, 690, 1184], ""), false)] {
        let s = Screen { elements: vec![list.clone(), e.clone()], ..Default::default() }; assert_eq!(cut_off(&e, &s), cut, "{:?}", e.area);
    }
}
#[test] fn unsure_decider_hands_over_to_the_planner() {
    let direct = vec![Step { element: Some(4), ..step(Do::Tap, "the next button", "") }, step(Do::Done, "", "posted")];
    for low in [false, true] { let mut t = t("form", vec![vec![step(Do::Tap, if low { "Next" } else { "Something else" }, "")], direct.clone()]); if low { t.picks.as_mut().unwrap().confidence = 0.6; }
        assert_eq!(t.go(), done(false)); assert_eq!(t.plans.why.len(), 2); assert_eq!(t.app.0.borrow().acts, [Act::Tap { i: 4 }]); }
}
#[test] fn without_a_decider_clear_names_need_no_extra_plans() {
    let mut p = post(); p[1].target = "Title text field".into(); p[3].target = "Publish button".into(); let mut t = t("home", vec![p, vec![step(Do::Done, "", "posted")]]); t.picks = None;
    assert_eq!(t.go(), done(true), "the planner looked at the screen and says it is done"); assert_eq!((t.plans.why.len(), t.posts()), (2, 1)); assert!(t.plans.why[1].contains("answer with `done` alone"), "{:?}", t.plans.why);
}
#[test] fn without_a_decider_unclear_names_go_to_the_planner() {
    let mut t = t("form", vec![vec![step(Do::Tap, "the button", "")], vec![Step { element: Some(4), ..step(Do::Tap, "it", "") }, step(Do::Done, "", "posted")]]); t.picks = None; assert_eq!(t.go(), done(false)); assert_eq!(t.app.0.borrow().acts, [Act::Tap { i: 4 }]);
    let mut t = self::t("form", vec![vec![step(Do::Tap, "Next or Publish", "")]]); t.picks = None; t.go(); assert!(t.app.0.borrow().acts.is_empty(), "two fit, so none is taken");
}
#[test] fn a_later_done_is_not_a_check() { let mut p = post(); p.truncate(4); let mut t = t("home", vec![p, vec![step(Do::Wait, "", ""), step(Do::Done, "", "posted")]]); t.picks = None; assert_eq!(t.go(), done(false)); }
#[test] fn broken_decider_falls_back() { let mut t = t("form", vec![vec![step(Do::Tap, "Next", ""), step(Do::Done, "", "posted")]]); t.picks.as_mut().unwrap().fail = true; assert_eq!(t.go(), done(false)); assert_eq!(t.app.0.borrow().acts, [Act::Tap { i: 4 }]); }
#[test] fn points_in_the_picture_are_scaled_to_the_screen_and_need_approval() { let mut t = t("form", vec![vec![Step { x: Some(300.0), y: Some(600.0), ..step(Do::Tap, "a picture", "") }, step(Do::Done, "", "posted")]]); t.go(); assert_eq!(t.app.0.borrow().acts, [Act::TapAt { x: 600, y: 1200 }]); assert_eq!(t.boss.seen.len(), 1); }
#[test] fn element_numbers_are_only_trusted_for_the_first_step() { let mut t = t("form", vec![vec![step(Do::Type, "Title", "Kopi"), Step { element: Some(3), ..step(Do::Tap, "Next", "") }, step(Do::Done, "", "posted")]]); t.go(); assert_eq!(t.app.0.borrow().acts[1], Act::Tap { i: 4 }); }
#[test] fn injected_text_makes_ordinary_taps_ask() { let mut t = t("form", vec![vec![step(Do::Tap, "Next", ""), step(Do::Done, "", "posted")]]); t.picks.as_mut().unwrap().trick = 1.0; t.go(); assert_eq!(t.boss.seen.len(), 1); }
#[test] fn sign_in_goes_to_the_owner_and_no_model_sees_it() {
    for page in ["login", "code"] { let mut t = t(page, vec![vec![step(Do::Tap, "Next", ""), step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(false)); assert_eq!(t.boss.handed, 1, "{page}"); assert_eq!(t.plans.why.len(), 1); }
}
#[test] fn a_locked_phone_is_left_to_its_owner_at_once() {
    let mut t = t("home", vec![post()]).fault("locked"); assert_eq!(t.go(), done(true)); assert_eq!((t.boss.handed, t.plans.why.len()), (1, 1)); assert!(t.log[1]["owner_needed"].as_str().unwrap().contains("the phone is locked"), "{:?}", t.log[1]);
}
#[test] fn password_that_stays_stops_the_run() { let mut t = t("login", vec![vec![step(Do::Tap, "Next", "")]]).fault("stuck"); assert!(stopped(&t.go(), "password")); assert!(t.app.0.borrow().acts.is_empty()); assert!(t.plans.why.is_empty()); }
#[test] fn a_false_alarm_can_be_waved_on_by_the_owner() { let mut t = t("code", vec![vec![step(Do::Tap, "Next", ""), step(Do::Done, "", "posted")]]).fault("stuck"); assert_eq!(t.go(), done(false)); assert_eq!(t.boss.handed, 1); }
#[test] fn other_apps_are_left_alone() { let mut t = t("bank", vec![vec![step(Do::Tap, "Next", "")], vec![open(), step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(false)); assert_eq!(t.app.0.borrow().acts, [Act::Open { app: "app".into() }]); }
#[test] fn keyboard_is_hidden_before_a_covered_button_and_approved_after() { let mut t = t("form", vec![vec![step(Do::Tap, "Publish", ""), step(Do::Done, "", "posted")]]); t.app.0.borrow_mut().keyboard = true; t.go(); assert_eq!(t.app.0.borrow().acts, [Act::HideKeyboard, Act::Tap { i: 3 }]); assert_eq!(t.posts(), 1); }
#[test] fn limits_stop_it() {
    let next = || vec![step(Do::Wait, "", ""); 30]; let mut a = t("form", vec![next(), next()]); a.rules.max_steps = 20; assert!(stopped(&a.go(), "steps"));
    let lost = || vec![step(Do::Tap, "Nowhere", "")]; let mut b = t("form", (0..20).map(|_| lost()).collect()); b.rules.max_plans = 4; assert!(stopped(&b.go(), "plans")); assert_eq!(b.plans.why.len(), 4);
    let mut c = t("form", (0..20).map(|_| lost()).collect()); c.rules.max_dollars = 0.025; assert!(stopped(&c.go(), "spending")); assert_eq!(c.plans.why.len(), 3);
}
#[test] fn failed_check_goes_back_to_the_planner() { let mut t = t("form", vec![vec![step(Do::Check, "Kopi", "")], vec![step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(true)); let w: Vec<_> = t.plans.why[1].split(" | ").collect(); assert!(w[0].contains("Kopi") && w[1].contains("Kopi"), "it is in the reason and stays in the history: {w:?}"); }
#[test] fn answers_from_the_owner_reach_the_planner() { let mut t = t("form", vec![vec![step(Do::Ask, "", "Which colour?")], vec![step(Do::Done, "", "posted")]]); t.go(); assert!(t.plans.why[1].contains("blue"), "{:?}", t.plans.why); }
#[test] fn the_log_says_what_happened_before_it_happens() { let mut t = t("home", vec![post()]).fault("lost"); t.go(); let l: Vec<String> = t.log.iter().map(|v| v.to_string()).collect(); assert!(l.iter().any(|x| x.contains("approved") && x.contains("Publish")), "{l:?}"); }

#[test] fn approved_typing_is_remembered_and_is_not_an_unconfirmed_action() {
    let mut t = t("system", vec![vec![step(Do::Type, "Title", "Kopi"), step(Do::Tap, "Next", ""), step(Do::Done, "", "posted")]]); t.go(); assert_eq!(t.boss.seen.len(), 2); assert!(t.boss.seen[1].warnings.is_empty(), "{:?}", t.boss.seen[1]);
    let mut t = self::t("system", vec![vec![step(Do::Type, "Title", "Kopi"), step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(false));
}
#[test] fn approved_typing_that_did_not_stick_is_noticed() { let mut t = t("system", vec![vec![step(Do::Type, "Title", "Kopi"), step(Do::Done, "", "posted")]]).fault("drops"); t.go(); assert!(t.plans.why[1].contains("did not keep the text")); }
#[test] fn the_planner_can_settle_a_failed_check_by_looking() { let mut p = post(); p[4].target = "Kopi and also the body".into(); let mut t = t("home", vec![p, vec![step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(true)); }

#[test] fn giving_up_is_not_done() {
    let end = || vec![step(Do::GiveUp, "", "the code is missing")]; let mut t = t("form", vec![end(), end()]); assert!(stopped(&t.go(), "the code is missing")); assert!(t.plans.why[1].contains("You want to give up: \"the code is missing\""));
    let mut t = self::t("home", vec![end(), post()]); assert_eq!(t.go(), done(true), "another way was found"); let mut t = self::t("form", vec![vec![step(Do::Ask, "", "Go on?")], end()]); assert!(stopped(&t.go(), "gave up"), "after an answer of the owner it is believed at once"); assert_eq!(t.plans.why.len(), 2);
}
#[test] fn done_without_any_check_is_not_confirmed() { let mut t = t("form", vec![vec![step(Do::Done, "", "posted")]]); assert_eq!(t.go(), done(false)); }
#[test] fn the_warning_names_the_earlier_approved_action() {
    let mut t = t("form", vec![vec![Step { risky: true, ..step(Do::Tap, "Next", "") }, step(Do::Tap, "Publish", ""), step(Do::Done, "", "posted")]]); t.rules.risky.push("next".into()); t.plans.next.push_back(vec![step(Do::Tap, "Publish", "")]); t.go();
    assert!(t.boss.seen[1].warnings.iter().any(|w| w.contains("tap \"Next\"")), "{:?}", t.boss.seen[1]);
}

#[test] fn after_an_unclear_result_the_planner_is_told_to_look_elsewhere_and_not_redo() {
    let mut t = t("home", vec![post(), vec![step(Do::Wait, "", ""), step(Do::Tap, "Nowhere", "")], vec![step(Do::GiveUp, "", "x")]]).fault("silent"); t.go();
    for w in &t.plans.why[1..] { assert!(w.contains("Never do it again") && w.contains("Publish"), "every later plan is told: {w}"); }
    assert!(!t.plans.why[0].contains("Never do it again"));
}
#[test] fn opening_a_menu_called_post_is_not_mistaken_for_posting() { let mut t = t("form", vec![vec![step(Do::Tap, "Next", ""), step(Do::Tap, "Nowhere", "")], vec![step(Do::GiveUp, "", "x")]]); t.rules.risky.push("next".into()); t.go(); assert_eq!(t.boss.seen.len(), 1); assert!(!t.plans.why[1].contains("Never do it again")); }

#[test] fn done_too_early_gets_a_second_look() {
    let mut t = t("form", vec![vec![step(Do::Done, "", "the first screen is open")], vec![step(Do::Tap, "Next", ""), step(Do::Check, "Publish", ""), step(Do::Done, "", "posted")]]);
    assert_eq!(t.go(), done(true)); assert_eq!(t.app.0.borrow().acts, [Act::Tap { i: 4 }]); assert!(t.plans.why[1].contains("whole goal"), "{:?}", t.plans.why);
}
#[test] fn a_finished_plan_does_not_leave_an_old_reason_behind() { let mut t = t("form", vec![vec![step(Do::Check, "Nope", "")], vec![step(Do::Tap, "Next", "")], vec![step(Do::GiveUp, "", "x")]]); t.go(); assert!(t.plans.why[1].contains("Nope")); assert!(!t.plans.why[2].contains("Nope |") && t.plans.why[2].contains("carried out"), "{:?}", t.plans.why[2]); }

// ---- pop-ups ----
#[test] fn notifications_are_refused_without_a_plan_or_the_owner() { let mut t = t("home", vec![post()]).fault("notify"); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.plans.why.len(), t.boss.seen.len()), (1, 1, 1)); assert!(t.app.0.borrow().acts.contains(&Act::Tap { i: 5 })); }
#[test] fn a_window_that_does_not_go_away_is_not_tapped_forever() { let mut t = t("notify", vec![vec![step(Do::GiveUp, "", "stuck")]; 2]).fault("stubborn"); assert!(stopped(&t.go(), "stuck")); assert!(t.app.0.borrow().acts.len() <= 3); }
#[test] fn other_permissions_are_for_the_planner_and_allowing_for_the_owner() {
    let mut t = t("home", vec![post(), [vec![Step { element: Some(2), ..step(Do::Tap, "Allow", "") }], post()[1..].to_vec()].concat()]).fault("photos"); assert_eq!(t.go(), done(true)); assert_eq!((t.plans.why.len(), t.boss.seen.len()), (2, 2)); assert!(t.plans.why[1].contains("permission") && t.boss.seen[0].action.contains("Allow"));
}
#[test] fn refusing_a_permission_does_not_bother_the_owner() { let mut t = t("home", vec![post(), [vec![Step { element: Some(5), ..step(Do::Tap, "Don’t allow", "") }], post()[1..].to_vec()].concat()]).fault("photos"); assert_eq!(t.go(), done(true)); assert_eq!(t.boss.seen.len(), 1); }
fn offer(close: (usize, f64), plans: Vec<Vec<Step>>) -> T { let mut t = t("home", plans).fault("offer"); t.picks.as_mut().unwrap().close = Some(close); t }
#[test] fn a_pop_up_is_closed_and_the_plan_goes_on() { let mut t = offer((5, 0.95), vec![post()]); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.plans.why.len(), t.boss.seen.len()), (1, 1, 1)); }
#[test] fn an_unsure_pop_up_is_left_to_the_planner() { let mut t = offer((5, 0.85), vec![post()]); t.go(); assert!(!t.app.0.borrow().acts.contains(&Act::Tap { i: 5 })); assert_eq!(t.plans.why.len(), 2); }
#[test] fn a_pop_up_button_that_needs_approval_is_left_to_the_planner() { let mut t = offer((3, 0.99), vec![vec![open(), step(Do::Tap, "Next", "")]]); t.app.0.borrow_mut().fault = ""; t.go(); assert_eq!((t.posts(), t.boss.seen.len()), (0, 0)); assert!(t.plans.why[1].contains("pop-up")); }
#[test] fn text_that_gives_orders_cannot_get_its_button_pressed() { let mut t = offer((5, 0.99), vec![post()]); t.picks.as_mut().unwrap().trick = 0.9; t.go(); assert!(!t.app.0.borrow().acts.contains(&Act::Tap { i: 5 })); }
#[test] fn a_button_the_planner_named_itself_wins() { let mut t = offer((5, 0.99), vec![vec![Step { element: Some(4), ..step(Do::Tap, "Next", "") }]]); t.app.0.borrow_mut().page = "form".into(); t.go(); assert!(t.app.0.borrow().acts.contains(&Act::Tap { i: 4 })); }

// ---- answers ----
#[test] fn a_number_guessed_before_the_screen_was_seen_is_not_an_answer() {
    let mut t = t("home", vec![vec![open(), step(Do::Done, "", "You have 0 posts.")], vec![step(Do::Done, "", "You have 7 posts.")]]);
    assert!(matches!(t.go(), Outcome::Done { summary, confirmed: true } if summary.contains('7'))); assert!(t.plans.why[1].contains("guess"));
}

#[test] fn a_number_read_on_this_very_screen_needs_no_second_plan() {
    let mut t = t("form", vec![vec![step(Do::Check, "New post", ""), step(Do::Done, "", "You have 7 posts.")]]); t.picks.as_mut().unwrap().picture = Some(Ok(0.99));
    assert_eq!(t.go(), Outcome::Done { summary: "You have 7 posts.".into(), confirmed: true }); assert_eq!(t.plans.why.len(), 1);
}

// ---- reading ----
#[test] fn quotes_are_compared_by_letters_and_digits() {
    assert_eq!(quotes(r#"It says: "Kopi pagi, hujan!" and "ok"."#), ["Kopi pagi, hujan!"]); assert_eq!(quotes("It says “Kopi pagi hujan”."), ["Kopi pagi hujan"]); assert!(quotes("no quote \" here").is_empty());
    assert_eq!(quotes("Saved \"Beras lima kilo\" and \"Telur, “organik” segar\"."), ["Beras lima kilo", "Telur, “organik” segar"]);
    assert_eq!(quotes(r#""a "b" c d e f g h i j k l m""#).len(), 1); assert_eq!(plain("Kopi 😱 —\nPagi!"), "kopipagi");
    assert!(is_more("… more") && is_more("more") && !is_more("More") && !is_more("more options"));
}
const STORY: &str = "The first line of the story\nand its end.";
fn story(answers: &[&str], says: &[f64]) -> T {
    let mut plans = vec![vec![step(Do::Read, "the caption", "")]]; plans.extend(answers.iter().map(|a| vec![step(Do::Done, "", a)])); let mut t = t("story", plans); t.picks.as_mut().unwrap().says = says.iter().copied().collect(); t
}
#[test] fn a_long_text_is_read_with_one_step_and_the_answer_is_proven() {
    let mut t = story(&["It says \"The first line of the story and its end.\""], &[0.1, 0.9, 0.9, 0.9]); assert!(matches!(t.go(), Outcome::Done { confirmed: true, .. })); assert_eq!(t.plans.why.len(), 2);
    let p = t.picks.as_ref().unwrap(); let read = p.asks[1]["read"].as_str().unwrap(); assert!(read.contains("and its end.") && read.contains("screen 2"), "{read}"); let a = t.app.0.borrow(); assert_eq!(a.acts.iter().filter(|a| matches!(a, Act::Tap { i: 2 })).count(), 1, "only the first more: {:?}", a.acts); assert_eq!(a.acts.len(), 2);
}
#[test] fn a_quote_that_was_not_on_the_screen_is_never_confirmed() {
    let mut t = story(&["\"Something that nobody wrote here\"", "\"Something else nobody wrote\""], &[0.9]); assert!(matches!(t.go(), Outcome::Done { confirmed: false, .. })); assert!(t.plans.why[2].contains("not on the screen"));
}
#[test] fn an_answer_about_the_next_item_is_doubted() {
    let mut t = story(&["\"The second story is here\"", "\"The first line of the story and its end.\""], &[0.1, 0.9, 0.1, 0.9, 0.9]); assert!(matches!(t.go(), Outcome::Done { confirmed: true, summary } if summary.contains("first"))); assert!(t.plans.why[2].contains("a later item"));
}
#[test] fn a_cut_off_answer_is_doubted() { let mut t = story(&["\"The first line of the story\"", "\"The first line of the story and its end.\""], &[0.9, 0.9, 0.1, 0.9, 0.9]); assert!(matches!(t.go(), Outcome::Done { confirmed: true, .. })); assert!(t.plans.why[2].contains("cut off")); }
#[test] fn reading_stops_at_the_end_of_the_page_also_without_a_decider() { let mut t = story(&["ok"], &[]); t.picks = None; t.go(); let a = t.app.0.borrow(); assert_eq!(a.acts.iter().filter(|a| matches!(a, Act::Scroll { .. })).count(), 2); }

// ---- other blockers ----
fn blocked(fault: &'static str) -> T { t("home", vec![vec![open(), step(Do::Tap, "Next", ""), step(Do::Type, "Title", "Kopi"), step(Do::Type, "Body", "Halo"), step(Do::Tap, "Publish", ""), step(Do::Check, "Kopi", ""), step(Do::Done, "", "posted")]]).fault(fault) }
#[test] fn after_a_crash_or_another_app_it_goes_back_and_on() { let mut t = blocked("crash"); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.plans.why.len()), (1, 1)); assert_eq!(t.app.0.borrow().acts.iter().filter(|a| matches!(a, Act::Open { .. })).count(), 2); }
#[test] fn after_a_crash_a_harmless_approved_tap_may_be_asked_again_but_a_real_post_may_not() {
    let two = || vec![step(Do::Tap, "Publish", ""), step(Do::Tap, "Publish", "")];
    let mut a = t("form", vec![two(), vec![step(Do::GiveUp, "", "x")]]).fault("crash_post"); a.go(); assert_eq!((a.boss.seen.len(), a.posts()), (2, 1));
    let mut b = t("form", vec![[vec![step(Do::Type, "Title", "Kopi")], two()].concat(), vec![step(Do::GiveUp, "", "x")]]).fault("crash_post"); b.go(); assert_eq!((b.boss.seen.len(), b.posts()), (1, 0)); assert!(b.plans.why[1].contains("do not repeat"));
}
#[test] fn a_frozen_app_gets_time() { let mut t = blocked("freeze"); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.plans.why.len()), (1, 1)); }
#[test] fn an_app_that_keeps_closing_is_not_opened_forever() { let p = || vec![step(Do::Tap, "Next", ""), step(Do::Tap, "Next", "")]; let mut t = t("form", (0..12).map(|_| p()).collect()).fault("loop"); assert!(stopped(&t.go(), "stuck")); assert_eq!(t.boss.handed, 1); assert!(t.app.0.borrow().acts.iter().filter(|a| matches!(a, Act::Open { .. })).count() <= 5); }
#[test] fn a_tap_without_effect_is_not_repeated_forever() { let mut t = t("form", vec![vec![step(Do::Tap, "Next", ""), step(Do::Tap, "Next", ""), step(Do::Tap, "Next", "")], vec![step(Do::GiveUp, "", "x")]]); t.go(); assert_eq!(t.app.0.borrow().acts.len(), 2); assert!(t.plans.why[1].contains("nothing changed")); }
#[test] fn the_owner_is_asked_when_it_is_stuck() { let p = || vec![step(Do::Tap, "Nowhere", "")]; let mut t = t("form", (0..12).map(|_| p()).collect()); assert!(stopped(&t.go(), "stuck")); assert_eq!(t.boss.handed, 1); assert!(t.plans.why.len() <= 11, "{}", t.plans.why.len()); }

// ---- finding things in the picture ----
fn seen(target: &str, found: Result<Found, String>) -> T { let mut t = t("form", vec![vec![open(), step(Do::Tap, target, ""), step(Do::Done, "", "posted")]]); t.picks.as_mut().unwrap().found = found; t }
#[test] fn a_button_without_a_fitting_name_is_found_in_the_picture() { let mut t = seen("the arrow", Ok(Found::Element(4, 0.95))); t.go(); assert!(t.app.0.borrow().acts.contains(&Act::Tap { i: 4 })); assert_eq!(t.plans.why.len(), 1, "no new plan"); }
#[test] fn a_button_found_in_the_picture_follows_the_same_rules() { let mut t = seen("the arrow", Ok(Found::Element(3, 0.95))); t.boss.yes = false; assert!(stopped(&t.go(), "owner")); assert_eq!(t.posts(), 0); }
#[test] fn an_unlisted_place_needs_the_owner() { let mut t = seen("the arrow", Ok(Found::Point(600, 900))); t.go(); assert_eq!(t.boss.seen.len(), 1); assert!(t.app.0.borrow().acts.contains(&Act::TapAt { x: 600, y: 900 })); }
#[test] fn an_unsure_look_goes_to_the_planner() { for f in [Ok(Found::Element(4, 0.5)), Ok(Found::Nothing), Err("down".to_string())] { let mut t = seen("the arrow", f); t.go(); assert!(!t.app.0.borrow().acts.contains(&Act::Tap { i: 4 })); assert!(t.plans.why.len() >= 2 && t.plans.why[1].contains("the arrow")); } }
#[test] fn the_picture_is_only_used_when_names_are_not_enough() { let mut t = seen("Next", Ok(Found::Element(3, 1.0))); t.go(); assert_eq!(t.picks.as_ref().unwrap().asked, 0); assert_eq!(t.posts(), 0); }
#[test] fn typing_is_never_aimed_by_picture() { let mut t = t("form", vec![vec![open(), step(Do::Type, "the box", "x")]]); t.picks.as_mut().unwrap().found = Ok(Found::Element(3, 1.0)); t.go(); assert_eq!(t.picks.as_ref().unwrap().asked, 0); }

fn shown(mut t: T, picture: Result<f64, String>) -> T { t.picks.as_mut().unwrap().picture = Some(picture); t }
#[test] fn a_picture_shows_what_no_text_says() { let mut t = shown(t("form", vec![vec![open(), step(Do::Check, "the heart is red", ""), step(Do::Done, "", "posted")]]), Ok(0.95)); assert_eq!(t.go(), done(true)); assert_eq!(t.plans.why.len(), 1); }
#[test] fn a_picture_that_does_not_show_it_goes_to_the_planner() { let mut t = shown(t("form", vec![vec![open(), step(Do::Check, "the heart is red", ""), step(Do::Done, "", "posted")]]), Ok(0.5)); t.go(); assert!(t.plans.why[1].contains("does not seem to be true")); }
#[test] fn after_an_approved_action_a_picture_alone_proves_nothing() {
    let p = || vec![open(), step(Do::Type, "Title", "Kopi"), step(Do::Type, "Body", "Halo"), step(Do::Tap, "Publish", ""), step(Do::Check, "it was posted", ""), step(Do::Done, "", "posted")];
    let mut t = shown(t("home", vec![p(), vec![step(Do::Done, "", "posted")]]), Ok(0.99)); assert_eq!(t.go(), done(true)); assert_eq!(t.posts(), 1);
    assert_eq!(t.plans.why.len(), 2, "the planner has to look"); assert!(t.plans.why[1].contains("nothing has shown that yet") && t.plans.why[1].contains("Never do it again"), "{}", t.plans.why[1]);
}
#[test] fn text_and_picture_together_prove_it() { let mut t = shown(t("home", vec![post()]), Ok(0.99)); assert_eq!(t.go(), done(true)); assert_eq!(t.plans.why.len(), 1); }
#[test] fn a_picture_jev_cannot_read_leaves_the_text() { let mut t = shown(t("home", vec![post()]), Err("bad picture".into())); assert_eq!(t.go(), done(true)); assert_eq!(t.plans.why.len(), 1); }

// ---- steps from an outside agent ----
fn el(i: usize, s: Step) -> Step { Step { element: Some(i), ..s } }
#[test] fn an_outside_agent_works_under_the_same_rules() {
    let mut t = t("form", vec![]); let mut st = Session::default(); let (s, shot) = t.agent(|a| a.look(&mut st, true)).unwrap(); assert!(shot.is_some());
    let r = t.agent(|a| a.one(&mut st, el(1, step(Do::Type, "", "Kopi")), Some(s.number))).unwrap(); assert!(r.contains("Kopi")); let n = st.screen().number;
    t.agent(|a| a.one(&mut st, el(3, step(Do::Tap, "", "")), Some(n))).unwrap(); assert_eq!((t.boss.seen.len(), t.posts()), (1, 1)); assert!(t.boss.seen[0].warnings.is_empty(), "it remembers between calls what was typed: {:?}", t.boss.seen[0]); assert!(t.plans.why.is_empty(), "no planner is used");
}
#[test] fn an_outside_agent_must_name_the_screen_it_saw() {
    let mut t = t("form", vec![]); let mut st = Session::default(); let (s, _) = t.agent(|a| a.look(&mut st, false)).unwrap();
    for n in [None, Some(s.number + 1), Some(0)] { assert!(t.agent(|a| a.one(&mut st, el(4, step(Do::Tap, "", "")), n)).unwrap_err().contains("look"), "{n:?}"); } assert!(t.app.0.borrow().acts.is_empty());
}
#[test] fn an_outside_agent_is_told_no_and_can_go_on() {
    let mut t = t("form", vec![]); t.boss.yes = false; let mut st = Session::default(); let (s, _) = t.agent(|a| a.look(&mut st, false)).unwrap(); let e = t.agent(|a| a.one(&mut st, el(3, step(Do::Tap, "", "")), Some(s.number))).unwrap_err(); assert!(e.contains("owner did not approve")); assert_eq!(t.posts(), 0);
    let n = st.screen().number; assert!(t.agent(|a| a.one(&mut st, el(4, step(Do::Tap, "", "")), Some(n))).is_ok());
}
#[test] fn an_app_that_shows_no_result_is_not_searched_forever() {
    let look = |t: &str| vec![step(Do::Check, t, "")]; let mut t = t("home", vec![post(), look("it was sent"), look("it is in the list"), vec![step(Do::Done, "", "done, but the app shows no confirmation")]]).fault("silent");
    let r = t.go(); assert!(matches!(r, Outcome::Done { confirmed: false, .. }), "{r:?} {:?}", t.plans.why); assert_eq!(t.posts(), 1); let told: Vec<bool> = t.plans.why.iter().map(|w| w.contains("shows no confirmation. Do not")).collect(); assert_eq!(told, [false, false, false, true], "{:?}", t.plans.why);
    // once it was told to say so, it is believed at once, also when it never said "done" before
    let mut first = post(); first.pop(); let mut t = self::t("home", vec![first, look("it was sent"), look("it is in the list"), vec![step(Do::Done, "", "done, but the app shows no confirmation")]]).fault("silent"); let r = t.go();
    assert!(matches!(&r, Outcome::Done { confirmed: false, summary } if summary.contains("no confirmation")), "its first answer counts: {r:?}");
}
#[test] fn an_outside_agent_cannot_repeat_an_approved_action() { let mut t = t("form", vec![]).fault("silent"); let mut st = Session::default(); t.app.0.borrow_mut().title = "x".into(); for k in 0..2 { let (s, _) = t.agent(|a| a.look(&mut st, false)).unwrap(); let r = t.agent(|a| a.one(&mut st, el(3, step(Do::Tap, "", "")), Some(s.number))); assert!(r.unwrap_err().contains(if k == 0 { "nothing visible changed" } else { "Already did this" })); } assert_eq!((t.posts(), t.boss.seen.len()), (1, 1)); }
#[test] fn other_apps_and_sign_ins_are_not_shown_outside() {
    let mut t = t("bank", vec![]); let mut st = Session::default(); let (s, shot) = t.agent(|a| a.look(&mut st, true)).unwrap(); assert!(s.elements.is_empty() && shot.is_none() && s.app == "bank");
    let mut t = self::t("login", vec![]); let mut st = Session::default(); let (s, _) = t.agent(|a| a.look(&mut st, true)).unwrap(); assert_eq!(t.boss.handed, 1); assert!(!s.elements.iter().any(|e| e.password));
}
#[test] fn an_old_point_is_not_tapped() { let mut t = t("form", vec![]); let mut st = Session::default(); let (s, _) = t.agent(|a| a.look(&mut st, true)).unwrap(); t.app.0.borrow_mut().title = "new".into(); assert!(t.agent(|a| a.one(&mut st, Step { x: Some(50.0), y: Some(210.0), ..step(Do::Tap, "", "") }, Some(s.number))).unwrap_err().contains("look")); assert!(t.app.0.borrow().acts.is_empty()); }
#[test] fn an_approval_that_comes_after_a_cancel_is_void() {
    let mut t = t("form", vec![]).fault("cancel"); let mut st = Session::default(); let (s, _) = t.agent(|a| a.look(&mut st, false)).unwrap(); assert_eq!(t.agent(|a| a.one(&mut st, el(3, step(Do::Tap, "", "")), Some(s.number))).unwrap_err(), "cancelled"); assert_eq!((t.posts(), t.boss.seen.len()), (0, 1));
    let mut t = self::t("form", vec![vec![step(Do::Tap, "Next", "")]]).quit(); assert!(stopped(&t.go(), "cancelled")); assert!(t.app.0.borrow().acts.is_empty());
}
#[test] fn only_real_steps_can_be_asked_for() { let mut t = t("form", vec![]); let mut st = Session::default(); t.agent(|a| a.look(&mut st, false)).unwrap(); for d in [Do::Listen, Do::Watch, Do::Send, Do::Pick, Do::Done, Do::GiveUp, Do::Ask, Do::Check] { assert!(t.agent(|a| a.one(&mut st, step(d, "x", "x"), None)).is_err()); } }
#[test] fn an_open_notification_shade_is_closed_without_leaving_the_form() {
    for all in [false, true] { let mut t = t("home", vec![post()]).fault("shade"); if all { t.rules.apps = vec!["*".into()]; } assert_eq!(t.go(), done(true)); assert_eq!(t.app.0.borrow().posts, [("Kopi".to_string(), "Halo".to_string())]);
    assert_eq!(t.app.0.borrow().acts.iter().filter(|a| matches!(a, Act::Open { .. })).count(), 1); assert_eq!(t.plans.why.len(), 1); }
}
#[test] fn lost_text_is_typed_again_before_the_owner_is_asked() {
    let mut t = t("home", vec![post()]).fault("emptied"); assert_eq!(t.go(), done(true)); assert_eq!(t.app.0.borrow().posts, [("Kopi".to_string(), "Halo".to_string())]);
    assert_eq!((t.boss.seen.len(), t.plans.why.len()), (1, 1)); assert!(t.boss.seen[0].warnings.is_empty(), "{:?}", t.boss.seen[0]);
}
#[test] fn the_planner_hears_that_the_screen_moved_by_itself() {
    let mut t = t("home", vec![post(), post()]).fault("moves"); t.go(); assert!(t.plans.why.iter().any(|w| w.contains("a person used the device")), "{:?}", t.plans.why);
}

fn desk(page: &str, plans: Vec<Vec<Step>>) -> T { let t = t(page, plans); t.app.0.borrow_mut().desk = true; t }
fn keys(k: &str) -> Step { Step { what: Do::Keys, keys: k.into(), ..Default::default() } }
#[test] fn a_desktop_posts_the_same_way() { let mut t = desk("home", vec![post()]); assert_eq!(t.go(), done(true)); assert_eq!(t.posts(), 1); assert_eq!(t.boss.seen.len(), 1); }
#[test] fn a_click_that_only_selects_is_not_taken_for_opening() {
    let tap = |k| vec![step(k, "Meeting", ""), step(Do::Done, "", "opened")]; let mut t = desk("rows", vec![tap(Do::Tap), tap(Do::Double)]); assert!(matches!(t.go(), Outcome::Done { .. }));
    assert!(t.plans.why.iter().any(|w| w.contains("only selected it") && w.contains("(this only selected it)")), "{:?}", t.plans.why); assert_eq!(t.app.0.borrow().acts, [Act::Tap { i: 1 }, Act::Double { i: 1 }]);
    let mut s = desk("rows", vec![]).app.0.borrow_mut().screen(); let mut after = s.clone(); after.elements[0].selected = true; assert!(only_selected(&s, &after, 1)); assert!(!only_selected(&s, &after, 2), "a button"); after.title = "Meeting".into(); assert!(!only_selected(&s, &after, 1)); s.elements.clear(); assert!(!only_selected(&s, &s, 1));
}
#[test] fn an_answer_given_in_another_window_of_the_desktop_still_counts() {
    let mut t = desk("home", vec![post()]).fault("elsewhere"); assert_eq!(t.go(), done(true)); assert_eq!((t.posts(), t.boss.seen.len()), (1, 1)); let a = t.app.0.borrow(); let n = a.acts.len(); assert!(matches!(a.acts[n - 2], Act::Open { .. }), "{:?}", a.acts); assert!(a.exact[n - 1]);
}
#[test] fn an_answer_given_elsewhere_does_not_count_for_a_changed_window() {
    let mut t = desk("home", vec![post()]).fault("elsewhere, moves"); t.go(); assert!(t.boss.seen.len() > 1 || t.posts() == 0); let mut t = self::t("home", vec![post()]).fault("elsewhere"); t.go(); assert_eq!(t.boss.seen.len(), 2, "a phone has no other window to answer in");
}
#[test] fn desktop_steps_become_desktop_actions() {
    let on = |d, target: &str| step(d, target, ""); let mut drag = on(Do::Drag, "Publish"); drag.to = "Next".into();
    let mut t = desk("form", vec![vec![on(Do::Double, "Next"), on(Do::Right, "Next"), on(Do::Hover, "Next"), keys("ctrl+a"), step(Do::Done, "", "posted")]]); t.go();
    assert_eq!(t.app.0.borrow().acts, [Act::Double { i: 4 }, Act::Right { i: 4 }, Act::Hover { i: 4 }, Act::Keys { keys: "ctrl+a".into() }]); assert!(t.boss.seen.is_empty());
    let mut t = desk("form", vec![vec![drag.clone()], vec![keys("alt+f4")]]); t.go(); assert_eq!(t.app.0.borrow().acts, [Act::Drag { i: 3, to: 4 }, Act::Keys { keys: "alt+f4".into() }], "each once, though nothing was seen to change");
    let asked: Vec<_> = t.boss.seen.iter().map(|a| a.action.clone()).collect(); assert!(asked.len() == 2 && asked[0].contains("drag") && asked[0].contains("Next") && asked[1] == "press alt+f4", "{asked:?}");
    drag.to = "Nowhere".into(); let mut t = desk("form", vec![vec![drag]]); t.go(); assert!(t.plans.why[1].contains("not clear where to drag"), "{:?}", t.plans.why); assert!(t.app.0.borrow().acts.is_empty());
}
#[test] fn each_kind_of_device_has_its_own_steps() {
    for (d, desktop) in [(Do::Long, true), (Do::Back, true), (Do::Home, true), (Do::Share, true), (Do::Double, false), (Do::Right, false), (Do::Hover, false), (Do::Keys, false)] {
        let s = Step { keys: "ctrl+a".into(), app: "app".into(), ..step(d, "Next", "x") }; let mut t = t("form", vec![vec![s]]); t.app.0.borrow_mut().desk = desktop; t.go(); assert!(t.plans.why[1].contains("There is no"), "{d:?} {:?}", t.plans.why); assert!(t.app.0.borrow().acts.is_empty(), "{d:?}");
    }
}
#[test] fn the_agent_waits_while_a_person_uses_the_desktop() {
    let mut t = desk("home", vec![post()]); t.app.0.borrow_mut().busy = 40; assert_eq!(t.go(), done(true)); assert_eq!(t.posts(), 1); assert_eq!(t.plans.why.len(), 1, "waiting costs no plan");
    assert_eq!(t.log.iter().filter(|l| !l["waiting"].is_null()).count(), 1, "said once"); let mut t = desk("home", vec![post()]).quit(); t.app.0.borrow_mut().busy = usize::MAX; assert!(stopped(&t.go(), ""));
}
#[test] fn an_app_that_is_not_allowed_shows_no_title_either() {
    let mut t = desk("bank", vec![]); let mut st = Session::default(); let (s, shot) = t.agent(|a| a.look(&mut st, true)).unwrap(); assert!(s.title.is_empty() && s.elements.is_empty() && shot.is_none(), "{s:?}");
    let mut t = desk("form", vec![]); let (s, _) = t.agent(|a| a.look(&mut st, true)).unwrap(); assert_eq!(s.title, "SECRET title");
}
#[test] fn typing_in_a_terminal_shows_the_whole_command() {
    let mut t = desk("form", vec![vec![step(Do::Type, "Title", "rm -r old"), step(Do::Done, "", "posted")]]); t.rules.commands.push("app".into()); t.go(); assert_eq!(t.boss.seen.len(), 1); assert!(t.boss.seen[0].texts[0].contains("rm -r old") && t.boss.seen[0].reasons[0].contains("runs commands"), "{:?}", t.boss.seen);
}
#[test] fn other_agents_may_drag_and_press_keys() {
    let mut t = desk("form", vec![]); let mut st = Session::default(); let n = t.agent(|a| a.look(&mut st, false)).unwrap().0.number; let one = |t: &mut T, st: &mut Session, s: Step| t.agent(|a| a.one(st, s, Some(n)));
    assert!(one(&mut t, &mut st, keys("write this")).unwrap_err().contains("shortcut")); assert!(one(&mut t, &mut st, Step { what: Do::Drag, element: Some(3), ..Default::default() }).unwrap_err().contains("to_element"));
    let mut p = Step { what: Do::Keys, keys: "Ctrl-A".into(), ..Default::default() }; assert!(one(&mut t, &mut st, p.clone()).unwrap().contains("ctrl+a")); p = Step { what: Do::Drag, element: Some(4), to_element: Some(1), ..Default::default() }; assert!(one(&mut t, &mut st, p).unwrap().contains("drag"));
    assert_eq!(t.app.0.borrow().acts, [Act::Keys { keys: "ctrl+a".into() }, Act::Drag { i: 4, to: 1 }]);
}

fn fan(mut t: T, theme: &str, scores: &[f64]) -> T { t.ears = Some(Fan { theme: theme.into(), scores: scores.iter().map(|s| Ok(*s)).collect(), asked: vec![] }); t }
fn hear(name: &str) -> Step { step(Do::Listen, name, "calm") }
#[test] fn it_listens_to_every_piece_and_then_takes_the_best() {
    let mut t = fan(t("form", vec![vec![hear("A"), hear("B"), hear("C"), step(Do::Tap, "Publish", "")], vec![step(Do::Done, "", "took B")]]), "", &[0.2, 0.9, 0.4]); t.go();
    assert_eq!(t.posts(), 0, "what the plan guessed after listening is not done"); assert_eq!(t.plans.why.len(), 2, "no plan between two pieces");
    let w = &t.plans.why[1]; assert!(w.contains("fits \"calm\": \"B\" 90%, \"C\" 40%, \"A\" 20%. Take \"B\"") && w.contains("listened to \"A\": it fits 20%, singing 10%"), "{w}"); assert_eq!(t.ears.unwrap().asked, ["calm"; 3]);
}
#[test] fn the_usual_theme_counts_when_the_goal_names_none() {
    let mut a = fan(t("form", vec![vec![step(Do::Listen, "A", "")], vec![step(Do::GiveUp, "", "x")]]), "quiet guitar", &[0.7]); a.go(); assert_eq!(a.ears.unwrap().asked, ["quiet guitar"]);
    let mut b = fan(t("form", vec![vec![step(Do::Listen, "A", " ")], vec![step(Do::GiveUp, "", "x")]]), "", &[]); b.go(); assert!(b.plans.why[1].contains("needs `text`"), "{:?}", b.plans.why);
}
#[test] fn the_music_that_the_goal_asked_for_is_remembered() {
    let mut t = fan(t("form", vec![vec![hear("A"), step(Do::Listen, "B", "")], vec![step(Do::GiveUp, "", "x")]]), "quiet guitar", &[0.7, 0.8]); t.go(); assert_eq!(t.ears.unwrap().asked, ["calm", "calm"]);
}
#[test] fn when_nothing_fits_it_listens_on_and_in_the_end_asks() {
    let some = |from: usize| (from..from + 5).map(|i| hear(&format!("S{i}"))).collect::<Vec<_>>();
    let mut t = fan(t("form", vec![some(0), some(5), vec![step(Do::GiveUp, "", "x")]]), "", &[0.1, 0.2, 0.3, 0.2, 0.1, 0.1, 0.5, 0.1, 0.1, 0.1]); t.go();
    assert!(t.plans.why[1].contains("Listen to others"), "{:?}", t.plans.why); assert!(t.plans.why[2].contains("Ask the owner whether to take \"S6\""), "{:?}", t.plans.why);
}
#[test] fn scores_for_other_music_are_forgotten() {
    let mut t = fan(t("form", vec![vec![hear("A")], vec![step(Do::Listen, "B", "loud")], vec![step(Do::GiveUp, "", "x")]]), "", &[0.9, 0.7]); t.go(); let w = t.plans.why[2].split(" | ").next().unwrap(); assert!(w.contains("\"B\" 70%") && !w.contains("\"A\""), "{w}");
}
#[test] fn silence_is_tried_twice_and_never_judged() {
    let mut a = fan(t("form", vec![vec![hear("A")], vec![step(Do::GiveUp, "", "x")]]), "", &[0.8]); a.app.0.borrow_mut().sounds = [Ok(0.0), Ok(0.3)].into(); a.go(); assert!(a.plans.why[1].contains("Take \"A\""), "{:?}", a.plans.why);
    let mut b = fan(t("form", vec![vec![hear("A"), hear("B")], vec![step(Do::GiveUp, "", "x")]]), "", &[]); b.app.0.borrow_mut().sounds = [Ok(0.0), Ok(0.001)].into(); b.go(); assert!(b.plans.why[1].contains("Nothing could be heard at \"A\""), "{:?}", b.plans.why); assert!(b.ears.unwrap().asked.is_empty());
}
#[test] fn an_app_that_stays_silent_is_not_listened_to_for_long() {
    let mut t1 = fan(t("form", vec![vec![hear("A")], vec![hear("B")], vec![hear("C")], vec![step(Do::GiveUp, "", "x")]]), "", &[]); t1.app.0.borrow_mut().sounds = [Ok(0.0), Ok(0.0), Ok(0.0), Ok(0.0)].into(); t1.go();
    assert!(!t1.plans.why[1].contains("does not let") && t1.plans.why[2].contains("does not let its sound be recorded") && t1.plans.why[3].contains("does not let"), "{:?}", t1.plans.why); assert!(t1.ears.unwrap().asked.is_empty(), "the third is not even tried, or it would be heard");
}
#[test] fn it_says_why_it_cannot_listen() {
    let two = || vec![vec![hear("A")], vec![step(Do::GiveUp, "", "x")]];
    let mut a = t("form", two()); a.go(); assert!(a.plans.why[1].contains("cannot listen here"));
    let mut b = fan(t("form", two()), "", &[]); b.app.0.borrow_mut().sounds = [Err(DeviceError::Refused { code: "no_sound".into(), why: "too old".into(), screen: None })].into(); b.go(); assert!(b.plans.why[1].contains("too old"));
    let mut c = fan(t("form", two()), "", &[]); c.app.0.borrow_mut().sounds = [Err(DeviceError::Lost("gone".into()))].into(); assert!(matches!(c.go(), Outcome::Stopped(w) if w.contains("lost the connection")));
    let mut d = fan(t("form", two()), "", &[]); d.ears.as_mut().unwrap().scores = [Err("down".to_string())].into(); d.go(); assert!(d.plans.why[1].contains("could not be judged: down"));
    let mut e = fan(t("bank", two()), "", &[]); e.go(); assert!(e.ears.unwrap().asked.is_empty(), "nothing is recorded in an app that is not allowed");
}
#[test] fn listening_costs_count_towards_the_limit() { let mut t = fan(t("form", vec![vec![hear("A"), hear("B")]]), "", &[0.1, 0.1]); t.rules.max_dollars = 0.0105; assert!(matches!(t.go(), Outcome::Stopped(w) if w.contains("spending limit"))); }
#[test] fn the_owner_sees_what_was_heard_before_it_is_posted() {
    let mut t = fan(t("form", vec![vec![hear("A")], vec![step(Do::Tap, "Publish", ""), step(Do::Check, "Kopi", ""), step(Do::Done, "", "posted")]]), "", &[0.9]); t.go();
    assert!(t.boss.seen[0].texts.contains(&"music heard for \"calm\": \"A\" 90%".to_string()), "{:?}", t.boss.seen); assert!(t.boss.seen[0].warnings.is_empty());
}
#[test] fn something_that_the_goal_still_needs_comes_before_the_final_step() {
    let share = || vec![step(Do::Tap, "Publish", ""), step(Do::Check, "Kopi", ""), step(Do::Done, "", "posted")]; let typed = || vec![open(), step(Do::Type, "Title", "Kopi")];
    let mut t1 = t("form", vec![[typed(), share()].concat(), [vec![step(Do::Type, "Body", "Halo")], share()].concat()]); t1.picks.as_mut().unwrap().early = [0.95, 0.1].into(); t1.go();
    assert_eq!(t1.app.0.borrow().posts, [("Kopi".to_string(), "Halo".to_string())]); assert_eq!(t1.boss.seen.len(), 1, "the owner is only asked once nothing is missing"); assert!(t1.plans.why[1].contains("still missing"), "{:?}", t1.plans.why);
    let asked = &t1.picks.as_ref().unwrap().held[0]; assert_eq!(asked["goal"], "post it"); assert!(asked["next step"].as_str().unwrap().contains("Publish") && asked["done"].to_string().contains("Kopi"), "{asked}");
    let mut t2 = t("form", vec![[typed(), share()].concat(), share()]); t2.picks.as_mut().unwrap().early = [0.95, 0.95].into(); t2.go(); assert_eq!(t2.posts(), 1, "held back once, then the owner decides");
}
#[test] fn typing_into_a_button_means_tapping_it_first() {
    let s = |edit| Screen { elements: vec![Element { i: 1, text: "Comment".into(), tap: true, edit, ..Default::default() }, Element { i: 2, text: "just text".into(), ..Default::default() }], ..Default::default() }; let by = |n| Step { what: Do::Type, element: Some(n), ..Default::default() };
    for (st, edit, yes) in [(step(Do::Type, "the Comment button", ""), false, true), (step(Do::Type, "the comment box", ""), false, false), (step(Do::Type, "the Comment button", ""), true, false), (by(1), false, true), (by(1), true, false), (by(2), false, false), (by(9), false, false)] { assert_eq!(brings_up_a_box(&st, &s(edit)), yes, "{st:?} {edit}"); }
}
#[test] fn the_owner_is_told_which_of_their_photos_is_posted() {
    let mut t = t("form", vec![]); let mut st = Session { goal: "post it".into(), ..Default::default() }; st.picked.push(("cup".into(), "IMG_1.jpg, photo of 2026-12-20 14:03, shows a cup".into())); t.agent(|a| a.look(&mut st, false)).unwrap();
    let at = Step { element: Some(st.screen.elements.iter().find(|e| e.name() == "Publish").unwrap().i), ..step(Do::Tap, "Publish", "") }; let n = Some(st.screen.number); let _ = t.agent(|a| a.one(&mut st, at, n)); assert_eq!(t.boss.seen.len(), 1); assert!(t.boss.seen[0].texts.contains(&"taken from your folders: IMG_1.jpg, photo of 2026-12-20 14:03, shows a cup".to_string()), "{:?}", t.boss.seen);
}
