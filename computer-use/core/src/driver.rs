//! Our own drivers: programs on the phone or on the desktop that talk in JSON lines.
use crate::{appium::Appium, config::{Config, DesktopConfig, PhoneConfig, Target}, device::*, screen::{Kind, Screen, Shot}};
use serde_json::{json, Value};
use std::{fs::File, io::{BufRead, BufReader, Read, Write}, path::Path, process::{Child, Command, Stdio}, sync::mpsc::{channel, Receiver}, time::Duration};

/// Reach the device that the settings name, and again whenever the connection breaks.
pub fn connect(cfg: &Config) -> Result<Box<dyn Device>, String> { let cfg = cfg.clone(); Ok(Box::new(crate::steady::Steady::new(Box::new(move || once(&cfg)))?)) }
fn once(cfg: &Config) -> Result<Box<dyn Device>, String> {
    Ok(match cfg.target() {
        Target::Phone(PhoneConfig::Appium { url, capabilities }) => Box::new(Appium::start(url, capabilities)?),
        Target::Phone(p) => Box::new(Driver::start(p, Path::new(cfg.driver.as_deref().unwrap_or("android/driver/bin/driver.jar")))?),
        Target::Desktop(d) => Box::new(Driver::desktop(d, cfg.driver.as_deref())?),
    })
}

/// A connection to one of them.
pub struct Driver { out: Box<dyn Write>, lines: Receiver<String>, child: Option<Child>, id: u64, broken: bool, kind: Kind }
const ON_PHONE: &str = "/data/local/tmp/plan6-driver.jar";
const REPLY: Duration = Duration::from_secs(40);
/// Opening an app takes longest: a slow computer can need a minute until its window is there.
const OPENED: Duration = Duration::from_secs(90);

impl Driver {
    /// Copy the driver to the phone and start it.
    pub fn start(cfg: &PhoneConfig, jar: &Path) -> Result<Driver, String> {
        let file = || File::open(jar).map_err(|e| format!("{}: {e}. Run android/driver/build.sh first", jar.display())); file()?;
        let ran = |c: &mut Command| { let o = c.output().map_err(|e| format!("{:?}: {e}", c.get_program()))?; if o.status.success() { Ok(()) } else { Err(format!("could not copy the driver to the phone: {}", String::from_utf8_lossy(&o.stderr).trim())) } };
        let start = format!("CLASSPATH={ON_PHONE} exec app_process / plan6.Driver");
        let d = match cfg {
            PhoneConfig::Appium { .. } => return Err("Appium brings its own driver".into()),
            PhoneConfig::Adb { serial } => { if serial.contains(':') { let _ = Command::new("adb").args(["connect", serial]).output(); } // a phone in the network can drop off
                ran(Command::new("adb").args(["-s", serial, "push"]).arg(jar).arg(ON_PHONE))?; spawn(Command::new("adb").args(["-s", serial, "shell", "-T", &start]))? }
            PhoneConfig::Container { name, runtime } => {
                if !good_name(name) { return Err("bad phone name".into()); }
                let run = Path::new(runtime).join("run").join(name); if run.join("paused").exists() { return Err(format!("{name} is paused for its owner")); }
                let engine = std::fs::read_to_string(run.join("engine")).map_err(|_| format!("there is no phone {name} in {runtime}; start it with boot.sh"))?;
                ran(Command::new("docker").args(["exec", "-i", name, "/system/bin/sh", "-c", &format!("cat > {ON_PHONE}")]).stdin(file()?))?;
                if engine.trim() == "kernel" { spawn(Command::new("docker").args(["exec", "-i", name, "/system/bin/sh", "-c", &start]))? } else { through_broker(&run, name, &start)? }
            }
        };
        d.greet()
    }
    /// Start our program on a desktop: this computer's own, or one in a container.
    pub fn desktop(cfg: &DesktopConfig, program: Option<&str>) -> Result<Driver, String> {
        match cfg {
            DesktopConfig::Here { quiet } => { let p = program.map_or_else(beside, |p| p.into()); spawn(Command::new(&p).args(["--quiet", &quiet.to_string()])).map_err(|e| format!("{}: {e}. Build it with: cargo build --release", p.display()))? }
            DesktopConfig::Container { name } => { if !good_name(name) { return Err("bad desktop name".into()); } spawn(Command::new(engine()).args(["exec", "-i", name, "plan6-desktop-here"]))? }
        }.greet().map_err(|e| if let DesktopConfig::Container { name } = cfg { format!("{e}. Is the desktop {name} running? Start it with desktop/linux/start.sh {name}") } else { e })
    }
    /// The first line says what is at the other end, or why it cannot work.
    fn greet(mut self) -> Result<Driver, String> {
        let h = self.line(REPLY).map_err(|e| format!("the driver did not start: {e}"))?;
        if h["ready"] != true || h["protocol"] != 1 { return Err(format!("the driver did not start: {}", h["why"].as_str().map_or_else(|| h.to_string(), String::from))); }
        if !h["device"].is_null() { self.kind = serde_json::from_value(h["device"].clone()).map_err(|_| format!("unknown kind of device: {}", h["device"]))?; } Ok(self)
    }
    /// Talk to a driver over any pair of streams.
    pub fn over(input: Box<dyn Read + Send>, out: Box<dyn Write>, child: Option<Child>) -> Driver {
        let (tx, lines) = channel(); std::thread::spawn(move || for l in BufReader::new(input).lines() { if l.map(|l| tx.send(l)).is_err() { break; } });
        Driver { out, lines, child, id: 0, broken: false, kind: Kind::Android }
    }
    fn line(&mut self, t: Duration) -> Result<Value, String> { let l = self.lines.recv_timeout(t).map_err(|_| "no answer".to_string())?; serde_json::from_str(&l).map_err(|_| format!("unexpected answer: {}", l.chars().take(200).collect::<String>())) }
    fn send(&mut self, mut q: Value) -> Result<Value, DeviceError> {
        if self.broken { return Err(DeviceError::Lost("the connection is broken".into())); }
        self.id += 1; q["id"] = json!(self.id);
        let r = self.out.write_all(format!("{q}\n").as_bytes()).and_then(|_| self.out.flush()).map_err(|e| e.to_string()).and_then(|_| self.line(if matches!(q["kind"].as_str(), Some("open" | "link")) { OPENED } else { REPLY })).and_then(|r| if r["id"] == self.id { Ok(r) } else { Err("an answer to another question".into()) });
        let r = r.map_err(|e| { self.broken = true; DeviceError::Lost(e) })?; // answers could be out of step from here on
        let Some(code) = r["error"].as_str() else { return Ok(r) }; let why = r["why"].as_str().unwrap_or(code).to_string();
        // For these the device may already have done part of it.
        if code == "failed" || code == "input_refused" { return Err(DeviceError::Lost(why)); }
        Err(DeviceError::Refused { code: code.into(), why, screen: screen(&r, self.kind).ok().map(Box::new) })
    }
}
pub(crate) fn good_name(n: &str) -> bool { !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !n.starts_with(['.', '-']) }
fn spawn(c: &mut Command) -> Result<Driver, String> { let mut c = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?; Ok(Driver::over(Box::new(c.stdout.take().unwrap()), Box::new(c.stdin.take().unwrap()), Some(c))) }
/// Our program for the desktop lies next to this one. If not, the system looks for it.
fn beside() -> std::path::PathBuf { let n = if cfg!(windows) { "plan6-desktop.exe" } else { "plan6-desktop" }; std::env::current_exe().ok().map(|p| p.with_file_name(n)).filter(|p| p.exists()).unwrap_or_else(|| n.into()) }
/// Docker, or Podman where there is no Docker.
pub(crate) fn engine() -> &'static str { let has = |n: &str| Command::new(n).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()); if !has("docker") && has("podman") { "podman" } else { "docker" } }
/// Only programs that the broker starts can reach Android's services.
#[cfg(target_os = "linux")]
fn through_broker(run: &Path, name: &str, start: &str) -> Result<Driver, String> {
    use std::os::{fd::AsRawFd, unix::net::UnixStream}; let dir = File::open(run).map_err(|e| e.to_string())?; // socket paths are length-limited, so go through the open folder
    let mut s = UnixStream::connect(format!("/proc/self/fd/{}/ctl.sock", dir.as_raw_fd())).map_err(|e| format!("{name} does not answer: {e}"))?;
    s.write_all(format!("@{start}\n").as_bytes()).map_err(|e| e.to_string())?; Ok(Driver::over(Box::new(s.try_clone().map_err(|e| e.to_string())?), Box::new(s), None))
}
/// Run a command in a phone of our own that needs Android's services, and return what it prints.
#[cfg(target_os = "linux")]
pub(crate) fn command(runtime: &str, name: &str, cmd: &str) -> Result<String, String> {
    use std::os::{fd::AsRawFd, unix::net::UnixStream}; let run = Path::new(runtime).join("run").join(name); let bad = |e: std::io::Error| e.to_string();
    if std::fs::read_to_string(run.join("engine")).map_err(bad)?.trim() == "kernel" { let o = Command::new("docker").args(["exec", name, "/system/bin/sh", "-c", cmd]).output().map_err(bad)?; return Ok(String::from_utf8_lossy(&o.stdout).into()); }
    let dir = File::open(run).map_err(bad)?; let mut s = UnixStream::connect(format!("/proc/self/fd/{}/ctl.sock", dir.as_raw_fd())).map_err(bad)?; s.set_read_timeout(Some(Duration::from_secs(60))).map_err(bad)?;
    s.write_all(format!("{cmd}\n").as_bytes()).map_err(bad)?; let mut o = String::new(); s.read_to_string(&mut o).map_err(bad)?; Ok(o)
}
#[cfg(not(target_os = "linux"))]
pub(crate) fn command(_: &str, _: &str, _: &str) -> Result<String, String> { Err("this phone can only be reached from Linux".into()) }
#[cfg(not(target_os = "linux"))]
fn through_broker(_: &Path, _: &str, _: &str) -> Result<Driver, String> { Err("this phone can only be reached from Linux; on a Mac use ./toolbox.sh plan6".into()) }
fn screen(r: &Value, kind: Kind) -> Result<Screen, DeviceError> { serde_json::from_value(r["screen"].clone()).map(|s| Screen { kind, ..s }).map_err(|e| DeviceError::Lost(format!("unreadable screen: {e}"))) }
fn seen(r: &Value, kind: Kind) -> Result<(Screen, Option<Shot>), DeviceError> { let s = screen(r, kind)?; let p = r["shot"].as_str().map(|j| Shot { jpeg: j.into(), size: serde_json::from_value(r["shot_size"].clone()).unwrap_or(s.size) }); Ok((s, p)) }
impl Device for Driver {
    fn kind(&self) -> Kind { self.kind }
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { let r = self.send(json!({"cmd": "look", "shot": shot}))?; seen(&r, self.kind) }
    fn view(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { if !self.kind.desktop() { return self.look(shot); } let r = self.send(json!({"cmd": "look", "shot": shot, "whole": true}))?; seen(&r, self.kind) }
    fn wait(&mut self, ms: u64) -> Result<Screen, DeviceError> { let r = self.send(json!({"cmd": "wait", "ms": ms}))?; screen(&r, self.kind) }
    fn text(&mut self, i: usize, number: u64) -> Result<String, DeviceError> { Ok(self.send(json!({"cmd": "text", "i": i, "screen": number}))?["text"].as_str().unwrap_or_default().into()) }
    fn act(&mut self, act: &Act, number: u64, exact: bool) -> Result<Acted, DeviceError> {
        let mut q = serde_json::to_value(act).map_err(|e| DeviceError::Lost(e.to_string()))?; q["cmd"] = json!("act"); q["screen"] = json!(number); q["exact"] = json!(exact);
        let r = self.send(q)?; Ok(Acted { screen: screen(&r, self.kind)?, changed: r["changed"] == true, typed: r["typed"].as_bool() })
    }
    fn apps(&mut self) -> Result<Vec<String>, DeviceError> { let r = self.send(json!({"cmd": "apps"}))?; Ok(serde_json::from_value(r["apps"].clone()).unwrap_or_default()) }
    fn listen(&mut self, ms: u64) -> Result<Sound, DeviceError> {
        let r = self.send(json!({"cmd": "listen", "ms": ms}))?; let bad = || DeviceError::Lost("the driver sent no sound".into());
        Ok(Sound { wav: r["wav"].as_str().ok_or_else(bad)?.into(), peak: r["peak"].as_f64().ok_or_else(bad)? })
    }
    fn film(&mut self, ms: u64, every: u64) -> Result<Film, DeviceError> {
        if self.kind.desktop() { let mut f = Film::default(); let start = std::time::Instant::now(); for k in 0..ms.div_ceil(every.max(1)) { std::thread::sleep(Duration::from_millis(k * every).saturating_sub(start.elapsed())); f.shots.extend(self.look(true)?.1); } return Ok(f); }
        let r = self.send(json!({"cmd": "film", "ms": ms, "every": every}))?; let shots = r["shots"].as_array().ok_or(DeviceError::Lost("the driver sent no pictures".into()))?;
        Ok(Film { shots: shots.iter().filter_map(|s| Some(Shot { jpeg: s["shot"].as_str()?.into(), size: serde_json::from_value(s["shot_size"].clone()).ok()? })).collect(), sound: r["sound"]["wav"].as_str().map(|w| Sound { wav: w.into(), peak: r["sound"]["peak"].as_f64().unwrap_or(0.0) }) })
    }
    fn hand(&mut self, h: &Hand) -> Result<(), DeviceError> { let mut q = serde_json::to_value(h).map_err(|e| DeviceError::Lost(e.to_string()))?; q["cmd"] = json!("hand"); self.send(q).map(|_| ()) }
}
impl Drop for Driver { fn drop(&mut self) { if let Some(c) = &mut self.child { let _ = c.kill(); let _ = c.wait(); } } }

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    /// A driver that gives these answers, and what it was sent.
    fn fake(answers: &'static [&'static str]) -> (Driver, Receiver<String>) {
        let (a, b) = UnixStream::pair().unwrap(); let (tx, rx) = channel(); let mut w = b.try_clone().unwrap();
        std::thread::spawn(move || for (l, a) in BufReader::new(b).lines().zip(answers) { let _ = tx.send(l.unwrap()); let _ = writeln!(w, "{a}"); }); (Driver::over(Box::new(a.try_clone().unwrap()), Box::new(a), None), rx)
    }
    const S: &str = r#"{"id":1,"changed":true,"typed":true,"screen":{"number":5,"app":"a","size":[720,1280],"elements":[{"i":1,"kind":"Button","box":[1,2,3,4],"text":"Hi","tap":true,"new_field":1}]}}"#;
    #[test] fn a_film_has_pictures_and_maybe_sound() {
        let (mut d, _rx) = fake(&[r#"{"shots":[{"shot":"QQ","shot_size":[3,4]},{}],"sound":{"wav":"UklG","peak":0.5},"id":1}"#, r#"{"shots":[],"no_sound":"too old","id":2}"#, r#"{"id":3}"#]);
        assert_eq!(d.film(3000, 1000).unwrap(), Film { shots: vec![Shot { jpeg: "QQ".into(), size: [3, 4] }], sound: Some(Sound { wav: "UklG".into(), peak: 0.5 }) }); assert_eq!(d.film(1, 1).unwrap(), Film::default()); assert!(matches!(d.film(1, 1), Err(DeviceError::Lost(_))));
    }
    #[test] fn a_recording_comes_with_its_loudness() {
        let (mut d, rx) = fake(&[r#"{"wav":"UklG","peak":0.25,"id":1}"#, r#"{"error":"no_sound","why":"too old","id":2}"#, r#"{"id":3}"#]);
        assert_eq!(d.listen(9000).unwrap(), Sound { wav: "UklG".into(), peak: 0.25 }); assert!(matches!(d.listen(1), Err(DeviceError::Refused { why, .. }) if why == "too old")); assert!(matches!(d.listen(1), Err(DeviceError::Lost(_))));
        let q: Value = serde_json::from_str(&rx.recv().unwrap()).unwrap(); assert_eq!((q["cmd"].as_str(), q["ms"].as_u64()), (Some("listen"), Some(9000)));
    }
    #[test] fn actions_are_sent_as_the_driver_expects() { let (mut d, rx) = fake(&[S]); let a = d.act(&Act::Type { i: 1, text: "x\ny".into() }, 4, true).unwrap(); assert_eq!((a.screen.number, a.changed, a.typed, a.screen.elements[0].area), (5, true, Some(true), [1, 2, 3, 4])); let q: Value = serde_json::from_str(&rx.recv().unwrap()).unwrap(); assert_eq!(q, json!({"id": 1, "cmd": "act", "kind": "type", "i": 1, "text": "x\ny", "screen": 4, "exact": true})); }
    #[test] fn a_tap_on_a_point_is_a_tap() { assert_eq!(serde_json::to_value(Act::TapAt { x: 1, y: 2 }).unwrap(), json!({"kind": "tap", "x": 1, "y": 2})); assert_eq!(serde_json::to_value(Act::HideKeyboard).unwrap(), json!({"kind": "hide_keyboard"})); }
    #[test] fn refusals_are_safe_and_failures_are_not() {
        let (mut d, _r) = fake(&[r#"{"id":1,"error":"old_screen","why":"w","screen":{"number":9}}"#, r#"{"id":2,"error":"failed","why":"w"}"#, r#"{"id":3,"error":"input_refused","why":"w"}"#]); let a = Act::Tap { i: 1 };
        assert!(matches!(d.act(&a, 1, true), Err(DeviceError::Refused { code, screen: Some(s), .. }) if code == "old_screen" && s.number == 9)); for _ in 0..2 { assert!(matches!(d.act(&a, 1, true), Err(DeviceError::Lost(_)))); }
    }
    #[test] fn an_app_that_did_not_open_is_no_broken_connection() {
        let a = Act::Open { app: "a".into() }; for (code, lost) in [("not_opened", false), ("no_app", false), ("failed", true), ("input_refused", true)] { let l: &'static str = Box::leak(format!(r#"{{"id":1,"error":"{code}","why":"w"}}"#).into_boxed_str()); let (mut d, _r) = fake(Box::leak(Box::new([l]))); assert_eq!(matches!(d.act(&a, 1, false), Err(DeviceError::Lost(_))), lost, "{code}"); }
    }
    #[test] fn a_wrong_or_missing_answer_breaks_the_connection_for_good() { let (mut d, _r) = fake(&[r#"{"id":7}"#, S]); assert!(matches!(d.wait(1), Err(DeviceError::Lost(_)))); assert!(matches!(d.wait(1), Err(DeviceError::Lost(w)) if w.contains("broken"))); let (mut d, _r) = fake(&[]); assert!(matches!(d.wait(1), Err(DeviceError::Lost(_)))); }
    #[test] fn a_desktop_says_what_it_is() {
        let hello = |l: &str| { let (a, b) = UnixStream::pair().unwrap(); (&b).write_all(format!("{l}\n").as_bytes()).unwrap(); Driver::over(Box::new(a.try_clone().unwrap()), Box::new(a), None).greet() };
        for (n, k) in [("linux", Kind::Linux), ("macos", Kind::Macos), ("windows", Kind::Windows), ("android", Kind::Android)] { assert_eq!(hello(&json!({"ready": true, "protocol": 1, "device": n}).to_string()).ok().unwrap().kind(), k); }
        assert_eq!(hello(r#"{"ready":true,"protocol":1}"#).ok().unwrap().kind(), Kind::Android);
        for (l, w) in [(r#"{"ready":false,"why":"allow Accessibility"}"#, "allow Accessibility"), (r#"{"ready":true,"protocol":2}"#, "did not start"), (r#"{"ready":true,"protocol":1,"device":"toaster"}"#, "unknown kind")] { let e = hello(l).err().unwrap(); assert!(e.contains(w), "{e}"); }
    }
    #[test] fn a_takeover_sees_the_whole_desktop() {
        let asks = |kind, view: bool| { let (mut d, rx) = fake(&[S]); d.kind = kind; let s = if view { d.view(false) } else { d.look(false) }.unwrap().0; assert_eq!(s.kind, kind); rx.recv().unwrap().contains("\"whole\":true") };
        assert!(asks(Kind::Linux, true)); assert!(!asks(Kind::Linux, false)); assert!(!asks(Kind::Android, true));
    }
    #[test] fn desktops_are_started_by_name_or_program() {
        assert!(Driver::desktop(&DesktopConfig::Container { name: "--rm".into() }, None).err().unwrap().contains("bad desktop name")); let e = Driver::desktop(&DesktopConfig::Here { quiet: 5 }, Some("/nowhere/plan6-desktop")).err().unwrap(); assert!(e.contains("/nowhere") && e.contains("cargo build"), "{e}");
        let p = std::env::temp_dir().join(format!("plan6-fake-desktop-{}", std::process::id())); std::fs::write(&p, "#!/bin/sh\n[ \"$1 $2\" = '--quiet 7' ] && echo '{\"ready\":true,\"protocol\":1,\"device\":\"linux\"}'\ncat >/dev/null\n").unwrap(); use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(Driver::desktop(&DesktopConfig::Here { quiet: 7 }, p.to_str()).ok().unwrap().kind(), Kind::Linux); assert!(Driver::desktop(&DesktopConfig::Here { quiet: 8 }, p.to_str()).is_err()); let _ = std::fs::remove_file(p); assert!(good_name("desk1") && !good_name("a b") && !good_name("")); assert!(beside().to_str().unwrap().contains("plan6-desktop"));
    }
}
