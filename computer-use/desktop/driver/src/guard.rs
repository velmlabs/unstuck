//! Notices when a step of the agent put on the screen what the person had copied. Of their text only hashes are kept, made with a secret key. plan6 stores them for the next driver, and the key never leaves the computer that it runs on except into the memory of a driver.
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet}, hash::{BuildHasher, Hasher, RandomState}, rc::Rc, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

/// Something the screen says. `of` is the element it belongs to, or `TITLE`. `key` tells a text box from others, whatever is in it.
#[derive(Clone, Debug, Default)]
pub struct Piece { pub of: usize, pub text: String, pub edit: bool, pub key: String }
pub const TITLE: usize = usize::MAX;
/// What is shown in place of it. It does not say why: an outside agent could guess a text and learn that it was right.
pub const HIDDEN: &str = "(hidden)";
/// A text that is shorter shows up by chance, so it counts only in a text box that took exactly it, or when it has digits like a PIN.
const SHORT: usize = 6;
/// So many of its letters in a row are taken for it, when an app cuts or splits it.
const RUN: usize = 24;
/// Or so many, when all that something says is a part of it.
const LINE: usize = 16;
/// How long after its step a text may come up, while other steps follow.
const LATE: Duration = Duration::from_secs(10);
/// So long something stays hidden that nobody has seen to be gone, in seconds.
const KEPT: u64 = 30 * 86_400;

/// What was copied: the hash of all, and of each run of letters.
struct Mark { long: usize, run: usize, whole: u64, runs: HashSet<u64>, /** Its beginnings, which is what a box for short texts keeps. */ starts: HashSet<u64>, /** Runs of `SHORT`, to know single lines of it. */ bits: HashSet<u64>, /** With its signs, and so for its beginnings, because a box can take only a part. */ exact: u64, cuts: HashSet<u64>, /** Without any punctuation, which apps change: how long, the hash, and those of its beginnings. */ loose: (usize, u64, HashSet<u64>), digits: bool, bare: bool, /** A word such as "Jakarta", which many screens say by themselves. */ common: bool }
impl Mark {
    fn of(&self, t: &str) -> Vec<char> { if self.bare { signs(t) } else { letters(t) } }
    fn save(&self) -> Value { let h = |s: &HashSet<u64>| hex(s.iter().copied()); json!({"long": self.long, "run": self.run, "digits": self.digits, "bare": self.bare, "common": self.common, "runs": h(&self.runs), "starts": h(&self.starts), "bits": h(&self.bits)}) }
    fn load(whole: u64, v: &Value) -> Option<Mark> { let n = |k: &str| v[k].as_u64().filter(|n| *n > 0).map(|n| n as usize); let s = |k: &str| Some(unhex(&v[k])?.into_iter().collect::<HashSet<_>>()); Some(Mark { long: n("long")?, run: n("run")?, whole, runs: s("runs")?, starts: s("starts")?, bits: s("bits")?, digits: v["digits"].as_bool()?, bare: v["bare"].as_bool()?, common: v["common"].as_bool()?, exact: 0, cuts: HashSet::new(), loose: (0, 0, HashSet::new()) }) }
    /// It counts wherever it comes up, not only in a text box that took exactly it.
    fn plain(&self) -> bool { !self.common && (self.long >= SHORT || self.long >= 4 && self.digits) }
}
/// One or two short words, written as words are. Codes and passwords mostly have digits, signs or capitals in the middle.
fn common(t: &str) -> bool {
    let l: Vec<&str> = t.trim().split([' ', '-']).collect(); letters(t).len() < LINE && l.len() <= 2 && l.iter().all(|w| { let mut c = w.chars().filter(|c| !matches!(c, '\'' | '’')); c.next().is_some_and(|c| c.is_lowercase() || c.is_uppercase()) && c.all(char::is_lowercase) })
}
/// Something of theirs that a step brought up and that may still be there.
struct Seen { id: u64, mark: Rc<Mark>, /** The text boxes, and the hashes of what they held before and with it. */ keys: HashMap<u64, (u64, u64)>, app: u64, /** What else the screen said then, to know it again. */ place: Vec<u64>, at: u64, /** From a driver before this one. Then it counts only in its own app: what other apps say may be the person's. */ old: bool }
/// A step that could bring it up, and what the screen said before.
struct Watch { id: u64, mark: Rc<Mark>, app: u64, since: Instant, at: u64, /** The text could be seen already. */ says: bool, had: HashMap<u64, i32>, runs: HashMap<u64, i32>, lines: HashSet<u64>, boxes: Vec<Held>, place: Vec<u64>, old: bool, /** Somebody looked when the time was over. */ over: bool, /** By then another app was in front, so it is looked for when its own is back. */ away: bool }
/// A text box before a step: which, the hash of what it held, how often it held all of the copied text, and in this driver also the letters.
struct Held { key: u64, hash: u64, times: usize, text: Option<Vec<char>> }
/// The secret of the hashes.
struct Key(u64, u64);
impl Default for Key { fn default() -> Key { let r = RandomState::new(); Key(r.hash_one(1), r.hash_one(2)) } }
fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
/// Numbers as one text.
fn hex(l: impl IntoIterator<Item = u64>) -> Value { json!(l.into_iter().map(|n| format!("{n:016x}")).collect::<String>()) }
fn unhex(v: &Value) -> Option<Vec<u64>> { let t = v.as_str()?.as_bytes(); if t.len() % 16 != 0 { return None; } t.chunks(16).map(|c| u64::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect() }
fn one(v: &Value) -> Option<u64> { match unhex(v)?[..] { [n] => Some(n), _ => None } }
/// Each number as often as it counts.
fn many(m: &HashMap<u64, i32>) -> Value { hex(m.iter().flat_map(|(h, n)| std::iter::repeat_n(*h, (*n).max(0) as usize))) }
fn count(l: impl IntoIterator<Item = u64>) -> HashMap<u64, i32> { let mut m = HashMap::new(); for h in l { *m.entry(h).or_default() += 1; } m }
#[derive(Default)]
pub struct Guard { salt: Key, ids: RandomState, made: u64, /** Something changed that the next driver has to know. */ pub news: bool, /** Texts that plan6 has already. */ told: HashSet<u64>, /** Steps before this goal, or of the driver before. What they bring up is hidden, but is not this goal's doing. */ late: Vec<Watch>, /** The app that was in front last. */ here: u64, /** What they copied last, and the number of that copy. */ theirs: Option<(Option<u64>, Option<Rc<Mark>>)>, /** Every text of theirs so far. */ past: HashSet<u64>, /** What the agent typed itself. */ wrote: Vec<Vec<char>>, /** The last step, and what must not come up now. */ watch: Option<Watch>, seen: Vec<Seen>, /** They said yes to this one. */ lent: Option<u64>, /** A step brought it up, and nobody has dealt with that yet. */ pub came: bool }

/// Only letters and digits, so that another way of writing it makes no difference.
fn letters(t: &str) -> Vec<char> { t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect() }
/// For what has no letters, such as an emoji.
fn signs(t: &str) -> Vec<char> { t.chars().filter(|c| !c.is_whitespace()).collect() }
/// With all signs, only without spaces and dashes, which apps add by themselves.
fn strict(t: &[char]) -> Vec<char> { t.iter().filter(|c| !c.is_whitespace() && **c != '-').flat_map(|c| c.to_lowercase()).collect() }
/// Only what no app changes when it takes a text: curly quotes, dashes, dots and commas in numbers, and spaces are left out, an emoji is not.
pub fn loose(t: &[char]) -> Vec<char> { t.iter().filter(|c| !(c.is_whitespace() || c.is_ascii_punctuation() || matches!(c, '\u{2000}'..='\u{206f}' | '\u{3000}'..='\u{303f}' | '\u{fe0f}' | '\u{feff}' | '«' | '»' | '¿' | '¡' | '´'))).flat_map(|c| c.to_lowercase()).collect() }
/// Where `new` differs from `old`: from here to there.
fn differ(old: &[char], new: &[char]) -> (usize, usize) { let a = old.iter().zip(new).take_while(|(x, y)| x == y).count(); (a, a + put(old, new).len()) }
/// What was put into `old`.
fn put<'a>(old: &[char], new: &'a [char]) -> &'a [char] {
    let a = old.iter().zip(new).take_while(|(x, y)| x == y).count(); let most = old.len().min(new.len()) - a; let b = old.iter().rev().zip(new.iter().rev()).take(most).take_while(|(x, y)| x == y).count(); &new[a..new.len() - b]
}
impl Guard {
    fn h(&self, l: impl AsRef<[char]>) -> u64 { #[allow(deprecated)] let mut s = std::hash::SipHasher::new_with_keys(self.salt.0, self.salt.1); for c in l.as_ref() { s.write(&(*c as u32).to_le_bytes()); } s.finish() }
    /// The hash of each beginning, for as many letters as a limit could leave.
    fn starts(&self, l: &[char]) -> HashSet<u64> { #[allow(deprecated)] let mut s = std::hash::SipHasher::new_with_keys(self.salt.0, self.salt.1); l.iter().take(100_000).map(|c| { s.write(&(*c as u32).to_le_bytes()); s.finish() }).collect() }
    fn t(&self, t: &str) -> u64 { self.h(t.chars().collect::<Vec<_>>()) }
    fn id(&mut self) -> u64 { self.made += 1; self.ids.hash_one(self.made) }
    fn piece(&self, p: &Piece) -> u64 { self.t(&format!("{}{}", p.edit as u8, p.text)) }
    /// How to know a screen again: by its words that are not in text boxes, and its boxes. Without what is hidden there.
    fn place(&self, l: &[Piece], but: &HashSet<usize>) -> Vec<u64> { let mut v: Vec<u64> = l.iter().filter(|p| p.edit || !p.text.is_empty() && !but.contains(&p.of)).map(|p| if p.edit { self.t(&format!("box {}", p.key)) } else { self.t(&format!("0{}", p.text)) }).collect(); v.sort(); v.dedup(); v }
    /// It is the same screen, or nearly, and has all these boxes. Something can also just be scrolled away.
    fn same(&self, place: &[u64], mut boxes: impl Iterator<Item = u64>, l: &[Piece]) -> bool {
        let now: HashSet<u64> = self.place(l, &HashSet::new()).into_iter().collect(); let there: HashSet<u64> = l.iter().filter(|p| p.edit).map(|p| self.t(&p.key)).collect();
        boxes.all(|b| there.contains(&b)) && !place.is_empty() && place.iter().filter(|h| now.contains(h)).count() * 10 >= place.len() * 9
    }
    /// The last step in each app is enough: the screen before it was looked at.
    fn later(&mut self, w: Watch) { self.late.retain(|o| o.old || (o.app, o.mark.whole) != (w.app, w.mark.whole)); self.late.push(w); }
    pub fn hash(&self, t: &str) -> u64 { let l = letters(t); self.h(if l.is_empty() { signs(t) } else { l }) }
    /// Whether what they copied has to be read again.
    pub fn unknown(&self, number: Option<u64>) -> bool { number.is_none() || self.theirs.as_ref().is_none_or(|t| t.0 != number) }
    /// What is in the clipboard and not from the agent. None: nothing, or it cannot be read, which then nobody can paste either.
    pub fn theirs(&mut self, number: Option<u64>, text: Option<&str>) {
        let t = text.unwrap_or_default(); let s = strict(&t.chars().collect::<Vec<_>>()); let mut l = letters(t); let bare = l.is_empty(); if bare { l = signs(t); } let run = if l.len() < SHORT { l.len() } else { (l.len() * 6 / 10).clamp(SHORT, RUN) };
        self.theirs = Some((number, (!l.is_empty()).then(|| Rc::new(Mark { long: l.len(), run, whole: self.h(&l), runs: l.windows(run).map(|w| self.h(w)).collect(), starts: (4..=l.len().min(RUN)).map(|n| self.h(&l[..n])).collect(), bits: l.windows(SHORT).map(|w| self.h(w)).collect(), exact: self.h(&s), cuts: (1..=s.len().min(300)).map(|n| self.h(&s[..n])).collect(), loose: { let l = loose(&t.chars().collect::<Vec<_>>()); (l.len(), self.h(&l), self.starts(&l)) }, digits: l.iter().any(|c| c.is_numeric()), bare, common: common(t) })))); if let Some(m) = self.theirs.as_ref().and_then(|t| t.1.as_ref()) { self.past.insert(m.whole); }
    }
    /// The same text as something of theirs since this began.
    pub fn was_theirs(&self, t: &str) -> bool { self.past.contains(&self.hash(t)) }
    /// The agent knows this text already.
    pub fn wrote(&mut self, t: &str) { if self.wrote.len() == 50 { self.wrote.remove(0); } self.wrote.push(letters(t)); }
    /// They allowed what they copied last to be used.
    pub fn lend(&mut self) { self.lent = self.theirs.as_ref().and_then(|t| t.1.as_ref()).map(|m| m.whole); self.watch = None; self.came = false; self.news = true; let l = self.lent; self.seen.retain(|s| Some(s.mark.whole) != l); self.late.retain(|w| Some(w.mark.whole) != l); }
    /// A new goal. What was already found stays hidden, and so does what the last step still brings up.
    pub fn over(&mut self) { if let Some(w) = self.watch.take().filter(|w| !w.over) { self.later(w); } self.news = true; self.came = false; self.lent = None; self.wrote.clear(); }
    /// Before a step: from now on it must not come up.
    pub fn before(&mut self, now: Vec<Piece>, app: &str) {
        let m = self.theirs.as_ref().and_then(|t| t.1.clone()).filter(|m| self.lent != Some(m.whole) && !self.wrote.iter().any(|w| w.len() >= m.long && w.windows(m.long).any(|w| self.h(w) == m.whole)));
        // What the step before brings up late is still not for the agent, also in the app that it was in.
        let here = self.t(app); if let Some(w) = self.watch.take().filter(|w| !w.over && (w.app != here || m.as_ref().is_none_or(|m| m.whole != w.mark.whole))) { self.later(w); }
        let id = self.id(); self.watch = m.map(|m| self.watching(id, m, &now, app)); self.news = true;
    }
    fn watching(&self, id: u64, m: Rc<Mark>, now: &[Piece], app: &str) -> Watch {
        let words = !m.plain() && !m.digits && !m.bare; let boxes = now.iter().filter(|p| p.edit).map(|p| { let l = m.of(&p.text); Held { key: self.t(&p.key), hash: self.h(&l), times: l.windows(m.long).filter(|w| self.h(w) == m.whole).count(), text: Some(l) } }).collect();
        Watch { id, app: self.t(app), since: Instant::now(), at: self::now(), says: words && now.iter().any(|p| self.says(&m, p)), had: count(now.iter().map(|p| self.piece(p))), runs: if m.plain() { count(self.runs(&m, &now.iter().collect::<Vec<_>>()).into_iter().map(|r| r.0)) } else { HashMap::new() },
            lines: now.iter().map(|p| m.of(&p.text)).filter(|l| l.len() >= LINE).map(|l| self.h(l)).collect(), boxes, place: self.place(now, &HashSet::new()), old: false, over: false, away: false, mark: m }
    }
    /// Before a step that brings up nothing itself. What the one before did can still come.
    pub fn other(&mut self) { if self.watch.as_ref().is_some_and(|w| w.over) { self.watch = None; } }
    /// How long until somebody has to look whether a step brought it up late. None when nothing is open.
    pub fn due(&self) -> Option<Duration> { self.watch.iter().chain(self.late.iter().filter(|w| !w.old)).filter(|w| !w.over && !w.away).map(|w| (LATE + Duration::from_millis(100)).saturating_sub(w.since.elapsed())).min() }
    /// All that the next driver has to know, and nothing that anyone could read. Texts that were given before are left out.
    pub fn save(&mut self) -> Value {
        self.news = false; let mut new = serde_json::Map::new(); let marks: Vec<Rc<Mark>> = self.seen.iter().map(|s| s.mark.clone()).chain(self.watch.iter().filter(|w| !w.over).chain(&self.late).map(|w| w.mark.clone())).collect();
        let had = std::mem::take(&mut self.told); for m in marks { if self.told.insert(m.whole) && !had.contains(&m.whole) { new.insert(format!("{:016x}", m.whole), m.save()); } }
        let list: Vec<Value> = self.seen.iter().map(|s| json!({"id": hex([s.id]), "mark": hex([s.mark.whole]), "app": hex([s.app]), "at": s.at, "place": hex(s.place.iter().copied()), "keys": hex(s.keys.iter().flat_map(|(k, h)| [*k, h.0, h.1]))}))
            .chain(self.watch.iter().filter(|w| !w.over).chain(&self.late).map(|w| json!({"id": hex([w.id]), "mark": hex([w.mark.whole]), "app": hex([w.app]), "at": w.at, "place": hex(w.place.iter().copied()), "late": {"says": w.says, "had": many(&w.had), "runs": many(&w.runs), "lines": hex(w.lines.iter().copied()), "boxes": hex(w.boxes.iter().flat_map(|b| [b.key, b.hash, b.times as u64]))}}))).collect();
        json!({"list": list, "new": new})
    }
    /// What the driver before this one knew. None when it cannot be read.
    pub fn load(&mut self, key: &str, v: &Value) -> Option<()> {
        let [a, b] = unhex(&json!(key))?[..] else { return None }; *self = Guard { salt: Key(a, b), news: true, ..Default::default() }; if v.is_null() { return Some(()); }
        let mut marks = HashMap::new(); for (k, m) in v["new"].as_object()? { let m = Mark::load(one(&json!(k))?, m)?; self.told.insert(m.whole); marks.insert(m.whole, Rc::new(m)); }
        for e in v["list"].as_array()? {
            let (id, mark, app, at, place) = (one(&e["id"])?, marks.get(&one(&e["mark"])?)?.clone(), one(&e["app"])?, e["at"].as_u64()?, unhex(&e["place"])?); if now().saturating_sub(at) > KEPT { continue; } let l = &e["late"];
            if l.is_null() { let k = unhex(&e["keys"])?; if k.len() % 3 != 0 { return None; } self.seen.push(Seen { id, mark, app, at, place, keys: k.chunks(3).map(|k| (k[0], (k[1], k[2]))).collect(), old: true }); continue; }
            let b = unhex(&l["boxes"])?; if b.len() % 3 != 0 { return None; } let empty = self.h([]); let boxes = b.chunks(3).map(|b| Held { key: b[0], hash: b[1], times: b[2] as usize, text: (b[1] == empty).then(Vec::new) }).collect();
            self.late.push(Watch { id, mark, app, at, place, since: Instant::now(), says: l["says"].as_bool()?, had: count(unhex(&l["had"])?), runs: count(unhex(&l["runs"])?), lines: unhex(&l["lines"])?.into_iter().collect(), boxes, old: true, over: false, away: false });
        }
        Some(())
    }
    /// The step was taken back, and all that still holds it did so before. That was no secret then.
    pub fn undone(&mut self) { self.seen.pop(); self.news = true; }
    /// Where what was found last was put into these text boxes: for each the place and the length. None when anything else changed there too, which is a person's.
    pub fn put(&self, old: &[Vec<char>], now: &[Vec<char>]) -> Option<Vec<(usize, usize)>> {
        let m = &self.seen.last()?.mark; let is = |t: &[char]| { let l = strict(t); !l.is_empty() && { let h = self.h(&l); h == m.exact || l.len() <= 300 && m.cuts.contains(&h) } }; let (mut out, mut all, mut each) = (vec![], vec![], true);
        for (a, b) in old.iter().zip(now) {
            let from = a.iter().zip(b).take_while(|(x, y)| x == y).count(); let end = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count(); let more = b.len().saturating_sub(a.len());
            // The same letters next to it can make the place unclear, so each is tried. Without one it took the place of what was marked.
            let at = (a.len() - end..=from).filter(|_| more > 0).find(|f| is(&b[*f..f + more])).map(|f| (f, more)); let wide = (from, b.len() - end.min(a.len().min(b.len()) - from) - from);
            let part = &b[wide.0..wide.0 + wide.1]; all.extend_from_slice(part); each &= at.is_some() || is(part) || self.all(m, &loose(a), &loose(b)); out.push(at.unwrap_or(wide));
        }
        (each || self.h(strict(&all)) == m.exact || m.loose.0 > 0 && self.h(loose(&all)) == m.loose.1).then_some(out)
    }
    /// All that is new in `b` belongs to it. It can begin and end with the same letters as what it replaced, so it is looked for over those too. The end of `a` may be cut off, because the box is full.
    fn all(&self, m: &Mark, a: &[char], b: &[char]) -> bool {
        let (long, whole, starts) = &m.loose; let (from, to) = differ(a, b); let few = 4.min(*long);
        *long > 0 && (from.saturating_sub(*long)..=from).rev().filter(|s| b.get(*s..s + few).is_none_or(|w| starts.contains(&self.h(w)))).take(20 + 300_000 / long).any(|s| {
            b.get(s..s + long).is_some_and(|w| self.h(w) == *whole) && (s + long >= to || a[s..].starts_with(&b[s + long..])) || to > from && (s == from || to - s >= 4) && to - s < *long && starts.contains(&self.h(&b[s..to]))
        })
    }
    /// Whether a step could still bring something up in the app in front.
    pub fn open(&self) -> bool { self.watch.is_some() || self.late.iter().any(|w| !w.old && w.app == self.here) }
    /// A person uses the app in front through us, and what they put in is not hidden.
    pub fn free(&mut self) { if !self.open() { return; } self.watch = None; let here = self.here; self.late.retain(|w| w.old || w.app != here); self.news = true; }
    /// The elements that hold it now. The second is true when it has just come up.
    pub fn look(&mut self, now: &[Piece], app: &str) -> (HashSet<usize>, bool) {
        let mut new = false; let here = self.t(app); self.here = here;
        if let Some(mut w) = self.watch.take() {
            let hit = self.come(&w, now); let done = w.since.elapsed() >= LATE;
            if !hit.is_empty() { new = true; self.came = true; let (m, a) = (w.mark.whole, w.app); self.late.retain(|w| w.mark.whole != m || w.app != a && w.app != here); let s = self.found(w, &hit, now); self.seen.push(s); }
            else if done && w.app != here { self.news = true; self.later(w); } else { self.news |= done && !w.over; w.over |= done; self.watch = Some(w); }
        }
        for mut w in std::mem::take(&mut self.late) {
            let done = w.since.elapsed() >= LATE; if w.app != here && (w.old || done) { w.away = true; self.late.push(w); continue; }
            let hit = self.come(&w, now); if !hit.is_empty() { self.news = true; let s = self.found(w, &hit, now); self.seen.insert(0, s); } else if done && self.same(&w.place, w.boxes.iter().map(|b| b.key), now) { self.news = true; } else { w.away |= done; self.late.push(w); }
        }
        // It is gone only when the box where it was no longer has it. Elsewhere it may just be out of sight.
        let mut out = HashSet::new(); let mut seen = std::mem::take(&mut self.seen); let had = seen.len(); let mut again = false; let t = self::now();
        seen.retain_mut(|s| { if s.old && s.app != here { return true; } let hit = self.there(s, now); if !hit.is_empty() && t.saturating_sub(s.at) > 86_400 { s.at = t; again = true; } let keep = !hit.is_empty() || s.app != here || s.keys.is_empty() || !self.same(&s.place, s.keys.keys().copied(), now); out.extend(hit); keep });
        self.news |= new || again || seen.len() != had; self.seen = seen; (out, new)
    }
    fn found(&self, w: Watch, hit: &HashSet<usize>, now: &[Piece]) -> Seen { let keys = now.iter().filter(|p| p.edit && hit.contains(&p.of)).map(|p| { let k = self.t(&p.key); (k, (w.boxes.iter().find(|b| b.key == k).map_or_else(|| self.h([]), |b| b.hash), self.h(w.mark.of(&p.text)))) }).collect(); Seen { id: w.id, place: self.place(now, hit), mark: w.mark, keys, app: self.here, at: self::now(), old: w.old } }
    /// All runs of these pieces that belong to it: first of the text boxes alone, because a code can be split over some of them, then of everything.
    fn runs(&self, m: &Mark, l: &[&Piece]) -> Vec<(u64, Vec<usize>)> {
        let mut out = vec![]; for boxes in [true, false] { let (mut c, mut of) = (vec![], vec![]); for p in l.iter().filter(|p| p.edit || !boxes) { let t = m.of(&p.text); of.resize(of.len() + t.len(), p.of); c.extend(t); } if m.run == 0 || c.len() < m.run { continue; }
            for (k, w) in c.windows(m.run).enumerate() { let h = self.h(w); if m.runs.contains(&h) { let mut o = of[k..k + m.run].to_vec(); o.dedup(); out.push((h, o)); } } } out
    }
    /// A short word that could be seen before the step is no secret: the agent may have put it in itself, by a suggestion.
    fn says(&self, m: &Mark, p: &Piece) -> bool { let w: Vec<Vec<char>> = p.text.split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '’')).map(letters).filter(|w| !w.is_empty()).collect(); (1..=2).any(|n| w.windows(n).any(|w| self.h(w.concat()) == m.whole)) }
    fn come(&self, was: &Watch, now: &[Piece]) -> HashSet<usize> {
        let m = &*was.mark; if was.says { return HashSet::new(); } let mut had = was.had.clone();
        let new: Vec<&Piece> = now.iter().filter(|p| !p.text.is_empty() && had.get_mut(&self.piece(p)).is_none_or(|n| { *n -= 1; *n < 0 })).collect(); let mut out = HashSet::new();
        if m.plain() { let hits = self.runs(m, &new); if !hits.is_empty() { let b = count(self.runs(m, &now.iter().collect::<Vec<_>>()).into_iter().map(|r| r.0)); for (h, of) in hits { if b.get(&h).copied().unwrap_or(0).max(1) > was.runs.get(&h).copied().unwrap_or(0) { out.extend(of); } } } }
        // Exactly it, put into a text box, or spread over several.
        let mut nth: HashMap<&str, usize> = HashMap::new(); let mut all = vec![]; let mut boxes = vec![];
        for p in now.iter().filter(|p| p.edit) {
            let k = nth.entry(&p.key).or_default(); let key = self.t(&p.key); let old = was.boxes.iter().filter(|o| o.key == key).nth(*k); *k += 1; let w = m.of(&p.text); if w.is_empty() || old.is_some_and(|o| o.hash == self.h(&w)) { continue; }
            // A driver before this one did not say what the box held, only how often it held this text.
            let d = match old { None => &w[..], Some(Held { text: Some(t), .. }) => put(t, &w), Some(o) => w.windows(m.long).filter(|x| self.h(x) == m.whole).nth(o.times).unwrap_or(&w) };
            // What it took the place of can begin or end with the same letters.
            let over = match old { Some(Held { text: Some(t), .. }) if !d.is_empty() && !m.plain() => { let (a, b) = differ(t, &w); (b.saturating_sub(m.long)..=a).find_map(|s| w.get(s..s + m.long).filter(|x| self.h(x) == m.whole)) } _ => None }; let d = over.unwrap_or(d);
            if [d, &w[..]].iter().any(|x| x.len() == m.long && self.h(*x) == m.whole || m.long >= SHORT && !m.common && m.starts.contains(&self.h(*x))) { out.insert(p.of); } all.extend_from_slice(d); boxes.push(p.of);
        }
        if all.len() == m.long && self.h(&all) == m.whole { out.extend(boxes); }
        if !out.is_empty() || new.iter().any(|p| { let l = m.of(&p.text); l.len() >= LINE && self.line(m, p) && !was.lines.contains(&self.h(&l)) }) { out.extend(new.iter().filter(|p| self.line(m, p)).map(|p| p.of)); } out
    }
    /// A line of it. Fewer letters could be anything.
    fn line(&self, m: &Mark, p: &Piece) -> bool { let l = m.of(&p.text); l.len() >= 2 * SHORT && l.windows(SHORT).all(|w| m.bits.contains(&self.h(w))) }
    /// Where it still is.
    fn there(&self, s: &Seen, now: &[Piece]) -> HashSet<usize> {
        let m = &s.mark; if m.plain() { let mut o: HashSet<usize> = self.runs(m, &now.iter().collect::<Vec<_>>()).into_iter().flat_map(|r| r.1).collect(); o.extend(now.iter().filter(|p| self.line(m, p) || p.edit && s.keys.contains_key(&self.t(&p.key)) && m.starts.contains(&self.h(m.of(&p.text)))).map(|p| p.of)); return o; }
        now.iter().filter(|p| p.edit && !p.text.is_empty() && s.keys.get(&self.t(&p.key)).is_some_and(|h| { let l = m.of(&p.text); let n = self.h(&l); n != h.0 && (n == h.1 || l.windows(m.long).any(|w| self.h(w) == m.whole)) })).map(|p| p.of).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen(l: &[&str]) -> Vec<Piece> { l.iter().enumerate().map(|(of, t)| { let edit = t.starts_with('>'); Piece { of, text: t.trim_start_matches('>').into(), edit, key: if edit { "box".into() } else { String::new() } } }).collect() }
    /// The elements that are hidden after a step.
    fn step(copied: &str, was: &[&str], now: &[&str]) -> Vec<usize> { let mut g = Guard::default(); g.theirs(Some(1), Some(copied)); g.before(screen(was), "a"); let (h, new) = g.look(&screen(now), "a"); assert_eq!(new, !h.is_empty(), "{copied}"); assert_eq!(g.came, new); let mut h: Vec<_> = h.into_iter().collect(); h.sort(); h }
    #[test] fn a_pasted_text_is_found_in_any_shape() {
        let long = "Dear Ana, the code for the door is 4711 and the key lies under the blue pot next to the stairs."; let b = |t: &str| format!(">{t}");
        for (copied, now) in [("hunter2secret", "hunter2secret".to_string()), ("hunter2secret", "Hello hunter2secret!".into()), ("https://shop.id/a?b=c", "shop.id/a?b=c".into()), ("4111 1111 1111 1234", "4111-1111-1111-1234".into()), ("0812 3456 7890", "+62 812 3456 7890".into()), (long, long[..40].into()), (long, long[30..].to_uppercase()), (long, long.replace(' ', "\n")), ("ключ от двери", "Ключ от двери".into()), ("秘密の暗証番号です", "秘密の暗証番号です".into())] {
            assert_eq!(step(copied, &["Q", ">"], &["Q", &b(&now)]), [1], "{copied} in a box"); assert_eq!(step(copied, &["Q"], &["Q", &now]), [1], "{copied} elsewhere"); }
        assert_eq!(step("493817", &["Code", ">", ">", ">", ">", ">", ">"], &["Code", ">4", ">9", ">3", ">8", ">1", ">7"]), [1, 2, 3, 4, 5, 6], "a box for each digit"); assert_eq!(step("4938", &[">", "-", ">"], &[">49", "-", ">38"]), [0, 2]);
        assert_eq!(step(long, &["a"], &[&long[..30], "Quit", &long[30..60]]), [0, 2], "in two lines"); assert_eq!(step(long, &["a", ">"], &["a", ">Dear Ana, t"]), [1], "a box for 11 signs");
    }
    #[test] fn very_short_ones_count_where_they_were_put_in() {
        for t in ["ok", "7", "a b", "👍", "!?", "ya"] { assert_eq!(step(t, &[">"], &[&format!(">{t}")]), [0], "{t}"); assert_eq!(step(t, &[">see you  there"], &[&format!(">see you {t} there")]), [0], "{t} inside"); }
        assert_eq!(step("ok", &["Save?"], &["Save?", "OK", "Cancel"]), [0usize; 0], "a button that says so"); assert_eq!(step("4711", &["x"], &["x", "4711"]), [1], "a PIN is found anywhere"); assert_eq!(step("ok", &[">"], &[">a look at it"]), [0usize; 0]);
    }
    #[test] fn what_was_there_or_has_nothing_of_it_is_left_alone() {
        let t = "The quick brown fox jumps over the lazy dog"; assert_eq!(step(t, &[t, ">"], &[t, ">other words"]), [0usize; 0]); assert_eq!(step(t, &[t, "3 min"], &[&format!("{t}. "), "4 min"]), [0usize; 0], "only written anew"); assert_eq!(step(t, &[t, ">"], &[t, &format!(">{t}")]), [0, 1], "a second time, and then the first is hidden too");
        assert_eq!(step(t, &["a"], &["The quick way to the lazy river", "brown bears"]), [0usize; 0]); assert_eq!(step("", &["a"], &["b"]), [0usize; 0]); assert_eq!(step("  ", &[">"], &[">x"]), [0usize; 0]);
    }
    #[test] fn where_it_was_put_in_is_known() {
        let c = |t: &str| t.chars().collect::<Vec<_>>(); let put = |copied: &str, old: &[&str], now: &[&str]| { let b = |l: &[&str]| l.iter().map(|t| format!(">{t}")).collect::<Vec<_>>(); let s = |l: &[String]| screen(&l.iter().map(String::as_str).collect::<Vec<_>>()); let mut g = Guard::default(); g.theirs(Some(1), Some(copied)); g.before(s(&b(old)), "a"); g.look(&s(&b(now)), "a"); g.put(&old.iter().map(|t| c(t)).collect::<Vec<_>>(), &now.iter().map(|t| c(t)).collect::<Vec<_>>()) };
        assert_eq!(put("PIN 4711", &["Dear Ana"], &["Dear PIN 4711Ana"]), Some(vec![(5, 8)])); assert_eq!(put("a4711a", &["aa"], &["aa4711aa"]), Some(vec![(1, 6)]), "the same letters around it"); assert_eq!(put("PIN 4711", &["Dear Ana"], &["Dear PIN 4711"]), Some(vec![(5, 8)]), "in place of a word");
        assert_eq!(put("4711 0000 1111", &["x "], &["x 4711-0000-1111"]), Some(vec![(2, 14)])); assert_eq!(put("493817", &["", "", ""], &["49", "38", "17"]), Some(vec![(0, 2); 3]), "over some boxes"); assert_eq!(put("a longer text 4711", &["x"], &["xa longer text"]), Some(vec![(1, 13)]), "the box took only a part");
        for now in ["Dear Ana PIN 4711 and more", "Dear Bob PIN 4711", "Oh dear Ana PIN 4711"] { assert_eq!(put("PIN 4711", &["Dear Ana "], &[now]), None, "{now}"); } assert_eq!(Guard::default().put(&[c("a")], &[c("b")]), None);
        // What was marked has letters in common with it, or the app wrote it another way, or a limit cut something off.
        for (copied, old, now, why) in [("PIN 4711", "Dear Paul", "Dear PIN 4711", "the same letter in front"), ("4711 for Ana", "Dear Bea", "Dear 4711 for Ana", "behind"), ("PIN 4711 is it, Pal", "Dear Paul", "Dear PIN 4711 is it, Pal", "on both sides"), ("PIN 4711", "PIN 4712", "PIN 4711", "all but one"), ("PIN 4711", "PIN 4711 and more", "PIN 4711", "it was there already, in a longer text"), ("it's \"4711\" - ok...", "Dear Ana ", "Dear Ana it’s “4711” — ok…", "curly quotes"), ("1234567", "", "1,234,567", "commas"), ("34567", "12", "1,234,567", "commas over all of it"), ("1234567", "19", "1.234.567", "dots, over the same digit"), ("the PIN is 4711", "Dear tom", "Dear the PIN i", "cut by a limit, over the same letter"), ("PIN 4711", "Dear Ana, thanks", "Dear PIN 4711Ana, th", "their end is cut off"), ("👍 4711", "Dear Ana", "👍 4711 Dear Ana", "")] { assert!(put(copied, &[old], &[now]).is_some(), "{why}: {now}"); }
        for (copied, old, now) in [("PIN 4711", "Dear Paul", "Dear PIN 4711 and more"), ("PIN 4711", "Dear Paul", "Dear Bob PIN 4711"), ("PIN 4711", "Dear Paul", "Dear PIN 4711👍"), ("1234567", "1", "1,234,5678"), ("PIN 4711", "Dear Paul, thanks", "Dear PIN 4711, hugs")] { assert_eq!(put(copied, &[old], &[now]), None, "{now}"); }
        let long = "4711 abc ".repeat(9000); assert!(put(&long, &[""], &[&long[..50_000]]).is_some(), "a part of a long one"); let a = c(&"a".repeat(9000)); let mut g = Guard::default(); g.theirs(Some(1), Some(&"a".repeat(9000))); let m = g.theirs.take().unwrap().1.unwrap(); let t = Instant::now(); assert!(!g.all(&m, &[&a[..], &a, &a].concat(), &[&a[..], &['b'], &a].concat())); assert!(t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
    }
    #[test] fn it_stays_hidden_until_it_is_gone_or_allowed() {
        let mut g = Guard::default(); g.theirs(Some(1), Some("hunter2secret")); assert!(!g.unknown(Some(1)) && g.unknown(Some(2)) && g.unknown(None)); g.before(screen(&[">"]), "a"); assert_eq!(g.look(&screen(&[">"]), "a").0.len(), 0); let bad = screen(&["title hunter2secret", ">hunter2secret"]);
        assert_eq!((g.look(&bad, "a").0.len(), g.came), (2, true), "also when it comes late"); g.over(); assert!(!g.came); let (h, new) = g.look(&bad, "a"); assert_eq!((h.len(), new, g.came), (2, false, false), "the next goal does not see it either");
        g.look(&screen(&["x"]), "b"); assert_eq!(g.look(&bad, "a").0.len(), 2, "another app was in front"); g.look(&screen(&[">"]), "a"); assert_eq!(g.look(&bad, "a").0.len(), 0, "it was gone, so this is somebody else's doing");
        g.before(screen(&[">"]), "a"); g.look(&bad, "a"); assert!(g.came); g.lend(); assert_eq!((g.look(&bad, "a").0.len(), g.came), (0, false)); g.before(screen(&[">"]), "a"); assert_eq!(g.look(&bad, "a").0.len(), 0, "allowed"); g.theirs(Some(2), Some("another one")); g.before(screen(&[">"]), "a"); assert_eq!(g.look(&screen(&[">another one"]), "a").0.len(), 1, "a yes is for one text only");
        let mut g = Guard::default(); g.theirs(Some(1), Some("ok")); g.before(screen(&[">"]), "a"); assert_eq!(g.look(&screen(&[">ok", "ok"]), "a").0.into_iter().collect::<Vec<_>>(), [0]); assert_eq!(g.look(&screen(&[">ok"]), "a").0.len(), 1);
    }
    #[test] fn a_common_word_counts_only_where_it_was_put_in() {
        for t in ["Jakarta", "jakarta", "New York", "Saint-Denis"] { assert_eq!(step(t, &["Q"], &["Q", t, &format!("Weather in {t} today")]), [0usize; 0], "{t} elsewhere"); assert_eq!(step(t, &["Q", ">"], &["Q", &format!(">{t}")]), [1], "{t} in a box"); assert_eq!(step(t, &["Q", ">to "], &["Q", &format!(">to {t}")]), [1]); assert_eq!(step(t, &[t, ">"], &[t, &format!(">{t}")]), [0usize; 0], "{t} could be seen before"); assert_eq!(step(t, &[&format!("From {t} to Bali"), ">"], &[&format!(">{t}")]), [0usize; 0]); }
        assert_eq!(step("ok", &["Save?", "OK", ">"], &["Save?", "OK", ">ok"]), [0usize; 0]); assert_eq!(step("Jakarta", &[">"], &[">Jaka"]), [0usize; 0]); assert_eq!(step("Peter", &[">Dear Paul"], &[">Dear Peter"]), [0], "over a word that begins the same"); assert_eq!(step("Peter", &[">Dear Peter x"], &[">Dear Peter"]), [0usize; 0], "it was there"); assert_eq!(step("Jakarta", &["Jakartans", ">"], &["Jakartans", ">Jakarta"]), [1], "another word");
        for t in ["Jakarta7", "hunterSecret", "XKCDQZWV", "ab_cdefg", "correcthorsebattery", "one two three", "暗証番号秘密"] { assert_eq!(step(t, &["Q"], &["Q", t]), [1], "{t} is no common word"); }
    }
    #[test] fn a_text_that_comes_late_is_found_after_another_step() {
        let late = |ago: u64| { let mut g = Guard::default(); g.theirs(Some(1), Some("hunter2secret")); g.before(screen(&["a"]), "a"); g.look(&screen(&["a"]), "a"); g.watch.as_mut().unwrap().since = Instant::now().checked_sub(Duration::from_secs(ago)).unwrap(); g.look(&screen(&["a"]), "a"); g.other(); g.look(&screen(&["b", "hunter2secret"]), "a").0.len() }; assert_eq!((late(3), late(30)), (1, 0));
    }
    const KEY: &str = "00112233445566778899aabbccddeeff";
    fn first() -> Guard { let mut g = Guard::default(); g.load(KEY, &Value::Null).unwrap(); g }
    /// The driver ends, and another one gets what plan6 stored. `had` is what was stored before.
    fn restart(mut g: Guard, had: &mut Value) -> Guard { let v = g.save(); assert!(!g.news); let mut new = v["new"].as_object().unwrap().clone(); if let Some(o) = had["new"].as_object() { for (k, m) in o { new.entry(k.clone()).or_insert(m.clone()); } } *had = json!({"list": v["list"], "new": new}); let mut g = Guard::default(); g.load(KEY, had).unwrap(); g }
    fn long_ago(g: &mut Guard) { let t = Instant::now().checked_sub(LATE * 2).unwrap(); for w in g.watch.iter_mut().chain(&mut g.late) { w.since = t; } }
    fn hidden(g: &mut Guard, now: &[&str], app: &str) -> Vec<usize> { let mut l: Vec<_> = g.look(&screen(now), app).0.into_iter().collect(); l.sort(); l }
    #[test] fn a_new_driver_hides_what_the_one_before_did() {
        for t in ["hunter2secret", "4711", "ok", "👍", "Jakarta", "Dear Ana, the code for the door is 4711 and the key lies under the blue pot."] {
            let bad = ["Note", &format!(">hi {t}"), "x"]; let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&["Note", ">hi ", "x"]), "a"); assert_eq!(hidden(&mut g, &bad, "a"), [1], "{t}"); g.over(); let mut had = Value::Null;
            for n in 0..3 { g = restart(g, &mut had); g.theirs(Some(2), (n > 0).then_some("something else")); assert_eq!(g.look(&screen(&bad), "a"), (HashSet::from([1]), false), "{t}"); assert!(!g.came); }
            assert_eq!(hidden(&mut g, &["Note", &format!(">hi {t} and more"), "x"], "a"), [1], "{t}: more was added"); assert!(hidden(&mut g, &bad, "b").is_empty(), "{t}: what another app says is theirs");
            assert!(hidden(&mut g, &["List", "x"], "a").is_empty()); assert_eq!(hidden(&mut g, &bad, "a"), [1], "{t}: another page of the app was shown"); assert!(hidden(&mut g, &["Note", ">own words", "x"], "a").is_empty(), "{t}: what the person wrote"); g = restart(g, &mut had); assert_eq!(had["list"], json!([]), "{t}: it was gone"); assert_eq!(had["new"].as_object().unwrap().len(), 1); assert!(hidden(&mut g, &bad, "a").is_empty(), "{t}: so this is somebody else's doing");
        }
    }
    #[test] fn a_new_driver_finds_what_came_after_the_end_of_the_one_before() {
        for t in ["hunter2secret", "4711", "ok", "Jakarta"] {
            let bad = ["Note", &format!(">hi {t}"), "x"]; let last = || { let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&["Note", ">hi ", "x"]), "a"); assert!(hidden(&mut g, &["Note", ">hi ", "x"], "a").is_empty()); g };
            let mut g = restart(last(), &mut Value::Null); g.theirs(Some(2), Some("something else")); assert_eq!(g.look(&screen(&bad), "a"), (HashSet::from([1]), false), "{t}"); assert!(!g.came); let mut g = restart(g, &mut last().save()); assert_eq!(hidden(&mut g, &bad, "a"), [1], "{t}: and after one more");
            let mut g = restart(last(), &mut Value::Null); assert!(hidden(&mut g, &["Home"], "b").is_empty()); long_ago(&mut g); assert!(hidden(&mut g, &["List"], "a").is_empty()); assert_eq!(hidden(&mut g, &bad, "a"), [1], "{t}: another page first");
            let mut g = restart(last(), &mut Value::Null); long_ago(&mut g); assert!(hidden(&mut g, &["Note", ">hi ", "x"], "a").is_empty()); assert!(hidden(&mut g, &bad, "a").is_empty(), "{t}: it did not come, so this is theirs");
            let mut g = last(); g.over(); assert_eq!(g.look(&screen(&bad), "a"), (HashSet::from([1]), false), "{t}: the next goal, same driver"); assert!(!g.came);
        }
        let mut g = first(); g.theirs(Some(1), Some("hunter2secret")); g.before(screen(&["hunter2secret", ">hunter2secret"]), "a"); let mut g = restart(g, &mut Value::Null); assert!(hidden(&mut g, &["hunter2secret", ">hunter2secret"], "a").is_empty(), "it was there before the step");
    }
    #[test] fn what_comes_late_in_an_app_that_was_left_is_found_there() {
        let mut g = first(); g.theirs(Some(1), Some("hunter2secret")); g.before(screen(&["Note", ">"]), "a"); assert!(g.due().is_some_and(|d| d > LATE / 2)); g.before(screen(&["Map"]), "b"); long_ago(&mut g); assert!(hidden(&mut g, &["Map"], "b").is_empty()); assert_eq!(g.due(), None, "nothing to look for now"); assert_eq!(hidden(&mut g, &["Note", ">hunter2secret"], "a"), [1]);
        let mut g = first(); g.theirs(Some(1), Some("hunter2secret")); g.before(screen(&["Note", ">"]), "a"); assert!(!g.save()["list"].as_array().unwrap().is_empty()); long_ago(&mut g); assert_eq!(g.due(), Some(Duration::ZERO)); g.look(&screen(&["Note", ">"]), "a"); assert_eq!((g.due(), g.news), (None, true)); assert_eq!(g.save()["list"], json!([]), "nothing came, so there is nothing to remember");
        let mut g = first(); g.theirs(Some(1), Some("hunter2secret")); g.before(screen(&["Note", ">"]), "a"); g.look(&screen(&["Note", ">"]), "a"); assert!(g.open()); g.free(); assert!(!g.open()); assert!(hidden(&mut g, &["Note", ">hunter2secret"], "a").is_empty(), "a person put it in");
    }
    #[test] fn nothing_that_is_stored_can_be_read() {
        let mut g = first(); g.theirs(Some(1), Some("PIN 4711")); g.before(screen(&["Private note", ">Dear Ana"]), "my.app"); g.look(&screen(&["Private note", ">Dear Ana PIN 4711"]), "my.app"); g.before(screen(&["Private note", ">Dear Ana"]), "my.app"); let v = g.save().to_string().to_lowercase(); for w in ["pin", "private", "dear", "ana", "my.app", "note"] { assert!(!v.contains(w), "{w}: {v}"); }
        let bad = g.save(); let mut other = Guard::default(); other.load("ff112233445566778899aabbccddeeff", &bad); assert_ne!(other.hash("4711"), g.hash("4711")); assert_eq!(first().hash("PIN 4711"), 7639196524035683448, "the phone's driver computes the same");
    }
    #[test] fn marks_that_cannot_be_read_are_refused() {
        let mut g = first(); g.theirs(Some(1), Some("hunter2secret")); g.before(screen(&[">"]), "a"); g.look(&screen(&[">hunter2secret"]), "a"); g.before(screen(&[">", "b"]), "a"); let v = g.save(); assert_eq!(v["list"].as_array().unwrap().len(), 2); assert!(Guard::default().load(KEY, &v).is_some());
        for k in ["", "xyz", "0011", "00112233445566778899aabbccddeefg"] { assert!(Guard::default().load(k, &v).is_none(), "{k}"); }
        for (p, x) in [("/list", json!(1)), ("/new", json!(null)), ("/new", json!({})), ("/list/0/keys", json!("0011")), ("/list/0/app", json!("z")), ("/list/0/at", json!("now")), ("/list/1/late/boxes", json!("0011223344556677")), ("/list/1/late/says", json!(null)), ("/list/1/late/had", json!("x"))] { let mut b = v.clone(); *b.pointer_mut(p).unwrap() = x; assert!(Guard::default().load(KEY, &b).is_none(), "{p}"); }
        let mut old = v.clone(); for e in old["list"].as_array_mut().unwrap() { e["at"] = json!(now() - KEPT - 9); } let mut g = Guard::default(); g.load(KEY, &old).unwrap(); assert!(hidden(&mut g, &[">hunter2secret"], "a").is_empty()); assert_eq!(g.save()["list"], json!([]));
    }
    #[test] fn what_the_agent_wrote_itself_is_no_secret() { let mut g = Guard::default(); g.theirs(Some(1), Some("https://x.y/post")); for k in 0..60 { g.wrote(&format!("word {k}")); } g.wrote("open https://x.y/post now"); g.before(vec![], "a"); assert_eq!(g.look(&screen(&["https://x.y/post"]), "a").0.len(), 0); g.over(); g.before(vec![], "a"); assert_eq!(g.look(&screen(&["https://x.y/post"]), "a").0.len(), 1); assert!(g.was_theirs("https://x.y/post") && !g.was_theirs("https://x.y/pos")); assert_eq!(g.hash("A b"), g.hash("ab")); assert_ne!(Guard::default().hash("ab"), Guard::default().hash("ab"), "salted"); }
}
