//! Keeping folders on this computer and on the phone or the separate desktop the same. New and changed files go both ways. Nothing is ever deleted, and when both sides changed a file, both are kept.
use crate::config::{Config, DesktopConfig, PhoneConfig, Target};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::{self, File}, path::{Path, PathBuf}, process::{Command, Stdio}};

/// Size and time of the last change.
type Mark = (u64, i64);
type List = BTreeMap<String, Mark>;
/// How a file looked on both sides when they were last the same.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
struct Same { here: Mark, there: Mark }
/// What a sync did. `kept` are files that changed on both sides, `skipped` those that could not be copied, with the reason.
#[derive(Default, Debug, PartialEq)]
pub struct Report { pub sent: Vec<String>, pub fetched: Vec<String>, pub kept: Vec<String>, pub skipped: Vec<String> }
impl Report {
    pub fn lines(&self) -> Vec<String> {
        let l = |w: &str, v: &[String]| v.iter().map(|f| format!("{w} {f}")).collect::<Vec<_>>();
        let mut o = l("sent", &self.sent); o.extend(l("fetched", &self.fetched)); o.extend(l("changed on both sides, kept both:", &self.kept)); o.extend(l("not copied:", &self.skipped)); if o.is_empty() { o.push("everything is the same already".into()); } o
    }
}
/// Runs a shell command at the other end, with a file going in or coming out.
type Shell<'a> = dyn Fn(&str, Option<File>, Option<File>) -> Result<String, String> + 'a;

fn quote(s: &str) -> String { format!("'{}'", s.replace('\'', "'\\''")) }
/// A name that is safe as a path below a folder on every system. Names from the phone can be anything.
pub(crate) fn fine(rel: &str) -> bool { !rel.is_empty() && rel.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with(['.', ' ']) && !p.chars().any(|c| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))) }
fn hidden(rel: &str) -> bool { rel.split('/').any(|p| p.starts_with('.')) }
fn mark(p: &Path) -> Option<Mark> { let m = fs::symlink_metadata(p).ok()?; m.is_file().then(|| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64))) }
/// Links are not followed: they could lead out of the folder.
fn here(root: &Path, at: &str, out: &mut List) -> Result<(), String> {
    for e in fs::read_dir(root.join(at)).map_err(|e| format!("{}: {e}", root.join(at).display()))?.flatten() {
        let Ok(n) = e.file_name().into_string() else { continue }; if n.starts_with('.') { continue; }
        let rel = if at.is_empty() { n } else { format!("{at}/{n}") }; let Ok(t) = e.file_type() else { continue };
        if t.is_dir() { here(root, &rel, out)?; } else if let Some(m) = mark(&root.join(&rel)) { out.insert(rel, m); }
    } Ok(())
}
fn there(sh: &Shell, base: &str) -> Result<List, String> {
    let b = quote(base); let t = sh(&format!("umask 022; mkdir -p {b} && find {b}/ -type f -exec stat -c '%s %Y %n' {{}} +"), None, None)?;
    // "." is what an ending slash and a second one can leave behind
    Ok(t.lines().filter_map(|l| { let (s, r) = l.split_once(' ')?; let (m, n) = r.split_once(' ')?; Some((n.strip_prefix(base)?.trim_start_matches('/').to_string(), (s.parse().ok()?, m.parse().ok()?))) }).collect())
}
/// No folder on the way to a file here may be a link to somewhere else.
fn inside(root: &Path, rel: &str) -> bool { let mut p = root.to_path_buf(); let mut parts: Vec<&str> = rel.split('/').collect(); parts.pop(); parts.iter().all(|d| { p.push(d); fs::symlink_metadata(&p).map_or(true, |m| m.is_dir()) }) }
fn alike(a: &Path, b: &Path) -> bool { matches!((fs::read(a), fs::read(b)), (Ok(a), Ok(b)) if a == b) }
/// "photo.jpg" → "photo (phone).jpg", or with a number when that is taken.
fn beside(root: &Path, rel: &str, who: &str) -> String {
    let (dir, name) = rel.rsplit_once('/').map_or(("", rel), |(d, n)| (d, n)); let (stem, end) = name.rsplit_once('.').map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    (1..).map(|k| format!("{}{}{stem} ({who}{}){end}", dir, if dir.is_empty() { "" } else { "/" }, if k == 1 { String::new() } else { format!(" {k}") })).find(|n| fs::symlink_metadata(root.join(n)).is_err()).unwrap()
}

/// The same folder at the other end: where, its short name, what the other end is, and the largest file in bytes.
#[derive(Clone, Copy)]
struct Other<'a> { base: &'a str, name: &'a str, who: &'a str, most: u64 }
/// Make one folder the same on both sides. `last` is what is known from before.
fn folder(sh: &Shell, root: &Path, Other { base, name, who, most }: Other, last: &mut BTreeMap<String, Same>, r: &mut Report) -> Result<(), String> {
    fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?; let (mut a, mut b) = (List::new(), there(sh, base)?); here(root, "", &mut a)?; b.retain(|n, _| !hidden(n));
    let part = root.join(".plan6-part"); let mut pushed = vec![];
    let get = |rel: &str| -> Result<(), String> { let _ = fs::remove_file(&part); sh(&format!("cat {}", quote(&format!("{base}/{rel}"))), None, Some(File::create(&part).map_err(|e| e.to_string())?)).map(|_| ()) };
    let put = |rel: &str| -> Result<(), String> { let to = format!("{base}/{rel}"); let (dir, file) = to.rsplit_once('/').unwrap(); let tmp = quote(&format!("{dir}/.plan6-part"));
        sh(&format!("umask 022; mkdir -p {} && cat > {tmp} && mv -f {tmp} {}", quote(dir), quote(&format!("{dir}/{file}"))), Some(File::open(root.join(rel)).map_err(|e| e.to_string())?), None).map(|_| ()) };
    let keep = |rel: &str, time: i64| -> Result<Mark, String> { let to = root.join(rel); if let Some(d) = to.parent() { fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        if let (Ok(f), Ok(t)) = (File::options().write(true).open(&part), u64::try_from(time)) { let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(t)); } fs::rename(&part, &to).map_err(|e| e.to_string())?; mark(&to).ok_or("it is gone again".into()) };
    let all: std::collections::BTreeSet<String> = a.keys().chain(b.keys()).cloned().collect();
    for rel in all {
        let (h, p, was) = (a.get(&rel).copied(), b.get(&rel).copied(), last.get(&rel).copied()); let shown = format!("{name}/{rel}");
        let (h_new, p_new) = (h.is_some() && h != was.map(|w| w.here), p.is_some() && p != was.map(|w| w.there)); if !h_new && !p_new { continue; }
        if !fine(&rel) { r.skipped.push(format!("{shown:?}: its name does not work on every system")); continue; }
        if !inside(root, &rel) || h.is_none() && fs::symlink_metadata(root.join(&rel)).is_ok() { r.skipped.push(format!("{shown}: there is a link or folder in its place here")); continue; }
        if h.filter(|_| h_new).into_iter().chain(p.filter(|_| p_new)).any(|m| m.0 > most) { r.skipped.push(format!("{shown}: larger than {} MB", most / 1_000_000)); continue; }
        let done = (|| -> Result<(), String> {
            if h_new && !p_new { put(&rel)?; pushed.push((rel.clone(), h.unwrap())); r.sent.push(shown.clone()); return Ok(()); }
            get(&rel)?; let time = p.unwrap().1;
            if !h_new { let here = keep(&rel, time)?; last.insert(rel.clone(), Same { here, there: p.unwrap() }); r.fetched.push(shown.clone()); return Ok(()); }
            if alike(&part, &root.join(&rel)) { last.insert(rel.clone(), Same { here: h.unwrap(), there: p.unwrap() }); return Ok(()); }
            // Theirs gets a new name on both sides, and ours takes the old place.
            let other = beside(root, &rel, who); let m = keep(&other, time)?; r.kept.push(format!("{shown} and {name}/{other}")); put(&other)?; pushed.push((other, m)); put(&rel)?; pushed.push((rel.clone(), h.unwrap())); Ok(())
        })();
        if let Err(e) = done { r.skipped.push(format!("{shown}: {e}")); }
    }
    let _ = fs::remove_file(&part);
    if !pushed.is_empty() { let now = there(sh, base)?; for (rel, here) in pushed { match now.get(&rel) { Some(&t) if t.0 == here.0 => { last.insert(rel, Same { here, there: t }); } _ => r.skipped.push(format!("{name}/{rel}: it did not arrive whole, or changed meanwhile")) } } }
    Ok(())
}

/// The toolbox runs as root. What it makes in the owner's folder belongs to whoever has the folder around it.
#[cfg(unix)]
fn yours(folder: &Path) {
    use std::os::unix::fs::{lchown, MetadataExt}; let up = match folder.parent() { Some(p) if !p.as_os_str().is_empty() => p, _ => Path::new(".") }; let (Ok(to), Ok(me)) = (fs::metadata(up), fs::metadata("/proc/self")) else { return }; if me.uid() != 0 || to.uid() == 0 { return; }
    fn give(p: &Path, u: u32, g: u32) { let Ok(m) = fs::symlink_metadata(p) else { return }; if m.uid() == 0 { let _ = lchown(p, Some(u), Some(g)); }
    if m.is_dir() { for e in fs::read_dir(p).into_iter().flatten().flatten() { give(&e.path(), u, g); } } }
    give(folder, to.uid(), to.gid());
}
#[cfg(not(unix))]
fn yours(_: &Path) {}
fn run(mut c: Command, i: Option<File>, o: Option<File>) -> Result<String, String> {
    c.stdin(i.map_or_else(Stdio::null, Stdio::from)).stdout(o.map_or_else(Stdio::piped, Stdio::from)).stderr(Stdio::piped()); let o = c.output().map_err(|e| format!("{:?}: {e}", c.get_program()))?;
    if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).into()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().chars().take(300).collect()) }
}
/// Where files go to: a phone, or a separate desktop by its name.
#[derive(Clone, Debug)]
pub enum End { Phone(PhoneConfig), Desktop(String), #[cfg(test)] Here(PathBuf) }
impl End {
    /// None for devices that files cannot be copied to.
    pub fn of(cfg: &Config) -> Option<End> { match cfg.target() { Target::Phone(PhoneConfig::Appium { .. }) => None, Target::Phone(p) => Some(End::Phone(p.clone())), Target::Desktop(DesktopConfig::Container { name }) => Some(End::Desktop(name.clone())), _ => None } }
    fn who(&self) -> &'static str { if matches!(self, End::Desktop(_)) { "desktop" } else { "phone" } }
    fn id(&self) -> String { match self { End::Phone(PhoneConfig::Container { name, .. } | PhoneConfig::Adb { serial: name }) | End::Desktop(name) => name.clone(), _ => String::new() } }
    /// Where its own files are.
    fn base(&self) -> String { match self { End::Desktop(_) => "/home/owner".into(), #[cfg(test)] End::Here(d) => d.display().to_string(), _ => "/sdcard".into() } }
    fn sh(&self, cmd: &str, i: Option<File>, o: Option<File>) -> Result<String, String> {
        let exec = |engine: &str, name: &str, shell: &str| { if !crate::driver::good_name(name) { return Err("bad name".to_string()); } let mut c = Command::new(engine); c.args(["exec", "-i", name, shell, "-c", cmd]); Ok(c) };
        match self {
            End::Phone(PhoneConfig::Adb { serial }) => { let mut c = Command::new("adb"); c.args(["-s", serial, "shell", "-T", cmd]); run(c, i, o) }
            End::Phone(PhoneConfig::Container { name, .. }) => run(exec("docker", name, "/system/bin/sh")?, i, o),
            End::Desktop(name) => run(exec(crate::driver::engine(), name, "/bin/sh")?, i, o), End::Phone(_) => Err("files cannot be copied through Appium".into()),
            #[cfg(test)] End::Here(_) => { let mut c = Command::new("/bin/sh"); c.args(["-c", cmd]); run(c, i, o) }
        }
    }
    /// A phone in the network can drop off.
    fn reach(&self) { if let End::Phone(PhoneConfig::Adb { serial }) = self { if serial.contains(':') { let _ = Command::new("adb").args(["connect", serial]).output(); } } }
    /// Put one file there, as a new one.
    pub fn put(&self, from: &Path, rel: &str) -> Result<(), String> { self.put_at(from, &format!("{}/{rel}", self.base())) }
    /// Put a file where only our driver looks for it, not among the owner's own, and say where that is. The next one takes its place.
    pub fn lend(&self, from: &Path, name: &str) -> Result<String, String> { let dir: String = match self { #[cfg(test)] End::Here(d) => d.display().to_string(), _ => "/data/local/tmp".into() }; let to = format!("{dir}/plan6-lent-{name}"); self.put_at(from, &to).map(|_| to) }
    fn put_at(&self, from: &Path, to: &str) -> Result<(), String> {
        self.reach(); let (dir, _) = to.rsplit_once('/').unwrap(); let tmp = quote(&format!("{dir}/.plan6-part")); let size = fs::metadata(from).map_err(|e| e.to_string())?.len();
        let got = self.sh(&format!("umask 022; mkdir -p {} && cat > {tmp} && rm -f {to} && mv -f {tmp} {to} && stat -c %s {to}", quote(dir), to = quote(to)), Some(File::open(from).map_err(|e| e.to_string())?), None)?; if got.trim() == size.to_string() { Ok(()) } else { Err("it did not arrive whole".into()) }
    }
    /// Apps find pictures only after Android has listed them. False when that did not work.
    pub fn scan(&self) -> bool {
        let scan = "content call --uri content://media --method scan_volume --arg external_primary >/dev/null 2>&1; echo listed"; match self { End::Phone(PhoneConfig::Container { name, runtime }) => crate::driver::command(runtime, name, scan), End::Phone(_) => self.sh(scan, None, None), _ => return true }.is_ok_and(|o| o.contains("listed"))
    }
}
/// The owner's own folders that `pick` may take photos and videos from. They are only read.
#[derive(Clone, Debug)]
pub struct Store { pub from: Vec<String>, pub newest: usize, /** Bytes. */ pub max: u64, pub end: End }

/// Sync every folder of [files]. `runs` keeps what is known from before.
pub fn sync(cfg: &Config, runs: &Path) -> Result<Report, String> {
    let f = cfg.files.as_ref().ok_or("there is no [files] block in the settings")?; let end = End::of(cfg).ok_or("[files] does not work with this device")?; let (who, base) = (end.who(), end.base()); end.reach(); let sh = |cmd: &str, i: Option<File>, o: Option<File>| end.sh(cmd, i, o);
    let safe: String = end.id().chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect(); let known: PathBuf = runs.join(format!("files-{who}-{safe}.json"));
    let mut last: BTreeMap<String, BTreeMap<String, Same>> = match fs::read(&known) { Ok(b) => serde_json::from_slice(&b).unwrap_or_default(), Err(_) => Default::default() }; let mut r = Report::default(); let mut wrong = None;
    for n in &f.folders { if let Err(e) = folder(&sh, &Path::new(&f.folder).join(n), Other { base: &format!("{base}/{n}"), name: n, who, most: f.max_mb * 1_000_000 }, last.entry(n.clone()).or_default(), &mut r) { wrong = Some(e); break; } }
    yours(Path::new(&f.folder));
    let tmp = known.with_extension("new"); fs::write(&tmp, serde_json::to_vec(&last).unwrap()).and_then(|_| fs::rename(&tmp, &known)).map_err(|e| format!("{}: {e}", known.display()))?;
    if let Some(e) = wrong { return Err(e); }
    if (!r.sent.is_empty() || !r.kept.is_empty()) && !end.scan() { r.skipped.push("the phone could not list the new files yet; apps may show them only later".into()); }
    Ok(r)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    /// Two folders on this computer, one of them reached through a real shell.
    struct Two { dir: PathBuf, last: BTreeMap<String, Same> }
    impl Drop for Two { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.dir); } }
    fn two(n: &str) -> Two { let dir = std::env::temp_dir().join(format!("plan6 fi'les {n} {}", std::process::id())); let _ = fs::remove_dir_all(&dir); fs::create_dir_all(dir.join("a")).unwrap(); fs::create_dir_all(dir.join("b")).unwrap(); Two { dir, last: Default::default() } }
    fn shell(cmd: &str, i: Option<File>, o: Option<File>) -> Result<String, String> { let o = Command::new("/bin/sh").args(["-c", cmd]).stdin(i.map_or_else(Stdio::null, Stdio::from)).stdout(o.map_or_else(Stdio::piped, Stdio::from)).output().unwrap(); if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).into()) } else { Err(String::from_utf8_lossy(&o.stderr).into()) } }
    impl Two {
        fn put(&self, p: &str, t: &str, time: u64) { let p = self.dir.join(p); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(&p, t).unwrap(); File::options().write(true).open(&p).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(time)).unwrap(); }
        fn get(&self, p: &str) -> Option<String> { fs::read_to_string(self.dir.join(p)).ok() }
        fn go(&mut self) -> Report { let mut r = Report::default(); folder(&shell, &self.dir.join("a"), Other { base: self.dir.join("b").to_str().unwrap(), name: "F", who: "phone", most: 1000 }, &mut self.last, &mut r).unwrap(); r }
    }
    #[test] fn new_and_changed_files_go_both_ways_once() {
        let mut t = two("ways"); t.put("a/x y/it's.txt", "one", 100); t.put("b/deep/er/z.txt", "two", 200); t.put("b/.trashed-1.jpg", "no", 1); t.put("a/.hidden", "no", 1);
        let r = t.go(); assert_eq!((r.sent, r.fetched, r.skipped), (vec!["F/x y/it's.txt".to_string()], vec!["F/deep/er/z.txt".to_string()], vec![])); assert_eq!((t.get("b/x y/it's.txt").unwrap(), t.get("a/deep/er/z.txt").unwrap()), ("one".into(), "two".into())); assert_eq!(mark(&t.dir.join("a/deep/er/z.txt")), Some((3, 200)), "it keeps its time");
        assert!(t.get("a/.trashed-1.jpg").is_none() && t.get("b/.hidden").is_none()); assert_eq!(t.go(), Report::default());
        t.put("a/x y/it's.txt", "newer", 300); t.put("b/deep/er/z.txt", "newest", 400); let r = t.go(); assert_eq!((r.sent.len(), r.fetched.len(), r.kept.len()), (1, 1, 0)); assert_eq!((t.get("b/x y/it's.txt").unwrap(), t.get("a/deep/er/z.txt").unwrap()), ("newer".into(), "newest".into()));
    }
    #[test] fn nothing_is_lost_when_both_changed_or_one_was_deleted() {
        let mut t = two("both"); t.put("a/n.txt", "ours", 100); t.put("b/n.txt", "theirs", 200); t.put("a/same", "s", 1); t.put("b/same", "s", 9); let r = t.go(); assert_eq!(r.kept, ["F/n.txt and F/n (phone).txt"]); for d in ["a", "b"] { assert_eq!((t.get(&format!("{d}/n.txt")).unwrap(), t.get(&format!("{d}/n (phone).txt")).unwrap()), ("ours".into(), "theirs".into())); }
        assert_eq!(t.go(), Report::default()); fs::remove_file(t.dir.join("b/n.txt")).unwrap(); fs::remove_file(t.dir.join("a/same")).unwrap(); assert_eq!(t.go(), Report::default(), "a file that was deleted on one side stays on the other"); assert!(t.get("a/n.txt").is_some() && t.get("b/same").is_some());
        assert_eq!(beside(&t.dir.join("a"), "n.txt", "phone"), "n (phone 2).txt"); assert_eq!(beside(&t.dir, "x/noend", "desktop"), "x/noend (desktop)");
    }
    #[test] fn names_and_links_cannot_lead_out_of_the_folder() {
        for (n, ok) in [("a/b.txt", true), ("../x", false), ("a/../../x", false), ("/x", false), ("a//b", false), ("a\nb", false), ("c:x", false), ("a\\b", false), ("x.", false), ("", false), ("\u{1f600} kopi.jpg", true)] { assert_eq!(fine(n), ok, "{n:?}"); }
        let mut t = two("out"); fs::create_dir(t.dir.join("secret")).unwrap(); std::os::unix::fs::symlink(t.dir.join("secret"), t.dir.join("a/link")).unwrap(); std::os::unix::fs::symlink("/etc/hostname", t.dir.join("a/l.txt")).unwrap(); t.put("b/link/x.txt", "bad", 1); t.put("b/l.txt", "bad", 1); t.put("b/we:ird", "x", 1); t.put("b/big", &"x".repeat(1001), 1);
        let r = t.go(); assert_eq!(r.skipped.len(), 4, "{r:?}"); assert!(r.sent.is_empty() && r.fetched.is_empty()); assert_eq!(fs::read_dir(t.dir.join("secret")).unwrap().count(), 0); assert!(r.lines().iter().all(|l| l.starts_with("not copied:")));
        // An answer that lists what was not asked for is not believed.
        let l = there(&|_, _, _| Ok("1 2 /etc/passwd\nrubbish\n3 4 /sdcard/P/ok\n".into()), "/sdcard/P").unwrap(); assert_eq!(l.keys().collect::<Vec<_>>(), ["ok"]);
    }
    #[test] fn a_file_that_did_not_arrive_is_said_and_tried_again() {
        let mut t = two("lost"); t.put("a/f", "text", 5); let (a, b) = (t.dir.join("a"), t.dir.join("b")); let mut r = Report::default(); let broken = |c: &str, i: Option<File>, o: Option<File>| if c.contains("mv -f") { Err("disk full".into()) } else { shell(c, i, o) };
        folder(&broken, &a, Other { base: b.to_str().unwrap(), name: "F", who: "phone", most: 1000 }, &mut t.last, &mut r).unwrap(); assert_eq!(r.skipped, ["F/f: disk full"]); assert_eq!(t.go().sent, ["F/f"]);
    }
}
