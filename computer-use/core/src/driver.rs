//! Our own drivers: programs on the phone or on the desktop that talk in JSON lines.
use crate::{appium::Appium, config::{Config, DesktopConfig, PhoneConfig, Target}, device::*, marks::Marks, screen::{Kind, Screen, Shot}, stop};
use serde_json::{json, Value};
use std::{fs::File, io::{BufRead, BufReader, Read, Write}, path::Path, process::{Child, Command, Stdio}, sync::{atomic::{AtomicU64, Ordering::SeqCst}, mpsc::{channel, Receiver, RecvTimeoutError}, Arc, Mutex, Weak}, time::{Duration, Instant}};

/// Reach the device that the settings name, and again whenever the connection breaks.
pub fn connect(cfg: &Config) -> Result<Box<dyn Device>, String> { let cfg = cfg.clone(); Ok(Box::new(crate::steady::Steady::new(Box::new(move || once(&cfg)))?)) }
fn once(cfg: &Config) -> Result<Box<dyn Device>, String> {
    Ok(match cfg.target() {
        Target::Phone(PhoneConfig::Appium { url, capabilities }) => Box::new(Appium::start(url, capabilities)?),
        Target::Phone(p) => Box::new(patient(&mut || Driver::start(p, Path::new(cfg.driver.as_deref().unwrap_or("android/driver/bin/driver.jar"))), Duration::from_millis(500))?.stops(&cfg.rules)?),
        Target::Desktop(d) => Box::new(Driver::desktop(d, cfg.driver.as_deref())?.stops(&cfg.rules)?),
    })
}

/// Android lets only one program see the screen. One that has just ended needs a moment to let go.
fn patient<T>(start: &mut dyn FnMut() -> Result<T, String>, wait: Duration) -> Result<T, String> { for _ in 0..12 { match start() { Err(e) if e.contains("already registered") => std::thread::sleep(wait), r => return r } } start() }

/// A connection to one of them.
type Out = Arc<Mutex<Box<dyn Write + Send>>>;
pub struct Driver { out: Out, /** What this driver hides, on this computer. */ marks: Arc<Mutex<Option<Marks>>>, eyes: Arc<Look>, /** Whether the driver knows of them. */ sees: bool, lines: Receiver<String>, child: Option<Child>, id: u64, /** Answers to questions that nobody waited for in the end. */ owed: Vec<u64>, broken: bool, kind: Kind, /** A desktop notes down notifications from the first question on. */ listens: bool, /** Ends the connection. The thread that reads would keep it open. */ bye: Option<Box<dyn FnOnce()>> }
/// Asks for pictures between everything else. The driver answers them at once, whatever it is doing.
struct Look { out: Weak<Mutex<Box<dyn Write + Send>>>, lines: Mutex<Receiver<String>>, n: AtomicU64 }
/// Marks these questions and their answers. In a text on the screen its quotes would be escaped.
const PEEK: &str = "\"peek\":";
/// How a line begins that says what the driver hides now. No answer begins so. With `wait` the driver does nothing until it hears that this is stored.
const MARKS: &str = "{\"marks\":";
/// How marks and what the owner allowed are told. A driver says in its first line which form it knows; those from before the second say nothing. The fourth knows whose goal it is, and the fifth looks for a security check in what it hides.
const MARKS_FORM: u8 = 6;
pub const OLD_DRIVER: &str = "the driver did not start: it is of another version than plan6 and cannot read what has to stay hidden. Nothing is lost: build it again (for a phone: android/driver/build.sh), or take plan6 and its driver from the same release";
impl Eyes for Look {
    fn peek(&self, fresh: bool) -> Result<Option<([i32; 2], String)>, String> {
        let lines = self.lines.lock().unwrap(); let n = self.n.fetch_add(1, SeqCst) + 1; let gone = || "the connection is broken".to_string();
        { let out = self.out.upgrade().ok_or_else(gone)?; let mut o = out.lock().unwrap(); o.write_all(format!("{}\n", json!({"cmd": "peek", "peek": n, "fresh": fresh})).as_bytes()).and_then(|_| o.flush()).map_err(|e| e.to_string())?; }
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let v: Value = serde_json::from_str(&lines.recv_timeout(end.saturating_duration_since(Instant::now())).map_err(|_| gone())?).map_err(|e| e.to_string())?; if v["peek"] != n { continue; }
            if let Some(e) = v["error"].as_str() { return Err(v["why"].as_str().unwrap_or(e).into()); }
            if v["same"] == true { return Ok(None); }
            return Ok(Some((serde_json::from_value(v["size"].clone()).map_err(|e| e.to_string())?, v["shot"].as_str().ok_or("the driver sent no picture")?.into())));
        }
    }
}
const ON_PHONE: &str = "/data/local/tmp/plan6-driver.jar";
const REPLY: Duration = Duration::from_secs(40);
/// A recording may take two minutes, and the phone turns it into another form before.
const LONG: Duration = Duration::from_secs(200);
/// Opening an app takes longest: a slow computer can need a minute until its window is there.
const OPENED: Duration = Duration::from_secs(90);

impl Driver {
    /// Copy the driver to the phone and start it.
    pub fn start(cfg: &PhoneConfig, jar: &Path) -> Result<Driver, String> {
        let file = || File::open(jar).map_err(|e| format!("{}: {e}. Run android/driver/build.sh first", jar.display())); file()?;
        let ran = |c: &mut Command| { let o = c.output().map_err(|e| format!("{:?}: {e}", c.get_program()))?; if o.status.success() { Ok(()) } else { Err(format!("could not copy the driver to the phone: {}", complaint(&o))) } };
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
        d.greet(&match cfg { PhoneConfig::Adb { serial } => serial.clone(), PhoneConfig::Container { name, .. } => format!("container {name}"), _ => String::new() })
    }
    /// Start our program on a desktop: this computer's own, or one in a container.
    pub fn desktop(cfg: &DesktopConfig, program: Option<&str>) -> Result<Driver, String> {
        match cfg {
            DesktopConfig::Here { quiet } => { let p = program.map_or_else(beside, |p| p.into()); spawn(Command::new(&p).args(["--quiet", &quiet.to_string()])).map_err(|e| format!("{}: {e}. Build it with: cargo build --release", p.display()))? }
            DesktopConfig::Container { name } => { if !good_name(name) { return Err("bad desktop name".into()); } spawn(Command::new(engine()).args(["exec", "-i", name, "plan6-desktop-here"]))? }
        }.greet(&match cfg { DesktopConfig::Here { .. } => "here".into(), DesktopConfig::Container { name } => format!("desktop {name}") }).map_err(|e| if e.contains(crate::marks::BROKEN) { e } else if let DesktopConfig::Container { name } = cfg { format!("{e}. Is the desktop {name} running? Start it with desktop/linux/start.sh {name}") } else { e })
    }
    /// The first line says what is at the other end, or why it cannot work. Before anything else the driver hears what the one before had hidden.
    /// `name`: how the settings call this device, for one that has no name of its own.
    fn greet(mut self, name: &str) -> Result<Driver, String> {
        let h = self.line(REPLY).map_err(|e| format!("the driver did not start: {e}"))?;
        if h["ready"] != true || h["protocol"] != 1 { return Err(format!("the driver did not start: {}", h["why"].as_str().map_or_else(|| h.to_string(), String::from))); }
        // Before it gets anything: one that knows another form would send back what is not to be stored.
        if h["hides"] != MARKS_FORM { return Err(OLD_DRIVER.into()); }
        self.sees = h["eyes"] == true; if !h["device"].is_null() { self.kind = serde_json::from_value(h["device"].clone()).map_err(|_| format!("unknown kind of device: {}", h["device"]))?; }
        let id = h["id"].as_str().filter(|i| !i.is_empty()).map_or_else(|| name.to_string(), |i| format!("id {i}")); let (m, had) = Marks::open(&crate::marks::folder()?, &id)?; let key = m.key().to_string(); *self.marks.lock().unwrap() = Some(m);
        self.send(json!({"cmd": "marks", "key": key, "marks": had})).map_err(|e| match e { DeviceError::Refused { code, .. } if code == "bad_marks" => format!("{}: the driver does not understand them. First remove from your apps what you copied and did not allow; then delete the files key and *.marks in {} and start again", crate::marks::BROKEN, crate::marks::folder().unwrap_or_default().display()), DeviceError::Refused { why, .. } => format!("the driver did not start: it is of another version than plan6: {why}"), DeviceError::Lost(e) => e })?; Ok(self)
    }
    /// What only the owner may deal with, and what needs their yes. The driver looks for these words itself in what it hides, so nobody has to see the text for that.
    fn stops(mut self, r: &crate::config::Rules) -> Result<Driver, String> {
        let risky: Vec<&String> = r.risky.iter().chain(r.risky_desktop.iter().filter(|_| self.kind.desktop())).collect(); let q = json!({"cmd": "stops", "words": r.challenge, "risky": risky, "harmless": r.harmless});
        self.send(q).map_err(|e| format!("the driver did not start: {}", match e { DeviceError::Refused { why, .. } => why, DeviceError::Lost(e) => e }))?; Ok(self)
    }
    /// Talk to a driver over any pair of streams.
    pub fn over(input: Box<dyn Read + Send>, out: Box<dyn Write + Send>, child: Option<Child>) -> Driver {
        let ((tx, lines), (ptx, peeks)) = (channel(), channel()); let marks: Arc<Mutex<Option<Marks>>> = Default::default(); let keep = marks.clone(); let out: Out = Arc::new(Mutex::new(out)); let back = Arc::downgrade(&out);
        std::thread::spawn(move || for l in BufReader::new(input).lines() { let Ok(l) = l else { break };
            // It is on the disk before whatever the driver says next is heard. Without it this connection cannot go on.
            if l.starts_with(MARKS) { let r = serde_json::from_str::<Value>(&l).map_err(|e| format!("{}: {e}", crate::marks::BROKEN)).and_then(|v| { keep.lock().unwrap().as_mut().map_or(Ok(()), |m| m.store(&v["marks"]))?; Ok(v["wait"] == true) });
                match r { Err(e) => { let _ = tx.send(json!({"broken": e}).to_string()); break; } Ok(false) => {} Ok(true) => if let Some(o) = back.upgrade() { let mut o = o.lock().unwrap(); let _ = o.write_all(b"{\"kept\":true}\n").and_then(|_| o.flush()); } } continue; }
            let _ = if l.contains(PEEK) { ptx.send(l) } else { tx.send(l) }; });
        let eyes = Arc::new(Look { out: Arc::downgrade(&out), lines: Mutex::new(peeks), n: AtomicU64::new(0) });
        Driver { out, eyes, marks, sees: false, lines, child, id: 0, owed: vec![], broken: false, kind: Kind::Android, listens: false, bye: None }
    }
    fn line(&mut self, t: Duration) -> Result<Value, String> { let l = self.lines.recv_timeout(t).map_err(|_| "no answer".to_string())?; serde_json::from_str(&l).map_err(|_| format!("unexpected answer: {}", l.chars().take(200).collect::<String>())) }
    /// The answer to the question just asked. One that only looks is not waited for after a stop; None then.
    fn reply(&mut self, t: Duration, looks: bool) -> Result<Option<Value>, String> {
        let end = Instant::now() + t;
        loop {
            if looks && stop::came() { return Ok(None); } let left = end.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(if looks { left.min(stop::TICK) } else { left }) {
                Err(RecvTimeoutError::Timeout) if !left.is_zero() => {} Err(_) => return Err("no answer".into()),
                Ok(l) => { let v: Value = serde_json::from_str(&l).map_err(|_| format!("unexpected answer: {}", l.chars().take(200).collect::<String>()))?; if let Some(e) = v["broken"].as_str() { return Err(e.into()); }
                    if let Some(k) = self.owed.iter().position(|o| v["id"] == *o) { self.owed.remove(k); continue; } return Ok(Some(v)); }
            }
        }
    }
    fn sound(&mut self, q: Value) -> Result<Sound, DeviceError> {
        let r = self.send(q)?; let bad = || DeviceError::Lost("the driver sent no sound".into());
        Ok(Sound { wav: r["wav"].as_str().ok_or_else(bad)?.into(), peak: r["peak"].as_f64().ok_or_else(bad)? })
    }
    fn send(&mut self, mut q: Value) -> Result<Value, DeviceError> {
        if self.broken { return Err(DeviceError::Lost("the connection is broken".into())); }
        // Nothing on the device changes by these. A long one is not worth waiting for later either, so the connection is made anew then.
        let long = matches!(q["cmd"].as_str(), Some("film" | "listen")); let looks = long || matches!(q["cmd"].as_str(), Some("look" | "wait" | "text" | "apps" | "clip")) || (q["cmd"] == "notices" && q["open"].is_null()) || (q["cmd"] == "quick" && q["set"].is_null());
        self.id += 1; q["id"] = json!(self.id);
        let r = { let mut o = self.out.lock().unwrap(); o.write_all(format!("{q}\n").as_bytes()).and_then(|_| o.flush()) }.map_err(|e| e.to_string()).and_then(|_| self.reply(if matches!(q["kind"].as_str(), Some("open" | "link")) { OPENED } else if q["kind"] == "record" || q["cmd"] == "camera" || q["cmd"] == "listen" && !q["i"].is_null() { LONG } else { REPLY }, looks)).and_then(|r| if r.as_ref().is_none_or(|r| r["id"] == self.id) { Ok(r) } else { Err("an answer to another question".into()) });
        let r = r.map_err(|e| { self.broken = true; DeviceError::Lost(e) })?; // answers could be out of step from here on
        let Some(r) = r else { self.owed.push(self.id); self.broken |= long; return Err(DeviceError::cancelled()) };
        let Some(code) = r["error"].as_str() else { return Ok(r) }; let why = r["why"].as_str().unwrap_or(code).to_string();
        // For these the device may already have done part of it.
        if code == "failed" || code == "input_refused" { return Err(DeviceError::Lost(why)); }
        Err(DeviceError::Refused { code: code.into(), why, screen: screen(&r, self.kind).ok().map(Box::new) })
    }
}
pub(crate) fn good_name(n: &str) -> bool { !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !n.starts_with(['.', '-']) }
/// Why a program failed. adb says some of it on its normal output.
pub(crate) fn complaint(o: &std::process::Output) -> String { let t = [&o.stderr, &o.stdout].map(|t| String::from_utf8_lossy(t).lines().filter(|l| !l.starts_with("* daemon ")).collect::<Vec<_>>().join("\n").trim().chars().take(300).collect::<String>()); t.into_iter().find(|t| !t.is_empty()).unwrap_or_else(|| o.status.to_string()) }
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
    s.write_all(format!("@{start}\n").as_bytes()).map_err(|e| e.to_string())?; let (r, end) = (s.try_clone().map_err(|e| e.to_string())?, s.try_clone().map_err(|e| e.to_string())?);
    let mut d = Driver::over(Box::new(r), Box::new(s), None); d.bye = Some(Box::new(move || { let _ = end.shutdown(std::net::Shutdown::Both); })); Ok(d)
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
impl Driver {
    fn done(&mut self, act: &Act, number: u64, exact: bool, clip: Option<u64>) -> Result<Acted, DeviceError> {
        let mut q = serde_json::to_value(act).map_err(|e| DeviceError::Lost(e.to_string()))?; q["cmd"] = json!("act"); q["screen"] = json!(number); q["exact"] = json!(exact); if let Some(n) = clip { q["paste"] = json!(n); }
        let r = self.send(q)?; Ok(Acted { screen: screen(&r, self.kind)?, changed: r["changed"] == true, typed: r["typed"].as_bool().or(r["recorded"]["whole"].as_bool()), copied: r["copied"].as_u64(), same: r["same"] == true })
    }
}
impl Device for Driver {
    fn kind(&self) -> Kind { self.kind }
    fn eyes(&mut self) -> Option<Arc<dyn Eyes>> { self.sees.then(|| self.eyes.clone() as _) }
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { let r = self.send(json!({"cmd": "look", "shot": shot}))?; seen(&r, self.kind) }
    fn view(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { let r = self.send(json!({"cmd": "look", "shot": shot, "whole": true}))?; seen(&r, self.kind) }
    fn wait(&mut self, ms: u64) -> Result<Screen, DeviceError> { let r = self.send(json!({"cmd": "wait", "ms": ms}))?; screen(&r, self.kind) }
    fn text(&mut self, i: usize, number: u64) -> Result<String, DeviceError> { Ok(self.send(json!({"cmd": "text", "i": i, "screen": number}))?["text"].as_str().unwrap_or_default().into()) }
    fn act(&mut self, act: &Act, number: u64, exact: bool) -> Result<Acted, DeviceError> {
        self.done(act, number, exact, None)
    }
    fn paste(&mut self, act: &Act, number: u64, exact: bool, clip: u64) -> Result<Acted, DeviceError> { self.done(act, number, exact, Some(clip)) }
    fn ours(&mut self, own: u64) -> Result<(), DeviceError> { self.send(json!({"cmd": "clip", "own": own, "check": true})).map(|_| ()) }
    fn lend(&mut self, number: u64) -> Result<(), DeviceError> { self.send(json!({"cmd": "lend", "number": number})).map(|_| ()) }
    fn unsure(&mut self) -> Result<Unsure, DeviceError> { let r = self.send(json!({"cmd": "unsure"}))?; serde_json::from_value(r).map_err(|e| DeviceError::Lost(e.to_string())) }
    fn settle(&mut self, ids: &str, yes: bool, texts: &str) -> Result<(), DeviceError> { self.send(json!({"cmd": "settle", "ids": ids, "yes": yes, "texts": texts})).map(|_| ()) }
    fn whose(&mut self, own: bool) -> Result<(), DeviceError> { self.send(json!({"cmd": "whose", "own": own})).map(|_| ()) }
    fn forget_clip(&mut self) -> Result<(), DeviceError> { self.send(json!({"cmd": "forget"})).map(|_| ()) }
    fn apps(&mut self) -> Result<Vec<String>, DeviceError> { let r = self.send(json!({"cmd": "apps"}))?; Ok(serde_json::from_value(r["apps"].clone()).unwrap_or_default()) }
    fn unheard(&mut self) { if std::mem::take(&mut self.listens) { let _ = self.send(json!({"cmd": "notices", "stop": true})); } }
    fn notices(&mut self, apps: &[String]) -> Result<(Vec<Notice>, usize), DeviceError> { self.listens = self.kind.desktop(); let r = self.send(json!({"cmd": "notices", "apps": apps}))?; Ok((serde_json::from_value(r["notices"].clone()).map_err(|e| DeviceError::Lost(e.to_string()))?, r["others"].as_u64().unwrap_or(0) as usize)) }
    fn open_notice(&mut self, apps: &[String], key: &str) -> Result<Screen, DeviceError> { let r = self.send(json!({"cmd": "notices", "apps": apps, "open": key}))?; screen(&r, self.kind) }
    fn follow(&mut self, apps: Option<&[String]>) -> Result<Vec<Seen>, DeviceError> { if self.kind.desktop() { return Err(DeviceError::Refused { code: "no_follow".into(), why: "learning by watching works on phones only for now".into(), screen: None }); } let r = self.send(json!({"cmd": "follow", "apps": apps}))?; serde_json::from_value(r["seen"].clone()).map_err(|e| DeviceError::Lost(e.to_string())) }
    fn clip(&mut self, own: Option<u64>) -> Result<Clip, DeviceError> { let mut q = json!({"cmd": "clip"}); if let Some(n) = own { q["own"] = json!(n); } let r = self.send(q)?; Ok(Clip { text: r["text"].as_str().ok_or_else(|| DeviceError::Lost("the driver sent no text".into()))?.into(), number: r["number"].as_u64().filter(|n| *n > 0).ok_or_else(|| DeviceError::Refused { code: "no_clip".into(), why: "the device does not say whether something else was copied meanwhile".into(), screen: None })? }) }
    fn quick(&mut self) -> Result<Vec<Tile>, DeviceError> { let r = self.send(json!({"cmd": "quick"}))?; serde_json::from_value(r["tiles"].clone()).map_err(|e| DeviceError::Lost(e.to_string())) }
    fn switch(&mut self, name: &str, on: bool) -> Result<(Screen, bool), DeviceError> { let r = self.send(json!({"cmd": "quick", "set": name, "on": on}))?; Ok((screen(&r, self.kind)?, r["on"].as_bool().ok_or_else(|| DeviceError::Lost("the driver did not say how the switch stands".into()))?)) }
    fn camera(&mut self, file: &str) -> Result<(), DeviceError> { self.send(json!({"cmd": "camera", "file": file})).map(|_| ()) }
    fn listen(&mut self, ms: u64) -> Result<Sound, DeviceError> { self.sound(json!({"cmd": "listen", "ms": ms})) }
    fn hear(&mut self, i: usize, number: u64, ms: u64) -> Result<Sound, DeviceError> { self.sound(json!({"cmd": "listen", "i": i, "screen": number, "ms": ms})) }
    fn film(&mut self, ms: u64, every: u64, sound: bool) -> Result<Film, DeviceError> {
        if self.kind.desktop() {
            // A desktop that cannot be heard still has pictures. It plays everything through one output, so nothing is recorded that nobody will listen to.
            let tape = sound && self.kind != Kind::Macos && match self.send(json!({"cmd": "listen", "tape": true})) { Ok(_) => true, Err(DeviceError::Refused { .. }) => false, Err(e) => return Err(e) };
            let mut f = Film::default(); let start = std::time::Instant::now(); for k in 0..ms.div_ceil(every.max(1)) { if !stop::nap(Duration::from_millis(k * every).saturating_sub(start.elapsed())) { return Err(DeviceError::cancelled()); } f.shots.extend(self.look(true)?.1); }
            if tape { f.sound = self.sound(json!({"cmd": "listen", "tape": false})).ok(); } return Ok(f);
        }
        let r = self.send(json!({"cmd": "film", "ms": ms, "every": every}))?; let shots = r["shots"].as_array().ok_or(DeviceError::Lost("the driver sent no pictures".into()))?;
        Ok(Film { shots: shots.iter().filter_map(|s| Some(Shot { jpeg: s["shot"].as_str()?.into(), size: serde_json::from_value(s["shot_size"].clone()).ok()? })).collect(), sound: r["sound"]["wav"].as_str().map(|w| Sound { wav: w.into(), peak: r["sound"]["peak"].as_f64().unwrap_or(0.0) }) })
    }
    fn tape(&mut self, ms: u64, sound: bool) -> Result<(), DeviceError> { self.send(json!({"cmd": "tape", "ms": ms, "sound": sound})).map(|_| ()) }
    fn taped(&mut self) -> Result<Tape, DeviceError> { let r = self.send(json!({"cmd": "tape", "stop": true}))?; Ok(Tape { file: r["file"].as_str().ok_or_else(|| DeviceError::Lost("the driver named no file".into()))?.into(), ms: r["ms"].as_u64().unwrap_or(0), mute: r["no_sound"].as_str().map(String::from), peak: r["peak"].as_f64().unwrap_or(0.0), covered: r["covered"] == true }) }
    fn untape(&mut self) { let _ = self.send(json!({"cmd": "tape", "drop": true})); }
    fn snap(&mut self) -> Result<(Screen, Option<Shot>), DeviceError> { let r = self.send(json!({"cmd": "look", "shot": true, "most": 4096}))?; seen(&r, self.kind) }
    fn hand(&mut self, h: &Hand) -> Result<(), DeviceError> { let mut q = serde_json::to_value(h).map_err(|e| DeviceError::Lost(e.to_string()))?; q["cmd"] = json!("hand"); self.send(q).map(|_| ()) }
}
impl Drop for Driver { fn drop(&mut self) {
    let ends = self.bye.is_some() || self.child.is_some(); if let Some(b) = self.bye.take() { b(); }
    if let Some(c) = &mut self.child { let _ = c.kill(); let _ = c.wait(); }
    // What it said last is stored before the next connection asks for it.
    while ends && self.lines.recv_timeout(Duration::from_secs(2)).is_ok() {}
} }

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
    /// A driver that answers each question after so many ms.
    fn slow(ms: &'static [u64]) -> Driver {
        let (a, b) = UnixStream::pair().unwrap(); let mut w = b.try_clone().unwrap(); std::thread::spawn(move || for (l, ms) in BufReader::new(b).lines().zip(ms) { let Ok(l) = l else { return }; let q: Value = serde_json::from_str(&l).unwrap(); std::thread::sleep(Duration::from_millis(*ms)); let _ = writeln!(w, "{}", json!({"id": q["id"], "changed": true, "screen": {"number": q["id"], "app": "a", "size": [1, 1], "elements": []}})); });
        Driver::over(Box::new(a.try_clone().unwrap()), Box::new(a), None)
    }
    #[cfg(unix)] #[test] fn what_a_program_says_is_found_wherever_it_says_it() { for (c, want) in [("echo a; echo b >&2; exit 1", "b"), ("echo \"adb: device 'X' not found\"; exit 1", "adb: device 'X' not found"), ("echo '* daemon started successfully' >&2; echo gone; exit 1", "gone"), ("exit 3", "exit status: 3")] { assert_eq!(complaint(&Command::new("sh").args(["-c", c]).output().unwrap()), want); } }
    #[test] fn a_peek_is_answered_while_something_else_is_done() {
        let (a, b) = UnixStream::pair().unwrap(); let mut w = b.try_clone().unwrap(); writeln!(w, r#"{{"ready":true,"protocol":1,"hides":6,"eyes":true}}"#).unwrap();
        std::thread::spawn(move || { let mut slow = None; for l in BufReader::new(b).lines() { let Ok(l) = l else { return }; let q: Value = serde_json::from_str(&l).unwrap(); if q["cmd"] == "marks" { writeln!(w, "{}", json!({"id": q["id"], "ok": true})).unwrap(); continue; }
            if q["cmd"] != "peek" { slow = Some(q["id"].clone()); continue; }
            let r = match q["peek"].as_u64().unwrap() { 1 => { assert_eq!(q["fresh"], true); json!({"shot": "AAA", "size": [7, 9]}) } 2 => json!({"same": true}), 3 => json!({"error": "no_screenshot", "why": "blocked"}), _ => { let id = slow.take(); writeln!(w, "{}", json!({"id": id, "changed": true, "screen": {"number": 5, "app": "\"peek\":", "size": [1, 1], "elements": []}})).unwrap(); json!({"same": true}) } };
            let mut r = r; r["peek"] = q["peek"].clone(); writeln!(w, "{r}").unwrap(); } });
        let mut d = Driver::over(Box::new(a.try_clone().unwrap()), Box::new(a), None).greet("p").unwrap(); let e = d.eyes().unwrap();
        let h = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(100)); let r = [e.peek(true), e.peek(false), e.peek(false), e.peek(false)]; (r, e) });
        let s = d.act(&Act::Tap { i: 1 }, 1, true).unwrap().screen; assert_eq!((s.number, s.app.as_str()), (5, "\"peek\":")); let ([one, two, three, _], e) = h.join().unwrap(); assert_eq!(one.unwrap(), Some(([7, 9], "AAA".into()))); assert_eq!(two.unwrap(), None); assert_eq!(three.unwrap_err(), "blocked"); drop(d); assert!(e.peek(true).is_err());
        assert!(fake(&[]).0.eyes().is_none(), "an older driver has none");
    }
    #[test] fn a_stop_does_not_wait_for_a_look_but_for_what_is_being_done() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst}; let flag = std::sync::Arc::new(AtomicBool::new(false)); let _d = stop::during(Some(stop::Stop { flag: flag.clone(), file: None })); let after = |ms| { flag.store(false, SeqCst); let f = flag.clone(); std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(ms)); f.store(true, SeqCst); }) };
        let mut d = slow(&[700, 0, 300, 5000]); let h = after(50); let t = Instant::now(); assert!(d.wait(3000).unwrap_err().is_cancelled()); assert!(t.elapsed() < Duration::from_millis(400)); h.join().unwrap(); flag.store(false, SeqCst);
        assert_eq!(d.wait(1).unwrap().number, 2, "the old answer is not taken for the new one"); let h = after(50); assert_eq!(d.act(&Act::Tap { i: 1 }, 2, true).unwrap().screen.number, 3, "an action is never cut off"); h.join().unwrap();
        let h = after(50); let t = Instant::now(); assert!(d.film(5000, 1000, true).unwrap_err().is_cancelled()); assert!(t.elapsed() < Duration::from_millis(400)); h.join().unwrap(); flag.store(false, SeqCst); assert!(matches!(d.wait(1), Err(DeviceError::Lost(_))), "a new connection is quicker than the end of the film");
    }
    #[test] fn a_film_has_pictures_and_maybe_sound() {
        let (mut d, _rx) = fake(&[r#"{"shots":[{"shot":"QQ","shot_size":[3,4]},{}],"sound":{"wav":"UklG","peak":0.5},"id":1}"#, r#"{"shots":[],"no_sound":"too old","id":2}"#, r#"{"id":3}"#]);
        assert_eq!(d.film(3000, 1000, true).unwrap(), Film { shots: vec![Shot { jpeg: "QQ".into(), size: [3, 4] }], sound: Some(Sound { wav: "UklG".into(), peak: 0.5 }) }); assert_eq!(d.film(1, 1, true).unwrap(), Film::default()); assert!(matches!(d.film(1, 1, true), Err(DeviceError::Lost(_))));
    }
    #[test] fn a_recording_comes_with_its_loudness() {
        let (mut d, rx) = fake(&[r#"{"wav":"UklG","peak":0.25,"id":1}"#, r#"{"error":"no_sound","why":"too old","id":2}"#, r#"{"id":3}"#]);
        assert_eq!(d.listen(9000).unwrap(), Sound { wav: "UklG".into(), peak: 0.25 }); assert!(matches!(d.listen(1), Err(DeviceError::Refused { why, .. }) if why == "too old")); assert!(matches!(d.listen(1), Err(DeviceError::Lost(_))));
        let q: Value = serde_json::from_str(&rx.recv().unwrap()).unwrap(); assert_eq!((q["cmd"].as_str(), q["ms"].as_u64()), (Some("listen"), Some(9000)));
    }
    #[test] fn camera_and_microphone_are_used_as_the_driver_expects() {
        let (mut d, rx) = fake(&[r#"{"id":1,"ms":0}"#, r#"{"id":2,"wav":"W","peak":0.5}"#, r#"{"id":3,"screen":{"number":5,"app":"a"},"changed":true,"recorded":{"seconds":3,"whole":false}}"#]); let q = || serde_json::from_str::<Value>(&rx.recv().unwrap()).unwrap();
        d.camera("/f.jpg").unwrap(); assert_eq!(q(), json!({"id": 1, "cmd": "camera", "file": "/f.jpg"})); assert_eq!(d.hear(4, 9, 1000).unwrap().peak, 0.5); assert_eq!(q(), json!({"id": 2, "cmd": "listen", "i": 4, "screen": 9, "ms": 1000}));
        let a = d.act(&Act::Record { i: 1, file: "/s.mp3".into(), hold: true, what: "secret".into() }, 4, true).unwrap(); assert_eq!(a.typed, Some(false)); assert_eq!(q(), json!({"id": 3, "cmd": "act", "kind": "record", "i": 1, "file": "/s.mp3", "hold": true, "screen": 4, "exact": true}));
    }
    #[test] fn gestures_and_notifications_are_sent_as_the_driver_expects() {
        for (a, want) in [(Act::Swipe { i: 1, dir: "left".into() }, json!({"kind": "swipe", "i": 1, "dir": "left"})), (Act::Zoom { i: None, out: true }, json!({"kind": "zoom", "out": true})), (Act::Zoom { i: Some(2), out: false }, json!({"kind": "zoom", "i": 2, "out": false})), (Act::Refresh, json!({"kind": "refresh"})), (Act::Rotate { i: None, dir: "left".into() }, json!({"kind": "rotate", "dir": "left"})), (Act::Drag { i: 1, to: 2 }, json!({"kind": "drag", "i": 1, "to": 2}))] {
            let (mut d, rx) = fake(&[S]); d.act(&a, 4, false).unwrap(); let q: Value = serde_json::from_str(&rx.recv().unwrap()).unwrap(); for (k, v) in want.as_object().unwrap() { assert_eq!(&q[k], v, "{q}"); } assert_eq!(q.get("i").is_some(), want.get("i").is_some(), "{q}");
        }
        let (mut d, rx) = fake(&[r#"{"id":1,"others":2,"notices":[{"key":"k","app":"a","title":"Hi","minutes":3}]}"#, r#"{"id":2,"screen":{"number":6,"app":"a","size":[720,1280],"elements":[]}}"#]); let apps = ["a".to_string()];
        let (l, n) = d.notices(&apps).unwrap(); assert_eq!((l[0].key.as_str(), l[0].minutes, l[0].text.as_str(), n), ("k", 3, "", 2)); assert_eq!(d.open_notice(&apps, "k").unwrap().number, 6);
        d.unheard(); assert!(!d.listens, "a phone keeps none"); for open in [Value::Null, json!("k")] { let q: Value = serde_json::from_str(&rx.recv().unwrap()).unwrap(); assert_eq!((&q["cmd"], &q["apps"], &q["open"]), (&json!("notices"), &json!(["a"]), &open)); }
    }
    #[test] fn quick_settings_are_sent_as_the_driver_expects() {
        let (mut d, rx) = fake(&[r#"{"id":1,"tiles":[{"name":"Wi-Fi","on":true},{"name":"Alarm","on":null}]}"#, r#"{"id":2,"on":false,"screen":{"number":6,"app":"a","size":[720,1280],"elements":[]}}"#, r#"{"id":3,"screen":{"number":6,"app":"a","size":[720,1280],"elements":[]}}"#]);
        assert_eq!(d.quick().unwrap(), [Tile { name: "Wi-Fi".into(), on: Some(true) }, Tile { name: "Alarm".into(), on: None }]); let (s, on) = d.switch("Wi-Fi", false).unwrap(); assert_eq!((s.number, on), (6, false)); assert!(matches!(d.switch("Wi-Fi", false), Err(DeviceError::Lost(_))));
        rx.recv().unwrap(); let q: Value = serde_json::from_str(&rx.recv().unwrap()).unwrap(); assert_eq!((&q["cmd"], &q["set"], &q["on"]), (&json!("quick"), &json!("Wi-Fi"), &json!(false)));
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
        let hello = |l: &str| { let (a, b) = UnixStream::pair().unwrap(); (&b).write_all(format!("{l}\n{}\n", json!({"id": 1, "ok": true})).as_bytes()).unwrap(); Driver::over(Box::new(a.try_clone().unwrap()), Box::new(a), None).greet("p") };
        for (n, k) in [("linux", Kind::Linux), ("macos", Kind::Macos), ("windows", Kind::Windows), ("android", Kind::Android)] { assert_eq!(hello(&json!({"ready": true, "protocol": 1, "hides": 6, "device": n}).to_string()).ok().unwrap().kind(), k); }
        assert_eq!(hello(r#"{"ready":true,"protocol":1,"hides":6}"#).ok().unwrap().kind(), Kind::Android);
        for (l, w) in [(r#"{"ready":false,"why":"allow Accessibility"}"#, "allow Accessibility"), (r#"{"ready":true,"protocol":2}"#, "did not start"), (r#"{"ready":true,"protocol":1,"hides":6,"device":"toaster"}"#, "unknown kind")] { let e = hello(l).err().unwrap(); assert!(e.contains(w), "{e}"); }
    }
    /// A driver that says before a step what it will hide, and makes the step only when that is stored.
    fn hides(hello: &str, answer: Value) -> (Result<Driver, String>, std::sync::mpsc::Receiver<Value>) {
        let (a, b) = UnixStream::pair().unwrap(); let mut w = b.try_clone().unwrap(); writeln!(w, "{hello}").unwrap(); let (tx, rx) = channel();
        std::thread::spawn(move || for l in BufReader::new(b).lines() { let Ok(l) = l else { return }; let q: Value = serde_json::from_str(&l).unwrap(); let _ = tx.send(q.clone()); let r = if q["cmd"] == "marks" { let mut r = answer.clone(); r["id"] = q["id"].clone(); r } else if q["cmd"] == "act" { json!({"marks": {"list": [{"id": "1", "long": 4}]}, "wait": true}) } else { json!({"id": 2, "changed": true, "screen": {"number": 5}}) }; let _ = writeln!(w, "{r}"); });
        (Driver::over(Box::new(a.try_clone().unwrap()), Box::new(a), None).greet("p"), rx)
    }
    /// It would take the empty marks, start, and send back hashes of what it hides. So it is refused before it hears anything.
    #[test] fn a_driver_of_another_version_is_refused_before_anything_is_stored() {
        let dir = crate::marks::folder().unwrap(); for form in ["", r#","hides":1"#, r#","hides":2"#, r#","hides":3"#, r#","hides":4"#, r#","hides":5"#, r#","hides":7"#, r#","hides":"6""#] {
            let _ = std::fs::remove_dir_all(&dir); let (d, rx) = hides(&format!(r#"{{"ready":true,"protocol":1,"id":"abc"{form}}}"#), json!({"ok": true})); assert_eq!(d.err().as_deref(), Some(OLD_DRIVER), "{form}"); assert!(rx.recv_timeout(Duration::from_millis(200)).is_err(), "it hears nothing, not even the key"); assert!(!dir.exists(), "nothing is written");
        }
    }
    #[test] fn a_new_driver_first_hears_what_has_to_stay_hidden() {
        let ok = || json!({"ok": true}); let hello = r#"{"ready":true,"protocol":1,"hides":6,"id":"abc"}"#; let dir = crate::marks::folder().unwrap(); let _ = std::fs::remove_dir_all(&dir);
        let (d, rx) = hides(hello, ok()); let mut d = d.unwrap(); let q = rx.recv().unwrap(); assert_eq!((q["cmd"].as_str(), q["marks"].is_null()), (Some("marks"), true)); let key = q["key"].clone(); assert_eq!(key.as_str().unwrap().len(), 32);
        d.act(&Act::Tap { i: 1 }, 1, true).unwrap(); assert_eq!(rx.recv().unwrap()["cmd"], "act"); assert_eq!(rx.recv().unwrap(), json!({"kept": true})); let (_d, rx) = hides(hello, ok()); let q = rx.recv().unwrap(); assert_eq!((&q["key"], &q["marks"]["list"][0]["long"]), (&key, &json!(4)), "also before the first look, and while the other one is still there"); assert!(hides(r#"{"ready":true,"protocol":1,"hides":6}"#, ok()).1.recv().unwrap()["marks"].is_null(), "another device");
        let e = hides(hello, json!({"error": "bad_marks", "why": "x"})).0.err().unwrap(); assert!(e.contains(crate::marks::BROKEN) && e.contains(dir.to_str().unwrap()));
        assert!(hides(hello, json!({"error": "bad_request", "why": "unknown cmd"})).0.err().unwrap().contains("another version"));
        let f = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().is_some_and(|e| e == "marks")).unwrap(); std::fs::write(&f, "{").unwrap(); while rx.try_recv().is_ok() {} let e = d.act(&Act::Tap { i: 1 }, 1, true).err().unwrap(); assert!(matches!(&e, DeviceError::Lost(w) if w.contains(crate::marks::BROKEN)), "{e:?}"); assert_eq!(hides(hello, ok()).1.try_recv().ok(), None, "nothing is asked of a driver then"); assert!(hides(hello, ok()).0.is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test] fn a_driver_hears_what_only_the_owner_may_deal_with() {
        let r = crate::config::Rules { challenge: vec!["captcha".into()], risky: vec!["send".into()], risky_desktop: vec!["move to trash".into()], harmless: vec!["send feedback".into()], ..Default::default() };
        for (kind, risky) in [(Kind::Android, json!(["send"])), (Kind::Linux, json!(["send", "move to trash"]))] {
            let (mut d, rx) = fake(&[r#"{"id":1,"ok":true}"#, r#"{"id":2,"screen":{"number":1,"stop":"check","risky":true}}"#]); d.kind = kind; let mut d = d.stops(&r).unwrap(); let q: Value = serde_json::from_str(&rx.recv().unwrap()).unwrap(); assert_eq!(q, json!({"id": 1, "cmd": "stops", "words": ["captcha"], "risky": risky, "harmless": ["send feedback"]})); let s = d.look(false).unwrap().0; assert_eq!((s.stop, s.risky), (Some(crate::screen::Stop::Check), true));
        }
        assert!(fake(&[r#"{"id":1,"error":"bad_request","why":"no words"}"#]).0.stops(&r).err().unwrap().contains("no words"));
    }
    #[test] fn what_was_copied_goes_by_its_number() {
        let (mut d, rx) = fake(&[r#"{"id":1,"changed":false,"copied":5,"screen":{"number":2}}"#, r#"{"id":2,"text":"x","number":5}"#, r#"{"id":3,"error":"not_yours","why":"w"}"#, r#"{"id":4,"ok":true}"#, r#"{"id":5,"changed":true,"screen":{"number":3}}"#, r#"{"id":6,"text":"y","number":6}"#]); let q = || serde_json::from_str::<Value>(&rx.recv().unwrap()).unwrap();
        assert_eq!(d.act(&Act::Tap { i: 1 }, 1, false).unwrap().copied, Some(5)); assert!(q()["paste"].is_null());
        let c = d.clip(Some(5)).unwrap(); assert_eq!((c.text.as_str(), c.number), ("x", 5)); let m = q(); assert_eq!((m["cmd"].as_str(), m["own"].as_u64()), (Some("clip"), Some(5)));
        assert!(matches!(d.ours(5), Err(DeviceError::Refused { code, .. }) if code == "not_yours")); assert_eq!(q()["check"], true);
        d.forget_clip().unwrap(); assert_eq!(q()["cmd"], "forget");
        assert_eq!(d.paste(&Act::Tap { i: 1 }, 2, true, 5).unwrap().copied, None); let m = q(); assert_eq!((m["paste"].as_u64(), m["exact"].as_bool()), (Some(5), Some(true)));
        assert_eq!(d.clip(None).unwrap().number, 6); assert!(q()["own"].is_null());
    }
    #[test] fn without_a_number_nothing_that_was_copied_is_used() {
        let (mut d, rx) = fake(&[r#"{"id":1,"text":"SECRET"}"#, r#"{"id":2,"text":"SECRET","number":0}"#, r#"{"id":3,"ok":true}"#]);
        for own in [None, Some(5)] { match d.clip(own) { Err(DeviceError::Refused { code, why, .. }) => assert!(code == "no_clip" && !why.contains("SECRET")), r => panic!("{:?}", r.map(|c| c.number)) } } d.lend(5).unwrap(); let q: Value = rx.iter().nth(2).map(|l| serde_json::from_str(&l).unwrap()).unwrap(); assert_eq!((q["cmd"].as_str(), q["number"].as_u64()), (Some("lend"), Some(5)));
        let (mut d, rx) = fake(&[r#"{"id":1,"screen":{"number":3,"unsure":true}}"#, r#"{"id":2,"texts":["a","b"],"keys":["01","02"],"ids":"00ff"}"#, r#"{"id":3,"ok":true}"#]); let s = d.wait(1).unwrap(); assert!(s.unsure && !serde_json::to_string(&s).unwrap().contains("unsure"), "nobody else hears of it"); let u = d.unsure().unwrap(); assert_eq!((u.texts.len(), &*u.keys[1], &*u.ids), (2, "02", "00ff")); d.settle(&u.ids, true, "02").unwrap(); drop(d); let q: Value = serde_json::from_str(&rx.iter().nth(2).unwrap()).unwrap(); assert_eq!((&q["cmd"], &q["ids"], &q["yes"], &q["texts"]), (&json!("settle"), &json!("00ff"), &json!(true), &json!("02")));
    }
    #[test] fn what_a_step_brought_up_is_heard_of() {
        let (mut d, _rx) = fake(&[r#"{"id":1,"changed":true,"same":true,"screen":{"number":3,"theirs":true,"undone":true,"lost":true}}"#, r#"{"id":2,"screen":{"number":3}}"#]);
        let a = d.act(&Act::Tap { i: 1 }, 1, false).unwrap(); assert!(a.same && a.copied.is_none() && a.screen.theirs && a.screen.undone && a.screen.lost); assert!(!serde_json::to_string(&d.wait(1).unwrap()).unwrap().contains("theirs"));
    }
    #[test] fn a_takeover_sees_the_whole_desktop() {
        let asks = |kind, view: bool| { let (mut d, rx) = fake(&[S]); d.kind = kind; let s = if view { d.view(false) } else { d.look(false) }.unwrap().0; assert_eq!(s.kind, kind); rx.recv().unwrap().contains("\"whole\":true") };
        assert!(asks(Kind::Linux, true)); assert!(!asks(Kind::Linux, false)); assert!(asks(Kind::Android, true), "with the keyboard, which the agent sees grey"); assert!(!asks(Kind::Android, false));
    }
    #[test] fn a_desktop_listens_only_while_it_must() {
        let (mut d, rx) = fake(&[r#"{"id":1,"others":0,"notices":[]}"#, r#"{"id":2,"ok":true}"#, r#"{"id":3,"ok":true}"#, r#"{"id":4,"ok":true}"#]); d.kind = Kind::Linux; d.unheard(); d.notices(&[]).unwrap(); d.unheard(); d.unheard(); d.tape(1000, false).unwrap(); d.tape(1000, true).unwrap();
        let q: Vec<Value> = (0..4).map(|_| serde_json::from_str(&rx.recv().unwrap()).unwrap()).collect(); assert_eq!((&q[0]["cmd"], &q[1]["cmd"], &q[1]["stop"]), (&json!("notices"), &json!("notices"), &json!(true))); assert_eq!((&q[2]["cmd"], &q[2]["sound"], &q[3]["sound"]), (&json!("tape"), &json!(false), &json!(true)));
        const SHOT: &[&str] = &[r#"{"id":1,"screen":{"number":6,"app":"a","size":[10,10],"elements":[]},"shot":"QQ","shot_size":[3,4]}"#]; let (mut d, rx) = fake(SHOT); d.kind = Kind::Linux; assert!(d.film(100, 100, false).unwrap().sound.is_none()); let q: Value = serde_json::from_str(&rx.recv().unwrap()).unwrap(); assert_eq!(q["cmd"], "look", "nothing is recorded that nobody listens to");
    }
    #[test] fn desktops_are_started_by_name_or_program() {
        assert!(Driver::desktop(&DesktopConfig::Container { name: "--rm".into() }, None).err().unwrap().contains("bad desktop name")); let e = Driver::desktop(&DesktopConfig::Here { quiet: 5 }, Some("/nowhere/plan6-desktop")).err().unwrap(); assert!(e.contains("/nowhere") && e.contains("cargo build"), "{e}");
        let p = std::env::temp_dir().join(format!("plan6-fake-desktop-{}", std::process::id())); std::fs::write(&p, "#!/bin/sh\n[ \"$1 $2\" = '--quiet 7' ] && echo '{\"ready\":true,\"protocol\":1,\"hides\":6,\"device\":\"linux\"}' && read q && echo '{\"id\":1,\"ok\":true}'\ncat >/dev/null\n").unwrap(); use std::os::unix::fs::PermissionsExt; std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(Driver::desktop(&DesktopConfig::Here { quiet: 7 }, p.to_str()).ok().unwrap().kind(), Kind::Linux); assert!(Driver::desktop(&DesktopConfig::Here { quiet: 8 }, p.to_str()).is_err()); let _ = std::fs::remove_file(p); assert!(good_name("desk1") && !good_name("a b") && !good_name("")); assert!(beside().to_str().unwrap().contains("plan6-desktop"));
    }
    #[test] fn one_that_is_just_ending_is_waited_for() {
        let mut n = 0; assert_eq!(patient(&mut || { n += 1; if n < 3 { Err("UiAutomationService already registered!".into()) } else { Ok(n) } }, Duration::ZERO), Ok(3)); let mut n = 0; assert!(patient::<()>(&mut || { n += 1; Err("no phone".into()) }, Duration::ZERO).is_err()); assert_eq!(n, 1);
        let mut n = 0; assert!(patient::<()>(&mut || { n += 1; Err("already registered".into()) }, Duration::ZERO).is_err()); assert_eq!(n, 13);
    }
    #[test] fn the_connection_ends_with_the_driver() { let (d, _) = fake(&[]); let n = std::rc::Rc::new(std::cell::Cell::new(0)); let m = n.clone(); let mut d = d; d.bye = Some(Box::new(move || m.set(1))); drop(d); assert_eq!(n.get(), 1); }
}
