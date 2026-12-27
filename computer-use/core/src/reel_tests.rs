use super::*;
use crate::{files::{End, Keep}, owner::Approval};
use std::{path::Path, process::{Command, Stdio}};

struct No; impl Device for No { fn look(&mut self, _: bool) -> Result<(Screen, Option<Shot>), DeviceError> { unreachable!() } fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { unreachable!() } fn text(&mut self, _: usize, _: u64) -> Result<String, DeviceError> { unreachable!() } fn act(&mut self, _: &Act, _: u64, _: bool) -> Result<Acted, DeviceError> { unreachable!() } }
/// The answer of the owner, and what they were asked.
struct Boss(bool, Vec<Approval>); impl Owner for Boss { fn approve(&mut self, a: &Approval) -> bool { self.1.push(a.clone()); self.0 } fn hand_over(&mut self, _: &str, _: &mut dyn Device) -> Result<bool, String> { unreachable!() } fn ask(&mut self, _: &str) -> Option<String> { unreachable!() } }
struct Chooses(Vec<Value>, Vec<(String, usize)>); impl Planner for Chooses { fn plan(&mut self, _: &Situation) -> Result<Vec<Step>, String> { unreachable!() } fn answer(&mut self, t: &Task) -> Result<Value, String> { self.1.push((t.text.clone(), t.shots.len())); if self.0.is_empty() { Err("no answer".into()) } else { Ok(self.0.remove(0)) } } }
struct T { dir: PathBuf, st: Session, mind: Chooses, boss: Boss, rules: Rules } impl Drop for T { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }
fn have() -> bool { let h = Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok(); if !h { eprintln!("ffmpeg is not here, so this was not tested"); } h }
fn ff(a: &str, to: &Path) { assert!(Command::new("ffmpeg").args(["-v", "error", "-y"]).args(a.split(' ')).arg(to).status().unwrap().success()); }
/// Three posts: a screen of red then green whose post is the part in the middle, with a tone; a blue picture; a status for friends.
fn t(name: &str, says: Vec<Value>, yes: bool) -> T {
    let dir = std::env::temp_dir().join(format!("plan6 reel {name} {}", std::process::id())); let _ = std::fs::remove_dir_all(&dir); std::fs::create_dir_all(dir.join("kept")).unwrap(); let k = dir.join("kept");
    ff("-f lavfi -i color=red:s=200x400:d=4 -f lavfi -i color=lime:s=200x400:d=4 -f lavfi -i sine=440:d=8 -filter_complex [0:v][1:v]concat=n=2,drawbox=0:0:200:100:white:fill -pix_fmt yuv420p", &k.join("a.mp4")); image::RgbImage::from_pixel(100, 200, image::Rgb([0, 0, 250])).save(k.join("b.jpg")).unwrap();
    let post = |n: usize, by: &str, app: &str, f: Value, l: bool| json!({"number": n, "author": by, "handle": if by == "kopi" { json!("kopi.id") } else { Value::Null }, "app": app, "about": "a deal", "caption": format!("{by} 5{n}% off"), "facts": [{"name": "discount", "value": format!("5{n}%")}], "seen": 1000, "files": [f], "limited": l});
    let st = Session { goal: "collect the discounts into one reel".into(), screen: Screen { app: "tiktok".into(), ..Default::default() }, posts: vec![post(1, "kopi", "tiktok", json!({"file": "a.mp4", "seconds": 8.0, "crop": [0.0, 0.25, 1.0, 1.0]}), false), post(2, "roti", "com.instagram.android", json!({"file": "b.jpg"}), false), post(3, "Rina", "com.whatsapp", json!({"file": "a.mp4", "from": 4.0, "seconds": 3.0}), true), json!({"number": 4, "author": "x", "app": "tiktok"})], ..Default::default() };
    T { rules: Rules { keep: Some(Keep { dir: k, end: Some(End::Here(dir.join("phone"))), sound: true, others: false }), ..Default::default() }, dir, st, mind: Chooses(says, vec![]), boss: Boss(yes, vec![]) }
}
impl T {
    fn go(&mut self, to: &str, count: usize) -> String { let mut a = Agent { rules: &self.rules, device: &mut No, planner: &mut self.mind, decider: None, ears: None, owner: &mut self.boss, log: &mut |_| {}, memory: None, job: None, pause: Default::default() }; match a.compile(Step { what: Do::Compile, to: to.into(), count, text: "Discounts".into(), ..Default::default() }, &mut self.st).unwrap() { Next::Replan(w) => w, _ => panic!() } }
    fn there(&self) -> Vec<PathBuf> { let mut v: Vec<PathBuf> = std::fs::read_dir(self.dir.join("phone/Pictures/Plan6")).into_iter().flatten().flatten().map(|f| f.path()).collect(); v.sort(); v }
}
fn clip(post: usize, from: f64, to: f64) -> Value { json!({"post": post, "file": 1, "from": from, "to": to, "shows": format!("5{post}% off")}) }
fn color(p: &Path, at: f64, x: u32, y: u32) -> [u8; 3] { let o = p.with_extension("one.png"); assert!(Command::new("ffmpeg").args(["-v", "error", "-y", "-ss", &at.to_string(), "-i"]).arg(p).args(["-frames:v", "1"]).arg(&o).status().unwrap().success()); let c = image::open(&o).unwrap().to_rgb8().get_pixel(x, y).0; let _ = std::fs::remove_file(o); c }

#[test] fn clips_and_pictures_become_one_reel_with_their_sound() {
    if !have() { return; } let mut t = t("made", vec![json!({"clips": [clip(1, 3.0, 5.0), {"post": 2, "file": 1, "shows": "52% off"}]})], false); let r = t.go("9:16 video", 30); assert!(r.contains("5 seconds long") && r.contains("@kopi.id: 51% off; then roti: 52% off"), "{r}"); assert!(t.boss.1.is_empty());
    let (text, shots) = &t.mind.1[0]; assert_eq!(*shots, 3); for w in ["Today is 20", "at most 30 seconds", "Post 1 by @kopi.id (tiktok)", "File 1: a video, 8 s", "File 1: a picture", "kopi 51% off"] { assert!(text.contains(w), "{w}: {text}"); } assert!(!text.contains("Post 4") && !text.contains(&t.dir.display().to_string()));
    let v = t.there(); assert_eq!(v.len(), 1); let f = t.dir.join("made.mp4"); std::fs::rename(&v[0], &f).unwrap(); assert_eq!(std::fs::read_dir(t.dir.join("kept")).unwrap().count(), 3, "a copy is kept");
    let near = |c: [u8; 3], w: [i32; 3]| c.iter().zip(w).all(|(a, b)| (*a as i32 - b).abs() < 60); let at = |s, y| color(&f, s, 540, y); assert!(near(at(0.5, 960), [250, 0, 0]), "{:?}", at(0.5, 960)); assert!(near(at(1.6, 960), [0, 250, 0]), "{:?}", at(1.6, 960)); assert!(near(at(3.5, 960), [0, 0, 250])); assert!(!near(at(0.5, 250), [250, 250, 250]), "the bar above the post is not part of it");
    let o = Command::new("ffmpeg").args(["-v", "info", "-i"]).arg(&f).args(["-t", "2", "-af", "volumedetect", "-vn", "-f", "null", "-"]).output().unwrap(); let o = String::from_utf8_lossy(&o.stderr).into_owned(); let loud: f64 = o.split("mean_volume: ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap(); assert!(loud > -25.0, "{loud}"); assert!(o.contains("1080x1920"));
    assert_eq!(t.st.sources, [("@kopi.id".into(), "tiktok".into()), ("roti".into(), "com.instagram.android".into())]); assert_eq!(t.st.media.len(), 1); assert!(t.go("9:16 video", 30).contains("made already"));
}
#[test] fn the_sound_stays_where_it_was() {
    if !have() { return; } let mut t = t("sync", vec![json!({"clips": [clip(1, 0.0, 5.0)]})], false); let a = t.dir.join("kept/a.mp4"); // white at 3 s, a tone at 3 s, and the sound track itself only begins at 0.5 s
    ff("-f lavfi -i color=black:s=200x400:d=6 -itsoffset 0.5 -f lavfi -i sine=440:d=5.5 -filter_complex [0:v]drawbox=0:0:200:400:white:fill:enable='gte(t,3)'[v];[1:a]volume=0:enable='lt(t,3)'[a] -map [v] -map [a] -pix_fmt yuv420p", &a);
    t.go("9:16 video", 30); let f = t.dir.join("made.mp4"); std::fs::rename(&t.there()[0], &f).unwrap(); let o = Command::new("ffmpeg").args(["-v", "info", "-i"]).arg(&f).args(["-af", "silencedetect=n=-40dB:d=0.5", "-vf", "blackdetect=d=0.5", "-f", "null", "-"]).output().unwrap(); let o = String::from_utf8_lossy(&o.stderr).into_owned(); let after = |w: &str| -> f64 { o.split(w).nth(1).unwrap_or_else(|| panic!("{o}")).split_whitespace().next().unwrap().parse().unwrap() };
    let (tone, light) = (after("silence_end: "), after("black_end:")); assert!((light - 3.0).abs() < 0.1 && (tone - light).abs() < 0.1, "{tone} {light}");
}
#[test] fn slides_are_pictures_in_their_shape() {
    if !have() { return; } let mut t = t("slides", vec![json!({"clips": [clip(2, 0.0, 0.0), clip(1, 6.0, 7.0)]})], false); let r = t.go("4:5 slides", 0); assert!(r.contains("2 clips of 2 accounts"), "{r}"); let v = t.there(); assert_eq!(v.len(), 2); assert!(v.iter().all(|p| image::open(p).is_ok_and(|i| (i.width(), i.height()) == (1080, 1350))), "{v:?}"); let c = image::open(&v[1]).unwrap().to_rgb8().get_pixel(540, 700).0; assert!(c[1] > 200 && c[0] < 60, "{c:?}");
}
#[test] fn what_friends_only_saw_needs_the_owner() {
    if !have() { return; } let v = || vec![json!({"clips": [clip(3, 0.0, 2.0)]})]; let mut a = t("no", v(), false); let r = a.go("", 0); assert!(r.contains("did not allow the use of: Rina in com.whatsapp"), "{r}"); assert!(a.there().is_empty()); assert_eq!(a.boss.1.len(), 1); assert!(a.boss.1[0].always.is_none() && a.boss.1[0].reasons[0].contains("did not show them to everyone"));
    let mut b = t("yes", v(), true); assert!(b.go("", 0).contains("2 seconds long")); let f = b.dir.join("f.mp4"); std::fs::rename(&b.there()[0], &f).unwrap(); let c = color(&f, 0.3, 540, 960); assert!(c[1] > 200 && c[0] < 60, "its part begins at 4 s: {c:?}");
}
#[test] fn wrong_choices_are_asked_again_and_nothing_is_said() {
    if !have() { return; } let mut a = t("again", vec![json!({"clips": [clip(4, 0.0, 2.0)]}), json!({"clips": [clip(1, 7.8, 9.0)]}), json!({"clips": []})], true); let r = a.go("", 0); assert!(r.contains("None of the kept posts fits"), "{r}"); assert!(a.mind.1[1].0.contains("no post 4") && a.mind.1[2].0.contains("too short"));
    let mut b = t("long", vec![json!({"clips": [clip(1, 0.0, 8.0)]}); 3], true); assert!(b.go("", 5).contains("8 seconds long, but at most 5")); let mut c = t("none", vec![], true); assert!(c.go("", 0).contains("could not be chosen by the model: it could not be reached.")); c.st.posts.clear(); assert!(c.go("", 0).contains("`watch` them again with `to` = \"keep\"")); c.rules.keep = None; assert!(c.go("", 0).contains("Nothing can be compiled"));
}
#[test] fn no_clip_runs_longer_than_the_video_before_it_repeats() { let p = [json!({"files": [{"file": "a", "seconds": 20.0, "loop": 6.0}]})]; let c = chosen(&json!({"clips": [clip(1, 2.0, 15.0)]}), &p, &[0], true, 60.0).unwrap(); assert_eq!(c[0].part, Some((2.0, 8.0))); }
#[test] fn an_account_is_named_once() { let mut v = vec![]; for (n, a) in [("kopi", "x"), ("@Kopi", "x"), ("kopi", "x"), ("kopi", "y")] { name_source(&mut v, (n.into(), a.into())); } assert_eq!(v, [("@Kopi".to_string(), "x".to_string()), ("kopi".into(), "y".into())]); }
