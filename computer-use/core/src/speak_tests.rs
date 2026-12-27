use super::*;
use crate::{ears::{Heard, Said}, files::{End, Store}};
use std::collections::VecDeque;

/// A chat with a button that records and a voice message to play.
#[derive(Default)] struct Phone { n: u64, acts: Vec<Act>, shown: Vec<String>, whole: bool, system: bool, who: &'static str, /** A small window over the chat, without its name. */ bar: bool, held: bool, sent: bool, peak: f64, fault: &'static str, drawn: bool, /** What was in the sound files, when they were to be heard. */ heard: Vec<Vec<u8>>, stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>> }
fn el(i: usize, text: &str) -> Element { Element { i, kind: "Button".into(), text: text.into(), tap: true, area: [0, i as i32 * 200, 200, i as i32 * 200 + 50], ..Default::default() } }
impl Phone {
    fn screen(&self) -> Screen { let b = if self.held { "Hold to record" } else { "Record" }; Screen { number: self.n + 1, app: if self.system { "com.android.permissioncontroller" } else { "app" }.into(), size: [720, 1600], elements: vec![Element { tap: false, area: [0, 20, 300, 60], ..el(0, self.who) }, el(1, b), el(2, "Stop"), el(3, "Send"), el(4, "Play voice message"), el(5, "Delete"), el(6, if self.sent { "Voice message sent" } else { "Hello" }), el(7, "")].into_iter().filter(|e| !self.bar || (2..6).contains(&e.i)).collect(), ..Default::default() } }
}
impl Device for Phone {
    fn look(&mut self, _: bool) -> Result<(Screen, Option<Shot>), DeviceError> { Ok((self.screen(), None)) } fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { Ok(self.screen()) } fn text(&mut self, _: usize, _: u64) -> Result<String, DeviceError> { unreachable!() }
    fn act(&mut self, a: &Act, n: u64, _: bool) -> Result<Acted, DeviceError> {
        assert_eq!(n, self.n + 1); if self.fault == "not_recording" { return Err(DeviceError::Refused { code: self.fault.into(), why: "nothing began to record".into(), screen: None }); }
        if let Act::Record { file, .. } = a { if !file.is_empty() { self.heard.push(std::fs::read(file).expect("it is there while it is needed")); } }
        if self.fault == "gone" { return Err(DeviceError::Lost("gone".into())); }
        if let Some(s) = &self.stop { s.store(true, std::sync::atomic::Ordering::SeqCst); }
        self.acts.push(a.clone()); self.n += 1; if matches!(a, Act::Tap { i: 3 } | Act::Record { hold: true, .. }) { self.sent = true; } Ok(Acted { screen: self.screen(), changed: true, typed: matches!(a, Act::Record { .. }).then_some(self.whole), copied: None, same: false })
    }
    fn camera(&mut self, f: &str) -> Result<(), DeviceError> { if self.fault == "no_camera" { return Err(DeviceError::Refused { code: self.fault.into(), why: "this phone has none".into(), screen: None }); } self.drawn = std::path::Path::new(f).exists(); self.shown.push(f.into()); Ok(()) }
    fn hear(&mut self, i: usize, n: u64, _: u64) -> Result<Sound, DeviceError> { assert_eq!(n, self.n + 1); match self.fault { "old_screen" => { self.fault = ""; self.n += 1; Err(DeviceError::Refused { code: "old_screen".into(), why: "x".into(), screen: None }) } "deaf" => Err(DeviceError::Lost("gone".into())), _ => { self.acts.push(Act::Tap { i }); Ok(Sound { wav: "WAV".into(), peak: self.peak }) } } }
}
#[derive(Default)] struct Voice { spoke: Vec<String>, says: VecDeque<Result<Option<String>, String>>, mute: bool }
impl Ears for Voice {
    fn theme(&self) -> &str { "" } fn long(&self) -> u64 { 1 } fn enough(&self) -> f64 { 0.5 } fn hear(&mut self, _: &str, _: &str) -> Result<Heard, String> { unreachable!() }
    fn said(&mut self, w: &str) -> Result<Said, String> { assert_eq!(w, "WAV"); self.says.pop_front().unwrap().map(|words| Said { words, music: 0.0 }) }
    fn say(&mut self, w: &str) -> Result<Vec<u8>, String> { if self.mute { return Err("down".into()); } self.spoke.push(w.into()); Ok(b"MP3".to_vec()) }
}
#[derive(Default)] struct Boss { no: bool, seen: Vec<Approval> }
impl Owner for Boss { fn approve(&mut self, a: &Approval) -> bool { self.seen.push(a.clone()); !self.no } fn hand_over(&mut self, _: &str, _: &mut dyn Device) -> Result<bool, String> { unreachable!() } fn ask(&mut self, _: &str) -> Option<String> { None } }
#[derive(Default)] struct Brain(VecDeque<serde_json::Value>, Vec<String>);
impl Planner for Brain { fn plan(&mut self, _: &Situation) -> Result<Vec<Step>, String> { unreachable!() } fn answer(&mut self, t: &Task) -> Result<serde_json::Value, String> { self.1.push(t.text.clone()); self.0.pop_front().ok_or("down".into()) } }
struct T { dir: PathBuf, phone: Phone, voice: Option<Voice>, boss: Boss, brain: Brain, rules: Rules, st: Session }
impl Drop for T { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }
fn t(name: &str) -> T {
    let dir = std::env::temp_dir().join(format!("plan6 speak {name} {}", std::process::id())); let _ = std::fs::remove_dir_all(&dir); for d in ["own/deep", "photos", "phone"] { std::fs::create_dir_all(dir.join(d)).unwrap(); } let s = |d: &str| dir.join(d).display().to_string();
    let end = End::Here(dir.join("phone")); let rules = Rules { apps: vec!["app".into()], voice: crate::config::VoiceConfig { from: vec![s("own")], ..Default::default() }, store: Some(Store { from: vec![s("photos")], newest: 9, max: 100_000, end: end.clone() }), end: Some(end), ..Default::default() };
    let phone = Phone { who: "Dewi", whole: true, peak: 0.3, ..Default::default() }; T { st: Session { screen: phone.screen(), goal: "Tell Dewi yes".into(), ..Default::default() }, dir, phone, voice: Some(Voice::default()), boss: Boss::default(), brain: Brain::default(), rules }
}
fn rec(target: &str, text: &str, to: &str) -> Step { Step { what: Do::Record, target: target.into(), text: text.into(), to: to.into(), ..Default::default() } }
fn step(what: Do, target: &str, text: &str) -> Step { Step { what, target: target.into(), text: text.into(), ..Default::default() } }
impl T {
    /// What came of a step, in words.
    fn go(&mut self, s: Step) -> String {
        let mut s = match draft::fill(&s, &self.st.drafts) { Ok(Some(t)) => Step { text: t, ..s }, Ok(None) => s, Err(e) => return format!("not filled: {e}") };
        for _ in 0..3 {
            let r = Agent { rules: &self.rules, device: &mut self.phone, planner: &mut self.brain, decider: None, ears: self.voice.as_mut().map(|e| e as &mut dyn Ears), owner: &mut self.boss, log: &mut |_| {}, memory: None, job: None, pause: Default::default() }.step("Tell Dewi yes", s, true, &mut self.st);
            match r { Ok(Next::On(n)) => { self.st.done.push(n.clone()); return format!("on: {n}"); } Ok(Next::Replan(w)) => return format!("replan: {w}"), Ok(Next::Again(x)) => s = x, Ok(_) => return "other".into(), Err(e) => return format!("stopped: {e}") }
        } "again".into()
    }
    fn on_phone(&self, n: &str) -> Option<Vec<u8>> { std::fs::read(self.dir.join("phone").join(format!("plan6-lent-{n}"))).ok() }
    fn texts(&self) -> String { self.boss.seen.last().map_or(String::new(), |a| a.texts.join(" | ")) }
}

#[test] fn words_are_spoken_into_the_recording_and_shown_before_it_is_sent() {
    let mut t = t("say"); let r = t.go(rec("Record", "See you at eight", "")); assert!(r.starts_with("on: tap \"Record\" and record this: a computer's voice says"), "{r}"); assert_eq!(t.phone.heard, [b"MP3"]); assert!(t.on_phone("sound.mp3").is_none(), "it is gone once it was heard"); assert_eq!(t.voice.as_ref().unwrap().spoke, ["See you at eight"]);
    assert!(matches!(&t.phone.acts[0], Act::Record { i: 1, file, hold: false, .. } if file.ends_with("plan6-lent-sound.mp3"))); assert!(t.boss.seen.is_empty(), "recording alone sends nothing");
    assert!(t.go(step(Do::Tap, "Stop", "")).starts_with("on")); assert!(t.go(step(Do::Tap, "Send", "")).starts_with("on")); assert!(t.texts().contains("recorded in this run: a computer's voice says: \"See you at eight\""), "{}", t.texts());
}
/// A whole goal that records one sentence, and how it ended.
fn whole(t: &mut T, stopped: bool) -> Outcome {
    struct Plans(usize); impl Planner for Plans { fn plan(&mut self, _: &Situation) -> Result<Vec<Step>, String> { self.0 += 1; if self.0 == 1 { Ok(vec![rec("Record", "See you", ""), step(Do::Tap, "Stop", "")]) } else { Err("the model is down".into()) } } }
    struct Quiet(Option<std::sync::Arc<std::sync::atomic::AtomicBool>>); impl Owner for Quiet { fn approve(&mut self, _: &Approval) -> bool { false } fn hand_over(&mut self, _: &str, _: &mut dyn Device) -> Result<bool, String> { unreachable!() } fn ask(&mut self, _: &str) -> Option<String> { None } fn stopped(&self) -> bool { self.0.as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::SeqCst)) } }
    let flag = stopped.then(std::sync::Arc::default); t.phone.stop = flag.clone();
    Agent { rules: &t.rules, device: &mut t.phone, planner: &mut Plans(0), decider: None, ears: t.voice.as_mut().map(|e| e as &mut dyn Ears), owner: &mut Quiet(flag), log: &mut |_| {}, memory: None, job: None, pause: Default::default() }.run("Tell Dewi yes")
}
#[test] fn no_sound_stays_on_the_phone_when_the_goal_breaks_off() {
    for (how, fault, stop, held) in [("stopped", "", true, false), ("refused", "not_recording", false, false), ("lost", "gone", false, false), ("not allowed", "", false, true)] {
        let mut t = t(how); t.phone.fault = fault; t.phone.held = held; let o = whole(&mut t, stop); assert!(matches!(o, Outcome::Stopped(_)), "{how}: {o:?}"); assert_eq!(t.voice.as_ref().unwrap().spoke, ["See you"], "{how}"); assert_eq!(std::fs::read_dir(t.dir.join("phone")).unwrap().count(), 0, "{how}");
    }
}
#[test] fn the_next_sound_and_the_camera_are_tidied_up_too() {
    let mut t = t("tidy"); t.phone.fault = "not_recording"; for w in ["one", "two"] { t.go(rec("Record", w, "")); assert!(t.on_phone("sound.mp3").is_some(), "{w}: it may be tried once more"); } t.phone.fault = ""; t.go(rec("Record", "two", "")); assert_eq!(t.phone.heard, [b"MP3"]); assert_eq!(t.voice.as_ref().unwrap().spoke, ["one", "two"]);
    image::RgbImage::from_pixel(40, 30, image::Rgb([9, 90, 200])).save(t.dir.join("photos/wall.png")).unwrap(); t.go(step(Do::Camera, "", "wall.png")); assert!(t.on_phone("camera.jpg").is_some()); t.st = Session::default(); assert_eq!(std::fs::read_dir(t.dir.join("phone")).unwrap().count(), 0);
}
#[test] fn a_button_that_is_held_always_asks_first() {
    let mut t = t("hold"); t.phone.held = true; t.st.screen = t.phone.screen(); assert!(t.go(rec("Hold to record", "Yes", "")).starts_with("on: hold \"Hold to record\"")); let a = &t.boss.seen[0]; assert!(a.reasons[0].contains("as soon as the button is let go") && a.texts[0].contains("to be recorded: a computer's voice says: \"Yes\""), "{a:?}"); assert!(t.phone.sent && t.st.let_go == Some(false));
    let mut n = self::t("hold no"); n.boss.no = true; let r = n.go(Step { hold: true, ..rec("Record", "Yes", "") }); assert!(r.contains("did not approve"), "{r}"); assert!(n.phone.acts.is_empty());
}
#[test] fn a_message_is_written_spoken_and_sent_to_that_person_only() {
    let mut t = t("reply"); t.brain.0.push_back(json!({"text": "Yes, of course"})); t.st.voices.push("the voice message: \"Are you coming?\"".into()); assert!(t.go(rec("Record", "{reply}", "")).starts_with("not filled"));
    let r = t.go(Step { to: "voice".into(), ..step(Do::Reply, "Dewi", "say yes") }); assert!(r.contains("to be spoken with `record`"), "{r}"); let q = &t.brain.1[0]; assert!(q.contains("Are you coming?") && q.contains("a voice says it, in English"), "{q}"); assert!(t.phone.acts.is_empty(), "nothing is typed");
    assert!(t.go(step(Do::Await, "Dewi", "")).contains("not spoken and sent yet")); assert!(t.go(rec("Record", "{reply}", "")).starts_with("on")); assert!(t.st.out.is_empty());
    t.phone.who = "Budi"; t.phone.n += 1; t.st.screen = t.phone.screen(); let r = t.go(step(Do::Tap, "Send", "")); assert!(r.contains("for the chat with Dewi") && !t.phone.sent, "{r}");
    t.phone.who = "Dewi"; t.phone.n += 1; t.st.screen = t.phone.screen(); assert!(t.go(step(Do::Tap, "Send", "")).starts_with("on")); assert!(t.texts().contains("a voice message to Dewi"), "{}", t.texts()); assert_eq!((t.st.out.len(), t.st.out[0].text.as_str(), t.st.out[0].place.as_str()), (1, "Yes, of course", VOICE));
}
#[test] fn a_held_message_to_the_wrong_chat_is_not_recorded_and_the_right_one_counts_as_sent() {
    let mut t = t("held reply"); t.st.drafts.push(Draft { place: VOICE.into(), title: "Budi".into(), text: "Yes".into() }); let hold = |t: &str| Step { hold: true, ..rec("Record", t, "") }; assert!(t.go(hold("{reply}")).contains("for the chat with Budi")); assert!(t.phone.acts.is_empty() && t.boss.seen.is_empty());
    t.st.drafts.push(Draft { place: VOICE.into(), title: "Dewi".into(), text: "Yes".into() }); assert!(t.go(hold("{reply}")).starts_with("on")); assert_eq!(t.st.out[0].title, "Dewi");
}
#[test] fn a_deleted_recording_was_not_sent_and_a_permission_is_no_message() {
    let mut t = t("delete"); t.st.drafts.push(Draft { place: VOICE.into(), title: "Dewi".into(), text: "Yes".into() }); t.go(rec("Record", "{reply}", "")); assert!(t.go(step(Do::Tap, "Delete", "")).starts_with("on")); assert!(t.st.out.is_empty() && t.st.spoken.is_some());
    t.phone.system = true; t.phone.who = "Allow recording?"; t.phone.n += 1; t.st.screen = t.phone.screen(); assert!(t.go(step(Do::Tap, "Stop", "")).starts_with("on")); assert!(t.st.out.is_empty() && !t.texts().contains("recorded in this run"), "{}", t.texts());
}
#[test] fn own_recordings_are_found_by_name() {
    let mut t = t("own"); for f in ["Happy birthday.m4a", "deep/shop.mp3", "notes.txt", ".secret.mp3"] { std::fs::write(t.dir.join("own").join(f), f).unwrap(); }
    assert!(t.go(rec("Record", "", "happy birthday")).contains("your own recording Happy birthday.m4a")); assert_eq!(t.phone.heard.last().unwrap(), b"Happy birthday.m4a"); assert!(t.go(rec("Record", "", "shop.mp3")).starts_with("on")); assert_eq!(t.phone.heard.last().unwrap(), b"deep/shop.mp3");
    let r = t.go(rec("Record", "", "wedding")); assert!(r.contains("no recording called \"wedding\"") && r.contains("shop.mp3") && !r.contains("notes") && !r.contains("secret"), "{r}"); t.rules.voice.from.clear(); assert!(t.go(rec("Record", "", "x")).contains("set up no folder")); assert!(t.voice.as_ref().unwrap().spoke.is_empty());
}
#[test] fn it_says_why_nothing_can_be_recorded() {
    let mut t = t("cannot"); assert!(t.go(rec("Record", "", "")).contains("`record` needs `text`")); assert!(t.go(rec("Record", &"a".repeat(901), "")).contains("at most 900")); t.voice.as_mut().unwrap().mute = true; assert!(t.go(rec("Record", "x", "")).contains("could not speak the words: it could not be reached.")); t.voice = None; assert!(t.go(rec("Record", "x", "")).contains("No voice is set up"));
    t.rules.end = None; assert!(t.go(rec("Record", "x", "")).contains("Nothing can be recorded")); assert!(t.phone.acts.is_empty());
    let mut b = self::t("refused"); b.phone.fault = "not_recording"; assert!(b.go(rec("Record", "x", "")).contains("So nothing was recorded")); assert!(b.st.voiced.is_empty());
}
#[test] fn a_recording_that_broke_off_is_not_taken_for_whole() {
    let mut t = t("short"); t.phone.whole = false; assert!(t.go(rec("Record", "x", "")).contains("stopped before everything was heard")); assert!(t.go(Step { hold: true, ..rec("Record", "x", "") }).contains("tell the owner")); assert_eq!(t.phone.acts.len(), 2);
}
#[test] fn the_camera_sees_a_photo_of_the_owner() {
    let mut t = t("camera"); image::RgbImage::from_pixel(40, 30, image::Rgb([9, 90, 200])).save(t.dir.join("photos/wall.png")).unwrap(); let r = t.go(step(Do::Camera, "", "wall.png")); assert!(r.contains("cameras see this now: wall.png, photo of"), "{r}"); assert!(t.phone.drawn);
    let p = image::open(t.dir.join("phone/plan6-lent-camera.jpg")).unwrap(); assert_eq!((p.width(), p.height()), (1080, 1920)); assert!(t.go(step(Do::Camera, "", "wall.png")).contains("sees that already"), "asked for again, it goes on"); assert!(t.go(rec("Record", "", "")).contains("Only when the camera sees a video"));
    t.go(step(Do::Tap, "Send", "")); assert!(t.texts().contains("the camera sees: wall.png"), "{}", t.texts());
}
#[test] fn it_says_why_the_camera_sees_nothing() {
    let mut t = t("no camera"); assert!(t.go(step(Do::Camera, "", "")).contains("needs `text`")); assert!(t.go(step(Do::Camera, "", "a cat")).contains("no photos or videos")); std::fs::write(t.dir.join("photos/broken.jpg"), "x").unwrap(); assert!(t.go(step(Do::Camera, "", "broken.jpg")).contains("could not be opened"));
    image::RgbImage::new(9, 9).save(t.dir.join("photos/wall.png")).unwrap(); t.phone.fault = "no_camera"; assert!(t.go(step(Do::Camera, "", "wall.png")).contains("nothing can be shown to the camera")); assert!(t.st.sight.is_none()); t.rules.store = None; assert!(t.go(step(Do::Camera, "", "wall.png")).contains("no folder with photos"));
}
#[test] fn a_video_of_the_owner_is_made_ready_for_the_camera() {
    let mut t = t("video"); let f = t.dir.join("photos/rocket.mp4"); let made = std::process::Command::new("ffmpeg").args(["-v", "error", "-f", "lavfi", "-i", "testsrc=s=160x90:d=1", "-pix_fmt", "yuv420p"]).arg(&f).status(); if !made.is_ok_and(|s| s.success()) { eprintln!("ffmpeg is not here, so this was not tested"); return; }
    let r = t.go(step(Do::Camera, "", "rocket.mp4")); assert!(r.contains("rocket.mp4, video of") && r.contains("until `record`"), "{r}"); assert!(t.on_phone("camera.mp4").unwrap().len() > 1000); assert!(t.go(rec("Record", "", "")).contains("with its own sound"));
    image::RgbImage::new(9, 9).save(t.dir.join("photos/rocket.png")).unwrap(); t.brain.0 = [serde_json::json!({"best": [1]}), serde_json::json!({"chosen": [{"number": 1, "shows": "a rocket"}]})].into(); let r = t.go(step(Do::Camera, "", "my video of the rocket")); assert!(r.contains("rocket.mp4, video of"), "{r}"); assert!(!t.brain.1[0].contains("rocket.png"), "a photo is no video: {}", t.brain.1[0]);
}
#[test] fn a_video_is_recorded_with_its_own_sound() {
    let mut t = t("film"); t.st.sight = Some(("the rocket".into(), "rocket.mp4, video".into(), true)); assert!(t.go(rec("Record", "", "")).contains("the video, with its own sound: rocket.mp4")); assert!(matches!(&t.phone.acts[0], Act::Record { file, .. } if file.is_empty())); assert!(t.voice.as_ref().unwrap().spoke.is_empty()); t.go(step(Do::Tap, "Send", "")); assert!(t.boss.seen.last().unwrap().warnings.is_empty());
    let mut t = self::t("plain tap"); t.st.sight = Some(("the rocket".into(), "rocket.mp4, video".into(), true)); let r = t.go(step(Do::Tap, "Record", "")); assert!(r.contains("the video, with its own sound"), "{r}"); assert!(matches!(&t.phone.acts[..], [Act::Record { i: 1, .. }])); t.go(step(Do::Tap, "Record", "")); assert!(matches!(t.phone.acts[1], Act::Tap { i: 1 }), "the same button can stop it");
    let mut t = self::t("tapped and recorded"); t.st.sight = Some(("the rocket".into(), "rocket.mp4, video".into(), true)); t.go(step(Do::Tap, "Record", "")); assert_eq!(t.go(rec("the shutter", "", "")), "on: "); assert_eq!(t.phone.acts.len(), 1, "it is not pressed twice");
    let mut t = self::t("wrong button"); t.st.sight = Some(("the rocket".into(), "rocket.mp4, video".into(), true)); t.go(Step { element: Some(2), ..rec("the round shutter", "", "") }); assert!(matches!(&t.phone.acts[..], [Act::Record { i: 1, .. }]), "the button that says it records");
    let mut t = self::t("photo instead"); t.st.sight = Some(("the rocket".into(), "rocket.mp4, video".into(), true)); t.go(step(Do::Tap, "Send", "")); assert!(t.boss.seen[0].warnings[0].contains("may be a photo"), "{:?}", t.boss.seen[0].warnings);
}
#[test] fn a_voice_message_is_heard_and_written_down() {
    let mut t = t("hear"); t.voice.as_mut().unwrap().says = [Ok(Some("Are you coming at 8?".into())), Ok(None), Err("down".into())].into(); let h = || step(Do::Hear, "Play voice message", ""); t.phone.fault = "old_screen"; let r = t.go(h()); assert!(r.contains("not the owner's"), "{r}"); assert!(t.st.read[0].contains("Are you coming at 8?")); assert_eq!(t.st.voices, ["Play voice message: \"Are you coming at 8?\""]);
    assert!(t.go(h()).contains("nobody speaks")); assert!(t.go(h()).contains("could not write down the sound: ")); t.phone.peak = 0.0; assert!(t.go(h()).contains("nothing could be heard")); t.phone.fault = "deaf"; assert!(t.go(h()).contains("lost the connection")); t.voice = None; assert!(t.go(h()).contains("cannot be heard here"));
}
#[test] fn a_play_button_without_a_name_needs_the_owner() {
    let mut t = t("unnamed"); t.voice.as_mut().unwrap().says = [Ok(Some("Hi".into()))].into(); let h = || Step { element: Some(7), ..step(Do::Hear, "the arrow", "") }; assert!(t.go(h()).contains("written down")); assert!(t.boss.seen[0].action.starts_with("play and listen to")); t.boss.no = true; assert!(t.go(h()).contains("did not approve"));
}
#[test] fn a_check_of_the_owners_face_is_left_to_the_owner() { for w in ["Position your face in the frame", "Take a video selfie to confirm", "Verifikasi wajah kamu"] { let s = Screen { app: "app".into(), elements: vec![el(1, w), el(2, "Start")], ..Default::default() }; assert!(rules::owner_only(&Rules::default(), &s).is_some(), "{w}"); } }
#[test] fn a_window_over_the_chat_still_belongs_to_it() {
    let say = |t: &mut T| t.st.drafts.push(Draft { place: VOICE.into(), title: "Dewi".into(), text: "Yes".into() });
    let mut t = t("bar"); say(&mut t); assert!(t.go(step(Do::Tap, "Record", "")).contains("would record silence")); assert!(t.phone.acts.is_empty()); assert!(t.go(rec("Record", "{reply}", "")).starts_with("on"));
    let show = |t: &mut T, who, bar| { t.phone.who = who; t.phone.bar = bar; t.phone.n += 1; t.st.screen = t.phone.screen(); }; show(&mut t, "Budi", false); assert!(t.go(step(Do::Tap, "Send", "")).contains("for the chat with Dewi"), "another chat"); show(&mut t, "", true); assert!(t.go(step(Do::Tap, "Send", "")).starts_with("on")); assert!(t.texts().contains("a voice message to Dewi"), "{}", t.texts()); assert_eq!(t.st.out.len(), 1); assert!(!silent(&t.st, 1));
    let mut t = self::t("bar of another"); say(&mut t); show(&mut t, "Budi", false); t.go(rec("Record", "{reply}", "")); show(&mut t, "", true); assert!(t.go(step(Do::Tap, "Send", "")).contains("for the chat with Dewi"), "it was not recorded in her chat");
}
#[test] fn what_letting_go_has_sent_is_not_sent_again() {
    let left = |targets: &[&str], knew: bool| { let mut p: VecDeque<Step> = targets.iter().map(|t| step(if *t == "the message" { Do::Check } else { Do::Tap }, t, "")).collect(); sent_already(&mut p, knew); p.iter().map(|s| s.target.clone()).collect::<Vec<_>>() };
    assert_eq!(left(&["the round button", "Send", "the message", "Back"], false), ["the message", "Back"]); assert_eq!(left(&["Send", "the message"], true), ["the message"]); assert_eq!(left(&["Back", "Send"], true), ["Back", "Send"]);
}
