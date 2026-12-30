use super::*;
use crate::{files::{End, Keep}, owner::Approval};
use std::sync::{atomic::{AtomicBool, Ordering::SeqCst}, Arc};

/// A phone that records. After `turn` looks another app is in front.
#[derive(Default)] struct Phone { dir: PathBuf, on: bool, asked: Vec<u64>, loud: Vec<bool>, thrown: usize, looks: usize, turn: Option<usize>, app: &'static str, tape: Tape, deaf: bool, lost: bool, stop: Option<Arc<AtomicBool>>, acts: usize }
impl Phone { fn screen(&self) -> Screen { let app = if self.turn.is_some_and(|t| self.looks > t) { "bank" } else if self.app.is_empty() { "app" } else { self.app }; Screen { number: 1, app: app.into(), size: [600, 1200], elements: vec![Element { i: 1, text: "Kopi".into(), tap: true, area: [0, 0, 100, 100], ..Default::default() }], ..Default::default() } } }
fn picture(w: u32, h: u32) -> Shot { use base64::Engine; let mut j = vec![]; image::codecs::jpeg::JpegEncoder::new(&mut j).encode_image(&image::RgbImage::from_pixel(w, h, image::Rgb([200, 30, 30]))).unwrap(); Shot { jpeg: base64::engine::general_purpose::STANDARD.encode(j), size: [w as i32, h as i32] } }
impl Device for Phone {
    fn look(&mut self, _: bool) -> Result<(Screen, Option<Shot>), DeviceError> { self.looks += 1; if let Some(s) = &self.stop { s.store(true, SeqCst); } Ok((self.screen(), None)) }
    fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { self.looks += 1; Ok(self.screen()) } fn text(&mut self, _: usize, _: u64) -> Result<String, DeviceError> { unreachable!() }
    fn act(&mut self, _: &Act, _: u64, _: bool) -> Result<Acted, DeviceError> { self.acts += 1; Ok(Acted { screen: self.screen(), changed: true, typed: None, copied: None, same: false }) }
    fn snap(&mut self) -> Result<(Screen, Option<Shot>), DeviceError> { Ok((self.screen(), (!self.deaf).then(|| picture(1200, 2400)))) }
    fn tape(&mut self, ms: u64, sound: bool) -> Result<(), DeviceError> { if self.deaf { return Err(DeviceError::Refused { code: "no_recording".into(), why: "it does not run here".into(), screen: None }); } self.asked.push(ms); self.loud.push(sound); self.on = true; Ok(()) }
    fn taped(&mut self) -> Result<Tape, DeviceError> { assert!(std::mem::take(&mut self.on), "only what runs is ended"); if self.lost { return Err(DeviceError::Lost("gone".into())); } let f = self.dir.join("phone/plan6-lent-tape.mp4"); std::fs::write(&f, "FILM").unwrap(); Ok(Tape { file: f.display().to_string(), ..self.tape.clone() }) }
    fn untape(&mut self) { self.on = false; self.thrown += 1; }
}
struct Boss(Option<Arc<AtomicBool>>); impl Owner for Boss { fn approve(&mut self, a: &Approval) -> bool { panic!("{a:?}") } fn hand_over(&mut self, _: &str, _: &mut dyn Device) -> Result<bool, String> { unreachable!() } fn ask(&mut self, _: &str) -> Option<String> { None } fn stopped(&self) -> bool { self.0.as_ref().is_some_and(|s| s.load(SeqCst)) } }
struct Plans(Vec<Vec<Step>>, Vec<String>); impl Planner for Plans { fn plan(&mut self, s: &Situation) -> Result<Vec<Step>, String> { assert!(s.keep); self.1.push(s.why.into()); if self.0.is_empty() { Err("no more".into()) } else { Ok(self.0.remove(0)) } } }
struct T { dir: PathBuf, phone: Phone, rules: Rules, st: Session }
impl Drop for T { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }
fn t(name: &str) -> T {
    let dir = std::env::temp_dir().join(format!("plan6 keep {name} {}", std::process::id())); let _ = std::fs::remove_dir_all(&dir); std::fs::create_dir_all(dir.join("phone")).unwrap();
    let phone = Phone { dir: dir.clone(), tape: Tape { ms: 2100, peak: 0.4, ..Default::default() }, ..Default::default() }; let rules = Rules { apps: vec!["app".into()], keep: Some(Keep { dir: dir.join("kept"), end: Some(End::Here(dir.join("phone"))), sound: true, others: false }), ..Default::default() }; T { st: Session { screen: phone.screen(), ..Default::default() }, dir, phone, rules }
}
fn step(to: &str, text: &str, count: usize) -> Step { Step { what: Do::Capture, to: to.into(), text: text.into(), count, ..Default::default() } }
impl T {
    fn with<R>(&mut self, plans: Vec<Vec<Step>>, f: impl FnOnce(&mut Agent, &mut Session) -> R) -> (R, Vec<String>) { let mut p = Plans(plans, vec![]); let r = f(&mut Agent { rules: &self.rules, device: &mut self.phone, planner: &mut p, decider: None, ears: None, owner: &mut Boss(None), log: &mut |_| {}, memory: None, job: None, pause: Default::default() }, &mut self.st); (r, p.1) }
    fn go(&mut self, s: Step) -> String { match self.with(vec![], |a, st| a.capture(s, st)).0.unwrap() { Next::On(n) => format!("on: {n}"), Next::Replan(w) => format!("replan: {w}"), _ => panic!() } }
    fn kept(&self) -> Vec<String> { let mut v: Vec<String> = std::fs::read_dir(self.dir.join("kept")).into_iter().flatten().map(|f| f.unwrap().file_name().into_string().unwrap()).collect(); v.sort(); v }
    fn left(&self) -> usize { std::fs::read_dir(self.dir.join("phone")).unwrap().count() }
}

#[test] fn a_picture_is_kept_as_large_as_it_is() {
    let mut t = t("picture"); let r = t.go(step("picture", "Promo Kopi / Senja!", 0)); assert!(r.starts_with("on: took a picture"), "{r}"); let r2 = t.go(step("", "Promo Kopi / Senja!", 0)); let k = t.kept(); assert_eq!(k.len(), 2, "{k:?}"); assert!(k.iter().all(|k| k.contains("-promo-kopi-senja") && k.ends_with(".jpg")), "{k:?}"); assert!([&r, &r2].iter().all(|r| k.iter().filter(|k| r.contains(k.as_str())).count() == 1), "each answer names its own: {k:?} {r} {r2}");
    let i = image::open(t.dir.join("kept").join(&k[0])).unwrap(); assert_eq!((i.width(), i.height()), (1200, 2400)); t.phone.deaf = true; assert!(t.go(step("picture", "", 0)).contains("does not allow pictures"));
}
#[test] fn it_records_for_so_long_with_the_sound() {
    let mut t = t("record"); let b = Instant::now(); let r = t.go(step("video", "live", 2)); assert!(b.elapsed() >= Duration::from_secs(2)); assert!(r.contains("for 2 s with its sound, and kept it as") && r.contains("-live.mp4"), "{r}"); assert_eq!((t.phone.asked.clone(), t.kept().len(), t.left()), (vec![2000], 1, 0)); assert_eq!(std::fs::read(t.dir.join("kept").join(&t.kept()[0])).unwrap(), b"FILM");
    t.phone.tape.peak = 0.0; assert!(t.go(step("video", "", 1)).contains("nothing could be heard")); t.phone.tape.mute = Some("needs Android 12".into()); assert!(t.go(step("video", "", 1)).contains("without sound (the sound cannot be recorded)"));
}
#[test] fn sound_is_recorded_only_where_the_owner_allows_it() { let mut t = t("loud"); t.go(step("video", "", 1)); t.rules.keep.as_mut().unwrap().sound = false; t.go(step("video", "", 1)); assert_eq!(t.phone.loud, [true, false]); }
#[test] fn the_folder_is_named_nowhere() {
    let mut t = t("folder"); let dir = t.dir.display().to_string(); for to in ["picture", "video"] { let r = t.go(step(to, "x", 1)); assert!(r.starts_with("on: ") && r.contains("kept it as 2") && !r.contains('/'), "{r}"); }
    let done = || Step { what: Do::Done, text: "Made it".into(), ..Default::default() }; let (o, _) = t.with(vec![vec![step("video", "", 0), done()], vec![done()]], |a, _| a.run("record it")); assert!(matches!(&o, Outcome::Done { summary, .. } if summary.contains("kept it as") && !summary.contains('/')), "{o:?}");
    std::fs::remove_dir_all(t.dir.join("kept")).unwrap(); std::fs::write(t.dir.join("kept"), "in the way").unwrap(); for to in ["picture", "video"] { let r = t.go(step(to, "x", 1)); assert!(r.starts_with("replan: ") && !r.contains(&dir), "{r}"); }
}
#[test] fn goals_of_others_keep_nothing_unless_the_owner_says_so() {
    let mut t = t("others"); t.rules.for_others(); for to in ["picture", "video"] { assert!(t.go(step(to, "", 1)).contains("switched off")); } for to in ["keep", "stories"] { let r = t.with(vec![], |a, st| a.watch(Step { what: Do::Watch, to: to.into(), count: 1, ..Default::default() }, st)).0; assert!(matches!(r, Ok(Next::Replan(w)) if w.contains("switched off"))); } assert!(t.phone.asked.is_empty() && t.kept().is_empty());
    let mut t = self::t("others2"); t.rules.keep.as_mut().unwrap().others = true; t.rules.for_others(); assert!(t.go(step("picture", "", 0)).starts_with("on: "));
}
#[test] fn nothing_but_the_allowed_apps_is_kept() {
    let mut t = t("private"); t.phone.turn = Some(0); let b = Instant::now(); let r = t.go(step("video", "x", 60)); assert!(b.elapsed() < Duration::from_secs(5)); assert!(r.contains("thrown away: bank came to the front"), "{r}"); assert_eq!((t.phone.thrown, t.kept().len(), t.left()), (1, 0, 0));
    t.st.screen = t.phone.screen(); for to in ["picture", "video"] { assert!(t.go(step(to, "", 1)).contains("Only allowed apps")); } t.phone.turn = None; t.st.screen = t.phone.screen(); t.phone.tape.covered = true; assert!(t.go(step("video", "x", 1)).contains("a notification of the owner's")); assert_eq!((t.kept().len(), t.left()), (0, 0), "not even what was fetched stays");
}
#[test] fn it_says_why_it_cannot() {
    let mut t = t("cannot"); assert!(t.go(step("stop", "", 0)).contains("nothing is being recorded")); t.phone.deaf = true; assert!(t.go(step("video", "", 3)).contains("the screen could not be recorded.")); t.rules.keep.as_mut().unwrap().end = None; assert!(t.go(step("video", "", 3)).contains("cannot record the screen")); t.rules.keep = None; assert!(t.go(step("picture", "", 0)).contains("switched off"));
}
#[test] fn it_records_what_the_agent_does_until_told_to_stop() {
    let tap = || Step { what: Do::Tap, target: "Kopi".into(), element: Some(1), ..Default::default() }; let done = || Step { what: Do::Done, text: "Made it".into(), ..Default::default() };
    let mut t = t("steps"); let (o, _) = t.with(vec![vec![step("video", "", 0), tap(), step("stop", "how to", 0), done()], vec![done()]], |a, _| a.run("record how to open Kopi")); assert!(matches!(&o, Outcome::Done { .. }), "{o:?}"); assert_eq!((t.phone.asked.clone(), t.phone.acts, t.kept().len()), (vec![180_000], 1, 1)); assert!(t.kept()[0].ends_with("-how-to.mp4"));
    let mut f = self::t("forgot"); let (o, _) = f.with(vec![vec![step("video", "", 0), tap(), done()], vec![done()]], |a, _| a.run("record it")); assert!(matches!(&o, Outcome::Done { summary, .. } if summary.contains("recorded the screen")), "{o:?}"); assert_eq!(f.kept().len(), 1);
    let mut g = self::t("gave up"); let (o, _) = g.with(vec![vec![step("video", "", 0), tap()]], |a, _| a.run("record it")); assert!(matches!(o, Outcome::Stopped(_))); assert_eq!((g.phone.on, g.phone.thrown, g.kept().len()), (false, 1, 0), "a goal that breaks off leaves no recording running");
}
#[test] fn a_stop_ends_the_recording() {
    let mut t = t("stop"); let s = Arc::new(AtomicBool::new(false)); t.phone.stop = Some(s.clone()); let b = Instant::now();
    let o = Agent { rules: &t.rules, device: &mut t.phone, planner: &mut Plans(vec![vec![step("video", "", 100)]], vec![]), decider: None, ears: None, owner: &mut Boss(Some(s)), log: &mut |_| {}, memory: None, job: None, pause: Default::default() }.run("record"); assert!(matches!(o, Outcome::Stopped(_))); assert!(b.elapsed() < Duration::from_secs(4)); assert!(!t.phone.on); assert_eq!((t.kept().len(), t.left()), (0, 0));
}
#[test] fn a_lost_phone_is_no_answer() { let mut t = t("lost"); t.phone.lost = true; let r = t.with(vec![], |a, st| a.capture(step("video", "", 1), st)).0; assert!(matches!(r, Err(w) if w.contains("lost the connection"))); }
#[test] fn names_are_safe_on_every_system() { assert_eq!(slug("../Kopi: 50% OFF? \"x\"\n"), "kopi-50-off-x"); assert_eq!(slug("日本"), ""); assert!(slug(&"ab-".repeat(50)).len() <= 40); }
