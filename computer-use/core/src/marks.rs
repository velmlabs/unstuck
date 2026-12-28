//! Keeps what the drivers have hidden, so that the next one goes on hiding it: what the person copied and did not allow. Only hashes come here, made with a key that only this computer has. All of it lies in a private folder of the user, not in `runs`, which people send to others or delete.
use ring::{hmac, rand::{SecureRandom, SystemRandom}};
use serde_json::{json, Map, Value};
use std::{collections::HashSet, fs::File, io::{ErrorKind::NotFound, Write}, path::{Path, PathBuf}};

/// What everybody may hear when it cannot be done. The rest names folders of the owner.
pub const BROKEN: &str = "what has to stay hidden on this device cannot be read or stored, so the agent does not look at it";
fn told(p: &Path, why: impl std::fmt::Display) -> String { format!("{BROKEN}: {}: {why}. Make that file readable for you, or free some disk space. If the file is damaged, first remove from your apps what you copied and did not allow; then delete the files key and *.marks in {} and start again", p.display(), p.parent().unwrap_or(p).display()) }

/// Where it is kept. PLAN6_STATE names another folder.
pub fn folder() -> Result<PathBuf, String> {
    #[cfg(test)] { thread_local! { static T: PathBuf = std::env::temp_dir().join(format!("plan6-marks-{}-{:?}", std::process::id(), std::thread::current().id())); } Ok(T.with(|t| t.clone())) }
    #[cfg(not(test))] {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute()); if let Some(p) = var("PLAN6_STATE") { return Ok(p); }
        let home = || var("HOME"); let p = if cfg!(windows) { var("LOCALAPPDATA") } else if cfg!(target_os = "macos") { home().map(|h| h.join("Library/Application Support")) } else { var("XDG_STATE_HOME").or_else(|| home().map(|h| h.join(".local/state"))) };
        p.map(|p| p.join("plan6")).ok_or_else(|| format!("{BROKEN}: there is no home folder. Set PLAN6_STATE to a folder that only you can read"))
    }
}

pub struct Marks { dir: PathBuf, file: PathBuf, key: String, /** What came from this connection. Another agent may have written the rest meanwhile. */ mine: HashSet<String> }
impl Marks {
    /// For this device, and what is known about it so far. The driver names the device in a way that stays the same.
    pub fn open(dir: &Path, device: &str) -> Result<(Marks, Value), String> {
        private(dir).map_err(|e| told(&dir.join("key"), e))?; let _lock = lock(dir)?; let key = key(dir)?;
        let name = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes()), device.as_bytes()); let file = dir.join(format!("{}.marks", hex(&name.as_ref()[..16]))); let had = read(&file)?;
        Ok((Marks { dir: dir.into(), mine: ids(&had), key, file }, had))
    }
    pub fn key(&self) -> &str { &self.key }
    /// What the driver hides now, on the disk before this returns.
    pub fn store(&mut self, now: &Value) -> Result<(), String> {
        let bad = |w: &str| told(&self.file, w); let _lock = lock(&self.dir)?; let had = read(&self.file)?; let list = now["list"].as_array().ok_or_else(|| bad("the driver sent no list"))?; let mine = ids(now);
        let all: Vec<&Value> = had["list"].as_array().into_iter().flatten().filter(|e| e["id"].as_str().is_none_or(|i| !self.mine.contains(i) && !mine.contains(i))).chain(list).collect(); let mut new = Map::new();
        for e in &all { let k = e["mark"].as_str().ok_or_else(|| bad("a text is missing"))?; if !new.contains_key(k) { new.insert(k.into(), now["new"].get(k).or_else(|| had["new"].get(k)).ok_or_else(|| bad("a text is missing"))?.clone()); } }
        let r = if all.is_empty() { std::fs::remove_file(&self.file).or_else(|e| if e.kind() == NotFound { Ok(()) } else { Err(e) }) } else { write(&self.file, json!({"list": all, "new": new}).to_string().as_bytes()) }; r.map_err(|e| told(&self.file, e))?; self.mine = mine; Ok(())
    }
}
fn ids(v: &Value) -> HashSet<String> { v["list"].as_array().into_iter().flatten().filter_map(|e| Some(e["id"].as_str()?.to_string())).collect() }
fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }
/// Null when nothing is known.
fn read(p: &Path) -> Result<Value, String> { match std::fs::read(p) { Err(e) if e.kind() == NotFound => Ok(Value::Null), Err(e) => Err(told(p, e)), Ok(b) => serde_json::from_slice::<Value>(&b).ok().filter(|v| v["list"].is_array() && v["new"].is_object()).ok_or_else(|| told(p, "it is damaged")) } }
/// The secret of the hashes, made once.
fn key(dir: &Path) -> Result<String, String> {
    let p = dir.join("key"); match std::fs::read_to_string(&p) {
        Ok(k) if k.len() == 32 && k.bytes().all(|b| b.is_ascii_hexdigit()) => return Ok(k), Ok(_) => return Err(told(&p, "it is damaged")), Err(e) if e.kind() != NotFound => return Err(told(&p, e)), _ => {}
    }
    // Without the old key nobody can know what the old marks mean.
    for e in std::fs::read_dir(dir).map_err(|e| told(&p, e))? { if e.map_err(|e| told(&p, e))?.path().extension().is_some_and(|e| e == "marks") { return Err(told(&p, "it is missing")); } }
    let mut b = [0; 16]; SystemRandom::new().fill(&mut b).map_err(|_| told(&p, "the system gives no random numbers"))?; let k = hex(&b); write(&p, k.as_bytes()).map_err(|e| told(&p, e))?; Ok(k)
}
fn lock(dir: &Path) -> Result<File, String> { let p = dir.join("lock"); let f = open(&p).map_err(|e| told(&p, e))?; f.lock().map_err(|e| told(&p, e))?; Ok(f) }
/// Only for the owner from its first moment on.
fn open(p: &Path) -> std::io::Result<File> { let mut o = File::options(); o.write(true).create(true).truncate(true); #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; o.mode(0o600); } let f = o.open(p)?; owned(p, 0o600)?; Ok(f) }
fn write(p: &Path, b: &[u8]) -> std::io::Result<()> { let t = p.with_extension("new"); let mut f = open(&t)?; f.write_all(b)?; f.sync_all()?; drop(f); std::fs::rename(&t, p)?; #[cfg(unix)] File::open(p.parent().unwrap_or(p))?.sync_all()?; Ok(()) }
fn private(dir: &Path) -> std::io::Result<()> { std::fs::create_dir_all(dir)?; owned(dir, 0o700) }
/// The toolbox works as root in a folder of the user, who must be able to read it later without the toolbox.
#[cfg(unix)] fn owned(p: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt}; let (me, up) = (std::fs::metadata(p)?, std::fs::metadata(p.parent().unwrap_or(p))?);
    if me.mode() & 0o777 != mode { std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))?; }
    if me.uid() == 0 && up.uid() != 0 { let _ = std::os::unix::fs::chown(p, Some(up.uid()), Some(up.gid())); } Ok(())
}
#[cfg(not(unix))] fn owned(_: &Path, _: u32) -> std::io::Result<()> { Ok(()) } // the folder for local program data is already closed to others

#[cfg(test)]
mod tests {
    use super::*;
    fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("plan6-marks-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); d }
    fn e(id: &str, mark: &str) -> Value { json!({"id": id, "mark": mark}) }
    fn sent(list: &[Value], new: &[&str]) -> Value { json!({"list": list, "new": new.iter().map(|k| (k.to_string(), json!({"long": 7}))).collect::<Map<_, _>>()}) }
    #[test] fn it_is_kept_for_the_next_connection_and_for_the_owner_only() {
        let d = dir("kept"); let (mut m, had) = Marks::open(&d, "phone A").unwrap(); assert!(had.is_null()); m.store(&sent(&[e("1", "a"), e("2", "b")], &["a", "b"])).unwrap(); m.store(&sent(&[e("2", "b"), e("3", "b")], &[])).unwrap();
        let (n, had) = Marks::open(&d, "phone A").unwrap(); assert_eq!(had, sent(&[e("2", "b"), e("3", "b")], &["b"])); assert_eq!((n.key(), n.key().len()), (m.key(), 32)); assert!(Marks::open(&d, "phone B").unwrap().1.is_null(), "another device");
        for f in std::fs::read_dir(&d).unwrap() { let f = f.unwrap(); assert!(!f.file_name().to_string_lossy().contains("phone")); #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600, "{f:?}"); } }
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700); std::fs::set_permissions(d.join("key"), std::fs::Permissions::from_mode(0o644)).unwrap(); }
        m.store(&sent(&[], &[])).unwrap(); assert!(Marks::open(&d, "phone A").unwrap().1.is_null(), "nothing is hidden any more"); let (o, _) = Marks::open(&dir("other"), "phone A").unwrap(); assert_ne!(o.key(), m.key()); std::fs::remove_dir_all(d).unwrap();
    }
    #[test] fn two_agents_do_not_forget_for_each_other() {
        let d = dir("two"); let (mut a, _) = Marks::open(&d, "p").unwrap(); let (mut b, _) = Marks::open(&d, "p").unwrap(); a.store(&sent(&[e("1", "a")], &["a"])).unwrap(); b.store(&sent(&[e("2", "b")], &["b"])).unwrap(); b.store(&sent(&[], &[])).unwrap(); assert_eq!(Marks::open(&d, "p").unwrap().1, sent(&[e("1", "a")], &["a"])); std::fs::remove_dir_all(d).unwrap();
    }
    #[test] fn what_cannot_be_read_is_never_taken_for_nothing() {
        let d = dir("bad"); let (mut m, _) = Marks::open(&d, "p").unwrap(); m.store(&sent(&[e("1", "a")], &["a"])).unwrap(); let good = std::fs::read(&m.file).unwrap(); let no = |m: &mut Marks| { for e in [Marks::open(&d, "p").err().unwrap(), m.store(&sent(&[], &[])).err().unwrap_or_else(|| BROKEN.into())] { assert!(e.contains(BROKEN)); assert_eq!(crate::told::device(&e), BROKEN); assert_eq!(crate::told::begin(&e), BROKEN); } };
        for b in ["", "{", "[]", "{\"list\":1,\"new\":{}}"] { std::fs::write(&m.file, b).unwrap(); no(&mut m); } std::fs::remove_file(&m.file).unwrap(); std::fs::create_dir(&m.file).unwrap(); no(&mut m); std::fs::remove_dir(&m.file).unwrap(); std::fs::write(&m.file, good).unwrap(); assert!(m.store(&sent(&[e("9", "never sent")], &[])).is_err()); assert!(m.store(&json!({})).is_err()); assert!(Marks::open(&d, "p").is_ok());
        std::fs::write(d.join("key"), "short").unwrap(); assert!(Marks::open(&d, "p").is_err()); std::fs::remove_file(d.join("key")).unwrap(); assert!(Marks::open(&d, "p").err().unwrap().contains("missing"), "a new key would forget them all"); std::fs::remove_file(&m.file).unwrap(); assert!(Marks::open(&d, "p").is_ok(), "nothing was hidden"); std::fs::remove_dir_all(d).unwrap();
        let f = dir("file"); std::fs::write(&f, "").unwrap(); assert!(Marks::open(&f, "p").is_err()); std::fs::remove_file(f).unwrap(); crate::told::real();
    }
}
