//! Keeping folders on this computer and on the phone or the separate desktop the same. New and changed files go both ways. Nothing is ever deleted, and when both sides changed a file, both are kept.
use crate::config::{Config, DesktopConfig, PhoneConfig, Target};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::{self, File}, io::Read, path::{Path, PathBuf}, process::{Command, Stdio}};

/// Size and time of the last change.
type Mark = (u64, i64);
/// The same, and the exact time as that side writes it. Only for the moment of replacing: what Android says about it can change later by itself.
type List = BTreeMap<String, (Mark, String)>;
/// How a file looked on both sides when they were last the same.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
struct Same { here: Mark, there: Mark }
/// What was the same on both sides, by folder and file. After every file a line is added to a second file, so a copy that is stopped goes on where it was. The whole is written only before the first of these lines: with many files it is big.
#[derive(Default, Serialize, Deserialize)]
struct Memory { #[serde(skip)] file: PathBuf, /** The lines since the whole was written. */ #[serde(skip)] lines: Option<File>, /** The folder on this computer that it is about. */ folder: String, /** Files were sent that Android has not listed yet. */ #[serde(default)] unlisted: bool, known: BTreeMap<String, BTreeMap<String, Same>> }
/// One line: folder and file, what is the same now, or nothing when that was forgotten, and `unlisted`. The first line of the file says what folder on this computer they are about.
type Line = (String, String, Option<Same>, bool);
impl Memory {
    /// Starts empty when it is about another folder, or does not say: what is known of one folder would overwrite files of another.
    fn open(file: &Path, folder: &Path) -> Memory {
        let folder = fs::canonicalize(folder).unwrap_or(folder.into()).to_string_lossy().into_owned(); let old = fs::read(file).ok().and_then(|b| serde_json::from_slice::<Memory>(&b).ok()).filter(|m| m.folder == folder);
        let old = old.map(|mut m| {
            let t = fs::read(file.with_extension("lines")).unwrap_or_default(); let mut l = t.split_inclusive(|b| *b == b'\n').filter(|l| l.ends_with(b"\n"));
            if l.next().and_then(|f| serde_json::from_slice::<String>(f).ok()).is_some_and(|f| f == folder) { for (name, rel, s, u) in l.map_while(|l| serde_json::from_slice::<Line>(l).ok()) { let k = m.known.entry(name).or_default(); match s { Some(s) => { k.insert(rel, s); } None => { k.remove(&rel); } } m.unlisted = u; } } m
        });
        Memory { file: file.into(), folder, ..old.unwrap_or_default() }
    }
    fn save(&mut self) -> Result<(), String> {
        self.lines = None; let (tmp, lines) = (self.file.with_extension("new"), self.file.with_extension("lines")); fs::write(&tmp, serde_json::to_vec(self).unwrap()).and_then(|_| fs::rename(&tmp, &self.file)).map_err(|e| format!("{}: {e}", self.file.display()))?;
        // Lines that stay say what the whole says already.
        match fs::remove_file(&lines) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", lines.display())), _ => Ok(()) }
    }
    fn add(&mut self, name: &str, rel: &str, s: Option<Same>) -> Result<(), String> {
        use std::io::Write; let path = self.file.with_extension("lines"); let line = |v: String| v + "\n"; let wrong = |e: std::io::Error| format!("{}: {e}", path.display());
        let Some(f) = &mut self.lines else { self.save()?; let mut f = File::create(&path).map_err(wrong)?; f.write_all(line(serde_json::to_string(&self.folder).unwrap()).as_bytes()).map_err(wrong)?; self.lines = Some(f); return Ok(()); };
        // Nothing can follow half a line, so then the whole is written again.
        let r = f.write_all(line(serde_json::to_string(&(name, rel, s, self.unlisted)).unwrap()).as_bytes()); if r.is_err() { self.lines = None; } r.map_err(wrong)
    }
    fn get(&self, name: &str, rel: &str) -> Option<Same> { self.known.get(name)?.get(rel).copied() }
    fn forget(&mut self, name: &str, rel: &str) -> Result<(), String> { if self.known.get_mut(name).and_then(|k| k.remove(rel)).is_some() { self.add(name, rel, None) } else { Ok(()) } }
    fn put(&mut self, name: &str, rel: &str, s: Same) -> Result<(), String> { self.known.entry(name.into()).or_default().insert(rel.into(), s); self.add(name, rel, Some(s)) }
}
/// Stands for a file here that the other end does not have yet.
const NOT_THERE: Mark = (u64::MAX, -1);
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

/// How an error begins that no other file of this copy would get around either.
const FULL: &str = "there is not enough free space";
const LATE: &str = "it changed or came while files were being copied, so it is left for the next time";
const LINK: &str = "a folder on the way to it is a link";
const PLACE: &str = "there is a link or folder in its place";
/// So much stays free on both sides: a phone that is all but full stops working well.
const SPARE: u64 = 100_000_000;
fn full(place: &str, size: u64, free: &str) -> String { format!("{FULL} on {place}: it needs {} MB and has {free} MB", (size + SPARE).div_ceil(1_000_000)) }
/// A command that takes a file in at the other end, first under another name. It gets its place only once it is stored there whole.
/// Android says that all was written, and gives the right size and even the right content, while the storage below had no room for it: it answers from memory. Only `fsync` through the same open file (`dd conv=fsync`) hears of it. With root the storage below is read as well. The time is set again at the end: a file that takes the place of another gets that one's old time from Android, which shows only later and would look like a change.
/// None of the folders in `ways` may be a link. `old` is what the list said of this file, `Some("")` when it had none, and None when anything may be replaced.
fn take(ways: &[String], to: &str, size: u64, sum: &str, who: &str, old: Option<&str>) -> String {
    let way = std::iter::once("true".to_string()).chain(ways.iter().map(|w| format!("[ ! -L {} ]", quote(w)))).collect::<Vec<_>>().join(" && ");
    // Free is only what is not there for sure: for a name that is there in other capitals Android says "Invalid argument", and `mv` replaces that file all the same. Sometimes it even says that it is not there, so the folder is listed too.
    let (dir, own) = to.rsplit_once('/').unwrap(); let twin = if old == Some("") { format!("[ -z \"$(ls -a {} | grep -ixF -e {} | grep -vxF -e {})\" ] || no {}\n", quote(dir), quote(own), quote(own), quote(LATE)) } else { String::new() };
    let look = old.map_or(String::new(), |o| format!("{twin}s=$(LC_ALL=C stat -c '%s %y' \"$t\" 2>&1); case \"$s\" in *': No such file or directory') s=;; esac; [ \"$s\" = {} ] || no {}", quote(o), quote(LATE)));
    let (tmp, d, to) = (quote(&format!("{dir}/.plan6-part")), quote(dir), quote(to)); let need = (size + SPARE).div_ceil(1024); let say = full(&format!("the {who}"), size, "$(($4 * 1024 / 1000000))");
    format!(r#"umask 022; t={to}; way() {{ {way}; }}; way || {{ echo '{LINK}' >&2; exit 1; }}; mkdir -p {d} && rm -f {tmp} || exit 1; no() {{ way && rm -f {tmp}; echo "$1" >&2; exit 1; }}; low=$(readlink -f {d}); case "$low" in /storage/emulated/*) low=/data/media/${{low#/storage/emulated/}}; [ -r "$low" ] || low=;; *) low=;; esac
for p in {d} "$low"; do [ -n "$p" ] || continue; set -- $(df -Pk "$p" 2>/dev/null | tail -n 1); case "$4" in ''|*[!0-9]*) ;; *) [ "$4" -ge {need} ] || no "{say}";; esac; done
e=$(dd of={tmp} bs=1048576 conv=fsync 2>&1) || case "$e" in *"No space"*) set -- 0 0 0 0; no "{say}";; *) no "$e";; esac
f={tmp}; [ -n "$low" ] && [ -f "$low/.plan6-part" ] && f=$low/.plan6-part; s=$({{ dd if="$f" bs=1048576 iflag=direct 2>/dev/null || cat "$f"; }} | sha256sum); [ "${{s%% *}}" = {sum} ] || no "it did not arrive whole"
n=$(date +%s); touch -d "@$n" {tmp} 2>/dev/null; way || no '{LINK}'; if [ -L "$t" ] || [ -e "$t" ] && [ ! -f "$t" ]; then no '{PLACE}'; fi
{look}
mv -f {tmp} "$t" || no "it could not get its place"; if touch -d "@$n" "$t" 2>/dev/null; then echo "{size} $n"; else stat -c '%s %Y' "$t"; fi; sync {d} 2>/dev/null; true"#)
}
/// SHA-256 of a file here.
fn sum(p: &Path) -> Result<String, String> {
    let mut f = File::open(p).map_err(|e| e.to_string())?; let mut c = ring::digest::Context::new(&ring::digest::SHA256); let mut b = vec![0; 1 << 20];
    loop { let n = f.read(&mut b).map_err(|e| e.to_string())?; if n == 0 { break; } c.update(&b[..n]); } Ok(c.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect())
}
/// Bytes that are free where this folder is. None when that is not known.
#[cfg(unix)]
fn free(dir: &Path) -> Option<u64> { let o = Command::new("df").arg("-Pk").arg(dir).output().ok()?; String::from_utf8_lossy(&o.stdout).lines().last()?.split_whitespace().nth(3)?.parse::<u64>().ok().map(|k| k * 1024) }
#[cfg(windows)]
fn free(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt; #[link(name = "kernel32")] unsafe extern "system" { fn GetDiskFreeSpaceExW(dir: *const u16, mine: *mut u64, all: *mut u64, free: *mut u64) -> i32; }
    let w: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect(); let mut n = 0; (unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut n, std::ptr::null_mut(), std::ptr::null_mut()) } != 0).then_some(n)
}
fn room(free: Option<u64>, size: u64) -> Result<(), String> { match free { Some(f) if f < size + SPARE => Err(full("this computer", size, &(f / 1_000_000).to_string())), _ => Ok(()) } }
/// Whether `a` is shorter than `b` and all of it is how `b` begins, as when the rest was cut off.
fn cut(a: &Path, b: &Path) -> bool {
    let (Ok(f), Ok(g)) = (File::open(a), File::open(b)) else { return false }; let (Ok(m), Ok(n)) = (f.metadata(), g.metadata()) else { return false }; if m.len() >= n.len() { return false; }
    let (mut f, mut g) = (std::io::BufReader::new(f), std::io::BufReader::new(g).take(m.len())); let (mut x, mut y) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop { let Ok(k) = f.read(&mut x) else { return false }; if k == 0 { return true; }
        if g.read_exact(&mut y[..k]).is_err() || x[..k] != y[..k] { return false; } }
}
/// The folders below `top` on the way to `rel`.
fn ways(top: &str, rel: &str) -> Vec<String> { rel.match_indices('/').map(|(k, _)| format!("{top}/{}", &rel[..k])).collect() }
/// The folder of [files] itself, and those above it that its name has too, as in "DCIM/Camera".
fn tops(base: &str, name: &str) -> Vec<String> { Path::new(base).ancestors().take(name.split('/').count()).map(|p| p.to_string_lossy().into_owned()).collect() }
fn quote(s: &str) -> String { format!("'{}'", s.replace('\'', "'\\''")) }
/// A name that is safe as a path below a folder on every system. Names from the phone can be anything.
pub(crate) fn fine(rel: &str) -> bool { !rel.is_empty() && rel.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with(['.', ' ']) && !p.chars().any(|c| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))) }
fn hidden(rel: &str) -> bool { rel.split('/').any(|p| p.starts_with('.')) }
fn mark(p: &Path) -> Option<Mark> { let m = fs::symlink_metadata(p).ok()?; m.is_file().then(|| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64))) }
/// The same with the exact time.
fn exact(p: &Path) -> Option<(Mark, String)> { let m = fs::symlink_metadata(p).ok()?; m.is_file().then(|| (mark(p), format!("{:?}", m.modified().ok()))).and_then(|(k, x)| Some((k?, x))) }
/// Links are not followed: they could lead out of the folder.
fn here(root: &Path, at: &str, out: &mut List) -> Result<(), String> {
    for e in fs::read_dir(root.join(at)).map_err(|e| format!("{}: {e}", root.join(at).display()))?.flatten() {
        let Ok(n) = e.file_name().into_string() else { continue }; if n.starts_with('.') { continue; }
        let rel = if at.is_empty() { n } else { format!("{at}/{n}") }; let Ok(t) = e.file_type() else { continue };
        if t.is_dir() { here(root, &rel, out)?; } else if let Some(m) = exact(&root.join(&rel)) { out.insert(rel, m); }
    } Ok(())
}
fn there(sh: &Shell, base: &str, name: &str) -> Result<List, String> {
    let b = quote(base); let t = sh(&format!("umask 022; {} || {{ echo {} >&2; exit 1; }}; mkdir -p {b} && find {b}/ -type f -exec stat -c '%s %Y %y %n' {{}} +", tops(base, name).iter().map(|w| format!("[ ! -L {} ]", quote(w))).collect::<Vec<_>>().join(" && "), quote(&format!("{base} is a link, and nothing is written through one"))), None, None)?;
    // "." is what an ending slash and a second one can leave behind
    Ok(t.lines().filter_map(|l| { let w: Vec<&str> = l.splitn(6, ' ').collect(); let [s, m, day, time, zone, n] = w[..] else { return None }; Some((n.strip_prefix(base)?.trim_start_matches('/').to_string(), ((s.parse().ok()?, m.parse().ok()?), format!("{s} {day} {time} {zone}")))) }).collect())
}
/// No folder on the way to a file here may be a link to somewhere else.
fn inside(root: &Path, name: &str, rel: &str) -> bool { if linked(root, name) { return false; } let mut p = root.to_path_buf(); let mut parts: Vec<&str> = rel.split('/').collect(); parts.pop(); parts.iter().all(|d| { p.push(d); fs::symlink_metadata(&p).map_or(true, |m| m.is_dir()) }) }
fn linked(root: &Path, name: &str) -> bool { root.ancestors().take(name.split('/').count()).any(|p| p.is_symlink()) }
fn alike(a: &Path, b: &Path) -> bool { matches!((fs::read(a), fs::read(b)), (Ok(a), Ok(b)) if a == b) }
/// "photo.jpg" → "photo (phone).jpg", or with a number when that is taken by something else than `part`. `taken` knows the names at the other end.
fn beside(root: &Path, rel: &str, who: &str, part: &Path, taken: &dyn Fn(&str) -> bool) -> String {
    let (dir, name) = rel.rsplit_once('/').map_or(("", rel), |(d, n)| (d, n)); let (stem, end) = name.rsplit_once('.').map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    (1..).map(|k| format!("{}{}{stem} ({who}{}){end}", dir, if dir.is_empty() { "" } else { "/" }, if k == 1 { String::new() } else { format!(" {k}") })).find(|n| { let p = root.join(n); fs::symlink_metadata(&p).is_err() && !taken(n) || mark(&p).is_some() && alike(&p, part) }).unwrap()
}

/// The same folder at the other end: where, its short name, what the other end is, and the largest file in bytes.
#[derive(Clone, Copy)]
struct Other<'a> { base: &'a str, name: &'a str, who: &'a str, most: u64 }
/// Make one folder the same on both sides. `known` is what is known from before.
fn folder(sh: &Shell, root: &Path, Other { base, name, who, most }: Other, known: &mut Memory, r: &mut Report) -> Result<(), String> {
    if linked(root, name) { return Err(format!("{} is a link, and nothing is written through one", root.display())); }
    fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?; let (mut a, mut b) = (List::new(), there(sh, base, name)?); here(root, "", &mut a)?; b.retain(|n, _| !hidden(n));
    // A storage that ignores capitals has room for only one of "A.txt" and "a.txt".
    let low = |l: &List| l.keys().map(|n| (n.to_lowercase(), n.clone())).fold(BTreeMap::<String, Vec<String>>::new(), |mut m, (k, n)| { m.entry(k).or_default().push(n); m }); let (mut a_low, mut b_low) = (low(&a), low(&b));
    let twin = |l: &BTreeMap<String, Vec<String>>, rel: &str| l.get(&rel.to_lowercase()).and_then(|v| v.iter().find(|n| *n != rel)).map(|n| format!("there is {name}/{n} too, and the names differ only in capitals"));
    let part = root.join(".plan6-part"); const BROKEN: &str = "it did not arrive whole, or changed meanwhile";
    let get = |rel: &str, size: u64| -> Result<(), String> { let _ = fs::remove_file(&part); room(free(root), size)?; let from = quote(&format!("{base}/{rel}")); let f = File::create(&part).map_err(|e| e.to_string())?;
        // Through the same open file, for the same reason as at the other end.
        sh(&format!("cat {from}"), None, Some(f.try_clone().map_err(|e| e.to_string())?))?; f.sync_all().map_err(|e| e.to_string())?; if mark(&part).is_none_or(|m| m.0 != size) { return Err(BROKEN.into()); }
        if sh(&format!("sha256sum < {from}"), None, None)?.split_whitespace().next() == Some(sum(&part)?.as_str()) { Ok(()) } else { Err(BROKEN.into()) } };
    // Gives how it looks there now, once it is there as a whole.
    let put = |rel: &str, was: &(Mark, String), old: &str| -> Result<Mark, String> { let from = root.join(rel); let still = || inside(root, name, rel) && exact(&from).as_ref() == Some(was); let s = sum(&from); if !still() { return Err(BROKEN.into()); }
        let t = sh(&take(&[tops(base, name), ways(base, rel)].concat(), &format!("{base}/{rel}"), was.0.0, &s?, who, Some(old)), Some(File::open(&from).map_err(|e| e.to_string())?), None)?;
        t.trim().split_once(' ').and_then(|(s, m)| Some((s.parse().ok()?, m.parse().ok()?))).filter(|m: &Mark| m.0 == was.0.0 && still()).ok_or(BROKEN.into()) };
    // On the disk before it is known: after a power cut an empty file would count as a new one.
    let keep = |rel: &str, time: i64, old: Option<&(Mark, String)>| -> Result<(Mark, String), String> { let to = root.join(rel); if !inside(root, name, rel) { return Err(LINK.into()); }
        if let Some(d) = to.parent() { fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        let f = File::options().write(true).open(&part).map_err(|e| e.to_string())?; if let Ok(t) = u64::try_from(time) { let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(t)); } f.sync_all().map_err(|e| e.to_string())?; drop(f); let new = exact(&part).ok_or(BROKEN)?;
        if !inside(root, name, rel) { return Err(LINK.into()); }
        if fs::symlink_metadata(&to).is_ok_and(|m| !m.is_file()) { return Err(PLACE.into()); }
        if exact(&to).as_ref() != old { return Err(LATE.into()); } fs::rename(&part, &to).map_err(|e| e.to_string())?; Ok(new) };
    let all: std::collections::BTreeSet<String> = a.keys().chain(b.keys()).cloned().collect();
    for rel in all {
        let (mine, theirs, was) = (a.get(&rel), b.get(&rel), known.get(name, &rel)); let (h, p) = (mine.map(|m| m.0), theirs.map(|m| m.0)); let shown = format!("{name}/{rel}");
        let (h_new, p_new) = (h.is_some() && h != was.map(|w| w.here), p.is_some() && p != was.map(|w| w.there)); if !h_new && !p_new { continue; }
        if !fine(&rel) { r.skipped.push(format!("{shown:?}: its name does not work on every system")); continue; }
        if h.is_none() && inside(root, name, &rel) && mark(&root.join(&rel)).is_some() { known.forget(name, &rel)?; r.skipped.push(format!("{shown}: {LATE}")); continue; }
        if !inside(root, name, &rel) || h.is_none() && fs::symlink_metadata(root.join(&rel)).is_ok() { r.skipped.push(format!("{shown}: there is a link or folder in its place here")); continue; }
        if h.filter(|_| h_new).into_iter().chain(p.filter(|_| p_new)).any(|m| m.0 > most) { r.skipped.push(format!("{shown}: larger than {} MB", most / 1_000_000)); continue; }
        // Both at the same end already: capitals count there.
        if let Some(w) = if h_new && p.is_none() { twin(&b_low, &rel) } else { None }.or_else(|| if p_new && h.is_none() { twin(&a_low, &rel) } else { None }) { r.skipped.push(format!("{shown}: {w}")); continue; }
        let done = (|| -> Result<(), String> {
            let old = theirs.map_or("", |t| t.1.as_str()); let send = |known: &mut Memory, rel: &str, here: &(Mark, String), old: &str| { let there = put(rel, here, old)?; known.unlisted = true; known.put(name, rel, Same { here: here.0, there }) };
            if h_new && !p_new { send(known, &rel, mine.unwrap(), old)?; b_low.entry(rel.to_lowercase()).or_default().push(rel.clone()); r.sent.push(shown.clone()); return Ok(()); }
            let there = p.unwrap(); get(&rel, there.0)?;
            // One that lost its end is not a change that anybody made: the whole one stays.
            if !h_new && !(h.is_some() && cut(&part, &root.join(&rel))) { let here = keep(&rel, there.1, mine)?.0; known.put(name, &rel, Same { here, there })?; a_low.entry(rel.to_lowercase()).or_default().push(rel.clone()); r.fetched.push(shown.clone()); return Ok(()); }
            if alike(&part, &root.join(&rel)) { return known.put(name, &rel, Same { here: h.unwrap(), there }); }
            // Theirs gets a new name on both sides, and ours takes the old place. Once theirs is safe here, only sending is left.
            let other = beside(root, &rel, who, &part, &|n| b_low.contains_key(&n.to_lowercase()) || a_low.get(&n.to_lowercase()).is_some_and(|v| v.iter().any(|o| o != n))); let m = keep(&other, there.1, exact(&root.join(&other)).filter(|_| alike(&root.join(&other), &part)).as_ref())?; known.put(name, &rel, Same { here: NOT_THERE, there })?; r.kept.push(format!("{shown} and {name}/{other}")); 
            // One that arrived before an earlier copy was stopped is compared on its own turn.
            if !b_low.contains_key(&other.to_lowercase()) { send(known, &other, &m, "")?; } send(known, &rel, mine.unwrap(), old)
        })();
        if let Err(e) = done {
            // The next copy must see that both changed, also when it happened within the same second and with the same size.
            if e.contains(LATE) { known.forget(name, &rel)?; } let e = format!("{shown}: {e}"); if e.contains(FULL) { let _ = fs::remove_file(&part); return Err(e); } r.skipped.push(e); }
    }
    let _ = fs::remove_file(&part); Ok(())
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
    if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).into()) } else { Err(crate::driver::complaint(&o)) }
}
/// Where files go to: a phone, or a separate desktop by its name.
#[derive(Clone, Debug)]
pub enum End { Phone(PhoneConfig), Desktop(String), /** This computer, with the home folder. */ Here(PathBuf) }
impl End {
    /// None for devices that files cannot be copied to.
    pub fn of(cfg: &Config) -> Option<End> { match cfg.target() { Target::Phone(PhoneConfig::Appium { .. }) => None, Target::Phone(p) => Some(End::Phone(p.clone())), Target::Desktop(DesktopConfig::Container { name }) => Some(End::Desktop(name.clone())), Target::Desktop(DesktopConfig::Here { .. }) => std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).filter(|h| !h.is_empty()).map(|h| End::Here(h.into())) } }
    fn who(&self) -> &'static str { if matches!(self, End::Desktop(_)) { "desktop" } else { "phone" } }
    fn id(&self) -> String { match self { End::Phone(PhoneConfig::Container { name, .. } | PhoneConfig::Adb { serial: name }) | End::Desktop(name) => name.clone(), _ => String::new() } }
    /// Where its own files are.
    fn base(&self) -> String { match self { End::Desktop(_) => "/home/owner".into(), End::Here(d) => d.display().to_string(), _ => "/sdcard".into() } }
    fn sh(&self, cmd: &str, i: Option<File>, o: Option<File>) -> Result<String, String> {
        let exec = |engine: &str, name: &str, shell: &str| { if !crate::driver::good_name(name) { return Err("bad name".to_string()); } let mut c = Command::new(engine); c.args(["exec", "-i", name, shell, "-c", cmd]); Ok(c) };
        match self {
            End::Phone(PhoneConfig::Adb { serial }) => { let mut c = Command::new("adb"); c.args(["-s", serial, "shell", "-T", cmd]); run(c, i, o) }
            End::Phone(PhoneConfig::Container { name, .. }) => run(exec("docker", name, "/system/bin/sh")?, i, o),
            End::Desktop(name) => run(exec(crate::driver::engine(), name, "/bin/sh")?, i, o), End::Phone(_) => Err("files cannot be copied through Appium".into()),
            End::Here(_) => { let mut c = Command::new("/bin/sh"); c.args(["-c", cmd]); run(c, i, o) }
        }
    }
    /// A phone in the network can drop off.
    fn reach(&self) { if let End::Phone(PhoneConfig::Adb { serial }) = self { if serial.contains(':') { let _ = Command::new("adb").args(["connect", serial]).output(); } } }
    /// Put one file there, as a new one.
    pub fn put(&self, from: &Path, rel: &str) -> Result<(), String> { self.put_at(from, &format!("{}/{rel}", self.base())) }
    /// Put a file where only our driver looks for it, not among the owner's own, and say where that is. It is deleted when nobody holds the answer any more, however that came about. Let go of the last one before the next of the same name.
    pub fn lend(&self, from: &Path, name: &str) -> Result<Lent, String> { let dir: String = match self { End::Here(d) => d.display().to_string(), _ => "/data/local/tmp".into() }; let l = Lent { end: self.clone(), file: format!("{dir}/plan6-lent-{name}") }; self.put_at(from, &l.file).map(|_| l) }
    fn put_at(&self, from: &Path, to: &str) -> Result<(), String> {
        if let End::Here(_) = self { let to = Path::new(to); let tmp = to.with_file_name(".plan6-part"); let dir = to.parent().unwrap_or(to); fs::create_dir_all(dir).map_err(|e| e.to_string())?; room(free(dir), fs::metadata(from).map_err(|e| e.to_string())?.len())?; return fs::copy(from, &tmp).and_then(|_| File::options().write(true).open(&tmp)?.sync_all()).and_then(|_| fs::rename(&tmp, to)).map_err(|e| { let _ = fs::remove_file(&tmp); e.to_string() }); }
        let base = self.base(); let (top, rel) = to.strip_prefix(&base).and_then(|r| r.strip_prefix('/')).map(|r| (base.as_str(), r)).or_else(|| to.rsplit_once('/')).ok_or("no folder")?;
        self.reach(); let size = fs::metadata(from).map_err(|e| e.to_string())?.len(); let got = self.sh(&take(&ways(top, rel), to, size, &sum(from)?, self.who(), None), Some(File::open(from).map_err(|e| e.to_string())?), None)?; if got.split_whitespace().next() == Some(size.to_string().as_str()) { Ok(()) } else { Err("it did not arrive whole".into()) }
    }
    /// How to type the path of such a file into an app's own window for choosing files. On this computer without the owner's name, which nobody else needs to read. None on a phone.
    pub fn typed(&self, rel: &str) -> Option<String> { match self { End::Phone(_) => None, End::Desktop(_) => Some(format!("{}/{rel}", self.base())), End::Here(_) if cfg!(windows) => Some(format!("%USERPROFILE%\\{}", rel.replace('/', "\\"))), End::Here(_) => Some(format!("~/{rel}")) } }
    /// Apps find pictures only after Android has listed them. False when that did not work.
    pub fn scan(&self) -> bool {
        let scan = "content call --uri content://media --method scan_volume --arg external_primary >/dev/null 2>&1; echo listed"; match self { End::Phone(PhoneConfig::Container { name, runtime }) => crate::driver::command(runtime, name, scan), End::Phone(_) => self.sh(scan, None, None), _ => return true }.is_ok_and(|o| o.contains("listed"))
    }
}
impl End {
    /// Get a file that our driver made there, which is then gone from there.
    pub fn fetch(&self, file: &str, to: &Path) -> Result<(), String> {
        let l = Lent { end: self.clone(), file: file.into() }; let part = to.with_extension("part"); if let Some(d) = to.parent() { fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?; }
        let r = match self { End::Here(_) => fs::copy(&l.file, &part).map(|_| ()).map_err(|e| e.to_string()), _ => File::create(&part).map_err(|e| e.to_string()).and_then(|f| self.sh(&format!("cat {}", quote(&l.file)), None, Some(f)).map(|_| ())) };
        let r = r.and_then(|_| if fs::metadata(&part).is_ok_and(|m| m.len() > 0) { fs::rename(&part, to).map_err(|e| e.to_string()) } else { Err("it is empty".into()) }); if r.is_err() { let _ = fs::remove_file(&part); } r
    }
}
/// Where pictures and recordings of the screen are kept on this computer, and where the device has them.
#[derive(Clone, Debug)]
pub struct Keep { pub dir: PathBuf, pub end: Option<End>, /** Recordings have sound. */ pub sound: bool, /** Also for goals that are not the owner's own. */ pub others: bool }
/// A file that lies on the device for a while.
#[derive(Debug)]
pub struct Lent { end: End, pub file: String }
impl Drop for Lent { fn drop(&mut self) { let _ = match &self.end { End::Here(_) => fs::remove_file(&self.file).map_err(|e| e.to_string()), e => { e.reach(); e.sh(&format!("rm -f {} {}", quote(&self.file), quote(&format!("{}/.plan6-part", self.file.rsplit_once('/').unwrap().0))), None, None).map(|_| ()) } }; } } // out of reach: our driver looks for old ones when it starts
/// The owner's own folders that `pick` may take photos and videos from. They are only read.
#[derive(Clone, Debug)]
pub struct Store { pub from: Vec<String>, pub newest: usize, /** Bytes. */ pub max: u64, pub end: End }

/// Sync every folder of [files]. `runs` keeps what is known from before.
pub fn sync(cfg: &Config, runs: &Path) -> Result<Report, String> {
    let f = cfg.files.as_ref().ok_or("there is no [files] block in the settings")?; if cfg.here() { return Err("nothing has to be copied: the agent works on this computer".into()); } let end = End::of(cfg).ok_or("[files] does not work with this device")?; let (who, base) = (end.who(), end.base()); end.reach(); let sh = |cmd: &str, i: Option<File>, o: Option<File>| end.sh(cmd, i, o);
    let safe: String = end.id().chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect(); let known: PathBuf = runs.join(format!("files-{who}-{safe}.json"));
    fs::create_dir_all(&f.folder).map_err(|e| format!("{}: {e}", f.folder))?; let mut known = Memory::open(&known, Path::new(&f.folder)); let mut r = Report::default(); let mut wrong = None;
    for n in &f.folders { if let Err(e) = folder(&sh, &Path::new(&f.folder).join(n), Other { base: &format!("{base}/{n}"), name: n, who, most: f.max_mb * 1_000_000 }, &mut known, &mut r) { wrong = Some(e); break; } }
    yours(Path::new(&f.folder));
    // Also for files of an earlier copy that was stopped before this.
    if known.unlisted { if end.scan() { known.unlisted = false; known.save()?; } else { r.skipped.push("the phone could not list the new files yet; apps may show them only later".into()); } }
    if let Some(e) = wrong { return Err(e); }
    Ok(r)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    /// Two folders on this computer, one of them reached through a real shell.
    struct Two { dir: PathBuf, last: Memory }
    impl Drop for Two { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.dir); } }
    fn two(n: &str) -> Two { let dir = std::env::temp_dir().join(format!("plan6 fi'les {n} {}", std::process::id())); let _ = fs::remove_dir_all(&dir); fs::create_dir_all(dir.join("a")).unwrap(); fs::create_dir_all(dir.join("b")).unwrap(); Two { last: Memory::open(&dir.join("known.json"), &dir.join("a")), dir } }
    fn shell(cmd: &str, i: Option<File>, o: Option<File>) -> Result<String, String> { let o = Command::new("/bin/sh").args(["-c", cmd]).stdin(i.map_or_else(Stdio::null, Stdio::from)).stdout(o.map_or_else(Stdio::piped, Stdio::from)).output().unwrap(); if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).into()) } else { Err(String::from_utf8_lossy(&o.stderr).trim().into()) } }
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
        assert_eq!(beside(&t.dir.join("a"), "n.txt", "phone", Path::new("/none"), &|_| false), "n (phone 2).txt"); assert_eq!(beside(&t.dir, "x/noend", "desktop", Path::new("/none"), &|_| false), "x/noend (desktop)");
    }
    #[test] fn names_and_links_cannot_lead_out_of_the_folder() {
        for (n, ok) in [("a/b.txt", true), ("../x", false), ("a/../../x", false), ("/x", false), ("a//b", false), ("a\nb", false), ("c:x", false), ("a\\b", false), ("x.", false), ("", false), ("\u{1f600} kopi.jpg", true)] { assert_eq!(fine(n), ok, "{n:?}"); }
        let mut t = two("out"); fs::create_dir(t.dir.join("secret")).unwrap(); std::os::unix::fs::symlink(t.dir.join("secret"), t.dir.join("a/link")).unwrap(); std::os::unix::fs::symlink("/etc/hostname", t.dir.join("a/l.txt")).unwrap(); t.put("b/link/x.txt", "bad", 1); t.put("b/l.txt", "bad", 1); t.put("b/we:ird", "x", 1); t.put("b/big", &"x".repeat(1001), 1);
        let r = t.go(); assert_eq!(r.skipped.len(), 4, "{r:?}"); assert!(r.sent.is_empty() && r.fetched.is_empty()); assert_eq!(fs::read_dir(t.dir.join("secret")).unwrap().count(), 0); assert!(r.lines().iter().all(|l| l.starts_with("not copied:")));
        // An answer that lists what was not asked for is not believed.
        let l = there(&|_, _, _| Ok("1 2 2026-01-01 00:00:00.5 +0000 /etc/passwd\nrubbish\n3 4 2026-01-01 00:00:00.5 +0000 /sdcard/P/ok\n".into()), "/sdcard/P", "P").unwrap(); assert_eq!(l.keys().collect::<Vec<_>>(), ["ok"]);
    }
    /// Every run is cut off after so many commands, as if plan6 were killed, and the next one knows only what is on the disk.
    fn cut_off(t: &mut Two, most: usize) -> usize {
        for run in 1..200 {
            let n = std::cell::Cell::new(0); let (a, b) = (t.dir.join("a"), t.dir.join("b")); let sh = |c: &str, i: Option<File>, o: Option<File>| { if n.replace(n.get() + 1) == most { std::panic::resume_unwind(Box::new("killed")); } shell(c, i, o) };
            let mut known = Memory::open(&t.last.file, &a); let mut r = Report::default(); let other = Other { base: b.to_str().unwrap(), name: "F", who: "phone", most: 1000 };
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| folder(&sh, &a, other, &mut known, &mut r).unwrap())).is_ok() { assert_eq!(r.skipped, [""; 0]); t.last = Memory::open(&t.last.file, &a); return run; }
        } panic!("it never ends");
    }
    #[test] fn a_copy_that_is_stopped_again_and_again_still_ends() {
        let mut t = two("stopped"); for k in 0..6 { t.put(&format!("a/ours {k}"), &format!("o{k}"), 10); t.put(&format!("b/theirs {k}"), &format!("t{k}"), 20); t.put(&format!("a/same {k}"), "s", 1); t.put(&format!("b/same {k}"), "s", 9); } t.put("a/n.txt", "ours", 1); t.put("b/n.txt", "theirs", 2);
        // The list, and at least one file in each run.
        let runs = cut_off(&mut t, 3); assert!(runs <= 22, "{runs}"); assert!(t.last.unlisted); for d in ["a", "b"] { for k in 0..6 { assert_eq!((t.get(&format!("{d}/ours {k}")), t.get(&format!("{d}/theirs {k}"))), (Some(format!("o{k}")), Some(format!("t{k}")))); } assert_eq!((t.get(&format!("{d}/n.txt")).unwrap(), t.get(&format!("{d}/n (phone).txt")).unwrap()), ("ours".into(), "theirs".into())); assert_eq!(fs::read_dir(t.dir.join(d)).unwrap().count(), 20, "nothing twice"); }
        assert_eq!(t.go(), Report::default());
    }
    #[test] fn half_a_file_never_takes_the_place_of_a_whole_one() {
        let mut t = two("half"); t.put("a/f", "whole text", 5); t.put("b/f", "whole text", 5); t.go(); t.put("a/f", "a newer text", 6); t.put("half", "a new", 6); let (a, b, h) = (t.dir.join("a"), t.dir.join("b"), t.dir.join("half")); let half = |c: &str, i: Option<File>, o: Option<File>| shell(c, i.map(|_| File::open(&h).unwrap()), o);
        let mut r = Report::default(); folder(&half, &a, Other { base: b.to_str().unwrap(), name: "F", who: "phone", most: 1000 }, &mut t.last, &mut r).unwrap(); assert!(r.sent.is_empty() && r.skipped[0].starts_with("F/f: it did not arrive whole"), "{r:?}"); assert_eq!((t.get("b/f").unwrap(), fs::read_dir(&b).unwrap().count()), ("whole text".into(), 1)); assert_eq!(t.go(), Report { sent: vec!["F/f".into()], ..Default::default() }); assert_eq!(t.get("b/f").unwrap(), "a newer text");
    }
    /// Runs the shell's command with a program of ours in front of the real one.
    fn with(t: &Two, name: &str, does: &str) -> impl Fn(&str, Option<File>, Option<File>) -> Result<String, String> { use std::os::unix::fs::PermissionsExt; let d = t.dir.join(format!("bin {name}")); fs::create_dir_all(&d).unwrap(); fs::write(d.join(name), format!("#!/bin/sh\n{does}\n")).unwrap(); fs::set_permissions(d.join(name), fs::Permissions::from_mode(0o755)).unwrap(); move |c, i, o| shell(&format!("PATH={}:$PATH; {c}", quote(d.to_str().unwrap())), i, o) }
    /// One copy in which something else happens once: before the first command that holds `at`, so after the lists were made.
    fn meanwhile(t: &mut Two, at: &str, does: impl Fn(&Path)) -> Report {
        let (dir, once) = (t.dir.clone(), std::cell::Cell::new(true)); let sh = |c: &str, i: Option<File>, o: Option<File>| { if c.contains(at) && once.replace(false) { does(&dir); } shell(c, i, o) };
        let mut r = Report::default(); folder(&sh, &t.dir.join("a"), Other { base: t.dir.join("b").to_str().unwrap(), name: "F", who: "phone", most: 1000 }, &mut t.last, &mut r).unwrap(); assert!(!once.get(), "{at} never came"); r
    }
    /// Every version of `all` is still somewhere on this side.
    fn has(t: &Two, d: &str, all: &[&str]) { let l: Vec<String> = fs::read_dir(t.dir.join(d)).unwrap().flatten().filter_map(|e| fs::read_to_string(e.path()).ok()).collect(); for v in all { assert!(l.iter().any(|x| x == v), "{v} is gone from {d}: {l:?}"); } }
    const SENDS: &str = "dd of="; const FETCHES: &str = "cat '";
    #[test] fn what_changed_or_came_after_the_list_is_never_replaced() {
        // (what was known, the new version, where it is, when, where the other one is written meanwhile)
        for (from, at, to) in [("a", SENDS, "b"), ("b", FETCHES, "a")] { for old in [true, false] {
            let mut t = two(&format!("late {from} {old}")); if old { t.put("a/f", "old", 5); t.go(); } t.put(&format!("{from}/f"), "new", 9);
            // As long as the old one, and even within the same second.
            let r = meanwhile(&mut t, at, |d| { fs::write(d.join(to).join("f"), "own").unwrap(); if old && to == "a" { File::options().write(true).open(d.join("a/f")).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(5500)).unwrap(); } });
            assert_eq!(t.get(&format!("{to}/f")).unwrap(), "own", "{from} {old}"); assert_eq!((r.skipped.len(), r.sent.len() + r.fetched.len()), (1, 0), "{r:?}"); assert!(r.skipped[0].starts_with("F/f: it changed or came"), "{r:?}");
            let r = t.go(); assert_eq!((r.kept.len(), r.skipped.len()), (1, 0), "{r:?}"); for d in ["a", "b"] { has(&t, d, &["new", "own"]); assert_eq!(fs::read_dir(t.dir.join(d)).unwrap().count(), 2); } assert_eq!(t.go(), Report::default());
        } }
        // While both are being kept.
        for (at, to) in [(FETCHES, "a"), (SENDS, "b")] { let mut t = two(&format!("late both {to}")); t.put("a/f", "ours", 1); t.put("b/f", "theirs", 2); meanwhile(&mut t, at, |d| { fs::write(d.join(to).join("f"), "third").unwrap(); fs::write(d.join(to).join("f (phone)"), "fourth").unwrap(); }); for _ in 0..3 { t.go(); } for d in ["a", "b"] { has(&t, d, if to == "a" { &["theirs", "third", "fourth"] } else { &["ours", "theirs", "third", "fourth"] }); } assert_eq!(t.go(), Report::default()); }
        // The one that is sent changes itself.
        let mut t = two("late self"); t.put("a/f", "first", 5); let r = meanwhile(&mut t, SENDS, |d| fs::write(d.join("a/f"), "other").unwrap()); assert_eq!(r.skipped.len(), 1, "{r:?}"); t.go(); for d in ["a", "b"] { has(&t, d, &["other"]); }
        // Only the phone has a file by the name that theirs would get.
        let mut t = two("late name"); t.put("a/f", "ours", 1); t.put("b/f", "theirs", 2); t.put("b/f (phone)", "older", 2); t.go(); t.go(); for d in ["a", "b"] { has(&t, d, &["ours", "theirs", "older"]); }
    }
    #[test] fn an_edit_right_after_it_got_its_place_is_seen() {
        let mut t = two("after"); t.put("b/f", "one", 5); t.go(); t.put("a/f", "two", 9); let b = t.dir.join("b/f"); let sh = |c: &str, i: Option<File>, o: Option<File>| { let r = shell(c, i, o); if c.contains(SENDS) { fs::write(&b, "own").unwrap(); File::options().write(true).open(&b).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(3)).unwrap(); } r };
        let mut r = Report::default(); folder(&sh, &t.dir.join("a"), Other { base: t.dir.join("b").to_str().unwrap(), name: "F", who: "phone", most: 1000 }, &mut t.last, &mut r).unwrap(); assert_eq!(t.go().fetched, ["F/f"]); assert_eq!(t.get("a/f").unwrap(), "own");
    }
    #[test] fn names_that_differ_only_in_capitals_never_meet() {
        for (from, to, at) in [("a", "b", SENDS), ("b", "a", FETCHES)] {
            let mut t = two(&format!("caps {from}")); t.put(&format!("{from}/A.txt"), "upper", 5); t.put(&format!("{to}/a.txt"), "lower", 5); let r = t.go(); assert_eq!((r.skipped.len(), r.sent.len() + r.fetched.len()), (2, 0), "{r:?}"); assert!(r.skipped.iter().all(|s| s.contains("only in capitals"))); for (d, f, v) in [(from, "A.txt", "upper"), (to, "a.txt", "lower")] { assert_eq!((t.get(&format!("{d}/{f}")).unwrap().as_str(), fs::read_dir(t.dir.join(d)).unwrap().count()), (v, 1)); }
            // It comes after the lists. A storage that ignores capitals finds it by the other's name.
            let mut t = two(&format!("caps late {from}")); t.put(&format!("{from}/A.txt"), "upper", 5); let r = meanwhile(&mut t, at, |d| { fs::write(d.join(to).join("a.txt"), "lower").unwrap(); fs::hard_link(d.join(to).join("a.txt"), d.join(to).join("A.txt")).unwrap(); }); assert_eq!((r.skipped.len(), t.get(&format!("{to}/A.txt")).unwrap().as_str()), (1, "lower"), "{r:?}");
        }
        // The storage does not tell, only the folder's list does.
        let mut t = two("caps quiet"); t.put("a/A.txt", "upper", 5); let r = meanwhile(&mut t, SENDS, |d| fs::write(d.join("b/a.txt"), "lower").unwrap()); assert_eq!((r.skipped.len(), fs::read_dir(t.dir.join("b")).unwrap().count()), (1, 1), "{r:?}");
        // Android says "Invalid argument" for a name that is there in other capitals, and `mv` replaces that file all the same.
        let mut t = two("caps android"); t.put("a/A.txt", "upper", 5); let sh = with(&t, "stat", r#"case "$*" in *A.txt) echo "stat: '$3': Invalid argument" >&2; exit 1;; esac; exec /usr/bin/stat "$@""#); let mut r = Report::default(); folder(&sh, &t.dir.join("a"), Other { base: t.dir.join("b").to_str().unwrap(), name: "F", who: "phone", most: 1000 }, &mut t.last, &mut r).unwrap(); assert_eq!((r.sent.len(), r.skipped.len(), fs::read_dir(t.dir.join("b")).unwrap().count()), (0, 1, 0), "{r:?}");
        let mut t = two("caps both"); for d in ["a", "b"] { t.put(&format!("{d}/A.txt"), "upper", 5); t.put(&format!("{d}/a.txt"), "lower", 5); } t.go(); t.put("a/A.txt", "upper 2", 6); t.put("b/a.txt", "lower 2", 6); let r = t.go(); assert_eq!((r.sent, r.fetched, r.skipped.len()), (vec!["F/A.txt".into()], vec!["F/a.txt".into()], 0));
        // Where capitals count, the first one is copied. The one that is known already goes before a new one.
        let mut t = two("caps known"); t.put("a/a.txt", "lower", 5); t.go(); t.put("a/A.txt", "upper", 6); t.put("a/a.txt", "lower 2", 7); let r = t.go(); assert_eq!(r.sent, ["F/a.txt"]); assert_eq!(r.skipped, ["F/A.txt: there is F/a.txt too, and the names differ only in capitals"]); assert!(t.get("b/A.txt").is_none());
    }
    #[test] fn nothing_is_written_through_a_link() {
        use std::os::unix::fs::symlink;
        for (from, to, at) in [("a", "b", SENDS), ("b", "a", FETCHES)] {
            // A linked folder that was there, one that came meanwhile, and a linked file.
            let mut t = two(&format!("link {from}")); t.put("out/x", "outside", 1); t.put(&format!("{from}/d/x"), "new", 5); t.put(&format!("{from}/d/deep/y"), "new", 5); symlink(t.dir.join("out"), t.dir.join(to).join("d")).unwrap(); let r = t.go(); assert_eq!((r.skipped.len(), r.sent.len() + r.fetched.len()), (2, 0), "{r:?}"); assert!(r.skipped.iter().all(|s| s.contains("link")), "{r:?}"); assert_eq!((t.get("out/x").unwrap(), fs::read_dir(t.dir.join("out")).unwrap().count()), ("outside".into(), 1));
            let mut t = two(&format!("link late {from}")); t.put("out/x", "outside", 1); t.put(&format!("{from}/d/x"), "new", 5); let r = meanwhile(&mut t, at, |d| symlink(d.join("out"), d.join(to).join("d")).unwrap()); assert_eq!(r.skipped.len(), 1, "{r:?}"); assert_eq!((t.get("out/x").unwrap(), fs::read_dir(t.dir.join("out")).unwrap().count()), ("outside".into(), 1));
            let mut t = two(&format!("link file {from}")); t.put("out/x", "outside", 1); t.put(&format!("{from}/x"), "new", 5); symlink(t.dir.join("out/x"), t.dir.join(to).join("x")).unwrap(); let r = t.go(); assert_eq!(r.skipped.len(), 1, "{r:?}"); assert!(t.dir.join(to).join("x").is_symlink() && t.get("out/x").unwrap() == "outside");
            // A folder by that name: the file must not end up in it.
            let mut t = two(&format!("folder {from}")); t.put(&format!("{from}/x"), "new", 5); fs::create_dir(t.dir.join(to).join("x")).unwrap(); let r = t.go(); assert_eq!((r.skipped.len(), fs::read_dir(t.dir.join(to).join("x")).unwrap().count()), (1, 0), "{r:?}");
        }
        // A link above the folder, whose name has two parts.
        for d in ["a", "b"] { let t = two(&format!("link above {d}")); fs::create_dir_all(t.dir.join("out/Camera")).unwrap(); t.put(if d == "a" { "b/DCIM/Camera/x" } else { "a/DCIM/Camera/x" }, "new", 5); symlink(t.dir.join("out"), t.dir.join(d).join("DCIM")).unwrap(); let e = folder(&shell, &t.dir.join("a/DCIM/Camera"), Other { base: t.dir.join("b/DCIM/Camera").to_str().unwrap(), name: "DCIM/Camera", who: "phone", most: 1000 }, &mut Memory::open(&t.dir.join("k"), &t.dir), &mut Report::default()).unwrap_err(); assert!(e.contains("is a link"), "{e}"); assert_eq!(fs::read_dir(t.dir.join("out/Camera")).unwrap().count(), 0); }
        // The whole folder is a link, on either side.
        for d in ["a", "b"] { let mut t = two(&format!("link all {d}")); fs::create_dir(t.dir.join("out")).unwrap(); t.put(if d == "a" { "b/x" } else { "a/x" }, "new", 5); fs::remove_dir(t.dir.join(d)).unwrap(); symlink(t.dir.join("out"), t.dir.join(d)).unwrap(); let mut r = Report::default(); let e = folder(&shell, &t.dir.join("a"), Other { base: t.dir.join("b").to_str().unwrap(), name: "F", who: "phone", most: 1000 }, &mut t.last, &mut r).unwrap_err(); assert!(e.contains("is a link"), "{e}"); assert_eq!(fs::read_dir(t.dir.join("out")).unwrap().count(), 0); }
    }
    #[test] fn a_full_phone_stops_the_copy_and_nothing_good_is_lost() {
        let mut t = two("full"); t.put("a/f", "whole text", 5); t.go(); t.put("a/f", "a newer text", 6); t.put("a/g", "more", 6); let (a, b) = (t.dir.join("a"), t.dir.join("b")); let other = Other { base: b.to_str().unwrap(), name: "F", who: "phone", most: 1000 }; let mut r = Report::default();
        // Not enough is free, or it was and then was not after all.
        for (name, does, has) in [("df", "echo Filesystem; echo /dev/fuse 9000 6000 3000 90% /x", "3"), ("dd", "case \"$*\" in *of=*) cat > /dev/null; echo \"dd: x: fsync: No space left on device\" >&2; exit 1;; esac; exec /bin/dd \"$@\"", "0")] {
            let e = folder(&with(&t, name, does), &a, other, &mut t.last, &mut r).unwrap_err(); assert_eq!(e, format!("F/f: there is not enough free space on the phone: it needs 101 MB and has {has} MB")); assert_eq!((t.get("b/f").unwrap(), fs::read_dir(&b).unwrap().count(), &r), ("whole text".into(), 1, &Report::default())); }
        // Stored other than it was sent, though nobody says so.
        folder(&with(&t, "dd", "case \"$*\" in *of=*) /bin/dd \"$@\"; for a; do case $a in of=*) printf 'a new' > \"${a#of=}\";; esac; done;; *) exec /bin/dd \"$@\";; esac"), &a, other, &mut t.last, &mut r).unwrap(); assert_eq!(r.skipped, ["F/f: it did not arrive whole", "F/g: it did not arrive whole"]); assert_eq!((t.get("b/f").unwrap(), fs::read_dir(&b).unwrap().count()), ("whole text".into(), 1));
        assert_eq!(t.go().sent, ["F/f", "F/g"]); assert_eq!(t.get("b/f").unwrap(), "a newer text");
    }
    #[test] fn a_full_disk_here_is_said_before_a_file_is_fetched() { assert_eq!(room(Some(103_000_000), 5_000_000).unwrap_err(), "there is not enough free space on this computer: it needs 105 MB and has 103 MB"); assert!(room(Some(105_000_000), 5_000_000).is_ok() && room(None, 5).is_ok()); assert!(free(Path::new("/tmp")).unwrap() > 0 && free(Path::new("/not there")).is_none()); }
    #[test] fn one_that_comes_back_without_its_end_does_not_replace_the_whole_one() {
        let mut t = two("shorter"); for f in ["cut", "none", "edited", "longer"] { t.put(&format!("a/{f}"), "whole text", 5); } t.go(); t.put("b/cut", "whole", 9); t.put("b/none", "", 9); t.put("b/edited", "Whole", 9); t.put("b/longer", "whole text and more", 9);
        let r = t.go(); assert_eq!((r.kept, r.fetched), (vec!["F/cut and F/cut (phone)".to_string(), "F/none and F/none (phone)".into()], vec!["F/edited".to_string(), "F/longer".into()]));
        for d in ["a", "b"] { let g = |f: &str| t.get(&format!("{d}/{f}")).unwrap(); assert_eq!([g("cut"), g("cut (phone)"), g("none"), g("none (phone)"), g("edited"), g("longer")], ["whole text", "whole", "whole text", "", "Whole", "whole text and more"]); } assert_eq!(t.go(), Report::default());
    }
    #[test] fn a_conflict_that_was_cut_off_before_it_was_known_makes_no_third_file() { let mut t = two("cut"); t.put("a/n.txt", "ours", 1); t.put("a/n (phone).txt", "theirs", 2); t.put("b/n.txt", "theirs", 2); let r = t.go(); assert_eq!(r.kept.len(), 1, "{r:?}"); assert_eq!(fs::read_dir(t.dir.join("a")).unwrap().count(), 2); assert_eq!(t.go(), Report::default()); }
    #[test] fn a_big_memory_is_not_written_anew_for_each_file() {
        let mut t = two("journal"); let f = t.last.file.clone(); let lines = f.with_extension("lines"); let a = t.dir.join("a"); let s = |n: i64| Same { here: (1, n), there: (2, n) }; for k in 0..500 { t.last.known.entry("F".into()).or_default().insert(format!("old {k}"), s(k)); }
        t.last.put("F", "x", s(1)).unwrap(); let whole = fs::read(&f).unwrap(); for k in 0..9 { t.last.put("F", &format!("new {k}\n\"'"), s(k)).unwrap(); } t.last.forget("F", "old 3").unwrap(); t.last.unlisted = true; t.last.put("G", "x", s(5)).unwrap(); assert_eq!(fs::read(&f).unwrap(), whole); assert!(fs::metadata(&lines).unwrap().len() < 2000);
        let m = Memory::open(&f, &a); assert_eq!((&m.known, m.unlisted), (&t.last.known, true)); assert_eq!((m.known["F"].len(), m.get("F", "old 3")), (509, None));
        // It stopped in the middle of a line, and the next run goes on from there.
        let l = fs::read_to_string(&lines).unwrap(); fs::write(&lines, &l[..l.len() - 9]).unwrap(); let mut m = Memory::open(&f, &a); assert_eq!((m.known["F"].len(), m.known.get("G"), m.unlisted), (509, None, false)); m.put("F", "later", s(7)).unwrap(); m.put("F", "last", s(8)).unwrap(); assert_eq!(Memory::open(&f, &a).known["F"].len(), 511);
        // What is known of one folder is never added to another, whichever of the two files is older.
        let was = fs::read(&lines).unwrap(); let c = t.dir.join("c"); fs::create_dir(&c).unwrap(); let mut o = Memory::open(&f, &c); assert!(o.known.is_empty()); o.put("F", "c", s(1)).unwrap(); fs::write(&lines, &was).unwrap(); assert_eq!(Memory::open(&f, &c).known["F"].len(), 1); assert!(Memory::open(&f, &a).known.is_empty());
        let mut o = Memory::open(&f, &c); o.put("F", "d", s(1)).unwrap(); o.save().unwrap(); assert!(!lines.exists()); assert_eq!(Memory::open(&f, &c).known["F"].len(), 2);
    }
    #[test] fn what_is_known_of_one_folder_is_not_used_for_another() {
        let mut t = two("other"); t.put("a/f", "first", 5); t.put("a/gone", "g", 5); t.go(); assert_eq!(Memory::open(&t.last.file, &t.dir.join("a")).known["F"].len(), 2); fs::rename(t.dir.join("a"), t.dir.join("old")).unwrap(); fs::create_dir(t.dir.join("a")).unwrap(); t.put("a/f", "another", 6);
        let c = t.dir.join("c"); fs::rename(t.dir.join("a"), &c).unwrap(); let mut known = Memory::open(&t.last.file, &c); assert!(known.known.is_empty()); let mut r = Report::default(); let b = t.dir.join("b"); folder(&shell, &c, Other { base: b.to_str().unwrap(), name: "F", who: "phone", most: 1000 }, &mut known, &mut r).unwrap();
        assert_eq!((r.kept.len(), r.fetched.as_slice(), t.get("b/f").unwrap(), t.get("b/f (phone)").unwrap(), t.get("c/f (phone)").unwrap()), (1, &["F/gone".to_string()][..], "another".into(), "first".into(), "first".into()));
        for old in ["{\"F\":{\"f\":{\"here\":[1,2],\"there\":[1,2]}}}", "", "{"] { fs::write(&t.last.file, old).unwrap(); assert!(Memory::open(&t.last.file, &c).known.is_empty(), "one that does not say its folder is not believed: {old}"); }
    }
    #[test] fn a_file_that_did_not_arrive_is_said_and_tried_again() {
        let mut t = two("lost"); t.put("a/f", "text", 5); let (a, b) = (t.dir.join("a"), t.dir.join("b")); let mut r = Report::default(); let broken = |c: &str, i: Option<File>, o: Option<File>| if c.contains("mv -f") { Err("disk full".into()) } else { shell(c, i, o) };
        let short = |c: &str, i: Option<File>, o: Option<File>| if c.starts_with("cat ") { shell("printf half", i, o) } else { shell(c, i, o) }; t.put("b/g", "whole text", 5); folder(&short, &a, Other { base: b.to_str().unwrap(), name: "F", who: "phone", most: 1000 }, &mut t.last, &mut r).unwrap(); assert!(r.skipped.len() == 1 && r.skipped[0].starts_with("F/g: it did not arrive whole") && t.get("a/g").is_none(), "{r:?}"); t.put("a/f", "text2", 6); fs::remove_file(b.join("g")).unwrap(); let mut r = Report::default();
        folder(&broken, &a, Other { base: b.to_str().unwrap(), name: "F", who: "phone", most: 1000 }, &mut t.last, &mut r).unwrap(); assert_eq!(r.skipped, ["F/f: disk full"]); assert_eq!(t.go().sent, ["F/f"]);
    }
}
