//! The loop: plan, pick, check the rules, act, look again.
use crate::{config::{Rules, SHADE}, ears::Ears, models::*, owner::*, device::*, rules::{self, Verdict}, screen::*};
use serde_json::json;
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome { /** `confirmed`: the result was seen on screen after the last approved action. */ Done { summary: String, confirmed: bool }, Stopped(String) }
pub struct Agent<'a> { pub rules: &'a Rules, pub device: &'a mut dyn Device, pub planner: &'a mut dyn Planner, pub decider: Option<&'a mut dyn Decider>, pub ears: Option<&'a mut dyn Ears>, pub owner: &'a mut dyn Owner, pub log: &'a mut dyn FnMut(serde_json::Value), /** Between tries of a check. */ pub pause: std::time::Duration }

/// What a step led to.
#[allow(clippy::large_enum_variant)] // there is only ever one of them
enum Next { /** Go on; the note joins the history. */ On(String), /** Try the same step again on the screen as it is now. */ Again(Step), Replan(String), End(Outcome), /** This button closes a pop-up that is in the way. Only from `target`; `step` deals with it. */ Close(usize), /** What the step is about is not on this screen, and why we think so. The same. */ Missing(String) }
#[derive(Default)]
/// What is remembered between steps.
pub struct Session {
    done: Vec<String>, screen: Screen, shot_size: Option<[i32; 2]>,
    /// Which box was typed into, and what. Cleared after an approved action.
    typed: Vec<(String, String)>,
    /// The same for texts that a box did not seem to keep. Something in front, such as a tip, can hide that it did.
    unsure: Vec<(String, String)>,
    /// Approved actions that were carried out. None of them ever runs twice.
    once: HashSet<String>,
    /// Those of `once` that share, send or change nothing. After the app had to be opened again they may be asked for again.
    light: HashSet<String>,
    /// Harmless approved actions that a broken connection may have swallowed; the owner may allow them again.
    maybe: HashSet<String>,
    waved: HashSet<String>, looked: HashSet<(u64, String)>, handed: usize, retries: usize,
    /// Something was seen to be true since the last approved action.
    checked: bool,
    doubted: bool,
    /// The screen changed between two steps without the agent doing anything.
    moved: bool,
    /// The goal, and the final steps that were already held back once because something seemed to be missing.
    goal: String, early: HashSet<String>,
    /// What the watched posts hold.
    posts: Vec<serde_json::Value>,
    /// What was picked from the owner's folders: what was asked for, and what it is.
    picked: Vec<(String, String)>,
    /// Which of them went where.
    sent: HashSet<String>,
    /// The music that was asked for, and how well each piece fits it.
    theme: String, heard: Vec<(String, f64)>,
    /// Pieces at which nothing could be heard, one entry for each try since something was heard.
    silent: Vec<String>,
    /// The plan has more pieces to listen to.
    more: bool,
    /// How often lost text was typed again.
    retyped: usize,
    /// Approved actions whose result was not seen yet.
    open: Vec<String>,
    /// How often such a result was looked for in vain.
    unseen: usize,
    /// The allowed app that was last on screen, and how often it had to be brought back.
    mine: String, back: usize,
    /// Actions that changed nothing, with the screen they were done on.
    still: HashMap<(String, u64), usize>,
    /// The planner was just asked to judge the screen itself.
    judging: bool,
    /// The screen that the present plan was made on.
    planned: u64,
    /// The last thing done was a scroll this way, how often it went on by itself since then, and whether the plan had asked for it.
    seek: Option<(Act, usize, bool)>,
    /// How often a scroll was repeated because what the plan scrolls for does not show yet.
    hunt: Option<usize>,
    /// The screen spoke against the answer once already.
    denied: bool,
    /// Where the list is that moved when something was scrolled last.
    scroller: Option<[i32; 4]>,
    /// What `read` steps collected, the newest last.
    read: Vec<String>,
    /// The last thing that was tapped, so a text can be told to belong to it.
    tapped: String,
    misquoted: bool,
    /// Our own agent decides the steps, not one from outside. Only then the next three count.
    own: bool,
    /// How often something was done on the same screen, although the screen changed each time.
    trail: HashMap<(String, String), usize>,
    /// It wanted to give up and was told to try another way.
    argued: bool,
    /// The owner answered a question; that can be a reason to give up.
    asked: bool,
}
type Res<T> = Result<T, String>;

const AGAINST: &str = "`answer` was written before the result was seen. `screen` holds the texts that are on the screen now, from top to bottom. Does `screen` show that `answer` is not true, for example because something that should be gone, moved or changed is still there as it was?";
const KNOWN: &str = "`goal` is what the owner asked for. Does it only ask to find something out or to open something, does `answer` answer all of it, and does `screen`, which holds texts from the screen, really say everything that `answer` says?";
const FIRST: &str = "`read` holds the texts of a screen, from top to bottom, collected while scrolling down. The first item in it is the one that was opened; other items may follow, each starting with its author's name again. `answer` quotes a text. Is that text from the first item, and not from a later one?";
const POSTS: &str = "`goal` is what the owner asked for, `posts` are all posts that were watched for it, and `answer` is what the owner will be told. Does `answer` tell what `goal` wants to know, and does nothing in `answer` contradict `posts`?";
const TOLD: &str = "`goal` is what the owner asked for. Does `goal` only ask to look at posts and tell something about them, and does `answer` tell all of it?";
const SENT: &str = "`goal` is what the owner asked for, and `sent` is what was sent on so far. Does `goal` only ask to look at posts, to tell something about them, and to send some of them on, and is all of that done by `answer` and `sent`?";
const WHOLE: &str = "`read` holds the texts of a screen, from top to bottom, collected while scrolling down. Is the text that `answer` quotes complete, so that nothing is missing at its end compared with the same text in `read`?";
const PERMISSION: &str = "If the goal can be reached without it, tap the button that refuses. Only if not, tap the one that allows the least. Then go on with the goal.";
const JUDGE: &str = "Only if the screen shows that the owner's whole goal is reached, answer with `done` alone. Otherwise plan everything that is still missing, without another check of the same thing.";
/// The one element whose text, label or hint appears in the words of the target. None when there is no such element, or more than one.
fn by_name(target: &str, s: &Screen, from: &[usize]) -> Option<usize> {
    let t = rules::words(target); let mut hits = s.elements.iter().filter(|e| from.contains(&e.i) && [&e.text, &e.label, &e.hint].into_iter().any(|n| rules::position(&t, n).is_some()));
    let one = hits.next()?.i; hits.next().is_none().then_some(one)
}
/// The edge of a row that is still scrolled away: thin, at the end of its list, and its name cannot be read yet. Nobody can tell which row it is.
fn cut_off(e: &Element, s: &Screen) -> bool {
    let a = e.area; !e.edit && e.name().is_empty() && (a[3] - a[1]) * 8 < a[2] - a[0] && s.elements.iter().any(|l| l.scroll && l.i != e.i && l.area[0] <= a[0] && l.area[2] >= a[2] && (l.area[1] == a[1] || l.area[3] == a[3]))
}
/// How often a scroll goes on by itself to find something.
const SEEK: usize = 12;
/// The same when the plan had not asked for any scrolling.
const PEEK: usize = 6;
/// A row of a list that says what is looked for, not a small button that every post may have.
fn row(a: &Act, s: &Screen, target: &str) -> bool {
    let (Act::Tap { i } | Act::Long { i } | Act::Double { i } | Act::Right { i } | Act::Hover { i }) = a else { return false }; let Some(e) = s.get(*i) else { return false };
    let wide = s.elements.iter().filter(|l| l.scroll && l.i != *i && l.area[0] <= e.area[0] && l.area[2] >= e.area[2]).map(|l| l.area[2] - l.area[0]).min().unwrap_or(s.size[0]);
    let (t, n) = (plain(target), plain(e.name())); (e.area[2] - e.area[0]) * 2 >= wide && n.chars().count() > 2 && (t.contains(&n) || n.starts_with(&t))
}
/// A button that shows the rest of a text. Written small, because "More" with a capital is usually a menu.
fn is_more(name: &str) -> bool { matches!(name.trim_start_matches(['.', '…', ' ']), "more" | "see more" | "See more" | "read more" | "Read more" | "show more" | "Show more" | "selengkapnya" | "lihat selengkapnya" | "Lihat selengkapnya" | "baca selengkapnya" | "Baca selengkapnya" | "lainnya") }
/// Only letters and digits, so line breaks, emoji and punctuation make no difference.
fn plain(s: &str) -> String { s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect() }
/// A step to type into what is not a text box but a button.
fn brings_up_a_box(step: &Step, s: &Screen) -> bool {
    match step.element { Some(i) => s.get(i).is_some_and(|e| !e.edit && e.tap), None => !s.elements.iter().any(|e| e.edit) && ["button", "icon", "tombol", "ikon"].iter().any(|w| step.target.to_lowercase().contains(w)) }
}
/// Texts between quotation marks that are long enough to be a quote. A quote may hold quotation marks itself.
fn quotes(s: &str) -> Vec<String> {
    // round marks inside straight ones belong to the text
    let s = if s.matches('"').count() >= 2 { s.to_string() } else { s.replace(['“', '”', '„'], "\"") }; let parts: Vec<&str> = s.split('"').collect(); if parts.len() < 3 { return vec![]; }
    let long = |q: &str| plain(q).chars().count() >= 12; let each: Vec<String> = parts.iter().skip(1).step_by(2).filter(|q| long(q)).map(|q| q.to_string()).collect();
    // an odd number of marks inside, or none that make sense: take all from the first to the last
    if each.is_empty() { let all = parts[1..parts.len() - 1].join(" "); if long(&all) { vec![all] } else { vec![] } } else { each }
}
/// Whether a click on something in a list did no more than select it.
fn only_selected(before: &Screen, after: &Screen, i: usize) -> bool {
    let plain = |s: &Screen| { let mut s = s.clone(); s.number = 0; for e in &mut s.elements { e.selected = false; e.focused = false; } s };
    before.get(i).is_some_and(|e| matches!(e.kind.as_str(), "ListItem" | "TreeItem" | "TableRow" | "TableCell")) && plain(before) == plain(after)
}
/// Steps with a target on the screen.
const EARLY: &str = "Does `goal` ask for something that belongs to it before `next step`, and that is missing in `done` and on `screen`? What can only come after the step, such as checking the result, does not count.";
/// Softer than this, 0 to 1, is silence.
const SILENT: f64 = 0.002;
/// After so many pieces the owner decides.
const PIECES: usize = 10;
const MUTE: &str = "This app does not let its sound be recorded. Do not listen again and do not choose by the names. If the owner has not said yet which piece to take, ask them, with the names on this screen; then do what they say.";
impl Session { /** Two pieces were silent, or one three times. */ fn mute(&self) -> bool { self.silent.len() > 2 || self.silent.iter().any(|n| *n != self.silent[0]) } /** What was heard, the best first. */ fn ranking(&self) -> String { self.heard.iter().map(|(n, p)| format!("\"{n}\" {:.0}%", p * 100.0)).collect::<Vec<_>>().join(", ") } }
fn aimed(d: Do) -> bool { matches!(d, Do::Tap | Do::Long | Do::Double | Do::Right | Do::Hover | Do::Drag | Do::Type) }
fn lost(e: DeviceError) -> String { match e { DeviceError::Refused { why, .. } => format!("the device refused: {why}"), DeviceError::Lost(w) => format!("lost the connection: {w}") } }
fn short(s: &str) -> String { let mut o: String = s.chars().take(80).collect(); if o.len() < s.len() { o.push('…'); } o }
/// Seconds between tries when the planning model cannot be reached. Each of them is several tries itself.
const PLANNER_WAITS: [u64; 4] = [10, 20, 40, 60];
/// Whether this trouble with the model may be over in a minute. A wrong key or address stays wrong.
fn passes(e: &str) -> bool { e.starts_with("the planning model gave no usable plan") || (e.starts_with("planning model: ") && !["environment variable", "must start with https", "unclosed {"].iter().any(|w| e.contains(w)) && (!e.contains("the server answered 4") || e.contains("answered 408") || e.contains("answered 429"))) }
const MOVED: &str = "\nNOTE: the screen changed without a step of yours: the app did it, or a person used the device, for example opened a notification or another window. Something done before may be undone, such as a form that was closed or a text that is gone. Trust only what is on the screen, leave what does not belong to the goal, and plan again whatever is missing.";
/// Which text box this is, whatever it holds. Empty when it has no lasting name.
fn box_name(e: &Element) -> String { [&e.hint, &e.label, &e.id].into_iter().filter(|s| !s.is_empty()).map(|s| s.as_str()).collect::<Vec<_>>().join(" / ") }

impl Session {
    pub fn screen(&self) -> &Screen { &self.screen }
    /// After a new connection, or when someone else used the device: screen numbers mean nothing any more. What was approved is still remembered.
    pub fn forget_screen(&mut self) { self.screen = Screen::default(); self.shot_size = None; self.waved.clear(); self.looked.clear(); self.typed.clear(); self.unsure.clear(); }
}

impl Agent<'_> {
    /// For an outside agent: what is on screen. Blocks while the owner has to act.
    pub fn look(&mut self, st: &mut Session, picture: bool) -> Res<(Screen, Option<Shot>)> {
        st.handed = 0;
        loop {
            self.go_on()?; st.screen = self.device.wait(3000).map_err(lost)?; if self.guard(st)? { continue; }
            let shot = if picture { let s = self.see(st)?; if self.guard(st)? { continue; } s } else { None };
            let hidden = self.private(&st.screen); let shot = shot.filter(|_| !hidden); st.shot_size = shot.as_ref().map(|s| s.size);
            return Ok((if hidden { st.screen.hidden() } else { st.screen.clone() }, shot));
        }
    }
    /// For an outside agent: do one step, seen on screen `number`, under the same rules.
    pub fn one(&mut self, st: &mut Session, mut step: Step, number: Option<u64>) -> Res<String> {
        const LOOK: &str = "Use `look` to see the screen as it is now.";
        if matches!(step.what, Do::Done | Do::GiveUp | Do::Ask | Do::Check | Do::Read | Do::Listen | Do::Watch | Do::Send | Do::Pick) { return Err("that is not something to do on the device".into()); }
        self.go_on()?; st.handed = 0; let aimed = aimed(step.what); if step.what == Do::Keys { step.keys = rules::shortcut(&step.keys).ok_or("`keys` needs a shortcut such as ctrl+s; use `type` for text")?; }
        if step.what == Do::Drag && step.to.is_empty() && step.to_element.is_none() { return Err("`drag` needs `to_element`".into()); }
        if st.screen.number == 0 && !aimed && step.element.is_none() { st.screen = self.device.wait(3000).map_err(lost)?; }
        else if number != Some(st.screen.number) && (aimed || number.is_some() || step.element.is_some()) { return Err(format!("That is not the newest screen. {LOOK}")); }
        if self.guard(st)? { return Err(format!("The owner dealt with something on the device first; this step was not done. {LOOK}")); }
        if aimed && step.element.is_none() && (step.what != Do::Tap || step.x.is_none() || step.y.is_none() || st.shot_size.is_none()) { return Err(format!("Give the element's number, or for a tap a point in the newest picture. {LOOK}")); }
        if let Some(i) = step.element { match st.screen.get(i) { None => return Err(format!("There is no element {i} on this screen. {LOOK}")), Some(e) => if step.target.is_empty() { step.target = e.name().into(); } } }
        self.note(json!({"outside": step})); let keep = st.open.len().saturating_sub(3); st.open.drain(..keep); // a session can be long; the owner needs the latest
        let mut first = true;
        for _ in 0..5 {
            self.go_on()?; let next = self.step("(another agent decides the steps)", step, first, st)?; first = false;
            match next {
                Next::On(n) => { let n = if n.is_empty() { "waited".into() } else { n }; self.note(json!({"did": n})); return Ok(n); }
                Next::Again(s) => step = s,
                Next::Replan(w) => { self.note(json!({"not_done": w})); return Err(format!("{w} {LOOK}")); }
                Next::End(_) => break,
                Next::Close(_) | Next::Missing(_) => unreachable!("step() deals with it"),
            }
        }
        Err(format!("The screen kept changing. {LOOK}"))
    }
    /// Waits while paused. An error when the task was cancelled.
    fn go_on(&mut self) -> Res<()> { self.owner.pause_point(self.device).map_err(|e| format!("lost the connection while paused: {e}"))?; if self.owner.stopped() { Err("cancelled".into()) } else { Ok(()) } }

    /// Work on the goal until it is done or something says stop.
    pub fn run(&mut self, goal: &str) -> Outcome {
        let mut n = json!({"goal": goal}); if let Some(v) = option_env!("PLAN6_VERSION") { n["version"] = json!(v); } self.note(n);
        let o = self.work(goal).unwrap_or_else(Outcome::Stopped);
        self.note(match &o { Outcome::Done { summary, confirmed } => json!({"done": summary, "confirmed": confirmed}), Outcome::Stopped(w) => json!({"stopped": w}) }); o
    }
    fn note(&mut self, v: serde_json::Value) { (self.log)(v) }

    fn work(&mut self, goal: &str) -> Res<Outcome> {
        let mut st = Session { screen: self.device.wait(3000).map_err(lost)?, own: true, goal: goal.into(), ..Default::default() };
        let apps = if self.rules.everything() { self.device.apps().map_err(lost)? } else { self.rules.apps.clone() };
        let mut plan: VecDeque<Step> = VecDeque::new(); let mut why = "This is the start.".to_string();
        let (mut plans, mut steps, mut refused, mut first) = (0, 0, 0, false); let mut expected = false; // the planner saw the permission window
        let mut stuck: HashMap<(String, String, String), usize> = HashMap::new(); let mut asked_help = false; let mut rescued = false;
        loop {
            self.go_on()?;
            if self.guard(&mut st)? { continue; }
            if self.rules.system(&st.screen.app) {
                if let Some(e) = rules::refuse_now(self.rules, &st.screen, goal).filter(|_| refused < 5) {
                    refused += 1;
                    match self.act(Act::Tap { i: e.i }, Step { what: Do::Tap, target: e.name().into(), ..Default::default() }, &mut st)? { Next::On(n) => { let n = format!("refused notifications: {n}"); self.note(json!({"did": n})); st.done.push(n); continue; } Next::Replan(w) => { why = w; plan.clear(); } _ => continue }
                } else if !plan.is_empty() && !expected { why = format!("{} asks for a permission in the middle of the plan. {PERMISSION}", { let s = st.screen.kind.system(); s[..1].to_uppercase() + &s[1..] }); self.note(json!({"replan": why})); plan.clear(); }
            }
            if self.rules.allows(&st.screen.app) { st.mine = st.screen.app.clone(); }
            if !plan.is_empty() && self.return_to_app(plan[0].what, &mut st)? { continue; }
            let spent = self.planner.spent() + self.decider.as_ref().map_or(0.0, |d| d.spent()) + self.ears.as_ref().map_or(0.0, |e| e.spent());
            if spent >= self.rules.max_dollars { return Err(format!("the spending limit is reached (${spent:.3})")); }
            if plan.is_empty() {
                if plans == self.rules.max_plans { return Err(format!("it needed more than {plans} plans; last reason: {why}")); }
                let shot = self.see(&mut st)?; if self.guard(&mut st)? { continue; }
                if std::mem::take(&mut st.moved) { why += MOVED; }
                if !st.open.is_empty() { why += &format!("\nIMPORTANT: this was already done and may well have worked: {}. Never do it again; an error message does not prove that it failed. If the result is not visible here, leave this screen (close messages, go back) and look where it would appear, such as the feed, a list or the owner's own profile. If it is truly not there, use the app's own retry button if it shows one, otherwise `give_up`.", st.open.join("; ")); }
                let n = stuck.entry((why.clone(), st.screen.app.clone(), st.screen.lines())).or_insert(0); *n += 1;
                if *n == 3 { // the same trouble on the same screen: thinking again will not help
                    if !std::mem::replace(&mut rescued, true) { let n = self.rescue(&mut st)?; stuck.clear(); why = format!("This did not work three times: {why}\nSo {n}. Look at the screen and take another way than before: another element, a menu, a shortcut, the search, or another order of steps."); continue; }
                    if asked_help { return Err(format!("the agent is stuck: {why}")); }
                    asked_help = true; let ask = format!("the agent is stuck and needs help on the {}: {}", st.screen.kind.word(), short(&why)); self.hand_over(&mut st, &ask)?; stuck.clear(); why = format!("The owner helped on the {}. Look at the screen again.", st.screen.kind.word()); continue;
                }
                plans += 1; let hidden = self.private(&st.screen); expected = self.rules.system(&st.screen.app); st.planned = st.screen.number;
                let screen = if hidden { st.screen.hidden() } else { st.screen.clone() };
                let shot = if hidden { None } else { shot }; st.shot_size = shot.as_ref().map(|s| s.size);
                let places: Vec<(String, String)> = self.rules.send.iter().map(|(n, p)| (n.clone(), p.about.clone())).collect();
                let read = st.read.concat(); let mut waits = PLANNER_WAITS.iter();
                plan = loop {
                    match self.planner.plan(&Situation { goal, apps: &apps, done: &st.done, why: &why, screen: &screen, shot: shot.as_ref(), read: &read, music: self.ears.as_ref().map(|e| e.theme()), places: &places, store: self.rules.store.is_some() }) {
                        // Later steps lose their numbers, which are for this screen only. Keep what they stood for.
                        Ok(mut p) => { if !hidden { for s in p.iter_mut().skip(1).filter(|s| s.target.trim().is_empty()) { if let Some(e) = s.element.and_then(|i| st.screen.get(i)) { s.target = e.name().into(); } } } break p.into() }
                        Err(e) => { let Some(w) = waits.next().filter(|_| passes(&e)) else { return Err(e) }; self.note(json!({"waiting": format!("{e}; trying again in {w} s")})); for _ in 0..*w { self.go_on()?; std::thread::sleep(self.pause); } }
                    }
                };
                self.note(json!({"plan": plan, "why": why})); first = true; st.seek = None; st.hunt = None; st.judging = why.contains(JUDGE); why = "The steps of the last plan were carried out, but it did not end with `done`. Plan everything that is still missing.".into();
                if plan.is_empty() { why = "The last plan had no steps.".into(); continue; }
            }
            steps += 1; if steps > self.rules.max_steps { return Err(format!("it took more than {} steps", self.rules.max_steps)); }
            let mut step = plan.pop_front().unwrap();
            // "Type into the Comment button" means: tap it, then type into the box that comes up.
            if step.what == Do::Type && brings_up_a_box(&step, &st.screen) { let tap = Step { what: Do::Tap, text: String::new(), ..step.clone() }; plan.push_front(Step { element: None, target: "the text box that came up".into(), ..step }); step = tap; }
            let text = format!("{:?}", step.what); st.more = plan.iter().any(|s| s.what == Do::Listen);
            let next = self.step(goal, step, first, &mut st)?; if first { first = false; st.judging = false; }
            match next {
                Next::On(n) => { st.retries = 0; if !n.is_empty() { self.note(json!({"did": n})); st.done.push(n); } }
                Next::Again(s) => { st.retries += 1; if st.retries > 4 { plan.clear(); st.retries = 0; why = format!("The screen kept changing during the step {text}."); } else { plan.push_front(s); } }
                Next::Replan(w) => { self.note(json!({"replan": w})); why = w; plan.clear(); st.retries = 0; }
                Next::End(o) => return Ok(o),
                Next::Close(_) | Next::Missing(_) => unreachable!("step() deals with it"),
            }
        }
    }

    /// The app froze, crashed, or another app came to the front: wait or go back. True when something was done, so look again.
    fn return_to_app(&mut self, next: Do, st: &mut Session) -> Res<bool> {
        if st.mine.is_empty() || !(aimed(next) || matches!(next, Do::Scroll | Do::Enter | Do::Keys | Do::Wait | Do::Check)) || !self.private(&st.screen) { return Ok(false); }
        let end = std::time::Instant::now() + self.pause * if st.screen.kind.desktop() { 5 } else { 25 }; // a frozen app shows nothing at all; Android closes it after a while. On a desktop its window may just be gone
        loop {
            st.screen = self.device.wait(1500).map_err(lost)?; if !self.private(&st.screen) { return Ok(true); }
            if !st.screen.app.is_empty() || std::time::Instant::now() >= end { break; }
            self.go_on()?; std::thread::sleep(self.pause);
        }
        if st.back == 5 { return Ok(false); } // the planner may know better
        for k in std::mem::take(&mut st.light) { st.once.remove(&k); }
        st.back += 1; st.moved = true; let shade = st.screen.app == SHADE;
        let n = if shade { "Android's notifications or quick settings were open over the app, so they were closed".into() } else { format!("{} was on screen instead of {} (it closed, crashed or was left), so it was opened again; it may have started from its first screen", if st.screen.app.is_empty() { "nothing" } else { &st.screen.app }, st.mine) };
        self.note(json!({"back_to_app": n})); st.done.push(n); let app = st.mine.clone();
        match self.press(&if shade { Act::Key { key: "back".into() } } else { Act::Open { app } }, st.screen.number, false)? { Ok(a) => st.screen = a.screen, Err(DeviceError::Refused { screen, .. }) => if let Some(s) = screen { st.screen = *s; }, Err(DeviceError::Lost(_)) => st.screen = self.device.wait(3000).map_err(lost)? }
        Ok(true)
    }

    /// The same trouble again and again: leave whatever is open there and start from the app's window. Says what was done.
    fn rescue(&mut self, st: &mut Session) -> Res<String> {
        let mut did = vec![]; st.trail.clear(); st.still.clear(); st.looked.clear(); st.moved = false;
        let app = if st.mine.is_empty() && self.rules.apps.len() == 1 && !self.rules.everything() { self.rules.apps[0].clone() } else { st.mine.clone() };
        let out = if st.screen.kind.desktop() { Act::Keys { keys: "escape".into() } } else { Act::Key { key: "back".into() } };
        for (act, n) in [(out, if st.screen.kind.desktop() { "escape was pressed" } else { "`back` was pressed" }.to_string()), (Act::Open { app: app.clone() }, format!("{app} was opened again"))] {
            if matches!(&act, Act::Open { .. }) { if app.is_empty() { continue; } } else if self.private(&st.screen) || rules::judge(self.rules, &st.screen, &act, None, false) != Verdict::Go { continue; }
            match self.press(&act, st.screen.number, false)? { Ok(a) => { st.screen = a.screen; did.push(n); } Err(DeviceError::Refused { screen, .. }) => if let Some(s) = screen { st.screen = *s; }, Err(DeviceError::Lost(_)) => st.screen = self.device.wait(3000).map_err(lost)? }
        }
        let n = if did.is_empty() { "the agent waited".into() } else { did.join(" and ") }; self.note(json!({"rescue": n})); st.done.push(format!("(to get out of trouble) {n}")); st.screen = self.device.wait(3000).map_err(lost)?; Ok(n)
    }

    /// Screens of other apps are not shown to any model.
    fn private(&self, s: &Screen) -> bool { !self.rules.allows(&s.app) && !self.rules.system(&s.app) }
    /// Look again, with a picture when the app allows one.
    fn see(&mut self, st: &mut Session) -> Res<Option<Shot>> {
        let (s, shot) = match self.device.look(true) { Err(DeviceError::Refused { .. }) => self.device.look(false).map_err(lost)?, r => r.map_err(lost)? };
        st.screen = s; Ok(shot)
    }
    /// Give the device to the owner when only they may act. True when that happened, so look again.
    fn guard(&mut self, st: &mut Session) -> Res<bool> {
        let Some(w) = rules::owner_only(self.rules, &st.screen) else { return Ok(false) };
        let key = format!("{w} {}", st.screen.number);
        if st.waved.contains(&key) && !st.screen.locked && !st.screen.elements.iter().any(|e| e.password) { return Ok(false); }
        self.hand_over(st, &w)?; Ok(true)
    }
    fn hand_over(&mut self, st: &mut Session, why: &str) -> Res<()> {
        st.handed += 1; if st.handed > 4 { return Err(format!("the owner is needed: {why}")); }
        self.note(json!({"owner_needed": why}));
        let ok = self.owner.hand_over(why, self.device).map_err(|e| format!("lost the connection during the takeover: {e}"))?;
        if !ok { return Err(format!("the owner did not take over: {why}")); }
        st.waved.insert(format!("{why} {}", st.screen.number)); st.screen = self.device.wait(3000).map_err(lost)?; Ok(())
    }

    fn step(&mut self, goal: &str, mut step: Step, first: bool, st: &mut Session) -> Res<Next> {
        if !first { step.element = None; step.x = None; step.y = None; } // that was about an earlier screen
        let app = if step.app.is_empty() && self.rules.apps.len() == 1 { self.rules.apps[0].clone() } else { self.rules.apps.iter().find(|a| a.eq_ignore_ascii_case(&step.app)).unwrap_or(&step.app).clone() };
        let key = |k: &str| Act::Key { key: k.into() };
        let was = step.clone(); let desk = st.screen.kind.desktop();
        if let (true, Do::Long | Do::Back | Do::Home | Do::Share) | (false, Do::Double | Do::Right | Do::Hover | Do::Drag | Do::Keys) = (desk, step.what) { return Ok(Next::Replan(format!("There is no `{}` on a {}.", serde_json::to_value(step.what).unwrap().as_str().unwrap(), st.screen.kind.word()))); }
        if let (Do::Scroll, false, None, true) = (step.what, step.target.is_empty(), st.hunt, st.own) { if self.shows(&step.target, st)? == Some(false) { st.hunt = Some(0); } }
        let (act, hint) = match step.what {
            Do::Done => {
                // An answer with a number in it has to come from the screen, not from a plan made before the screen was seen.
                let digits = |t: &str| -> HashSet<String> { t.split(|c: char| !c.is_ascii_digit()).filter(|x| !x.is_empty()).map(String::from).collect() }; let mut known = digits(goal); for (_, t) in &st.typed { known.extend(digits(t)); }
                if !first && st.planned != st.screen.number && !digits(&step.text).is_subset(&known) { return Ok(Next::Replan(format!("The answer was written before this screen was seen, so it was a guess and is not used.\n{JUDGE}"))); }
                if first && st.judging { st.checked = true; }
                if self.denies(&step.text, st)? { st.checked = false;
                    if st.denied { return Ok(Next::End(Outcome::Done { summary: step.text, confirmed: false })); }
                    st.denied = true; return Ok(Next::Replan(format!("You said \"{}\", but this screen seems to show that it is not true. Look at the list and the picture. If it did not work, say so with `give_up`, or reach the goal in another way.", step.text))); }
                if let Some(next) = self.answer(goal, &step.text, st)? { return Ok(next); }
                if !st.checked && !st.doubted { st.doubted = true; return Ok(Next::Replan(format!("You said it is done (\"{}\"), but nothing has shown that yet.\n{JUDGE}", step.text))); }
                return Ok(Next::End(Outcome::Done { summary: step.text, confirmed: st.checked })); }
            Do::GiveUp if st.own && !st.argued && !st.asked => { st.argued = true; return Ok(Next::Replan(format!("You want to give up: \"{}\". Think again first, because you control the whole {}. What would a person try now? Close what is in the way, go back, open the app again, use a menu, a shortcut or the search, scroll, or wait. Plan another way. Give up again only if no way is left, or if only the owner can or may do it.", step.text, st.screen.kind.word()))); }
            Do::GiveUp => return Err(format!("the agent gave up: {}", if step.text.is_empty() { "no reason given" } else { &step.text })),
            Do::Wait => { st.screen = self.device.wait(3000).map_err(lost)?; return Ok(Next::On(String::new())); }
            Do::Ask => { let q = if step.text.is_empty() { &step.target } else { &step.text }; let Some(a) = self.owner.ask(q) else { return Err(format!("the owner did not answer: {q}")) };
                st.asked = true; st.done.push(format!("asked the owner \"{q}\"; answer: \"{a}\"")); return Ok(Next::Replan("The owner answered a question.".into())); }
            Do::Check => return self.check(step, st),
            Do::Read => return self.read(step, st),
            Do::Listen => return self.listen(step, st),
            Do::Watch => return self.watch(step, st),
            Do::Send => return self.send(step, st),
            Do::Pick => return self.pick(step, st),
            Do::Open => (Act::Open { app }, None), Do::Link => (Act::Link { app, url: step.url.clone() }, None), Do::Share => (Act::Share { app, text: step.text.clone() }, None),
            Do::Back => (key("back"), None), Do::Home => (key("home"), None), Do::Enter => (key("enter"), None),
            Do::Keys => (if step.keys == "enter" { key("enter") } else { Act::Keys { keys: step.keys.clone() } }, None),
            Do::Scroll => (Act::Scroll { i: step.element, dir: if step.direction.is_empty() { "down".into() } else { step.direction.clone() } }, None),
            Do::Tap | Do::Long | Do::Double | Do::Right | Do::Hover | Do::Drag | Do::Type => {
                if self.private(&st.screen) { return Ok(Next::Replan(format!("{} is on screen and is not an allowed app. Open an allowed app first.", st.screen.app))); }
                match self.target(goal, &step, st)? {
                    // Nobody planned to scroll here, so in a feed this could be the button of another post. A row of a list is what it says.
                    Ok((act, _)) if matches!(st.seek, Some((_, 1.., false))) && !row(&act, &st.screen, &step.target) => return Ok(Next::Replan(format!("\"{}\" was not on the screen. After scrolling, something like it came up: {}. It may belong to something else. Look at the screen.", step.target, self.name(&act, &st.screen)))),
                    Ok(x) => x, Err(Next::Close(i)) => return self.close(i, was, st), Err(Next::Missing(w)) => return self.seek(was, w, st), Err(next) => return Ok(next) }
            }
        };
        match rules::judge(self.rules, &st.screen, &act, hint.as_ref(), step.risky) {
            Verdict::No(w) => Ok(Next::Replan(format!("Not allowed: {w}."))),
            Verdict::Go => { let (way, n) = (matches!(act, Act::Scroll { .. }).then(|| act.clone()), st.screen.number); let next = if let Act::Scroll { i: None, dir } = &act { self.scroll(dir, step, st)? } else { self.act(act, step, st)? }; st.seek = way.filter(|_| matches!(next, Next::On(_)) && st.screen.number != n).map(|w| (w, 0, true));
                if let (Some(k), Next::On(d), true) = (st.hunt.take(), &next, matches!(was.what, Do::Scroll)) { if k < SEEK && st.screen.number != n && self.shows(&was.target, st)? == Some(false) {
                    let d = format!("{d}, looking for \"{}\"", short(&was.target)); self.note(json!({"did": d})); st.done.push(d); st.hunt = Some(k + 1); st.retries = 0; return Ok(Next::Again(was));
                } }
                Ok(next) }
            Verdict::Ask(why) => { st.seek = None; let risky = step.risky || hint.is_some_and(|h| h.risky >= 0.5); self.ask_and_act(act, why, risky, step, st) }
        }
    }

    /// Whether the screen speaks against an answer about something that was approved and done.
    fn denies(&mut self, text: &str, st: &mut Session) -> Res<bool> {
        if st.once.is_empty() || text.is_empty() || self.private(&st.screen) { return Ok(false); } let screen = self.texts(st)?.unwrap_or_default().join("\n"); if screen.is_empty() { return Ok(false); }
        Ok(match self.decider.as_mut().and_then(|d| d.judge(json!({"answer": text, "screen": screen}), AGAINST)) { Some(Ok(p)) => { self.note(json!({"screen_against_it": p})); p >= 0.6 } Some(Err(e)) => { self.note(json!({"decider_failed": e})); false } None => false })
    }
    /// Whether something can be seen now, by its words. None when nobody can say.
    fn shows(&mut self, what: &str, st: &Session) -> Res<Option<bool>> {
        if self.private(&st.screen) || rules::owner_only(self.rules, &st.screen).is_some() { return Ok(None); }
        Ok(match self.decider.as_mut().map(|d| d.check(&format!("This can be seen: {what}"), &st.screen, None)) { Some(Ok(p)) => { self.note(json!({"in_sight": what, "sure": p})); Some(p >= 0.5) } Some(Err(e)) => { self.note(json!({"decider_failed": e})); None } None => None })
    }
    /// Scroll what scrolled before, or else the biggest thing that can. When nothing moves, the other lists on the screen are tried: beside a big empty text box there may be a small list.
    fn scroll(&mut self, dir: &str, step: Step, st: &mut Session) -> Res<Next> {
        let mut l: Vec<(usize, [i32; 4])> = st.screen.elements.iter().filter(|e| e.scroll && !e.off).map(|e| (e.i, e.area)).collect(); let size = |a: &[i32; 4]| (a[2] - a[0]) as i64 * (a[3] - a[1]) as i64;
        l.sort_by_key(|(_, a)| (st.scroller != Some(*a), -size(a)));
        // What lies under the middle of one that was tried has been scrolled with it.
        let mut tries: Vec<(usize, [i32; 4])> = vec![]; for (i, a) in l { let hit = |t: &[i32; 4]| { let (x, y) = ((t[0] + t[2]) / 2, (t[1] + t[3]) / 2); a[0] <= x && x < a[2] && a[1] <= y && y < a[3] }; if tries.len() < 3 && !tries.iter().any(|t| hit(&t.1)) { tries.push((i, a)); } }
        let known = tries.first().is_some_and(|t| st.scroller == Some(t.1)); let mut k = 0;
        loop {
            let (place, number) = (format!("{}\n{}", st.screen.place(), st.screen.lines()), st.screen.number); let act = Act::Scroll { i: tries.get(k).filter(|_| k > 0 || known).map(|t| t.0), dir: dir.into() }; let name = self.name(&act, &st.screen);
            let next = self.act(act, step.clone(), st)?; if !matches!(next, Next::On(_)) { return Ok(next); }
            if st.screen.number != number { st.scroller = tries.get(k).map(|t| t.1); return Ok(next); }
            k += 1; if k >= tries.len() { return Ok(next); }
            st.still.remove(&(name.clone(), number)); if let Some(n) = st.trail.get_mut(&(name, place)) { *n -= 1; } // it was another list, not the same thing again
        }
    }
    /// The plan was scrolling to find something that has not come up yet: scroll on until it does or the list ends, instead of asking the planner each time.
    fn seek(&mut self, step: Step, why: String, st: &mut Session) -> Res<Next> {
        let (way, n, planned) = st.seek.take().unwrap_or((Act::Scroll { i: None, dir: "down".into() }, 0, false)); if !planned && !st.screen.elements.iter().any(|e| e.scroll) { return Ok(Next::Replan(why)); } let (Act::Scroll { dir, .. }, false) = (&way, step.target.is_empty() || !st.own) else { return Ok(Next::Replan(why)) };
        if n == if planned { SEEK } else { PEEK } { return Ok(Next::Replan(format!("{why} It was looked for by scrolling {dir} {n} more times, and there is still more to scroll."))); }
        // The list has another number after each scroll, so the biggest one is scrolled, as without a number.
        let act = Act::Scroll { i: None, dir: dir.clone() }; let before = st.screen.number; if rules::judge(self.rules, &st.screen, &act, None, false) != Verdict::Go { return Ok(Next::Replan(why)); }
        Ok(match self.scroll(dir, Step { what: Do::Scroll, direction: dir.clone(), ..Default::default() }, st)? {
            Next::On(d) => { let end = st.screen.number == before; let d = format!("{d}, looking for \"{}\"", short(&step.target)); self.note(json!({"did": d})); st.done.push(d);
                if end { return Ok(Next::Replan(format!("{why} It was looked for by scrolling {dir} to the end, and it did not come up. It may have another name, be further back, or be somewhere else."))); }
                st.seek = Some((act, n + 1, planned)); st.retries = 0; Next::Again(step) }
            other => other,
        })
    }

    /// Close a pop-up that is in the way, then try the step again. Whatever needs approval is left to the planner.
    fn close(&mut self, i: usize, step: Step, st: &mut Session) -> Res<Next> {
        let act = Act::Tap { i }; if rules::judge(self.rules, &st.screen, &act, None, false) != Verdict::Go { return Ok(Next::Replan(format!("A pop-up is in the way of \"{}\". Close it without agreeing to anything, then go on.", step.target))); }
        Ok(match self.act(act, Step { what: Do::Tap, target: "the button that closes the pop-up".into(), ..Default::default() }, st)? { Next::On(n) => { let n = format!("closed a pop-up: {n}"); self.note(json!({"did": n})); st.done.push(n); Next::Again(step) } Next::Again(_) => Next::Again(step), other => other })
    }

    /// Find what the step is about: the planner's own number or point, or the decider's pick.
    fn target(&mut self, goal: &str, step: &Step, st: &mut Session) -> Res<Result<(Act, Option<Pick>), Next>> {
        let from: Vec<usize> = st.screen.elements.iter().filter(|e| !e.off && !e.password && !cut_off(e, &st.screen) && if step.what == Do::Type { e.edit } else { e.tap || e.edit }).map(|e| e.i).collect();
        let hint = match self.decider.as_mut() { None => None, Some(d) => match d.pick(goal, step, &st.screen, &from) { Ok(p) => Some(p), Err(e) => { self.note(json!({"decider_failed": e})); None } } };
        if let Some(h) = &hint {
            self.note(json!({"pick": h.choice, "confidence": h.confidence, "risky": h.risky, "trick": h.trick, "signin": h.signin, "close": h.close}));
            let w = "the decision model sees a sign-in or security check";
            if h.signin >= 0.7 && !st.waved.contains(&format!("{w} {}", st.screen.number)) { self.hand_over(st, w)?; return Ok(Err(Next::Replan("The owner dealt with a sign-in or security check.".into()))); }
        }
        // Not when the planner has seen this very screen and named the element or the place itself, and not when text here tries to give orders.
        if let (None, None, Some(Pick { close: Some((i, sure)), choice, trick, .. })) = (step.element, step.x, &hint) { if *sure >= self.rules.sure.max(0.9) && *trick < 0.5 && *choice != Some(*i) { return Ok(Err(Next::Close(*i))); } }
        let i = match (step.element, step.x, step.y, st.shot_size) {
            (Some(i), ..) => i,
            (None, Some(x), Some(y), Some(size)) if step.what == Do::Tap => {
                let f = |v: f64, from: i32, to: i32| (v * to as f64 / from as f64).round() as i32;
                return Ok(Ok((Act::TapAt { x: f(x, size[0], st.screen.size[0]), y: f(y, size[1], st.screen.size[1]) }, hint)));
            }
            _ => match &hint {
                Some(Pick { choice: Some(i), confidence, .. }) if *confidence >= self.rules.sure => *i,
                Some(_) if step.what != Do::Type && !st.looked.contains(&(st.screen.number, step.target.clone())) => {
                    let (n, shot) = (st.screen.number, self.see(st)?); if st.screen.number != n { return Ok(Err(Next::Again(step.clone()))); }
                    st.looked.insert((n, step.target.clone())); // once: the answer would be the same
                    let found = match (shot, self.decider.as_mut()) { (Some(shot), Some(d)) => d.find(step, &st.screen, &from, &shot), _ => Ok(Found::Nothing) };
                    self.note(match &found { Ok(f) => json!({"looked_for": step.target, "found": format!("{f:?}")}), Err(e) => json!({"decider_failed": e}) });
                    match found {
                        Ok(Found::Element(i, sure)) if sure >= self.rules.sure => i,
                        Ok(Found::Point(x, y)) if step.what == Do::Tap => return Ok(Ok((Act::TapAt { x, y }, hint))),
                        // With something that may be it on the screen, scrolling could lose it.
                        _ => { let w = format!("The next step is about \"{}\", but it is not clear which element that is, or whether it is on this screen. Give the element number yourself.", step.target); return Ok(Err(if hint.as_ref().is_some_and(|h| h.choice.is_none() || h.confidence < 0.5) { Next::Missing(w) } else { Next::Replan(w) })); }
                    }
                }
                // An editor's empty page often has no name. When it is the only place to type there is nothing to mix up, and nothing to overwrite.
                Some(Pick { choice: Some(i), confidence, trick, .. }) if step.what == Do::Type && *confidence >= 0.5 && *trick < 0.5 && from == [*i] && st.screen.get(*i).is_some_and(|e| e.kind == "TextArea" && e.text.is_empty() && !rules::search(e)) => *i,
                Some(Pick { choice: Some(i), .. }) => return Ok(Err(Next::Replan(format!("It is not clear which element is \"{}\"; maybe number {i}. Give the element number yourself.", step.target)))),
                Some(_) => return Ok(Err(Next::Missing(format!("Nothing on this screen matches \"{}\".{}", step.target, if st.screen.unread.is_empty() { String::new() } else { format!(" The app does not say what is in its window ({}), only the picture shows it.", st.screen.unread) })))),
                None => if let Some(i) = by_name(&step.target, &st.screen, &from) { i } else { return Ok(Err(Next::Replan(format!("The next step is about \"{}\". Give its element number on this screen.", step.target)))) },
            },
        };
        let to = if step.what != Do::Drag { 0 } else {
            let all: Vec<usize> = st.screen.elements.iter().filter(|e| !e.off).map(|e| e.i).collect();
            let mut place = step.to_element.filter(|_| step.element.is_some()).or_else(|| by_name(&step.to, &st.screen, &all));
            if let (None, false, Some(d)) = (place, step.to.is_empty(), self.decider.as_mut()) {
                match d.pick(goal, &Step { what: Do::Hover, target: step.to.clone(), ..Default::default() }, &st.screen, &all) { Ok(p) => { place = p.choice.filter(|_| p.confidence >= self.rules.sure && p.trick < 0.5); self.note(json!({"drop_on": p.choice, "confidence": p.confidence, "trick": p.trick})); } Err(e) => self.note(json!({"decider_failed": e})) }
            }
            match place { Some(t) if t != i => t, _ => return Ok(Err(Next::Replan(format!("It is not clear where to drag \"{}\": \"{}\". Give `element` and `to_element`.", step.target, step.to)))) }
        };
        Ok(Ok((match step.what { Do::Double => Act::Double { i }, Do::Right => Act::Right { i }, Do::Hover => Act::Hover { i }, Do::Drag => Act::Drag { i, to }, Do::Type => Act::Type { i, text: step.text.clone() }, Do::Long => Act::Long { i }, _ => Act::Tap { i } }, hint)))
    }

    fn check(&mut self, step: Step, st: &mut Session) -> Res<Next> {
        let fact = if step.target.is_empty() { &step.text } else { &step.target };
        let mut sure = 0.0;
        for k in 0..3 {
            if k > 0 { std::thread::sleep(self.pause); st.screen = self.device.wait(2500).map_err(lost)?; }
            let shot = if self.decider.is_some() { self.see(st)? } else { None };
            if self.private(&st.screen) { return Ok(Next::Replan(format!("{} is on screen, so this could not be checked: {fact}", st.screen.app))); }
            if rules::owner_only(self.rules, &st.screen).is_some_and(|w| !st.waved.contains(&format!("{w} {}", st.screen.number))) { return Ok(Next::Again(step.clone())); }
            let mut ask = |shot: Option<&Shot>| self.decider.as_mut().map(|d| d.check(fact, &st.screen, shot));
            let mut got = ask(shot.as_ref()); let mut seen = shot.is_some();
            if let (Some(Err(e)), true) = (&got, seen) { let e = json!({"decider_failed": e}); got = ask(None); seen = false; self.note(e); }
            match got { Some(Ok(p)) => sure = p, Some(Err(e)) => { self.note(json!({"decider_failed": e})); return Ok(Next::Replan(format!("Look at the screen: is this true? {fact}\n{JUDGE}"))); } None => return Ok(Next::Replan(format!("Look at the screen: is this true? {fact}\n{JUDGE}"))) }
            self.note(json!({"check": fact, "sure": sure, "picture": seen}));
            if sure >= 0.7 {
                // A picture of the same photo before and after sharing looks alike. So once something was approved and done, the text has to say it too, or the planner has to look.
                if seen && !st.once.is_empty() {
                    let text = self.decider.as_mut().map_or(0.0, |d| d.check(fact, &st.screen, None).unwrap_or(0.0)); self.note(json!({"check": fact, "sure": text, "picture": false}));
                    if text < 0.7 { return Ok(Next::On(format!("seen in the picture, but not proven: {fact}"))); }
                }
                st.checked = true; st.open.clear(); st.unseen = 0; return Ok(Next::On(format!("checked: {fact}")));
            }
        }
        st.done.push(format!("looked for this and did not find it: {fact}"));
        if !st.open.is_empty() { st.unseen += 1; if st.unseen >= 2 {
            st.doubted = true; // it is asked to say "done" now
            return Ok(Next::Replan(format!("You looked {} times and nothing shows the result of: {}. When the screen shows an error, or still shows what should be gone or different by now, it did not work: `give_up` and say so. Otherwise the app just does not show it: answer with `done` alone, and say that it was done but that the app shows no confirmation. Do not do it again.", st.unseen, st.open.join("; "))));
        } }
        Ok(Next::Replan(format!("This does not seem to be true of the screen ({sure:.2}): {fact}\n{JUDGE}")))
    }

    /// Hear the piece that plays now. After the last one of the plan the planner is told which fits best.
    fn listen(&mut self, step: Step, st: &mut Session) -> Res<Next> {
        let name = if step.target.trim().is_empty() { "the music" } else { step.target.trim() }.to_string();
        if self.private(&st.screen) { return Ok(Next::Replan(format!("{} is on screen, so nothing was listened to.", st.screen.app))); }
        let Some(ears) = self.ears.as_mut() else { return Ok(Next::Replan("The agent cannot listen here. If the goal needs it, ask the owner which piece to take.".into())) };
        let theme = [step.text.trim(), &st.theme, ears.theme()].into_iter().find(|t| !t.is_empty()).unwrap_or("").to_string(); let (long, enough) = (ears.long(), ears.enough());
        if theme.is_empty() { return Ok(Next::Replan("`listen` needs `text`: the music that the goal asks for. If the goal does not say it, ask the owner what music they like.".into())); }
        if st.mute() { return Ok(Next::Replan(MUTE.into())); }
        if st.theme != theme { st.theme = theme.clone(); st.heard.clear(); }
        let mut sound = None;
        for _ in 0..2 { // the driver waits a few seconds for the first sound
            self.go_on()?;
            match self.device.listen(long) {
                Ok(s) if s.peak >= SILENT => { sound = Some(s.wav); break; } Ok(_) => {}
                Err(DeviceError::Refused { why, .. }) => return Ok(Next::Replan(format!("Could not listen: {why}. Do not choose by the names; ask the owner which piece to take."))),
                Err(e) => return Err(lost(e)),
            }
        }
        st.screen = self.device.look(false).map_err(lost)?.0;
        let Some(wav) = sound else {
            let n = format!("listened to \"{name}\", but nothing could be heard"); self.note(json!({"did": n})); st.done.push(n); st.silent.push(name.clone()); if st.mute() { return Ok(Next::Replan(MUTE.into())); }
            return Ok(Next::Replan(format!("Nothing could be heard at \"{name}\". Is it playing? A second tap may have stopped it.")));
        };
        st.silent.clear();
        let h = match self.ears.as_mut().unwrap().hear(&wav, &theme) { Ok(h) => h, Err(e) => return Ok(Next::Replan(format!("The music could not be judged: {e}"))) };
        st.heard.retain(|x| x.0 != name); st.heard.push((name.clone(), h.fits)); st.heard.sort_by(|a, b| b.1.total_cmp(&a.1));
        let n = format!("listened to \"{name}\": it fits {:.0}%, singing {:.0}%", h.fits * 100.0, h.singing * 100.0);
        if st.more { return Ok(Next::On(n)); }
        self.note(json!({"did": n})); st.done.push(n); let best = &st.heard[0];
        let then = if best.1 >= enough { format!("Take \"{}\" and go on with the goal.", best.0) }
            else if st.heard.len() < PIECES { format!("None fits well enough. Listen to others that you have not heard yet, further down or under a fitting search or category. If there are no others, ask the owner whether to take \"{}\".", best.0) }
            else { format!("None fits well enough, and that is enough listening. Ask the owner whether to take \"{}\".", best.0) };
        Ok(Next::Replan(format!("How well the music fits \"{theme}\": {}. {then}", st.ranking())))
    }

    /// Collect the texts from here down, screen by screen, without asking the planner in between.
    fn read(&mut self, step: Step, st: &mut Session) -> Res<Next> {
        let what = if step.target.is_empty() { "what was opened" } else { &step.target }; let from = if st.tapped.is_empty() { String::new() } else { format!(", after: {}", st.tapped) };
        let mut out = format!("# {what}{from}\n"); let (mut seen, mut screens, mut more) = (HashSet::new(), 0, false);
        loop {
            self.go_on()?;
            if self.private(&st.screen) { return Ok(Next::Replan(format!("{} is on screen, so this could not be read: {what}", st.screen.app))); }
            if rules::owner_only(self.rules, &st.screen).is_some_and(|w| !st.waved.contains(&format!("{w} {}", st.screen.number))) { return Ok(Next::Again(step.clone())); }
            // Only the first "more": it belongs to what was opened, the others to what follows.
            if let Some(i) = st.screen.elements.iter().find(|e| !more && e.tap && !e.off && is_more(e.name())).map(|e| e.i) {
                let act = Act::Tap { i };
                if rules::judge(self.rules, &st.screen, &act, None, false) == Verdict::Go { more = true; let kept = st.tapped.clone(); let next = self.act(act, step.clone(), st)?; st.tapped = kept; match next { Next::On(n) => { self.note(json!({"did": n})); st.done.push(n); } other => return Ok(other) } continue; }
            }
            let Some(texts) = self.texts(st)? else { return Ok(Next::Again(step.clone())) };
            let fresh = texts.iter().filter(|t| seen.insert((*t).clone())).count(); if screens > 0 && fresh == 0 { break; }
            screens += 1; out += &format!("## screen {screens}\n");
            // Short texts are repeated, because a second name or "Like" shows where the next item begins.
            for t in &texts { out += &serde_json::to_string(t).unwrap(); out.push('\n'); }
            let enough = self.decider.as_mut().and_then(|d| d.judge(json!({"read": out, "wanted": what}), "`read` holds the texts of a screen from top to bottom, collected while scrolling down. Is all of `wanted` in it, up to its end? Something is cut off when it ends in the middle of a sentence, or with an ellipsis or \"more\"."));
            let enough = match enough { Some(Ok(p)) => { self.note(json!({"read": what, "screens": screens, "complete": p})); p >= 0.8 } Some(Err(e)) => { self.note(json!({"decider_failed": e})); false } None => false };
            if enough || screens == 5 || out.len() > 12_000 { break; }
            match self.act(Act::Scroll { i: None, dir: "down".into() }, step.clone(), st)? { Next::On(_) => {} Next::Replan(_) => break, other => return Ok(other) }
        }
        if out.len() > 12_000 { let mut n = 12_000; while !out.is_char_boundary(n) { n -= 1; } out.truncate(n); out += "\n(cut)\n"; }
        if st.read.len() == 3 { st.read.remove(0); } st.read.push(out);
        st.done.push(format!("read {what}, {screens} screens; the texts are given separately"));
        Ok(Next::Replan(format!("This was read: {what}. If that is all the goal needs, answer with `done` alone.")))
    }
    /// Every text on screen in full, from top to bottom. None when the screen changed meanwhile.
    fn texts(&mut self, st: &mut Session) -> Res<Option<Vec<String>>> { Ok(self.texts_at(st)?.map(|v| v.into_iter().map(|t| t.0).collect())) }
    /// The same, with how far from the left each one begins.
    fn texts_at(&mut self, st: &mut Session) -> Res<Option<Vec<(String, i32)>>> {
        let mut o = vec![]; if self.private(&st.screen) { return Ok(Some(o)); }
        for e in st.screen.elements.iter().filter(|e| !e.password) {
            let t = if e.length.is_some() { match self.device.text(e.i, st.screen.number) { Ok(t) => t, Err(DeviceError::Refused { screen, .. }) => { if let Some(s) = screen { st.screen = *s; } return Ok(None); } Err(e) => return Err(lost(e)) } } else if e.text.is_empty() { e.label.clone() } else { e.text.clone() };
            if !t.trim().is_empty() { o.push((t, e.area[0])); }
        }
        Ok(Some(o))
    }
    /// Check an answer: quoted texts must have been on the screen, and what was read must really answer the goal. Something to do first, or None.
    fn answer(&mut self, goal: &str, text: &str, st: &mut Session) -> Res<Option<Next>> {
        let given = plain(&format!("{goal} {}", st.typed.iter().map(|t| t.1.as_str()).collect::<Vec<_>>().join(" ")));
        let quotes: Vec<String> = quotes(text).into_iter().filter(|q| !given.contains(&plain(q))).collect();
        let watched = !st.posts.is_empty() && st.read.last().is_some_and(|r| r.starts_with(WATCHED));
        if watched && !st.checked && st.once.is_empty() {
            let last = &st.posts[st.posts.len().saturating_sub(30)..]; let state = json!({"goal": goal, "posts": last, "answer": text, "sent": st.done.iter().filter(|d| d.starts_with("sent ")).collect::<Vec<_>>()}); let mut p = [0.0; 2];
            for (p, q) in p.iter_mut().zip([POSTS, if st.done.iter().any(|d| d.starts_with("sent ")) { SENT } else { TOLD }]) { match self.decider.as_mut().and_then(|d| d.judge(state.clone(), q)) { Some(Ok(v)) => *p = v, Some(Err(e)) => { self.note(json!({"decider_failed": e})); *p = 0.5; } None => *p = 0.5 } }
            self.note(json!({"answer_fits_posts": p[0], "answer_tells_all": p[1]})); if p[0] >= 0.7 && p[1] >= 0.7 { st.checked = true; return Ok(None); }
            if p[0] < 0.3 && !st.misquoted { st.misquoted = true; return Ok(Some(Next::Replan("The answer does not fit what the watched posts hold, or a part of what the owner wants to know is missing. Compare it with the posts. If they do not say it, say so in the answer.".into()))); }
        }
        // An answer without a long quote, right after its screen was seen or read: the decider can compare the two, so the planner need not say it again.
        if quotes.is_empty() && !st.checked && st.once.is_empty() && (!st.read.is_empty() || st.planned == st.screen.number) {
            let screen = match st.read.last() { Some(r) => r.clone(), None => self.texts(st)?.unwrap_or_default().join("\n") };
            match self.decider.as_mut().and_then(|d| d.judge(json!({"goal": goal, "answer": text, "screen": screen}), KNOWN)) { Some(Ok(p)) => { self.note(json!({"answer_seen": p})); if p >= 0.8 { st.checked = true; } } Some(Err(e)) => self.note(json!({"decider_failed": e})), None => {} }
        }
        if quotes.is_empty() && st.read.is_empty() { return Ok(None); }
        let here = self.texts(st)?.unwrap_or_default().join(" "); let all = plain(&format!("{} {here}", st.read.concat().replace("\\n", " ")));
        let mut wrong = quotes.iter().find(|q| !all.contains(&plain(q))).map(|q| format!("This quote was not on the screen like that: \"{}\". Copy it exactly and completely; use `read` if it was not read yet.", short(q)));
        if let (None, false, Some(read), true) = (&wrong, quotes.is_empty() || watched, st.read.last(), st.once.is_empty()) {
            let state = json!({"read": read, "answer": text}); let mut sure = 1.0;
            for (q, w) in [(FIRST, "The quote seems to be from a later item, not from the one that was opened. The opened one comes first in what was read."), (WHOLE, "The quote seems to be cut off. Copy the whole text.")] {
                match self.decider.as_mut().and_then(|d| d.judge(state.clone(), q)) { Some(Ok(p)) => { sure = f64::min(sure, p); if p < 0.7 { wrong = Some(w.into()); break; } } Some(Err(e)) => { self.note(json!({"decider_failed": e})); sure = 0.0; } None => sure = 0.0 }
            }
            self.note(json!({"answer_right": sure})); if sure >= 0.7 { st.checked = true; }
        }
        let Some(w) = wrong else { return Ok(None) }; st.checked = false; self.note(json!({"doubt": w}));
        if st.misquoted { return Ok(Some(Next::End(Outcome::Done { summary: text.into(), confirmed: false }))); }
        st.misquoted = true; Ok(Some(Next::Replan(w)))
    }

    fn name(&self, a: &Act, s: &Screen) -> String {
        let n = |i: &usize| s.get(*i).map_or(String::new(), |e| match e.name() { "" => format!("the unnamed {} at {:?}", e.kind, e.area), n => format!("\"{}\"", short(n)) });
        match a {
            Act::Tap { i } => format!("tap {}", n(i)), Act::Long { i } => format!("press and hold {}", n(i)), Act::Double { i } => format!("double-click {}", n(i)), Act::Right { i } => format!("right-click {}", n(i)), Act::Hover { i } => format!("point at {}", n(i)), Act::Drag { i, to } => format!("drag {} to {}", n(i), n(to)), Act::Keys { keys } => format!("press {keys}"), Act::TapAt { x, y } => format!("tap the point {x},{y}"),
            Act::Type { i, text } => format!("type \"{}\" into {}", short(text), s.get(*i).map(box_name).filter(|b| !b.is_empty()).map_or("a text box".into(), |b| format!("\"{}\"", short(&b)))),
            Act::Scroll { dir, .. } => format!("scroll {dir}"), Act::Key { key } => format!("press {key}"), Act::HideKeyboard => "hide the keyboard".into(),
            Act::Open { app } => format!("open {app}"), Act::Link { url, .. } => format!("open {url}"), Act::Share { app, text } => format!("share \"{}\" to {app}", short(text)),
        }
    }
    /// The same step for a screen whose element numbers may have changed.
    fn again(&self, a: &Act, mut step: Step, s: &Screen) -> Next {
        let called = |i: &usize| s.get(*i).map(|e| if e.edit { box_name(e) } else { e.name().to_string() }).filter(|n| !n.is_empty());
        if let (Some(_), Act::Tap { i } | Act::Long { i } | Act::Double { i } | Act::Right { i } | Act::Hover { i } | Act::Drag { i, .. } | Act::Type { i, .. }) = (step.element, a) { if let Some(n) = called(i) { step.target = n; }
            if let Act::Drag { to, .. } = a { if let Some(n) = called(to) { step.to = n; } } }
        if matches!(a, Act::TapAt { .. }) { return Next::Replan("The screen changed before that point could be tapped.".into()); }
        Next::Again(step)
    }
    /// Do it, but not while a person uses the desktop: they come first.
    fn press(&mut self, act: &Act, number: u64, exact: bool) -> Res<Result<Acted, DeviceError>> {
        let mut told = false;
        loop {
            match self.device.act(act, number, exact) {
                Err(DeviceError::Refused { code, why, .. }) if code == PERSON => { if !std::mem::replace(&mut told, true) { self.note(json!({"waiting": why})); } self.go_on()?; std::thread::sleep(self.pause); }
                r => { if told { self.go_on()?; } return Ok(r); }
            }
        }
    }
    /// If another app is in front of what the owner was shown: brings it back. Gives its new number when nothing in it changed.
    fn as_shown(&mut self, shown: &Screen) -> Res<Option<u64>> {
        let now = self.device.wait(1500).map_err(lost)?; if now.app == shown.app { return Ok(None); }
        self.note(json!({"back_to_app": format!("the answer came from another window, so {} was brought back", shown.app)})); if let Err(DeviceError::Lost(_)) = self.press(&Act::Open { app: shown.app.clone() }, now.number, false)? { return Ok(None); }
        let now = self.device.wait(1500).map_err(lost)?; let plain = |s: &Screen| { let mut s = s.clone(); s.number = 0; for e in &mut s.elements { e.focused = false; } s }; Ok((plain(&now) == plain(shown)).then_some(now.number))
    }
    fn hide_keyboard(&mut self, st: &mut Session) -> Res<()> { st.screen = match self.press(&Act::HideKeyboard, st.screen.number, false)? { Ok(a) => a.screen, Err(DeviceError::Refused { screen: Some(s), .. }) => *s, Err(_) => self.device.wait(3000).map_err(lost)? }; Ok(()) }

    fn act(&mut self, act: Act, step: Step, st: &mut Session) -> Res<Next> {
        let name = self.name(&act, &st.screen); let before = st.screen.clone();
        if st.own {
            let n = st.trail.entry((name.clone(), format!("{}\n{}", before.place(), before.lines()))).or_insert(0);
            if *n == 3 { return Ok(Next::Replan(format!("This was done 3 times on this very screen, and each time it came back to where it was, so it was not done again: {name}. You are going round in circles. Take another way."))); } *n += 1;
        }
        match self.press(&act, st.screen.number, false)? {
            Err(DeviceError::Refused { code, why, screen }) => {
                if let Some(s) = screen { st.screen = *s; }
                match code.as_str() { "covered" if st.screen.keyboard => { self.hide_keyboard(st)?; Ok(self.again(&act, step, &before)) } "old_screen" => { st.moved = true; Ok(self.again(&act, step, &before)) } _ => Ok(Next::Replan(format!("Could not {name}: {why}."))) }
            }
            Err(DeviceError::Lost(w)) => { st.screen = self.device.wait(3000).map_err(lost)?; Ok(Next::Replan(format!("The connection broke during this: {name} ({w}). It works again, but it is unknown whether that was done. Look at the screen first."))) }
            Ok(a) => {
                st.screen = a.screen; if !matches!(act, Act::Scroll { .. }) { st.tapped = name.clone(); }
                if let Act::Type { i, text } = &act { return Ok(Self::typed(st, &before, *i, text, a.typed, name)); }
                if !a.changed { let n = st.still.entry((name.clone(), st.screen.number)).or_insert(0); *n += 1; if *n >= 2 { return Ok(Next::Replan(format!("This was done {n} times on this screen and nothing changed: {name}. Try another way: another element, `back`, scrolling, or opening the app again."))); } }
                if let (Act::Tap { i }, true) = (&act, a.changed && before.kind.desktop()) { if only_selected(&before, &st.screen, *i) {
                    let n = format!("{name} (this only selected it)"); self.note(json!({"did": n})); st.done.push(n);
                    return Ok(Next::Replan(format!("Did this: {name}. It only selected it; nothing else changed, so it is not open. If it has to be open, use `double`. Otherwise go on.")));
                } }
                Ok(Next::On(if a.changed { name } else { format!("{name} (nothing visible changed)") }))
            }
        }
    }

    /// Remember what was typed where, so the owner can be told which text is not the agent's.
    fn typed(st: &mut Session, before: &Screen, i: usize, text: &str, kept: Option<bool>, name: String) -> Next {
        let b = before.get(i).map(box_name).unwrap_or_default(); let search = before.get(i).is_some_and(rules::search); st.unsure.retain(|t| t.0 != b);
        if kept != Some(true) { if !b.is_empty() && !text.is_empty() && !search { st.unsure.push((b, text.into())); } return Next::Replan(format!("The box did not keep the text exactly: {name}. Look at what it holds now.")); }
        st.typed.retain(|t| b.is_empty() || t.0 != b); if !text.is_empty() && !search { st.typed.push((b, text.into())); }
        Next::On(name)
    }

    fn ask_and_act(&mut self, act: Act, reasons: Vec<String>, risky: bool, step: Step, st: &mut Session) -> Res<Next> {
        // The owner must see exactly the screen that will be acted on, without a keyboard over it.
        let before = st.screen.clone();
        if before.keyboard && !matches!(act, Act::Key { .. }) { self.hide_keyboard(st)?; return Ok(self.again(&act, step, &before)); }
        let shot = self.see(st)?; if st.screen.number != before.number { st.moved = true; return Ok(self.again(&act, step, &before)); }
        // Text that was typed but is gone, because the app or a person left the form and came back, is put back before anyone is asked.
        if let Some((i, text)) = st.screen.elements.iter().filter(|e| e.edit && !e.off && !e.password && e.text.is_empty() && !rules::search(e)).find_map(|e| { let b = box_name(e); st.typed.iter().find(|t| !b.is_empty() && t.0 == b && !t.1.is_empty()).map(|t| (e.i, t.1.clone())) }).filter(|_| st.retyped < 3) {
            st.retyped += 1; return Ok(match self.act(Act::Type { i, text: text.clone() }, Step { what: Do::Type, text, ..Default::default() }, st)? { Next::On(n) => { let n = format!("the text was gone, so again: {n}"); self.note(json!({"did": n})); st.done.push(n); Next::Again(Step { element: None, x: None, y: None, ..step }) } Next::Again(_) => Next::Again(step), other => other });
        }
        let name = self.name(&act, &st.screen);
        let mut boxes = vec![];
        for e in st.screen.elements.iter().filter(|e| e.edit && !e.password && !e.text.is_empty()) {
            boxes.push((box_name(e), if e.length.is_some() { match self.device.text(e.i, st.screen.number) { Ok(t) => t, Err(DeviceError::Refused { .. }) => return Ok(Next::Replan("A text box could not be read in full.".into())), Err(e) => return Err(lost(e)) } } else { e.text.clone() }));
        }
        let serious = risky || !boxes.is_empty(); // not just a harmless button with a risky word on it
        let mut warnings = vec![];
        for x in &boxes { if let Some(k) = st.unsure.iter().position(|u| u == x) { let u = st.unsure.remove(k); st.typed.retain(|t| t.0 != u.0); st.typed.push(u); } }
        for (b, t) in &boxes { if !st.typed.iter().any(|x| x.1 == *t) {
            if !b.is_empty() && st.typed.iter().any(|x| x.0 == *b) { return Ok(Next::Replan(format!("The box \"{b}\" no longer holds what was typed. Type it again."))); }
            warnings.push(format!("not written by the agent: \"{t}\"{}", if b.is_empty() { String::new() } else { format!(" in \"{b}\"") })); } }
        for (_, t) in &st.typed { if !boxes.iter().any(|b| b.1 == *t) { warnings.push(format!("typed earlier, not visible now: \"{t}\"")); } }
        if !st.open.is_empty() { warnings.push(format!("already approved and done in this run, result not checked: {}", st.open.join("; "))); }
        let full = if let Act::Type { text, .. } = &act { format!("{name}: {text}") } else { name.clone() }; let key = format!("{full}\n{}\n{}", st.screen.app, if boxes.is_empty() { st.screen.lines() } else { format!("{boxes:?}") });
        if st.once.contains(&key) { return Ok(Next::Replan(format!("Already did this once: {name}. It may have worked. Look for the result; do not repeat it."))); }
        if st.maybe.contains(&key) { warnings.push("the connection broke when this was done before; it may have happened already".into()); }
        // A plan made before this screen was seen can forget a part of the goal. Afterwards it is too late.
        if serious && !st.goal.is_empty() && !st.early.contains(&name) {
            let state = json!({"goal": st.goal, "done": st.done, "screen": st.screen.elements.iter().map(|e| e.line()).collect::<Vec<_>>(), "next step": name});
            match self.decider.as_mut().and_then(|d| d.judge(state, EARLY)) {
                Some(Ok(p)) => { self.note(json!({"too_early": p})); if p >= 0.8 { st.early.insert(name.clone()); return Ok(Next::Replan(format!("Before this: {name}. It seems that a part of the goal is still missing which has to come first. Compare the goal with what is done and with this screen. Do what is missing; if nothing is, plan this step again."))); } }
                Some(Err(e)) => self.note(json!({"decider_failed": e})), None => {}
            }
        }
        self.note(json!({"asking_owner": name, "reasons": reasons, "warnings": warnings}));
        let mut texts: Vec<String> = boxes.iter().map(|(b, t)| if b.is_empty() { t.clone() } else { format!("{b}: {t}") }).collect(); if let Act::Type { text, .. } = &act { texts.insert(0, format!("to be typed: {text}")); }
        if !st.heard.is_empty() { texts.push(format!("music heard for \"{}\": {}", st.theme, st.ranking())); }
        if !st.picked.is_empty() { texts.push(format!("taken from your folders: {}", st.picked.iter().map(|p| p.1.as_str()).collect::<Vec<_>>().join("; "))); }
        // A point or a button without a name says nothing to someone who only reads this.
        let action = if (matches!(act, Act::TapAt { .. }) || name.contains("the unnamed ")) && !step.target.is_empty() { format!("{name}. The agent takes it for: {}", short(&step.target)) } else { name.clone() };
        if !self.owner.approve(&Approval { action, app: st.screen.app.clone(), reasons, texts, warnings, shot }) { return Err(if self.owner.unanswered() { format!("nobody answered, so this was not done: {name}") } else { format!("the owner did not approve: {name}") }); }
        if self.owner.stopped() { return Err("cancelled".into()); }
        self.note(json!({"approved": name, "doing": act})); // written first, so a crash still leaves a trace
        st.once.insert(key.clone()); if !serious { st.light.insert(key.clone()); }
        let mut tried = self.press(&act, st.screen.number, true)?;
        // Whoever answers in a window on the same desktop has that window in front now. The answer counts if the app comes back exactly as it was shown.
        if let Err(DeviceError::Refused { code, .. }) = &tried { if code == "old_screen" && st.screen.kind.desktop() { if let Some(n) = self.as_shown(&st.screen)? { tried = self.press(&act, n, true)?; } } }
        match tried {
            Err(DeviceError::Refused { why, screen, code }) => {
                st.once.remove(&key); st.moved |= code == "old_screen"; if let Some(s) = screen { st.screen = *s; } self.note(json!({"approval_void": why}));
                Ok(if code == "old_screen" || code == "covered" { self.again(&act, step, &before) } else { Next::Replan(format!("Could not {name}: {why}.")) })
            }
            Err(DeviceError::Lost(w)) => {
                st.checked = false; if serious { st.open.push(name.clone()); } st.typed.clear(); st.unsure.clear(); st.done.push(format!("{name} (approved by the owner; the connection broke, so it may or may not have happened)"));
                st.screen = self.device.wait(3000).map_err(|e| format!("{}, during an approved action ({name}). It may or may not have happened. Look at the device; it will not be repeated", lost(e)))?;
                if !serious { st.once.remove(&key); st.maybe.insert(key); }
                Ok(Next::Replan(format!("The connection broke during this: {name} ({w}). It may or may not have happened. {}", if serious { "Look for the result; do not repeat it." } else { "Look at the screen: if it did not happen, do it again." })))
            }
            Ok(a) => {
                st.screen = a.screen; if let Act::Type { i, text } = &act { return Ok(Self::typed(st, &before, *i, text, a.typed, name)); }
                st.checked = false; if serious { st.open.push(name.clone()); } st.typed.clear(); st.unsure.clear();
                if a.changed { Ok(Next::On(format!("{name} (approved by the owner)"))) }
                else { st.done.push(format!("{name} (approved by the owner; nothing visible changed)")); Ok(Next::Replan(format!("Did this, but nothing visible changed: {name}. It may have worked. Look for the result; do not repeat it."))) }
            }
        }
    }
}

#[path = "pick.rs"]
mod pick;
#[path = "send.rs"]
mod send;
#[path = "watch.rs"]
mod watch;
use watch::WATCHED;
#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
