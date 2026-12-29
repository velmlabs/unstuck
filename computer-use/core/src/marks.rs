//! Keeps what the drivers have hidden, so that the next one goes on hiding it: what the person copied and did not allow. Only places come here: which app, page and text box, and how many letters from where, but nothing that depends on what the text says. Names of apps and boxes and other words of the page are hashed with a key, to know them again. All of it lies in a private folder of the user, not in `runs`, which people send to others or delete.
use ring::{hmac, rand::{SecureRandom, SystemRandom}};
use serde_json::{json, Map, Value};
use std::{collections::HashSet, fs::File, io::{ErrorKind::NotFound, Write}, path::{Path, PathBuf}};

/// What everybody may hear when it cannot be done. The rest names folders of the owner.
pub const BROKEN: &str = "what has to stay hidden on this device cannot be read or stored, so the agent does not look at it";
fn told(p: &Path, why: impl std::fmt::Display) -> String { format!("{BROKEN}: {}: {why}. Make that file readable for you, or free some disk space. If the file is damaged or missing, first remove from your apps what you copied and did not allow; then delete the files key and *.marks in {} and start again", p.display(), p.parent().unwrap_or(p).display()) }

/// Where it is kept. PLAN6_STATE names another folder.
pub fn folder() -> Result<PathBuf, String> {
    #[cfg(test)] { thread_local! { static T: PathBuf = std::env::temp_dir().join(format!("plan6-marks-{}-{:?}", std::process::id(), std::thread::current().id())); } Ok(T.with(|t| t.clone())) }
    #[cfg(not(test))] {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute()); if let Some(p) = var("PLAN6_STATE") { return Ok(p); }
        let home = || var("HOME"); let p = if cfg!(windows) { var("LOCALAPPDATA") } else if cfg!(target_os = "macos") { home().map(|h| h.join("Library/Application Support")) } else { var("XDG_STATE_HOME").or_else(|| home().map(|h| h.join(".local/state"))) };
        p.map(|p| p.join("plan6")).ok_or_else(|| format!("{BROKEN}: there is no home folder. Set PLAN6_STATE to a folder that only you can read"))
    }
}

/// Holds what is known about every device: first a line that shows that the rest is ours and whole, made with the key. It is always there, so that it can be missed.
const ALL: &str = "all.marks";
pub struct Marks { dir: PathBuf, name: String, key: String, /** What came from this connection. Another agent may have written the rest meanwhile. */ mine: HashSet<String> }
impl Marks {
    /// For this device, and what is known about it so far. The driver names the device in a way that stays the same.
    pub fn open(dir: &Path, device: &str) -> Result<(Marks, Value), String> {
        private(dir).map_err(|e| told(&dir.join("key"), e))?; let _lock = lock(dir)?; let (key, signed) = key(dir)?; let name = name(&key, device);
        let mut all = read(dir, &key, signed)?; let first = older(dir, &key, &mut all, &name)?; if !signed { save(dir, &key, &all)?; let p = dir.join("key"); write(&p, format!("{key}{SIGNED}").as_bytes()).map_err(|e| told(&p, e))?; }
        let mut changed = false; for e in all.values_mut().filter_map(Value::as_array_mut).flatten() { changed |= newer(e, true); } if changed { save(dir, &key, &all)?; } let mut list = all.get(&name).cloned().unwrap_or(json!([])); for e in list.as_array_mut().into_iter().flatten() { if let Some(f) = first.iter().find(|f| f["id"] == e["id"]) { *e = f.clone(); newer(e, false); } }
        let had = if list == json!([]) { Value::Null } else { json!({"list": list}) }; Ok((Marks { dir: dir.into(), mine: ids(&had), key, name }, had))
    }
    pub fn key(&self) -> &str { &self.key }
    /// What the driver hides now, on the disk before this returns.
    pub fn store(&mut self, now: &Value) -> Result<(), String> {
        let _lock = lock(&self.dir)?; let f = self.dir.join(ALL); if key(&self.dir)?.0 != self.key { return Err(told(&f, STRANGE)); } let mut all = read(&self.dir, &self.key, true)?; let list = now["list"].as_array().ok_or_else(|| told(&f, "the driver sent no list"))?; let mine = ids(now);
        let new: Vec<Value> = all.get(&self.name).and_then(Value::as_array).into_iter().flatten().filter(|e| e["id"].as_str().is_none_or(|i| !self.mine.contains(i) && !mine.contains(i))).chain(list).filter_map(known).collect();
        if new.is_empty() { all.remove(&self.name); } else { all.insert(self.name.clone(), json!(new)); } save(&self.dir, &self.key, &all)?; self.mine = mine; Ok(())
    }
}
/// The fields that say where something is. Whatever else a driver sends is not stored, because it could tell what the text says.
fn known(e: &Value) -> Option<Value> {
    let only = |v: &Value, f: &[&str]| -> Option<Value> { Some(v.as_object()?.iter().filter(|(k, _)| f.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect::<Map<_, _>>().into()) };
    let mut e = only(e, &["id", "app", "at", "long", "bare", "place", "keys", "loose", "late", "digits", "copy", "asked"])?; if !e["late"].is_null() { e["late"] = only(&e["late"], &["like", "boxes"])?; } Some(e)
}
/// Up to be7886f nothing said whether the text has a digit, and the last number of a box was the hash of what it held before. That can be a password, so it goes away. True when this was such an entry.
fn newer(e: &mut Value, wipe: bool) -> bool {
    let Some(m) = e.as_object_mut().filter(|m| !m.contains_key("digits")) else { return false }; let clear = |v: &mut Value, n: usize| if let Some(t) = v.as_str().filter(|t| t.is_ascii()) { *v = json!(t.as_bytes().chunks(n).map(|c| String::from_utf8_lossy(&c[..c.len().min(n - 16)]).to_string() + &"0".repeat(16)).collect::<String>()); };
    if let Some(k) = m.get_mut("keys") { clear(k, 80); }
    if let Some(b) = m.get_mut("late").and_then(|l| l.get_mut("boxes")).filter(|_| wipe) { clear(b, 48); }
    m.insert("digits".into(), json!(false)); m.insert("copy".into(), json!("")); true
}
/// Behind the key once there is such a file, so that nobody takes it for nothing when it is gone.
const SIGNED: &str = " signed\n";
const STRANGE: &str = "it does not belong to the key beside it, or somebody changed it";
fn sum(key: &str, t: &str) -> String { hex(hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes()), format!("all\n{t}").as_bytes()).as_ref()) }
fn save(dir: &Path, key: &str, all: &Map<String, Value>) -> Result<(), String> { let f = dir.join(ALL); let t = json!(all).to_string(); write(&f, format!("{}\n{t}", sum(key, &t)).as_bytes()).map_err(|e| told(&f, e)) }
/// Up to 539a0d6 there was a file for each device, with hashes from which a text could be rebuilt. Only the places are taken over from them, and then they are deleted.
/// What comes back is for the next driver only: the hashes of what the boxes held before the last step, so that it can tell once whether something came up.
fn older(dir: &Path, key: &str, all: &mut Map<String, Value>, name: &str) -> Result<Vec<Value>, String> {
    let (mut old, mut first) = (vec![], vec![]); for e in std::fs::read_dir(dir).map_err(|e| told(dir, e))? { let p = e.map_err(|e| told(dir, e))?.path(); if p.extension().is_some_and(|x| x == "new" || x == "marks") && p.file_name().is_some_and(|n| n != ALL) { old.push(p); } }
    for p in old.iter().filter(|p| p.extension().is_some_and(|x| x == "marks")) {
        let v = std::fs::read(p).map_err(|e| told(p, e))?; let l = serde_json::from_slice(&v).ok().and_then(|v| places(&v)).ok_or_else(|| told(p, "it is damaged"))?; let n = p.file_stem().unwrap_or_default().to_string_lossy().to_string(); let had = all.entry(n.clone()).or_insert(json!([])); let ids = ids(&json!({"list": had}));
        for (kept, once) in l { if kept["id"].as_str().is_some_and(|i| ids.contains(i)) { continue; }
            if n == name { first.push(once); }
            if let Some(h) = had.as_array_mut() { h.push(kept); } }
    }
    if old.is_empty() { return Ok(first); } all.retain(|_, l| *l != json!([])); save(dir, key, all)?; for p in &old { wipe(p).map_err(|e| told(p, e))?; } Ok(first)
}
/// The places in what an older plan6 stored: how to keep each, and how the next driver gets it.
fn places(v: &Value) -> Option<Vec<(Value, Value)>> {
    let numbers = |v: &Value, n: usize| -> Option<Vec<String>> { let t = v.as_str()?; if t.len() % n != 0 || !t.bytes().all(|b| b.is_ascii_hexdigit()) { return None; } Some((0..t.len()).step_by(n).map(|k| t[k..k + n].to_string()).collect()) }; let none = "0".repeat(16); let mut out = vec![];
    for e in v["list"].as_array()? {
        let m = &v["new"][e["mark"].as_str()?]; let mut p = json!({"id": e["id"].as_str()?, "app": e["app"].as_str()?, "at": e["at"].as_u64()?, "long": m["long"].as_u64().filter(|n| *n > 0)?, "bare": m["bare"].as_bool()?, "place": ""});
        // Which letters it was is not known, so all of the box is hidden, and what is new on that page.
        if e["late"].is_null() { p["place"] = json!(numbers(&e["place"], 16)?.concat()); p["keys"] = json!(numbers(&e["keys"], 48)?.iter().map(|k| format!("{}{}", &k[..16], none.repeat(4))).collect::<String>()); p["loose"] = json!(none.repeat(3)); out.push((p.clone(), p)); continue; }
        // The words of that page can have been the text itself.
        let b = numbers(&e["late"]["boxes"], 48)?; if b.is_empty() { continue; } let with = |f: &dyn Fn(&str) -> String| { let mut p = p.clone(); p["late"] = json!({"like": 0, "boxes": b.iter().map(|k| format!("{}{}{}", &k[..16], "f".repeat(16), f(&k[16..32]))).collect::<String>()}); p }; out.push((with(&|_| none.clone()), with(&|h| h.to_string())));
    }
    Some(out)
}
/// Writes over it first. Whether the disk then forgets it is up to the disk.
fn wipe(p: &Path) -> std::io::Result<()> { let n = std::fs::metadata(p)?.len(); if let Ok(mut f) = File::options().write(true).open(p) { let _ = std::io::copy(&mut std::io::Read::take(std::io::repeat(0), n), &mut f).and_then(|_| f.sync_all()); } std::fs::remove_file(p) }
fn name(key: &str, device: &str) -> String { hex(&hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes()), device.as_bytes()).as_ref()[..16]) }
fn ids(v: &Value) -> HashSet<String> { v["list"].as_array().into_iter().flatten().filter_map(|e| Some(e["id"].as_str()?.to_string())).collect() }
fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }
/// Empty when nothing is known. Before the key says so, the file can be missing or have no first line.
fn read(dir: &Path, key: &str, signed: bool) -> Result<Map<String, Value>, String> {
    let p = &dir.join(ALL); let t = match std::fs::read_to_string(p) { Err(e) if e.kind() == NotFound => return if signed { Err(told(p, "it is missing")) } else { Ok(Map::new()) }, r => r.map_err(|e| told(p, e))? };
    let t = match t.split_once('\n') { Some((s, t)) if s == sum(key, t) => t, None if !signed => &t, _ => return Err(told(p, STRANGE)) }; serde_json::from_str::<Map<String, Value>>(t).ok().filter(|m| m.values().all(Value::is_array)).ok_or_else(|| told(p, "it is damaged"))
}
/// The secret of the hashes, made once, and whether the list was there already.
fn key(dir: &Path) -> Result<(String, bool), String> {
    let p = dir.join("key"); match std::fs::read_to_string(&p) {
        Ok(t) if { let k = t.strip_suffix(SIGNED).unwrap_or(&t); k.len() == 32 && k.bytes().all(|b| b.is_ascii_hexdigit()) } => return Ok((t[..32].into(), t.len() > 32)), Ok(_) => return Err(told(&p, "it is damaged")), Err(e) if e.kind() != NotFound => return Err(told(&p, e)), _ => {}
    }
    // Without the old key nobody can know what the old marks mean.
    for e in std::fs::read_dir(dir).map_err(|e| told(&p, e))? { if e.map_err(|e| told(&p, e))?.path().extension().is_some_and(|e| e == "marks") { return Err(told(&p, "it is missing")); } }
    let mut b = [0; 16]; SystemRandom::new().fill(&mut b).map_err(|_| told(&p, "the system gives no random numbers"))?; let k = hex(&b); write(&p, k.as_bytes()).map_err(|e| told(&p, e))?; Ok((k, false))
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
    fn e(id: &str) -> Value { json!({"id": id, "long": 4, "digits": false, "copy": ""}) }
    fn sent(list: &[Value]) -> Value { json!({"list": list}) }
    #[test] fn it_is_kept_for_the_next_connection_and_for_the_owner_only() {
        let d = dir("kept"); let (mut m, had) = Marks::open(&d, "phone A").unwrap(); assert!(had.is_null()); m.store(&sent(&[e("1"), e("2")])).unwrap(); m.store(&sent(&[e("2"), e("3")])).unwrap();
        let (n, had) = Marks::open(&d, "phone A").unwrap(); assert_eq!(had, sent(&[e("2"), e("3")])); assert_eq!((n.key(), n.key().len()), (m.key(), 32)); assert!(Marks::open(&d, "phone B").unwrap().1.is_null(), "another device");
        for f in std::fs::read_dir(&d).unwrap() { let f = f.unwrap(); assert!(!std::fs::read_to_string(f.path()).unwrap().contains("phone")); #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600, "{f:?}"); } }
        #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o700); std::fs::set_permissions(d.join("key"), std::fs::Permissions::from_mode(0o644)).unwrap(); }
        m.store(&sent(&[])).unwrap(); assert!(Marks::open(&d, "phone A").unwrap().1.is_null(), "nothing is hidden any more"); let (o, _) = Marks::open(&dir("other"), "phone A").unwrap(); assert_ne!(o.key(), m.key()); std::fs::remove_dir_all(d).unwrap();
    }
    #[test] fn two_agents_do_not_forget_for_each_other() {
        let d = dir("two"); let (mut a, _) = Marks::open(&d, "p").unwrap(); let (mut b, _) = Marks::open(&d, "p").unwrap(); let (mut c, _) = Marks::open(&d, "q").unwrap(); a.store(&sent(&[e("1")])).unwrap(); b.store(&sent(&[e("2")])).unwrap(); c.store(&sent(&[e("3")])).unwrap(); b.store(&sent(&[])).unwrap(); assert_eq!(Marks::open(&d, "p").unwrap().1, sent(&[e("1")])); assert_eq!(Marks::open(&d, "q").unwrap().1, sent(&[e("3")])); std::fs::remove_dir_all(d).unwrap();
    }
    #[test] fn what_cannot_be_read_is_never_taken_for_nothing() {
        let d = dir("bad"); let (mut m, _) = Marks::open(&d, "p").unwrap(); m.store(&sent(&[e("1")])).unwrap(); let f = d.join(ALL); let good = std::fs::read(&f).unwrap(); let no = |m: &mut Marks| { for e in [Marks::open(&d, "p").err().unwrap(), m.store(&sent(&[])).err().unwrap_or_else(|| BROKEN.into())] { assert!(e.contains(BROKEN)); assert!(crate::told::device(&e).starts_with(BROKEN)); assert!(crate::told::begin(&e).starts_with(BROKEN)); } };
        for b in ["", "{", "[]", "{\"a\":1}"] { std::fs::write(&f, b).unwrap(); no(&mut m); } std::fs::remove_file(&f).unwrap(); std::fs::create_dir(&f).unwrap(); no(&mut m); std::fs::remove_dir(&f).unwrap(); std::fs::write(&f, good).unwrap(); assert!(m.store(&json!({})).is_err()); assert!(Marks::open(&d, "p").is_ok());
        std::fs::write(d.join("key"), "short").unwrap(); assert!(Marks::open(&d, "p").is_err()); std::fs::remove_file(d.join("key")).unwrap(); assert!(Marks::open(&d, "p").err().unwrap().contains("missing"), "a new key would forget them all"); std::fs::remove_dir_all(d).unwrap();
        let f = dir("file"); std::fs::write(&f, "").unwrap(); assert!(Marks::open(&f, "p").is_err()); std::fs::remove_file(f).unwrap(); crate::told::real();
    }
    /// Up to be7886f the hash of what a box held before was stored, which can be a password too.
    #[test] fn a_hash_from_an_older_plan6_goes_away() {
        let d = dir("was"); let (m, _) = Marks::open(&d, "p").unwrap(); let k = |n: &str| format!("{}{}{:016x}{}{n}", "a".repeat(16), "0".repeat(16), 4, "0".repeat(16)); let old = json!({m.name.clone(): [{"id": "1", "app": "b", "at": 1, "long": 4, "bare": false, "place": "", "keys": k(&"d".repeat(16)), "loose": ""}], "other": [{"id": "2", "keys": k(&"e".repeat(16))}, {"id": "3", "late": {"like": 0, "boxes": format!("{}{:016x}{}", "a".repeat(16), 4, "c".repeat(16))}}]});
        save(&d, m.key(), old.as_object().unwrap()).unwrap(); let (_, had) = Marks::open(&d, "p").unwrap(); let e = &had["list"][0]; assert_eq!((&e["keys"], &e["digits"], &e["copy"]), (&json!(k(&"0".repeat(16))), &json!(false), &json!(""))); let t = std::fs::read_to_string(d.join(ALL)).unwrap(); for x in ["dddd", "eeee", "cccc"] { assert!(!t.contains(x), "{t}"); }
        // How many letters it held may stay.
        let (mut m, _) = Marks::open(&d, "p").unwrap(); m.store(&sent(&[json!({"id": "1", "digits": true, "copy": "f".repeat(16), "keys": k(&format!("{:016x}", 9))})])).unwrap(); let e = Marks::open(&d, "p").unwrap().1["list"][0].clone(); assert_eq!((&e["keys"], &e["digits"], &e["copy"]), (&json!(k(&format!("{:016x}", 9))), &json!(true), &json!("f".repeat(16)))); std::fs::remove_dir_all(d).unwrap();
    }
    #[test] fn only_known_fields_are_stored() {
        let d = dir("fields"); let (mut m, _) = Marks::open(&d, "p").unwrap(); let seen = json!({"id": "1", "app": "a", "at": 9, "long": 4, "bare": true, "digits": true, "copy": "", "place": "b", "keys": "c", "loose": "d", "asked": true}); let late = json!({"id": "2", "app": "a", "at": 9, "long": 4, "bare": true, "digits": true, "copy": "", "place": "b", "late": {"like": 1, "boxes": "e"}});
        let (mut s, mut l) = (seen.clone(), late.clone()); s["mark"] = json!("HASH"); l["mark"] = json!("HASH"); l["late"]["runs"] = json!("HASH"); let mut v = sent(&[s, l, json!("HASH")]); v["new"] = json!({"HASH": 1}); m.store(&v).unwrap();
        assert!(!std::fs::read_to_string(d.join(ALL)).unwrap().contains("HASH")); assert_eq!(Marks::open(&d, "p").unwrap().1, sent(&[seen, late])); std::fs::remove_dir_all(d).unwrap();
    }
    /// Somebody, or a program that cleans up or restores a backup, changed the folder.
    #[test] fn what_is_missing_or_does_not_belong_together_is_said() {
        let d = dir("swapped"); let (mut m, _) = Marks::open(&d, "p").unwrap(); let f = d.join(ALL); assert!(f.exists(), "from the first moment on, so that it can be missed"); let none = std::fs::read(&f).unwrap(); m.store(&sent(&[e("1")])).unwrap(); let (good, key) = (std::fs::read_to_string(&f).unwrap(), std::fs::read_to_string(d.join("key")).unwrap());
        let no = |why: &str, m: &mut Marks| { let w = Marks::open(&d, "p").err().unwrap_or_else(|| panic!("{why}: not noticed")); assert!(w.contains(BROKEN) && w.contains(why), "{why}: {w}"); assert!(crate::told::begin(&w).starts_with(BROKEN)); assert!(m.store(&sent(&[e("2")])).is_err(), "{why}: also while it runs"); };
        std::fs::remove_file(&f).unwrap(); no("it is missing", &mut m); let list = good.lines().nth(1).unwrap();
        for t in ["{}".to_string(), good.replace(list, "{}"), good.replace("\"1\"", "\"2\""), list.to_string()] { std::fs::write(&f, t).unwrap(); no("does not belong", &mut m); } std::fs::write(&f, &good).unwrap(); assert!(Marks::open(&d, "p").is_ok());
        for k in ["00112233445566778899aabbccddeeff".to_string(), key.replace(&key[..32], "00112233445566778899aabbccddeeff")] { std::fs::write(d.join("key"), k).unwrap(); no("does not belong", &mut m); } std::fs::write(d.join("key"), &key).unwrap(); assert_eq!(Marks::open(&d, "p").unwrap().1, sent(&[e("1")]));
        // An older list of our own is not noticed, only a wrong one. And a key alone, from before there was a list, is fine.
        std::fs::write(&f, none).unwrap(); assert!(Marks::open(&d, "p").is_ok()); std::fs::remove_file(&f).unwrap(); std::fs::write(d.join("key"), &key[..32]).unwrap(); assert!(Marks::open(&d, "p").unwrap().1.is_null()); std::fs::remove_file(&f).unwrap(); assert!(Marks::open(&d, "p").is_err(), "but only once"); std::fs::remove_dir_all(d).unwrap();
    }
    /// What 539a0d6 stored: a text that was found, one that could still come up, and one without any text box.
    #[test] fn the_hashes_of_an_older_plan6_go_but_the_places_stay() {
        let d = dir("older"); let (m, _) = Marks::open(&d, "p").unwrap(); std::fs::remove_file(d.join(ALL)).unwrap(); std::fs::write(d.join("key"), m.key()).unwrap(); let n = |x: char| x.to_string().repeat(16); let mark = json!({"long": 7, "run": 6, "digits": true, "bare": false, "common": false, "runs": n('1'), "starts": n('2'), "bits": n('3')});
        let v = json!({"list": [{"id": n('a'), "mark": n('4'), "app": n('b'), "at": 9, "place": n('c'), "keys": n('d') + &n('5') + &n('6')}, {"id": n('e'), "mark": n('4'), "app": n('b'), "at": 9, "place": n('7'), "late": {"says": false, "had": n('8'), "runs": "", "lines": "", "boxes": n('d') + &n('9') + &n('0')}}, {"id": n('f'), "mark": n('4'), "app": n('b'), "at": 9, "place": n('7'), "late": {"says": false, "had": "", "runs": "", "lines": "", "boxes": ""}}], "new": {n('4'): mark}}).to_string();
        let p = d.join(format!("{}.marks", name(m.key(), "p"))); let q = d.join(format!("{}.marks", name(m.key(), "q"))); for f in [&p, &q] { std::fs::write(f, &v).unwrap(); } std::fs::write(d.join("x.new"), &v).unwrap();
        let (_, had) = Marks::open(&d, "p").unwrap(); let e = |id: char, place: String| json!({"id": n(id), "app": n('b'), "at": 9, "long": 7, "bare": false, "digits": false, "copy": "", "place": place}); let mut seen = e('a', n('c')); seen["keys"] = json!(n('d') + &"0".repeat(64)); seen["loose"] = json!("0".repeat(48)); let mut late = e('e', String::new()); late["late"] = json!({"like": 0, "boxes": n('d') + &n('f') + &n('9')}); assert_eq!(had, sent(&[seen, late]));
        let mut names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect(); names.sort(); assert_eq!(names, [ALL, "key", "lock"], "also of a device that is not here now"); let t = std::fs::read_to_string(d.join(ALL)).unwrap(); for x in "12345678 9".replace(' ', "").chars() { assert!(!t.contains(&n(x)), "{x}: {t}"); } assert_eq!(Marks::open(&d, "q").unwrap().1["list"].as_array().unwrap().len(), 2);
        for bad in [v.replace(&n('d'), "zz"), v.replace("\"long\":7", "\"long\":0"), v.replace("\"new\"", "\"old\""), "{".into()] { std::fs::write(&p, bad).unwrap(); assert!(Marks::open(&d, "p").err().unwrap().contains(BROKEN)); } std::fs::remove_dir_all(d).unwrap();
    }
}
