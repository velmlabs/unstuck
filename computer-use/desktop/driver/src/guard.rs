//! Notices when a step of the agent put on the screen what the person had copied. Hashes of their text stay in the memory of this driver. What plan6 stores for the next one says only where such a text is: the app, the page and the text box, and how many letters from where. Of what the text says it only tells whether it has a digit.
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
/// A text that is shorter, such as a year or a PIN, is on other pages too, so once they were asked about it, it is hidden only in the box and on the page where it came up.
const BRIEF: usize = 8;
/// How long after its step a text may come up, while other steps follow.
const LATE: Duration = Duration::from_secs(10);
/// So long something stays hidden that nobody has seen to be gone, in seconds.
const KEPT: u64 = 30 * 86_400;

/// What was copied: the hash of all, and of each run of letters.
struct Mark { long: usize, run: usize, whole: u64, runs: HashSet<u64>, /** Its beginnings, which is what a box for short texts keeps. */ starts: HashSet<u64>, /** Runs of `SHORT`, to know single lines of it. */ bits: HashSet<u64>, /** With its signs, and so for its beginnings, because a box can take only a part. */ exact: u64, cuts: HashSet<u64>, /** Without any punctuation, which apps change: how long, the hash, and those of its beginnings. */ loose: (usize, u64, HashSet<u64>), digits: bool, bare: bool, /** A word such as "Jakarta", which many screens say by themselves. */ common: bool }
impl Mark {
    fn of(&self, t: &str) -> Vec<char> { of(t, self.bare) }
    fn brief(&self) -> bool { self.plain() && self.long < BRIEF }
    /// It counts wherever it comes up, not only in a text box that took exactly it.
    fn plain(&self) -> bool { !self.common && (self.long >= SHORT || self.long >= 4 && self.digits) }
}
/// One or two short words, written as words are. Codes and passwords mostly have digits, signs or capitals in the middle.
fn common(t: &str) -> bool {
    let l: Vec<&str> = t.trim().split([' ', '-']).collect(); letters(t).len() < LINE && l.len() <= 2 && l.iter().all(|w| { let mut c = w.chars().filter(|c| !matches!(c, '\'' | '’')); c.next().is_some_and(|c| c.is_lowercase() || c.is_uppercase()) && c.all(char::is_lowercase) })
}
/// Letters in something that the screen says: from where, how many, and how many follow. None when that is not known.
#[derive(Clone, Copy, PartialEq, Default)]
struct Spot { from: usize, n: usize, rest: usize }
impl Spot { fn all(&self) -> usize { self.from + self.n + self.rest } }
/// A text box that holds it.
#[derive(Clone, PartialEq)]
struct Holds { /** The hash of what it held before, if that is known. It could be a secret too, so only how many letters it was is stored. */ was: Option<u64>, had: usize, /** The hash of what it held with it. */ with: u64, spot: Spot }
/// Something of theirs that a step brought up and that may still be there.
struct Seen { id: u64, /** They were asked about it and want it hidden. */ asked: bool, /** None: a driver before this one hid it, and this one does not know yet what it says. */ mark: Option<Rc<Mark>>, long: usize, bare: bool, /** It has a digit, and every place holds all of it. */ digits: bool, /** What the system calls the copy that it came from. */ copy: Option<u64>, /** What stands where it was, which may be it: the box, or 0 outside of boxes, and the hash of what that held. */ guess: Vec<(u64, Rc<Mark>, u64)>, /** Its boxes that were empty on another page: what is typed there is not it. */ blank: HashMap<u64, HashSet<u64>>, keys: HashMap<u64, Holds>, /** Where it is outside of text boxes. */ loose: Vec<Spot>, app: u64, /** What else the screen said then, to know it again, and what of that may be stored. */ place: Vec<u64>, said: Vec<u64>, /** The page as it was when it was seen there last, which may have scrolled, and its title. */ last: Vec<u64>, title: u64, at: u64, /** From a driver before this one. Then it counts only in its own app: what other apps say may be the person's. */ old: bool }
impl Seen { fn sure(&self) -> bool { self.mark.as_ref().map_or(self.digits, |m| m.digits && self.loose.iter().chain(self.keys.values().map(|h| &h.spot)).all(|p| p.n >= m.long)) } }
/// A step that could bring it up, and what the screen said before.
struct Watch { id: u64, mark: Rc<Mark>, copy: Option<u64>, app: u64, since: Instant, at: u64, /** The text could be seen already. */ says: bool, had: HashMap<u64, i32>, runs: HashMap<u64, i32>, lines: HashSet<u64>, boxes: Vec<Held>, said: Vec<u64>, /** How many texts that could be it were there, and must not be stored. */ like: usize, /** Somebody looked when the time was over. */ over: bool, /** By then another app was in front, so it is looked for when its own is back. */ away: bool, place: Vec<u64>, title: u64 }
/// A text box before a step: which, the hash of what it held, and its letters.
struct Held { key: u64, hash: u64, text: Vec<char>, /** Theirs was in it already. */ has: bool }
/// The last step of a driver before this one, which may have brought something up after its end. `boxes`: which, how many letters it held, and 1 if theirs was among them, or the hash of them if an older plan6 stored that.
struct Left { id: u64, asked: bool, app: u64, at: u64, mark: Option<Rc<Mark>>, copy: Option<u64>, long: usize, bare: bool, digits: bool, said: Vec<u64>, like: usize, boxes: Vec<[u64; 3]>, /** Somebody looked when the time was over, but at another page. */ away: bool }
/// How many letters there were is not known.
const MANY: u64 = u64::MAX;
/// The secret of the hashes.
struct Key(u64, u64);
impl Default for Key { fn default() -> Key { let r = RandomState::new(); Key(r.hash_one(1), r.hash_one(2)) } }
fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }
/// Numbers as one text.
pub fn hex(l: impl IntoIterator<Item = u64>) -> Value { json!(l.into_iter().map(|n| format!("{n:016x}")).collect::<String>()) }
pub fn unhex(v: &Value) -> Option<Vec<u64>> { let t = v.as_str()?.as_bytes(); if t.len() % 16 != 0 { return None; } t.chunks(16).map(|c| u64::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect() }
fn one(v: &Value) -> Option<u64> { match unhex(v)?[..] { [n] => Some(n), _ => None } }
fn groups<const N: usize>(v: &Value) -> Option<Vec<[u64; N]>> { let l = unhex(v)?; if l.len() % N != 0 { return None; } l.chunks(N).map(|c| c.try_into().ok()).collect() }
fn count(l: impl IntoIterator<Item = u64>) -> HashMap<u64, i32> { let mut m = HashMap::new(); for h in l { *m.entry(h).or_default() += 1; } m }
#[derive(Default)]
pub struct Guard { /** What the last look hid only by a guess and nobody was asked about yet: which places those are, and the elements. */ pub doubt: (Vec<u64>, HashSet<usize>), /** The texts that they let the agent see, for each such place. */ freed: HashMap<u64, HashSet<u64>>, /** The goal is their own. Nobody else gets to see those texts. */ pub own: bool, salt: Key, ids: RandomState, made: u64, /** Something changed that the next driver has to know. */ pub news: bool, /** Steps before this goal. What they bring up is hidden, but is not this goal's doing. */ late: Vec<Watch>, /** The same of the driver before. */ left: Vec<Left>, /** The app that was in front last. */ here: u64, /** What they copied last, and the number of that copy. */ theirs: Option<(Option<u64>, Option<Rc<Mark>>)>, /** What the system calls that copy, also for the next driver. It says nothing about the text. */ copy: Option<u64>, /** Those that are as long as something a driver before this one hid, so they may be it. */ alike: Vec<Rc<Mark>>, /** Every text of theirs so far, and how long it is. */ past: HashMap<u64, usize>, /** Those that came up once, so that they were asked. */ met: HashSet<u64>, /** What the agent typed itself. */ wrote: Vec<Vec<char>>, /** The last step, and what must not come up now. */ watch: Option<Watch>, seen: Vec<Seen>, /** They said yes to this one. */ lent: Option<u64>, yes: Option<Rc<Mark>>, /** A step brought it up, and nobody has dealt with that yet. */ pub came: bool }

/// Only letters and digits, so that another way of writing it makes no difference.
fn letters(t: &str) -> Vec<char> { t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect() }
/// For what has no letters, such as an emoji.
fn signs(t: &str) -> Vec<char> { t.chars().filter(|c| !c.is_whitespace()).collect() }
fn digits(t: &str) -> bool { t.chars().any(char::is_numeric) }
/// So many letters could be all of it, with others around it. Ordinary words are not it when it has a digit; when it has none, only the length tells.
fn fits(long: usize, digit: bool, bare: bool, t: &str) -> bool { let n = size(t, bare); if digit { n >= long && digits(t) } else { n == long } }
fn of(t: &str, bare: bool) -> Vec<char> { if bare { signs(t) } else { letters(t) } }
fn size(t: &str, bare: bool) -> usize { of(t, bare).len() }
/// These letters of it, with all signs between them.
fn part(t: &str, bare: bool, s: &Spot) -> String { let mut k = 0; t.chars().filter(|c| { let n = size(c.encode_utf8(&mut [0; 4]), bare); let a = k; k += n; if n > 0 { a >= s.from && a < s.from + s.n } else { a > s.from && a < s.from + s.n } }).collect() }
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
        let mut any = !place.is_empty(); boxes.all(|b| { any = true; there.contains(&b) }) && any && place.iter().filter(|h| now.contains(h)).count() * 10 >= place.len() * 9
    }
    /// The last step in each app is enough: the screen before it was looked at.
    fn later(&mut self, w: Watch) { self.late.retain(|o| (o.app, o.mark.whole) != (w.app, w.mark.whole)); self.late.push(w); }
    pub fn hash(&self, t: &str) -> u64 { let l = letters(t); self.h(if l.is_empty() { signs(t) } else { l }) }
    /// Whether what they copied has to be read again.
    pub fn unknown(&self, number: Option<u64>) -> bool { number.is_none() || self.theirs.as_ref().is_none_or(|t| t.0 != number) }
    /// What is in the clipboard and not from the agent. None: nothing, or it cannot be read, which then nobody can paste either.
    pub fn theirs(&mut self, number: Option<u64>, text: Option<&str>) {
        self.copy = None; self.theirs = Some((number, text.and_then(|t| self.mark(t)))); if let Some(m) = self.theirs.as_ref().and_then(|t| t.1.as_ref()) { self.past.insert(m.whole, m.long); if self.blind().any(|b| b == (m.long, m.bare)) && !self.alike.iter().any(|a| a.whole == m.whole) { self.alike.push(m.clone()); } }
    }
    /// What the system calls that copy. When a driver before this one saw the same copy, then this is the text, and nothing has to be guessed.
    pub fn named(&mut self, copy: Option<u64>) {
        self.copy = copy; let (Some(_), Some(m)) = (copy, self.theirs.as_ref().and_then(|t| t.1.clone())) else { return }; let is = |c: Option<u64>, long: usize, bare: bool| c == copy && (long, bare) == (m.long, m.bare);
        for s in self.seen.iter_mut().filter(|s| s.mark.is_none() && is(s.copy, s.long, s.bare)) { s.mark = Some(m.clone()); self.met.insert(m.whole); } for l in self.left.iter_mut().filter(|l| is(l.copy, l.long, l.bare)) { l.mark = Some(m.clone()); }
    }
    /// How long the texts are that a driver before this one hid or waited for, while this one does not know them.
    fn blind(&self) -> impl Iterator<Item = (usize, bool)> + '_ { self.seen.iter().filter(|s| s.mark.is_none()).map(|s| (s.long, s.bare)).chain(self.left.iter().map(|l| (l.long, l.bare))) }
    /// Then the clipboard has to be read before the first look: it may still hold one of them.
    pub fn asks(&self) -> bool { self.blind().next().is_some() }
    fn mark(&self, t: &str) -> Option<Rc<Mark>> {
        let s = strict(&t.chars().collect::<Vec<_>>()); let mut l = letters(t); let bare = l.is_empty(); if bare { l = signs(t); } let run = if l.len() < SHORT { l.len() } else { (l.len() * 6 / 10).clamp(SHORT, RUN) };
        (!l.is_empty()).then(|| Rc::new(Mark { long: l.len(), run, whole: self.h(&l), runs: l.windows(run).map(|w| self.h(w)).collect(), starts: (4..=l.len().min(RUN)).map(|n| self.h(&l[..n])).collect(), bits: l.windows(SHORT).map(|w| self.h(w)).collect(), exact: self.h(&s), cuts: (1..=s.len().min(300)).map(|n| self.h(&s[..n])).collect(), loose: { let l = loose(&t.chars().collect::<Vec<_>>()); (l.len(), self.h(&l), self.starts(&l)) }, digits: l.iter().any(|c| c.is_numeric()), bare, common: common(t) }))
    }
    /// The same text as something of theirs since this began.
    pub fn was_theirs(&self, t: &str) -> bool { self.past.contains_key(&self.hash(t)) }
    /// The agent knows this text already.
    pub fn wrote(&mut self, t: &str) { if self.wrote.len() == 50 { self.wrote.remove(0); } self.wrote.push(letters(t)); }
    /// They allowed what they copied last to be used.
    pub fn lend(&mut self) { self.yes = self.theirs.as_ref().and_then(|t| t.1.clone()); self.lent = self.yes.as_ref().map(|m| m.whole); self.watch = None; self.came = false; self.news = true; let l = self.lent; self.alike.retain(|m| Some(m.whole) != l); self.seen.retain(|s| l.is_none() || s.mark.as_ref().map(|m| m.whole) != l); self.late.retain(|w| Some(w.mark.whole) != l); self.left.retain(|w| l.is_none() || w.mark.as_ref().map(|m| m.whole) != l); }
    /// A new goal. What was already found stays hidden, and so does what the last step still brings up.
    pub fn over(&mut self) { if let Some(w) = self.watch.take().filter(|w| !w.over) { self.later(w); } self.news = true; self.came = false; self.lent = None; self.yes = None; self.wrote.clear(); }
    /// Before a step: from now on it must not come up.
    pub fn before(&mut self, now: Vec<Piece>, app: &str) {
        let m = self.theirs.as_ref().and_then(|t| t.1.clone()).filter(|m| self.lent != Some(m.whole) && !self.wrote.iter().any(|w| w.len() >= m.long && w.windows(m.long).any(|w| self.h(w) == m.whole)));
        // What the step before brings up late is still not for the agent, also in the app that it was in.
        let here = self.t(app); if let Some(w) = self.watch.take().filter(|w| !w.over && (w.app != here || m.as_ref().is_none_or(|m| m.whole != w.mark.whole))) { self.later(w); }
        let id = self.id(); self.watch = m.map(|m| self.watching(id, m, &now, app)); self.news = true;
    }
    fn watching(&self, id: u64, m: Rc<Mark>, now: &[Piece], app: &str) -> Watch {
        let (said, like) = self.said(&m, now, &HashSet::new()); let words = !m.plain() && !m.digits && !m.bare; let boxes = now.iter().filter(|p| p.edit).map(|p| { let l = m.of(&p.text); Held { key: self.t(&p.key), hash: self.h(&l), has: l.windows(m.long).any(|w| self.h(w) == m.whole), text: l } }).collect();
        Watch { id, copy: self.copy, app: self.t(app), since: Instant::now(), at: self::now(), says: words && now.iter().any(|p| self.says(&m, p)), had: count(now.iter().map(|p| self.piece(p))), runs: if m.plain() { count(self.runs(&m, &now.iter().collect::<Vec<_>>()).into_iter().map(|r| r.0)) } else { HashMap::new() },
            lines: now.iter().map(|p| m.of(&p.text)).filter(|l| l.len() >= LINE).map(|l| self.h(l)).collect(), boxes, place: self.place(now, &HashSet::new()), title: self.title(now, &HashSet::new()), said, like, over: false, away: false, mark: m }
    }
    /// Before a step that brings up nothing itself. What the one before did can still come.
    pub fn other(&mut self) { if self.watch.as_ref().is_some_and(|w| w.over) { self.watch = None; } }
    /// How long until somebody has to look whether a step brought it up late. None when nothing is open.
    pub fn due(&self) -> Option<Duration> { self.watch.iter().chain(&self.late).filter(|w| !w.over && !w.away).map(|w| (LATE + Duration::from_millis(100)).saturating_sub(w.since.elapsed())).chain(self.left.iter().filter(|l| l.app == self.here && !l.away).map(|l| Duration::from_secs((l.at + LATE.as_secs() + 1).saturating_sub(self::now()).min(LATE.as_secs() + 1)))).min() }
    /// What of this screen may be stored, to know it again: its boxes, and what has no digits and nothing of theirs. And how many of the other texts could be this one.
    fn said(&self, m: &Mark, now: &[Piece], hit: &HashSet<usize>) -> (Vec<u64>, usize) {
        let mut no: HashSet<usize> = hit.clone(); if m.plain() { no.extend(self.runs(m, &now.iter().collect::<Vec<_>>()).into_iter().flat_map(|r| r.1)); } let (mut v, mut like) = (vec![], 0);
        for p in now { if p.edit { v.push(self.t(&format!("box {}", p.key))); } else if !p.text.is_empty() { let l = m.of(&p.text); if !no.contains(&p.of) && self.clean(m, &l) && self.clean(m, &letters(&p.text)) { v.push(self.t(&format!("0{}", p.text))); } else if !hit.contains(&p.of) && fits(m.long, m.digits, m.bare, &p.text) { like += 1; } } } v.sort(); v.dedup(); (v, like)
    }
    /// Its hash says nothing about something that was copied. A number could be tried out, and in a long text it would take too long to find out.
    fn clean(&self, m: &Mark, l: &[char]) -> bool {
        l.len() <= 2000 && !l.iter().any(|c| c.is_numeric()) && !(l.len() >= 4 && m.starts.contains(&self.h(l))) && !(l.len() >= SHORT && l.windows(SHORT).any(|w| m.bits.contains(&self.h(w)))) && !self.past.iter().any(|(h, n)| if *n < 4 { l.len() == *n && self.h(l) == *h } else { *n <= l.len() && l.windows(*n).any(|w| self.h(w) == *h) })
    }
    /// All that the next driver has to know: where something is, and of what it says only whether it has a digit.
    pub fn save(&mut self) -> Value {
        self.news = false; let e = |id: u64, app: u64, at: u64, long: usize, bare: bool, digits: bool, copy: Option<u64>, place: &[u64]| json!({"id": hex([id]), "app": hex([app]), "at": at, "long": long, "bare": bare, "digits": digits, "copy": hex(copy), "place": hex(place.iter().copied())}); let spot = |s: &Spot| [s.from as u64, s.n as u64, s.rest as u64];
        let mut list: Vec<Value> = self.seen.iter().map(|s| { let mut v = e(s.id, s.app, s.at, s.long, s.bare, s.sure(), s.copy, &s.said); let mut k: Vec<_> = s.keys.iter().collect(); k.sort_by_key(|k| k.0); v["keys"] = hex(k.into_iter().flat_map(|(k, h)| { let [a, b, c] = spot(&h.spot); [*k, a, b, c, h.had as u64] })); v["loose"] = hex(s.loose.iter().flat_map(spot)); v["asked"] = json!(s.asked); v }).collect();
        list.extend(self.watch.iter().filter(|w| !w.over).chain(&self.late).map(|w| { let mut v = e(w.id, w.app, w.at, w.mark.long, w.mark.bare, w.mark.digits, w.copy, &w.said); v["late"] = json!({"like": w.like, "boxes": hex(w.boxes.iter().flat_map(|b| [b.key, b.text.len() as u64, b.has as u64]))}); v }));
        list.extend(self.left.iter().map(|l| { let mut v = e(l.id, l.app, l.at, l.long, l.bare, l.digits, l.copy, &l.said); v["late"] = json!({"like": l.like, "boxes": hex(l.boxes.iter().flat_map(|b| [b[0], b[1], (b[1] != MANY && b[2] == 1) as u64]))}); v["asked"] = json!(l.asked); v })); json!({"list": list})
    }
    /// What the driver before this one knew. None when it cannot be read.
    pub fn load(&mut self, key: &str, v: &Value) -> Option<()> {
        let [a, b] = unhex(&json!(key))?[..] else { return None }; *self = Guard { salt: Key(a, b), news: true, ..Default::default() }; if v.is_null() { return Some(()); }
        for e in v["list"].as_array()? {
            let (id, app, at, place) = (one(&e["id"])?, one(&e["app"])?, e["at"].as_u64()?, unhex(&e["place"])?); let (long, bare) = (e["long"].as_u64().filter(|n| *n > 0)? as usize, e["bare"].as_bool()?); let spot = |s: &[u64]| -> Option<Spot> { if s.iter().any(|n| *n > u32::MAX as u64) { return None; } Some(Spot { from: s[0] as usize, n: s[1] as usize, rest: s[2] as usize }) }; let gone = now().saturating_sub(at) > KEPT; let asked = e["asked"] == true; let (digits, copy) = (e["digits"].as_bool()?, unhex(&e["copy"])?.first().copied());
            if e["late"].is_null() { let keys = groups::<5>(&e["keys"])?.iter().map(|k| Some((k[0], Holds { was: None, had: usize::try_from(k[4]).ok()?, with: 0, spot: spot(&k[1..4])? }))).collect::<Option<_>>()?; let loose = groups::<3>(&e["loose"])?.iter().map(|s| spot(s)).collect::<Option<_>>()?; if !gone { self.seen.push(Seen { id, asked, mark: None, long, bare, digits, copy, guess: vec![], blank: HashMap::new(), keys, loose, app, said: place.clone(), last: vec![], title: 0, place, at, old: true }); } }
            else { let l = Left { id, asked, app, at, mark: None, copy, long, bare, digits, said: place, like: e["late"]["like"].as_u64()? as usize, boxes: groups(&e["late"]["boxes"])?, away: false }; if !gone { self.left.push(l); } }
        }
        Some(())
    }
    /// The step was taken back, and all that still holds it did so before. That was no secret then.
    pub fn undone(&mut self) { self.seen.pop(); self.news = true; }
    /// Where what was found last was put into these text boxes: for each the place and the length. None when anything else changed there too, which is a person's.
    pub fn put(&self, old: &[Vec<char>], now: &[Vec<char>]) -> Option<Vec<(usize, usize)>> {
        let m = self.seen.last()?.mark.as_ref()?; let is = |t: &[char]| { let l = strict(t); !l.is_empty() && { let h = self.h(&l); h == m.exact || l.len() <= 300 && m.cuts.contains(&h) } }; let (mut out, mut all, mut each) = (vec![], vec![], true);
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
    pub fn open(&self) -> bool { self.watch.is_some() || self.late.iter().any(|w| w.app == self.here) }
    /// A person uses the app in front through us, and what they put in is not hidden.
    pub fn free(&mut self) { if !self.open() { return; } self.watch = None; let here = self.here; self.late.retain(|w| w.app != here); self.news = true; }
    /// To say which texts they saw.
    pub fn keys<'a>(&self, l: impl IntoIterator<Item = &'a str>) -> Vec<u64> { l.into_iter().map(|t| self.t(t)).collect() }
    /// They were asked about these places. After a yes exactly the texts that they saw are no longer hidden there. That is not stored, because one of them can be what they copied. After a no all stays as it is and nobody asks again.
    pub fn settle(&mut self, ids: &[u64], yes: bool, texts: &[u64]) { self.doubt = Default::default(); if yes { self.own = true; for i in ids { self.freed.entry(*i).or_default().extend(texts); } return; } self.news = true; for s in self.seen.iter_mut().filter(|s| ids.contains(&s.id)) { s.asked = true; } for l in self.left.iter_mut().filter(|l| ids.contains(&l.id)) { l.asked = true; } }
    /// What of this is still hidden when a guess is all there is: not an element of which they saw every text and said yes, and not such a box when it now holds just what the agent wrote itself.
    fn still(&mut self, id: u64, hit: &HashSet<usize>, now: &[Piece]) -> HashSet<usize> {
        let Some(mut f) = self.own.then(|| self.freed.remove(&id)).flatten() else { return hit.clone() }; let mut out = HashSet::new();
        for p in now.iter().filter(|p| hit.contains(&p.of) && !p.text.is_empty()) {
            let (text, seen, own) = (self.t(&p.text), self.t(&format!("seen {}", p.key)), self.t(&format!("own {} {}", p.key, p.text))); if f.contains(&text) || p.edit && f.contains(&own) { if p.edit { f.insert(seen); } continue; }
            let l = letters(&p.text); if p.edit && f.contains(&seen) && !l.is_empty() && self.wrote.contains(&l) { f.insert(own); } else { out.insert(p.of); }
        }
        self.freed.insert(id, f); out
    }
    /// The elements that hold it now. The second is true when it has just come up.
    pub fn look(&mut self, now: &[Piece], app: &str) -> (HashSet<usize>, bool) {
        let mut new = false; let here = self.t(app); self.here = here;
        if let Some(mut w) = self.watch.take() {
            let hit = self.come(&w, now); let done = w.since.elapsed() >= LATE;
            if !hit.is_empty() { new = true; self.came = true; self.met.insert(w.mark.whole); let (m, a) = (w.mark.whole, w.app); self.late.retain(|w| w.mark.whole != m || w.app != a && w.app != here); let s = self.found(w, &hit, now); self.seen.push(s); }
            else if done && w.app != here { self.news = true; self.later(w); } else { self.news |= done && !w.over; w.over |= done; self.watch = Some(w); }
        }
        for mut w in std::mem::take(&mut self.late) {
            let done = w.since.elapsed() >= LATE; if w.app != here && done { w.away = true; self.late.push(w); continue; }
            let hit = self.come(&w, now); if !hit.is_empty() { self.news = true; let s = self.found(w, &hit, now); self.seen.insert(0, s); } else if done && self.same(&w.place, w.boxes.iter().map(|b| b.key), now) { self.news = true; } else { w.away |= done; self.late.push(w); }
        }
        let (mut out, mut sure) = (HashSet::new(), HashSet::<usize>::new()); let mut doubt: (Vec<u64>, HashSet<usize>) = Default::default(); let mut guess = |id: u64, asked: bool, hit: &HashSet<usize>| if !asked && !hit.is_empty() { if !doubt.0.contains(&id) { doubt.0.push(id); } doubt.1.extend(hit); }; for mut l in std::mem::take(&mut self.left) {
            if l.app != here { self.left.push(l); continue; } let hit = self.after(&l, now); let page = self.same(&l.said, l.boxes.iter().map(|b| b[0]), now); let copy = self.copied(l.long, l.bare, &l.said, &[], now); let mut all: HashSet<usize> = hit.union(&copy).copied().collect(); if l.mark.is_none() { all = self.still(l.id, &all, now); guess(l.id, l.asked, &all); } out.extend(all);
            if page && !hit.is_empty() { self.news = true; let s = self.arrived(l, &hit, now); self.seen.insert(0, s); } else { let done = self::now().saturating_sub(l.at) > LATE.as_secs(); if done && hit.is_empty() && copy.is_empty() && (page || self.within(&l, now)) { self.news = true; } else { l.away |= done; self.left.push(l); } }
        }
        // It is gone only when the box where it was no longer has it. Elsewhere it may just be out of sight.
        let mut seen = std::mem::take(&mut self.seen); let had = seen.len(); let mut again = false; let t = self::now();
        seen.retain_mut(|s| {
            if s.old && s.app != here { return true; } if s.mark.is_none() { self.learn(s, now); } let hit = match s.mark.clone() { Some(m) => { let hit = self.there(s, &m, now); if s.app == here && !hit.is_empty() { again |= self.moved(s, &m, &hit, now); } hit } None => self.unread(s, now) }; if s.mark.is_some() { sure.extend(&hit); out.extend(&hit); } else { let l = self.still(s.id, &hit, now); guess(s.id, s.asked, &l); out.extend(l); }
            if !hit.is_empty() && t.saturating_sub(s.at) > 86_400 && self.sees(s, now) { s.at = t; again = true; } let keep = !hit.is_empty() || s.app != here || s.keys.is_empty() || !self.same(&s.place, s.keys.keys().copied(), now); keep
        });
        self.news |= new || again || seen.len() != had; self.seen = seen; doubt.1.retain(|k| !sure.contains(k)); if doubt.1.is_empty() { doubt.0.clear(); } self.doubt = doubt; (out, new)
    }
    fn found(&self, w: Watch, hit: &HashSet<usize>, now: &[Piece]) -> Seen {
        let mut s = Seen { id: w.id, asked: false, long: w.mark.long, bare: w.mark.bare, digits: false, copy: w.copy, guess: vec![], blank: HashMap::new(), keys: HashMap::new(), loose: vec![], place: vec![], said: vec![], last: vec![], title: 0, app: self.here, at: self::now(), old: false, mark: None };
        for p in now.iter().filter(|p| p.edit && hit.contains(&p.of)) { let k = self.t(&p.key); let old = w.boxes.iter().find(|b| b.key == k).map_or(&[][..], |b| &b.text); s.keys.insert(k, Holds { was: Some(self.h(old)), had: old.len(), with: 0, spot: self.spot(&w.mark, Some(old), &w.mark.of(&p.text)) }); }
        self.moved(&mut s, &w.mark, hit, now); s.mark = Some(w.mark); s
    }
    /// Notes where it is now. True when that is somewhere else than before.
    fn moved(&self, s: &mut Seen, m: &Mark, hit: &HashSet<usize>, now: &[Piece]) -> bool {
        let (mut keys, mut loose) = (s.keys.clone(), vec![]); for p in now.iter().filter(|p| hit.contains(&p.of) && !p.text.is_empty()) {
            let l = m.of(&p.text); if !p.edit { if m.plain() && (self.line(m, p) || l.windows(m.run).any(|w| m.runs.contains(&self.h(w)))) { loose.push(self.spot(m, None, &l)); } continue; }
            let (k, with) = (self.t(&p.key), self.h(&l)); if keys.get(&k).is_none_or(|h| h.with != with) { let h = keys.entry(k).or_insert(Holds { was: None, had: 0, with, spot: Spot::default() }); let new = self.spot(m, None, &l); if h.with != 0 || h.spot.n == 0 || h.spot.all() != l.len() { h.spot = new; } h.with = with; }
        }
        // A box can be on every page. Then the page stays the one where it came up.
        if m.brief() && !s.place.is_empty() && !self.on(&[&s.place, &s.last], s.title, now) { let new = keys != s.keys; s.keys = keys; return new; }
        s.last = self.place(now, hit); if loose.is_empty() && keys.is_empty() { loose.push(Spot::default()); } let there: HashSet<u64> = now.iter().filter(|p| p.edit).map(|p| self.t(&p.key)).collect(); if !keys.keys().all(|k| there.contains(k)) { let new = keys != s.keys; s.keys = keys; return new; }
        let (said, _) = self.said(m, now, hit); let new = (&keys, &loose, &said) != (&s.keys, &s.loose, &s.said); (s.keys, s.loose, s.said, s.place) = (keys, loose, said, s.last.clone()); s.title = self.title(now, hit); new
    }
    /// Where all of it is in these letters, or else as much of it as there is.
    fn spot(&self, m: &Mark, old: Option<&[char]>, l: &[char]) -> Spot {
        let at = |a: usize, b: usize| Spot { from: a, n: b - a, rest: l.len() - b }; if m.long <= 300 { if let Some(k) = l.windows(m.long).position(|w| self.h(w) == m.whole) { return at(k, k + m.long); } }
        if let Some((a, b)) = old.map(|o| differ(o, l)).filter(|(a, b)| a < b) { return at(a, b); } let run: Vec<usize> = if m.run > 0 { l.windows(m.run).enumerate().filter(|(_, w)| m.runs.contains(&self.h(w))).map(|(k, _)| k).collect() } else { vec![] };
        match (run.first(), run.last()) { (Some(a), Some(b)) => at(*a, if l.get(*a..a + m.long).is_some_and(|w| self.h(w) == m.whole) { a + m.long } else { b + m.run }), _ => at(0, l.len()) }
    }
    /// On the page as it was then: what stands where it was may be it. That can be wrong, so it hides more and never less.
    fn learn(&self, s: &mut Seen, now: &[Piece]) {
        let page: HashSet<u64> = self.place(now, &HashSet::new()).into_iter().collect(); for k in now.iter().filter(|p| p.edit && size(&p.text, s.bare) == 0).map(|p| self.t(&p.key)).filter(|k| s.keys.contains_key(k)) { s.blank.insert(k, page.clone()); }
        if s.place.is_empty() || !s.place.iter().all(|h| page.contains(h)) { return; } let get = |p: &Piece, l: &Spot| (l.n == s.long && size(&p.text, s.bare) == l.all() && (!s.digits || digits(&p.text))).then(|| part(&p.text, s.bare, l)); let mut l = vec![];
        for p in now.iter().filter(|p| p.edit) { let k = self.t(&p.key); if s.guess.iter().any(|g| g.0 == k) { continue; } if let Some(t) = s.keys.get(&k).and_then(|h| get(p, &h.spot)) { l.push((k, t, self.h(of(&p.text, s.bare)))); } }
        for p in now.iter().filter(|p| self.fresh(&s.place, p)) { if let Some(t) = s.loose.iter().find_map(|o| get(p, o)) { l.push((0, t, 0)); } }
        for (k, t, with) in l { if let Some(m) = self.mark(&t).filter(|m| s.guess.len() < 20 && !s.guess.iter().any(|g| g.0 == k && g.1.whole == m.whole)) { s.guess.push((k, m, with)); } }
    }
    /// It is still there, and that is not only guessed from its length.
    fn sees(&self, s: &Seen, now: &[Piece]) -> bool { s.mark.is_some() || self.same(&s.place, s.keys.keys().copied(), now) && now.iter().any(|p| p.edit && s.keys.get(&self.t(&p.key)).is_some_and(|h| h.spot.n > 0 && h.spot.all() == size(&p.text, s.bare))) }
    /// A text outside of the boxes that this page did not have.
    fn fresh(&self, place: &[u64], p: &Piece) -> bool { !p.edit && !p.text.is_empty() && !place.contains(&self.t(&format!("0{}", p.text))) }
    /// Where a text is that may be it: it was in the clipboard since the restart and is as long, or it stands where it was. Wrong is no harm.
    fn copied(&self, long: usize, bare: bool, place: &[u64], guess: &[(u64, Rc<Mark>, u64)], now: &[Piece]) -> HashSet<usize> {
        let mut out = HashSet::new(); for m in self.alike.iter().filter(|m| m.long == long && m.bare == bare).chain(guess.iter().map(|g| &g.1)).filter(|m| Some(m.whole) != self.lent && m.plain() && (place.is_empty() || !m.brief() || self.close(long, place, now))) { out.extend(self.runs(m, &now.iter().collect::<Vec<_>>()).into_iter().flat_map(|r| r.1)); out.extend(now.iter().filter(|p| self.line(m, p)).map(|p| p.of)); } out
    }
    /// They said yes to a text, and what else is there is too short to be the other one.
    fn allowed(&self, long: usize, bare: bool, p: &Piece) -> bool { self.yes.as_ref().is_some_and(|m| { let l = m.of(&p.text); m.bare == bare && l.len() < m.long + long && l.windows(m.long).any(|w| self.h(w) == m.whole) }) }
    /// Whether this box may still hold it. Not when it holds as much as before and that cannot be it, nor what was typed on a page where it was empty, nor when it was seen to change into something without it.
    fn holds(&self, s: &Seen, h: &Holds, p: &Piece, page: &HashSet<u64>) -> bool {
        let (k, l) = (self.t(&p.key), of(&p.text, s.bare)); let n = l.len(); let could = !s.digits || digits(&p.text); if n == 0 || n == h.had && (n < s.long || !could) { return false; }
        if s.blank.get(&k).is_some_and(|b| b.iter().filter(|x| page.contains(x)).count() * 10 >= b.len() * 9 && s.place.iter().all(|x| !page.contains(x) || b.contains(x))) { return false; }
        s.guess.iter().find(|g| g.0 == k).is_none_or(|(_, m, with)| self.h(&l) == *with || l.windows(m.long).any(|w| self.h(w) == m.whole) || s.digits && could && n >= s.long)
    }
    /// What is hidden while nobody knows what it says: each box where it was, or that has another name now. If it was outside of boxes too: what could be it by its length and by whether it has a digit, on a page that is half the same also with other words around it.
    fn unread(&self, s: &Seen, now: &[Piece]) -> HashSet<usize> {
        let page: HashSet<u64> = self.place(now, &HashSet::new()).into_iter().collect(); let there: HashSet<u64> = now.iter().filter(|p| p.edit).map(|p| self.t(&p.key)).collect(); let near = self.close(s.long, &s.place, now); let renamed = near && s.keys.keys().any(|k| !there.contains(k));
        let mut out: HashSet<usize> = now.iter().filter(|p| p.edit).filter(|p| match s.keys.get(&self.t(&p.key)) { Some(h) => self.holds(s, h, p, &page), None => renamed && !s.place.contains(&self.t(&format!("box {}", p.key))) && size(&p.text, s.bare) >= s.long && (!s.digits || digits(&p.text)) }).map(|p| p.of).collect();
        let new = || now.iter().filter(|p| self.fresh(&s.place, p)); let wide = s.long >= BRIEF || s.place.is_empty();
        if s.loose.is_empty() {} else if s.digits { out.extend(new().filter(|p| fits(s.long, true, s.bare, &p.text) && (near || wide && size(&p.text, s.bare) == s.long)).map(|p| p.of)); } else {
            // It may be cut or in lines, and no digit tells it from other words.
            if self.same(&s.place, s.keys.keys().copied(), now) { out.extend(new().map(|p| p.of)); } let few = s.loose.iter().map(|l| if l.n > 0 { l.n } else { SHORT.min(s.long) }).min().unwrap_or(0);
            out.extend(new().filter(|p| { let n = size(&p.text, s.bare); near && n >= few || wide && n > 0 && (n == s.long || s.loose.iter().any(|l| l.all() == n)) }).map(|p| p.of));
        }
        out.retain(|k| !now.iter().any(|p| p.of == *k && self.allowed(s.long, s.bare, p))); out.extend(self.copied(s.long, s.bare, &s.place, &s.guess, now)); out
    }
    /// What may have come up after the end of the driver before this one: a box that changed since, a new one with as many letters, or such a text elsewhere on that page.
    fn after(&self, l: &Left, now: &[Piece]) -> HashSet<usize> {
        let some = l.long >= SHORT || l.digits && l.long >= 4; let could = |p: &Piece| !l.digits || digits(&p.text); let mut mine = HashSet::new(); // boxes that held it before
        let mut nth: HashMap<u64, usize> = HashMap::new(); let mut out: HashSet<usize> = now.iter().filter(|p| p.edit).filter(|p| { let key = self.t(&p.key); let k = nth.entry(key).or_default(); let b = l.boxes.iter().filter(|b| b[0] == key).nth(*k); *k += 1; let n = size(&p.text, l.bare); if b.is_some_and(|b| b[1] == n as u64 && b[2] == 1) { mine.insert(p.of); return false; }
            n > 0 && match b { None => n == l.long && could(p), Some([_, MANY, h]) => *h != self.h(of(&p.text, l.bare)), Some(b) => b[1] != n as u64 || some && n == l.long && could(p) } }).map(|p| p.of).collect();
        if some && self.near(&l.said, now, 2) { let new: Vec<_> = now.iter().filter(|p| self.fresh(&l.said, p) && fits(l.long, l.digits, l.bare, &p.text)).collect(); if new.len() > l.like { out.extend(new.iter().map(|p| p.of)); } }
        if let Some(m) = &l.mark { let of: HashSet<usize> = self.runs(m, &now.iter().filter(|p| !mine.contains(&p.of)).collect::<Vec<_>>()).into_iter().flat_map(|r| r.1).collect(); out.retain(|k| of.contains(k) || now.iter().any(|p| p.of == *k && p.edit && m.of(&p.text).windows(m.long).any(|w| self.h(w) == m.whole))); }
        out.retain(|k| !now.iter().any(|p| p.of == *k && self.allowed(l.long, l.bare, p))); out
    }
    /// At least half of what that page said, or a third and so on.
    fn near(&self, place: &[u64], now: &[Piece], part: usize) -> bool { let page: HashSet<u64> = self.place(now, &HashSet::new()).into_iter().collect(); !place.is_empty() && place.iter().filter(|h| page.contains(h)).count() * part >= place.len() }
    /// At least half of that page. A short text is on other pages too, and a browser has the same buttons on all of them, so with another title it takes three quarters.
    fn close(&self, long: usize, place: &[u64], now: &[Piece]) -> bool {
        let other = long < BRIEF && now.iter().any(|p| p.of == TITLE && self.fresh(place, p)); self.near(place, now, 2) && (!other || { let page: HashSet<u64> = self.place(now, &HashSet::new()).into_iter().collect(); place.iter().filter(|h| page.contains(h)).count() * 4 >= place.len() * 3 })
    }
    /// The words of the window's title, without numbers that count something. 0 when it has none or has their text in it.
    fn title(&self, l: &[Piece], hit: &HashSet<usize>) -> u64 { l.iter().find(|p| p.of == TITLE && !hit.contains(&TITLE)).map_or(0, |p| self.h(letters(&p.text).into_iter().filter(|c| !c.is_numeric()).collect::<Vec<_>>())) }
    /// This page, also scrolled a little, and not another one of the same app.
    fn on(&self, places: &[&[u64]], title: u64, now: &[Piece]) -> bool { let t = self.title(now, &HashSet::new()); let part = if title == 0 || t == 0 { 2 } else if t == title { 4 } else { return false }; places.iter().any(|p| self.near(p, now, part)) }
    /// A part of that page, such as beside a keyboard: it says nothing new, and a box of it can be seen.
    fn within(&self, l: &Left, now: &[Piece]) -> bool {
        let t: Vec<_> = now.iter().filter(|p| !p.edit && !p.text.is_empty() && !p.text.contains(char::is_numeric)).collect(); let there: HashSet<u64> = now.iter().filter(|p| p.edit).map(|p| self.t(&p.key)).collect();
        !t.is_empty() && t.iter().filter(|p| !self.fresh(&l.said, p)).count() * 10 >= t.len() * 9 && l.boxes.iter().any(|b| there.contains(&b[0]))
    }
    fn arrived(&self, l: Left, hit: &HashSet<usize>, now: &[Piece]) -> Seen {
        let mut keys = HashMap::new(); let mut loose = vec![]; let all = Spot { from: 0, n: l.long, rest: 0 }; let theirs = self.theirs.as_ref().and_then(|t| t.1.as_ref()).filter(|m| m.long == l.long);
        for p in now.iter().filter(|p| hit.contains(&p.of)) { if !p.edit { if !p.text.is_empty() { loose.push(if size(&p.text, l.bare) == l.long { all } else { Spot::default() }); } continue; } let k = self.t(&p.key); let n = size(&p.text, l.bare); let empty = l.boxes.iter().find(|b| b[0] == k).is_none_or(|b| b[1] == 0);
            let spot = if empty && n == l.long { all } else { theirs.map(|m| self.spot(m, None, &m.of(&p.text))).filter(|s| s.n == l.long && s.n < n).unwrap_or_default() }; keys.insert(k, Holds { was: None, had: 0, with: 0, spot }); }
        Seen { id: l.id, asked: l.asked, mark: l.mark, long: l.long, bare: l.bare, digits: l.digits, copy: l.copy, guess: vec![], blank: HashMap::new(), keys, loose, app: l.app, place: l.said.clone(), said: l.said, last: vec![], title: 0, at: self::now(), old: true }
    }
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
            let d = old.map_or(&w[..], |o| put(&o.text, &w));
            // What it took the place of can begin or end with the same letters.
            let over = match old { Some(o) if !d.is_empty() && !m.plain() => { let (a, b) = differ(&o.text, &w); (b.saturating_sub(m.long)..=a).find_map(|s| w.get(s..s + m.long).filter(|x| self.h(x) == m.whole)) } _ => None }; let d = over.unwrap_or(d);
            if [d, &w[..]].iter().any(|x| x.len() == m.long && self.h(*x) == m.whole || m.long >= SHORT && !m.common && m.starts.contains(&self.h(*x))) { out.insert(p.of); } all.extend_from_slice(d); boxes.push(p.of);
        }
        if all.len() == m.long && self.h(&all) == m.whole { out.extend(boxes); }
        if m.brief() && self.met.contains(&m.whole) && !now.iter().any(|p| p.edit && out.contains(&p.of)) && !(self.on(&[&was.place], was.title, now) && self.near(&was.place, now, 2)) { out.clear(); }
        if !out.is_empty() || new.iter().any(|p| { let l = m.of(&p.text); l.len() >= LINE && self.line(m, p) && !was.lines.contains(&self.h(&l)) }) { out.extend(new.iter().filter(|p| self.line(m, p)).map(|p| p.of)); } out
    }
    /// A line of it. Fewer letters could be anything.
    fn line(&self, m: &Mark, p: &Piece) -> bool { let l = m.of(&p.text); l.len() >= 2 * SHORT && l.windows(SHORT).all(|w| m.bits.contains(&self.h(w))) }
    /// Where it still is.
    fn there(&self, s: &Seen, m: &Mark, now: &[Piece]) -> HashSet<usize> {
        if m.plain() { let mut o: HashSet<usize> = self.runs(m, &now.iter().collect::<Vec<_>>()).into_iter().flat_map(|r| r.1).collect(); o.extend(now.iter().filter(|p| self.line(m, p) || p.edit && s.keys.contains_key(&self.t(&p.key)) && m.starts.contains(&self.h(m.of(&p.text)))).map(|p| p.of));
            if m.brief() && !o.is_empty() && !self.on(&[&s.place, &s.last], s.title, now) { let own: HashSet<usize> = now.iter().filter(|p| p.edit && s.keys.contains_key(&self.t(&p.key))).map(|p| p.of).collect(); o.retain(|k| own.contains(k)); } return o; }
        now.iter().filter(|p| p.edit && !p.text.is_empty() && s.keys.get(&self.t(&p.key)).is_some_and(|h| { let l = m.of(&p.text); let n = self.h(&l); Some(n) != h.was && (n == h.with || l.windows(m.long).any(|w| self.h(w) == m.whole)) })).map(|p| p.of).collect()
    }
}

/// Lower-case words, as plan6 itself makes them in core/src/rules.rs: "verifyYourIdentity" and "Verify your identity!" are the same.
fn plain(s: &str) -> Vec<String> {
    let mut out = vec![String::new()]; let mut small = false;
    for c in s.chars().filter(|c| !matches!(c, '\'' | '’')) {
        if !c.is_alphanumeric() || (small && c.is_uppercase()) { out.push(String::new()); }
        if c.is_alphanumeric() { out.last_mut().unwrap().extend(c.to_lowercase()); }
        small = c.is_lowercase();
    }
    out.retain(|w| !w.is_empty()); out
}
/// The words that only the owner may deal with or that need their yes, from the settings, and phrases that hold one but are harmless. Hiding a text must not switch these rules off, so it is searched here. None until plan6 has said them; then everything hidden counts.
#[derive(Default)] pub struct Stops(Option<Vec<Vec<String>>>, Vec<Vec<String>>);
impl Stops {
    fn all<T: AsRef<str>>(l: &[T]) -> Vec<Vec<String>> { l.iter().map(|t| plain(t.as_ref())).filter(|w| !w.is_empty()).collect() }
    pub fn new<T: AsRef<str>>(l: &[T]) -> Stops { Stops(Some(Stops::all(l)), vec![]) }
    pub fn but<T: AsRef<str>>(self, harmless: &[T]) -> Stops { Stops(self.0, Stops::all(harmless)) }
    pub fn at(&self, t: &str) -> bool {
        let Some(l) = &self.0 else { return true }; let mut t = plain(t); let find = |t: &[String], p: &[String]| t.windows(p.len()).position(|w| w == p);
        for h in &self.1 { while let Some(i) = find(&t, h) { t.splice(i..i + h.len(), [String::new()]); } } l.iter().any(|p| find(&t, p).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// As plan6 itself looks for them in what is shown.
    #[test] fn the_words_of_a_security_check_are_found() {
        let s = Stops::new(&["verify your identity", "confirm it's you", "captcha", "verifikasi wajah", "подтвердите вход", "身份验证", "İstanbul KODU"]); for t in ["Verify your identity", "please VERIFY your  identity!", "verifyYourIdentity", "verify_your_identity", "Confirm it’s you", "Confirm its you", "Solve this CAPTCHA", "Verifikasi wajah Anda", "ПОДТВЕРДИТЕ вход", "身份验证 now", "x\nverify your\nidentity", "ВХІД: İstanbul kodu"] { assert!(s.at(t), "{t}"); } for t in ["Verify your address", "identity verify your", "captchas", "Confirm it", "", "!?", "身份"] { assert!(!s.at(t), "{t}"); }
        assert!(Stops::default().at("Next"), "nobody said what to look for"); assert!(!Stops::new::<&str>(&[]).at("captcha"), "the owner wants none"); assert!(!Stops::new(&["", "!"]).at("x"));
    }
    /// A phrase that is harmless does not count, but the same word beside it does.
    #[test] fn risky_words_are_found_and_harmless_phrases_are_not() {
        let s = Stops::new(&["post", "delete", "send"]).but(&["post office", "send feedback", ""]); for t in ["Post", "Delete all of my notes", "The post office will post it", "send feedback, then send", "deletePhoto send"] { assert!(s.at(t), "{t}"); } for t in ["Post office", "Send feedback", "a post-office", "posts", ""] { assert!(!s.at(t), "{t}"); }
        assert!(!Stops::new(&["office send"]).but(&["post"]).at("office post send"), "what stood apart is not joined"); assert!(Stops::default().at("x"));
    }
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
    fn restart(mut g: Guard, had: &mut Value) -> Guard { let v = g.save(); assert!(!g.news); *had = v; let mut g = Guard::default(); g.load(KEY, had).unwrap(); g }
    fn long_ago(g: &mut Guard) { for l in &mut g.left { l.at -= 20; } let t = Instant::now().checked_sub(LATE * 2).unwrap(); for w in g.watch.iter_mut().chain(&mut g.late) { w.since = t; } }
    fn hidden(g: &mut Guard, now: &[&str], app: &str) -> Vec<usize> { let mut l: Vec<_> = g.look(&screen(now), app).0.into_iter().collect(); l.sort(); l }
    #[test] fn a_new_driver_hides_what_the_one_before_did() {
        for t in ["hunter2secret", "4711", "ok", "👍", "Jakarta", "Dear Ana, the code for the door is 4711 and the key lies under the blue pot."] {
            let bad = ["Note", &format!(">hi {t}"), "x"]; let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&["Note", ">hi ", "x"]), "a"); assert_eq!(hidden(&mut g, &bad, "a"), [1], "{t}"); g.over(); let mut had = Value::Null;
            for n in 0..3 { g = restart(g, &mut had); g.theirs(Some(2), (n > 0).then_some("something else")); assert_eq!(g.look(&screen(&bad), "a"), (HashSet::from([1]), false), "{t}"); assert!(!g.came); }
            assert_eq!(hidden(&mut g, &["Note", &format!(">hi {t} and more"), "x"], "a"), [1], "{t}: more was added"); assert!(hidden(&mut g, &bad, "b").is_empty(), "{t}: what another app says is theirs");
            assert!(hidden(&mut g, &["List", "x"], "a").is_empty()); assert_eq!(hidden(&mut g, &bad, "a"), [1], "{t}: another page of the app was shown"); assert!(hidden(&mut g, &["Note", ">own words", "x"], "a").is_empty(), "{t}: what the person wrote"); g = restart(g, &mut had); assert_eq!(had["list"], json!([]), "{t}: it was gone"); assert!(hidden(&mut g, &bad, "a").is_empty(), "{t}: so this is somebody else's doing");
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
        for (p, x) in [("/list", json!(1)), ("/list/0/long", json!(0)), ("/list/0/bare", json!(null)), ("/list/0/loose", json!("00")), ("/list/0/keys", json!("0011")), ("/list/0/app", json!("z")), ("/list/0/at", json!("now")), ("/list/1/late/boxes", json!("0011223344556677")), ("/list/1/late/like", json!(null)), ("/list/1/place", json!("x"))] { let mut b = v.clone(); *b.pointer_mut(p).unwrap() = x; assert!(Guard::default().load(KEY, &b).is_none(), "{p}"); }
        let mut old = v.clone(); for e in old["list"].as_array_mut().unwrap() { e["at"] = json!(now() - KEPT - 9); } let mut g = Guard::default(); g.load(KEY, &old).unwrap(); assert!(hidden(&mut g, &[">hunter2secret"], "a").is_empty()); assert_eq!(g.save()["list"], json!([]));
    }
    /// Every number that is stored, for somebody who has the whole folder.
    fn stored(v: &Value) -> HashSet<u64> { let t = v.to_string(); t.split(|c: char| !c.is_ascii_hexdigit()).filter(|w| w.len() >= 16 && w.len() % 16 == 0).flat_map(|w| unhex(&json!(w)).unwrap()).collect() }
    /// Rebuilds a text letter by letter from hashes of its beginnings or of short runs, and a PIN by trying all.
    fn attack(g: &Guard, v: &Value) -> Vec<String> {
        let had = stored(v); let abc: Vec<char> = ('a'..='z').chain('0'..='9').collect(); let mut out = vec![]; let mut go: Vec<Vec<char>> = vec![];
        for n in 0..36usize.pow(4) { let w = [abc[n / 46656], abc[n / 1296 % 36], abc[n / 36 % 36], abc[n % 36]]; if had.contains(&g.h(w)) { go.push(w.to_vec()); } }
        while let Some(w) = go.pop() { let more: Vec<_> = abc.iter().map(|c| [&w[..], &[*c]].concat()).filter(|x| had.contains(&g.h(x)) || x.len() > SHORT && had.contains(&g.h(&x[x.len() - SHORT..]))).collect(); if more.is_empty() || w.len() > 200 { out.push(w.iter().collect()); } else { go.extend(more); } }
        for n in 0..10_000 { let p = format!("{n:04}"); for x in [format!("0{p}"), format!("1{p}"), format!("1Dear Ana {p}"), format!("dearana{p}")] { if had.contains(&g.t(&x)) { out.push(p.clone()); } } } out
    }
    #[test] fn somebody_with_the_whole_folder_cannot_rebuild_what_was_copied() {
        let long = "Dear Ana, the code for the door is 4711 and the key lies under the blue pot next to the stairs in the old yard behind it"; let secret = "k7#Qz9!xR2vb";
        for t in [long, secret, "4711", "correct horse battery"] {
            let was = ["Note", t, ">Dear Ana ", ">"]; let bad = ["Note", t, &format!(">Dear Ana {t}"), &format!(">{t}"), &format!("{t} - Notes")]; let mut all = vec![];
            let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&was), "my.app"); all.push(("a tap that brought up nothing", g.save())); hidden(&mut g, &bad, "my.app"); all.push(("a refused paste", g.save())); g.over(); g.before(screen(&bad), "my.app"); all.push(("the next tap", g.save()));
            for (when, v) in all {
                assert_eq!(attack(&g, &v), Vec::<String>::new(), "{t}: rebuilt after {when}"); let had = stored(&v);
                // Not even somebody who guesses right can find that out.
                for l in [letters(t), signs(t), strict(&t.chars().collect::<Vec<_>>()), t.chars().collect::<Vec<_>>()] { for a in 0..l.len() { for b in a + 1..=l.len() { let w: String = l[a..b].iter().collect(); for x in ["", "0", "1", "dearana", "1Dear Ana ", "box "] { assert!(!had.contains(&g.t(&format!("{x}{w}"))), "{t}: {x}{w} can be tried after {when}"); } } } }
                assert!(v.to_string().len() < 3000, "{t}: {}", v.to_string().len());
            }
        }
    }
    #[test] fn what_is_stored_is_the_same_whatever_the_letters_are() {
        let v = |t: &str| { let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&["Note", t, ">Dear Ana "]), "my.app"); hidden(&mut g, &["Note", t, &format!(">Dear Ana {t}")], "my.app"); g.before(screen(&["Note", t, ">Dear Ana "]), "my.app"); let mut v = g.save(); for e in v["list"].as_array_mut().unwrap() { e["id"] = json!(0); e["at"] = json!(0); } v };
        for (a, b) in [("4711", "9305"), ("k7#Qz9!xR2vb", "m3#Wd8!yT5nc"), ("the PIN is 4711", "his age is 0815")] { assert_eq!(v(a), v(b)); }
    }
    #[test] fn a_box_stays_hidden_as_a_whole_while_nobody_knows_what_it_says() {
        for t in ["4711", "hunter2secret", "Surabaya", "the PIN is 4711"] {
            let after = || { let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&["Ana", ">Dear Ana ", "Send"]), "a"); hidden(&mut g, &["Ana", &format!(">Dear Ana {t}"), "Send"], "a"); let mut g = restart(g, &mut Value::Null); g.theirs(Some(2), Some("something else")); g };
            // Changed while no driver was there.
            for now in [format!(">Dear Ana {t} and more"), format!(">Hi {t}"), format!(">{}", &t[..3]), ">own words of theirs".into()] { let mut g = after(); assert_eq!(hidden(&mut g, &["Ana", &now, "Send"], "a"), [1], "{now}"); assert_eq!(hidden(&mut g, &["Ana", ">Dear Ana ", "Send"], "a"), [0usize; 0], "{t}: just as before"); assert_eq!(g.save()["list"], json!([])); let mut g = after(); hidden(&mut g, &["Ana", &now, "Send"], "a"); let mut g = restart(g, &mut Value::Null); assert_eq!(hidden(&mut g, &["Ana", &now, "Send"], "a"), [1], "{now}: once more"); hidden(&mut g, &["Ana", ">", "Send"], "a"); assert_eq!(g.save()["list"], json!([]), "it was empty"); }
            // Another chat with the same box, first with nothing in it.
            let mut g = after(); assert!(hidden(&mut g, &["Bob", ">", "Send"], "a").is_empty()); assert_eq!(hidden(&mut g, &["Ana", &format!(">Dear Ana {t}"), "Send"], "a"), [1], "{t}: it was in the other chat"); assert_eq!(hidden(&mut g, &["Ana", ">my own", "Send"], "a"), [0usize; 0], "{t}: and now it is known");
        }
        // Their own draft had as many letters, and what it said is not stored. So it stays hidden until the box is empty.
        let mut g = first(); g.theirs(Some(1), Some("Jakarta")); g.before(screen(&["Ana", ">Dear Ana", "Send"]), "a"); hidden(&mut g, &["Ana", ">Jakarta", "Send"], "a"); let mut g = restart(g, &mut Value::Null); assert_eq!(hidden(&mut g, &["Ana", ">Dear Ana", "Send"], "a"), [1]); hidden(&mut g, &["Ana", ">", "Send"], "a"); assert_eq!(hidden(&mut g, &["Ana", ">Dear Ana", "Send"], "a"), [0usize; 0]);
        // Sent: it is outside of the box now. Then a restart, and what else is new there cannot be told from it.
        let mut g = first(); g.theirs(Some(1), Some("hunter2secret")); g.before(screen(&["Ana", ">", "Send"]), "a"); let sent = ["Ana", ">", "Send", "hunter2secret"]; hidden(&mut g, &["Ana", ">hunter2secret", "Send"], "a"); assert_eq!(hidden(&mut g, &sent, "a"), [3]); let mut g = restart(g, &mut Value::Null); assert_eq!(hidden(&mut g, &sent, "a"), [3]); assert_eq!(hidden(&mut g, &["Chats", "Ana: hunter2secret"], "a"), [1], "known again, so it is found on another page too");
        // A digit for each box, the same name for all.
        let mut g = first(); g.theirs(Some(1), Some("4938")); g.before(screen(&["Code", ">", ">", ">", ">"]), "a"); let c = ["Code", ">4", ">9", ">3", ">8"]; assert_eq!(hidden(&mut g, &c, "a"), [1, 2, 3, 4]); let mut g = restart(g, &mut Value::Null); assert_eq!(hidden(&mut g, &c, "a"), [1, 2, 3, 4]);
        assert_eq!(part("Dear Ana, it's 47-11!", false, &Spot { from: 7, n: 7, rest: 0 }), "it's 47-11"); assert_eq!(part("👍 👍ok", true, &Spot { from: 1, n: 2, rest: 1 }), "👍o");
    }
    /// A message with it was sent, or a page shows it. Then a break or a restart, and the page has moved, or another one is open.
    #[test] fn a_text_outside_of_the_boxes_stays_hidden_after_a_restart() {
        let page = ["Ana", "Send", "Back", "Call"]; let came = |t: &str, l: &[&str]| { let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(l), "a"); let mut b = l.to_vec(); b.push(t); assert_eq!(hidden(&mut g, &b, "a"), [l.len()]); restart(g, &mut Value::Null) }; let t = "hunter2secret";
        // It is still in the clipboard, as after most breaks, so it is known.
        for (now, h) in [(vec!["Size", "Old", "You: hunter2secret"], vec![2]), (vec!["Chats", "Ana: hunter2secret, ok?", "Bob: see you"], vec![1]), (vec!["Ana", "Back", "words that are new here", t], vec![3])] { let mut g = came(t, &page); g.theirs(Some(1), Some(t)); let got = hidden(&mut g, &now, "a"); assert!(h.iter().all(|x| got.contains(x)), "{now:?}: {got:?}"); if !now.contains(&"Ana") { assert_eq!(got, h, "nothing else"); } assert!(hidden(&mut g, &now, "b").is_empty()); }
        let mut g = came(t, &page); g.theirs(Some(1), Some(t)); g.theirs(Some(2), Some("something else")); assert_eq!(hidden(&mut g, &["Chats", "Ana: hunter2secret, ok?"], "a"), [1], "still known after the next copy");
        // They have copied something else by then.
        let other = || { let mut g = came(t, &page); g.theirs(Some(2), Some("something else")); g };
        for (now, h) in [(vec!["Ana", "Back", "Ok", t, "Size"], vec![3]), (vec!["Ana", "Call", "Ok", "You: hunter2secret, 12:45"], vec![3]), (vec!["Chats", "Bob", t], vec![2]), (vec!["Chats", "Bob", "see you"], vec![])] { let mut g = other(); assert_eq!(hidden(&mut g, &now, "a"), h, "{now:?}"); let mut g = restart(g, &mut Value::Null); assert_eq!(hidden(&mut g, &now, "a"), h, "{now:?}, once more"); }
        // Another text there is as long: it must not be taken for it.
        let mut g = other(); assert_eq!(hidden(&mut g, &["Ana", "Send", "Back", "Call", "0123456789abc", t], "a"), [4, 5]); assert_eq!(hidden(&mut g, &["Chats", t], "a"), [1], "still not known");
        // Nothing on that page could be stored to know it again.
        for t in ["4711", t] { let mut g = came(t, &["12:45:10"]); g.theirs(Some(2), Some("something else")); assert_eq!(hidden(&mut g, &["12:46:10", t], "a"), [1], "{t}"); }
        // A short one is on other pages too, and there it is not theirs.
        let mut g = came("4711", &page); g.theirs(Some(1), Some("4711")); assert_eq!(hidden(&mut g, &["Paper", "Printed 4711"], "a"), [0usize; 0]); assert_eq!(hidden(&mut g, &["Ana", "Back", "Ok", "You: 4711"], "a"), [3]);
        // A yes is a yes.
        let mut g = came(t, &page); g.theirs(Some(1), Some(t)); g.lend(); assert_eq!(hidden(&mut g, &["Size", "You: hunter2secret"], "a"), [0usize; 0]);
    }
    // The cases that Unstuck found. A page is its title and what it says; a box is (its name, what it holds).
    const P: [&str; 7] = ["Chat - Rina", "Rina", "Send", "Attach", "Call", "Back", "hello there"]; const Q: [&str; 5] = ["Chat", "Rina", "Send", "Call", "hello"];
    fn page(l: &[&str], more: &[&str], boxes: &[(&str, &str)]) -> Vec<Piece> { let mut v = vec![Piece { of: TITLE, text: l[0].into(), ..Default::default() }]; for t in l[1..].iter().chain(more) { v.push(Piece { of: v.len(), text: t.to_string(), ..Default::default() }); } for (k, t) in boxes { v.push(Piece { of: v.len(), text: t.to_string(), edit: true, key: k.to_string() }); } v }
    /// What of a page is not hidden.
    fn shown(g: &mut Guard, l: &[Piece]) -> Vec<String> { let h = g.look(l, "a").0; l.iter().filter(|p| !p.text.is_empty() && !h.contains(&p.of)).map(|p| p.text.clone()).collect() }
    /// A step brought it up, then a restart. `now` is what is in the clipboard then, and how the system names that copy.
    fn came(t: &str, was: Vec<Piece>, with: Option<Vec<Piece>>, now: (&str, Option<u64>)) -> Guard { let mut g = first(); g.theirs(Some(5), Some(t)); g.named(Some(77)); g.before(was, "a"); if let Some(w) = with { assert!(!g.look(&w, "a").0.is_empty()); } let v = g.save(); let mut g = Guard::default(); g.load(KEY, &v).unwrap(); assert!(g.asks()); g.theirs(Some(1), Some(now.0)); g.named(now.1); g }
    /// The clipboard is as it was, the system does not say so, or it holds something else.
    fn each(t: &str, f: impl Fn((&str, Option<u64>), &str)) { f((t, Some(77)), "the same copy"); f((t, None), "the same text"); f(("something else", Some(78)), "something else"); }
    const T: &str = "hunter2secret";
    #[test] fn b1_no_other_text_is_taken_for_it() {
        let plus = |b: &[(&str, &str)], more: &[&str]| page(&P, &[&["how are you"], more].concat(), b);
        each(T, |c, w| {
            let mut g = came(T, page(&P, &[], &[("m", "")]), Some(page(&P, &[T], &[("m", "")])), c); shown(&mut g, &page(&P, &["Confirm orders"], &[("m", "")])); assert!(!shown(&mut g, &page(&P, &["Confirm orders", T], &[("m", "")])).contains(&T.to_string()), "b, {w}");
            let mut g = came(T, plus(&[("a", ""), ("b", "")], &[]), Some(plus(&[("a", T), ("b", T)], &[])), c); for _ in 0..2 { assert!(!shown(&mut g, &plus(&[("a", "ownwordshere1"), ("b", T)], &[])).contains(&T.to_string()), "c, {w}"); }
            let p = "Preview hunter2secret"; let mut g = came(T, plus(&[("a", "")], &[]), Some(plus(&[("a", T)], &[p])), c); for _ in 0..2 { assert!(!shown(&mut g, &plus(&[("a", "ownwordshere1")], &[p])).contains(&p.to_string()), "d, {w}"); }
        });
        // As in the real engine: the label says something as long, and then the text again.
        let pin = "the PIN is 4711"; each(pin, |c, w| { let mut g = came(pin, page(&P, &["ready"], &[]), Some(page(&P, &[pin], &[])), c); for _ in 0..2 { shown(&mut g, &page(&P, &["Confirm order"], &[])); assert!(!shown(&mut g, &page(&P, &[pin], &[])).contains(&pin.to_string()), "a, {w}"); } });
    }
    #[test] fn b2_only_it_is_hidden() {
        let all = |g: &mut Guard, l: Vec<Piece>, w: &str| { for _ in 0..2 { assert_eq!(shown(g, &l), l.iter().filter(|p| !p.text.is_empty()).map(|p| p.text.clone()).collect::<Vec<_>>(), "{w}"); } };
        let pin = "the PIN is 4711"; each(pin, |c, w| { let mut g = came(pin, page(&["Notes", "Say", "Less", "ready"], &[], &[]), Some(page(&["Notes", "Say", "Less", pin], &[], &[])), c); for _ in 0..2 { assert_eq!(shown(&mut g, &page(&["(1) Notes", pin], &["ok thanks", "Shall we meet tomorrow", "I will bring the cake", "See you"], &[])), ["(1) Notes", "ok thanks", "Shall we meet tomorrow", "I will bring the cake", "See you"], "a, {w}"); } });
        each("4711", |c, w| { let mut g = came("4711", page(&P, &[], &[("m", "")]), Some(page(&P, &["4711"], &[("m", "")])), c); all(&mut g, page(&P[..5], &["Shall we meet tomorrow?", "Okay", "Yes", "Delete"], &[("m", "")]), &format!("b, {w}")); });
        let new = ["Open settings", "Ok", "Delete message", "Friday morning", "Buy milk soon"]; fn q(c: (&str, Option<u64>)) -> Guard { came(T, page(&Q, &[], &[("m", "")]), Some(page(&Q, &[T], &[("m", "")])), c) }
        each(T, |c, w| { all(&mut q(c), page(&Q, &new, &[("m", "")]), &format!("c, {w}")); all(&mut q(c), page(&["Shop", "Cart", "Confirm orders"], &[], &[]), &format!("d, {w}")); });
        // Something as long is no sign that it is still there.
        let mut g = q(("something else", None)); g.seen[0].at -= 29 * 86_400; let old = g.seen[0].at; for _ in 0..3 { g.look(&page(&["Shop", "Cart", "Confirm orders", "0123456789abc"], &[], &[]), "a"); let v = g.save(); assert_eq!(v["list"][0]["at"], json!(old), "e"); g = Guard::default(); g.load(KEY, &v).unwrap(); g.theirs(Some(1), Some("something else")); }
        // They said yes.
        for c in [(T, Some(77)), (T, None)] { for look in [false, true] { let l = page(&Q, &[T, "You: hunter2secret"], &[("m", "")]); let mut g = q(c); if look { g.look(&l, "a"); } g.lend(); all(&mut g, l, "f"); } }
        // From Unstuck's phone: something harmless stands where it was.
        let pin = "PIN 4711 for Ana"; each(pin, |c, w| for new in ["Clock 40", "Swap Paul"] { let mut g = came(pin, page(&Q, &[], &[]), Some(page(&Q, &[pin], &[])), c); all(&mut g, page(&Q, &[new], &[]), w); });
    }
    #[test] fn d1_a_box_that_was_empty_in_another_chat_is_theirs() {
        let was = |t: &str| page(&Q, &[], &[("m", t)]); let tom = |t: &str| page(&["Chat", "Tom", "Send", "Call", "bye"], &[], &[("m", t)]); let bad = "my draft 1hunter2secret";
        each(T, |c, w| { let mut g = came(T, was("my draft 1"), Some(was(bad)), c); shown(&mut g, &tom("")); for _ in 0..2 { assert!(shown(&mut g, &tom("all my own words")).contains(&"all my own words".into()), "{w}"); } assert!(!shown(&mut g, &was(bad)).contains(&bad.into()), "{w}: back in the first chat"); });
    }
    #[test] fn d2_what_a_box_held_before_is_not_stored() {
        for (c, had) in [("something else", "correcthorse"), (T, "the blue door")] { let p = |t: &str| page(&["Site", "Login"], &[], &[("pw", t)]); let mut g = first(); g.theirs(Some(1), Some(c)); g.before(p(had), "a"); g.look(&p(c), "a"); let mut all = stored(&g.save()); g.before(p(c), "a"); all.extend(stored(&g.save())); for x in [g.hash(had), g.t(had), g.t(&format!("0{had}")), g.t(&format!("1{had}"))] { assert!(!all.contains(&x), "{had}"); } }
    }
    #[test] fn d3_it_is_hidden_also_when_something_else_was_copied_since() {
        let plus = |k: &str, t: &str| page(&P, &["how are you"], &[(k, t)]);
        each(T, |c, w| {
            let mut g = came(T, plus("msg", ""), Some(plus("msg", "hi hunter2secret")), c); for _ in 0..2 { assert!(!shown(&mut g, &plus("message", "hi hunter2secret")).contains(&"hi hunter2secret".into()), "a, {w}"); }
            // The engine ended between the step and the first look.
            let mut g = came(T, page(&P, &[], &[("m", "")]), None, c); for _ in 0..2 { assert!(!shown(&mut g, &page(&P, &["You: hunter2secret"], &[("m", "")])).contains(&"You: hunter2secret".into()), "b, a label, {w}"); }
            let mut g = came(T, page(&P, &[], &[("m", "ownwordshere1")]), None, c); for _ in 0..2 { assert!(!shown(&mut g, &page(&P, &[], &[("m", T)])).contains(&T.into()), "b, a box, {w}"); }
        });
        each("4711", |c, w| { let mut g = came("4711", page(&P, &[], &[("m", "")]), None, c); for _ in 0..2 { assert!(!shown(&mut g, &page(&P, &["4711"], &[("m", "")])).contains(&"4711".into()), "b, a PIN, {w}"); } });
    }
    /// The clipboard cannot say whether a text is theirs, so they are asked, once for each place.
    #[test] fn they_are_asked_once_about_what_is_only_a_guess() {
        let t = "hunter2secret"; let bare = "blue door over"; const PAGE: [&str; 4] = ["Ana", "Send", "Back", "Call"]; fn with<'a>(x: &[&'a str]) -> Vec<&'a str> { [&PAGE[..], x].concat() } let ask = |g: &Guard| { let mut v: Vec<_> = g.doubt.1.iter().copied().collect(); v.sort(); (g.doubt.0.len(), v) };
        for (t, other) in [(t, "0123456789abc"), (bare, "harmless text")] {
            // Outside of the boxes, in a box, and after the end of the driver before.
            let at = |step: bool, now: &str| { let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&with(&[">"])), "a"); if step { hidden(&mut g, &with(&[now]), "a"); } let mut g = restart(g, &mut Value::Null); g.theirs(Some(2), Some("quite another thing")); g };
            for (step, came, now, hit) in [(true, t.to_string(), with(&[">", other, t]), vec![5, 6]), (true, format!(">{t}"), with(&[">own words"]), vec![4]), (false, String::new(), with(&[">", other]), vec![5])] {
                let mut g = at(step, &came); let h = hidden(&mut g, &now, "a"); assert_eq!((&h, ask(&g)), (&hit, (1, hit.clone())), "{t} {now:?}"); assert!(hidden(&mut g, &now, "b").is_empty()); assert_eq!(ask(&g), (0, vec![]), "nothing is hidden in another app");
                hidden(&mut g, &now, "a"); let ids = g.doubt.0.clone(); g.settle(&ids, false, &[]); assert!(g.news); for _ in 0..3 { assert_eq!(hidden(&mut g, &now, "a"), hit, "{t}: a no"); assert_eq!(ask(&g), (0, vec![]), "{t}: they said it already"); g = restart(g, &mut Value::Null); g.theirs(Some(3), Some("and one more")); }
                let mut g = at(step, &came); hidden(&mut g, &now, "a"); let ids = g.doubt.0.clone(); let all = g.keys(now.iter().map(|t| t.trim_start_matches('>'))); g.settle(&[7], true, &all); assert_eq!(hidden(&mut g, &now, "a"), hit, "another one"); g.settle(&ids, true, &all); assert!(hidden(&mut g, &now, "a").is_empty(), "{t}: a yes"); assert_eq!(ask(&g), (0, vec![]));
            }
            // What is known is not asked about, and stays hidden after a yes to the rest.
            let mut g = at(true, t); g.theirs(Some(3), Some(t)); g.named(None); let mut k = first(); k.theirs(Some(1), Some(t)); k.before(screen(&PAGE), "a"); hidden(&mut k, &with(&[t]), "a"); assert_eq!((hidden(&mut k, &with(&[t]), "a"), ask(&k)), (vec![4], (0, vec![])));
            k.seen.append(&mut g.seen); assert_eq!(hidden(&mut k, &with(&[other, t]), "a"), [4, 5]); assert_eq!(ask(&k), (1, vec![4])); let ids = k.doubt.0.clone(); let all = k.keys([other, t]); k.settle(&ids, true, &all); assert_eq!(hidden(&mut k, &with(&[other, t]), "a"), [5]);
        }
    }
    /// They saw a list and said yes to that. What comes up in the same place later was not in it.
    #[test] fn a_yes_frees_only_the_texts_that_were_shown() {
        const PAGE: [&str; 4] = ["Ana", "Send", "Back", "Call"]; fn with<'a>(x: &[&'a str]) -> Vec<&'a str> { [&PAGE[..], x].concat() }
        for (t, one, two) in [("hunter2secret", "0123456789abc", "0123456789abd"), ("blue door over", "harmless text", "harmless next")] {
            let at = |step: bool, now: &str| { let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&with(&[">"])), "a"); if step { hidden(&mut g, &with(&[now]), "a"); } let mut g = restart(g, &mut Value::Null); g.theirs(Some(2), Some("quite another thing")); g };
            for (step, came, now, next, k) in [(true, t.to_string(), with(&[">", one]), with(&[">", one, two]), 6), (true, format!(">{t}"), with(&[">own words"]), with(&[">own words and more"]), 4), (false, String::new(), with(&[">", one]), with(&[">", two]), 5)] {
                let mut g = at(step, &came); assert!(!hidden(&mut g, &now, "a").is_empty()); let shown = g.keys([now[now.len() - 1].trim_start_matches('>')]); let ids = g.doubt.0.clone(); g.settle(&ids, true, &shown);
                for _ in 0..3 { assert!(hidden(&mut g, &now, "a").is_empty(), "{t}: a yes"); assert_eq!(hidden(&mut g, &next, "a"), [k], "{t}: that was not in the list"); assert_eq!((g.doubt.0.len(), g.doubt.1.contains(&k)), (1, true), "they are asked about it"); g.over(); }
                // Nothing that depends on a text is stored, so the next driver asks again.
                let v = g.save(); assert!(!v.to_string().contains(&hex(shown).as_str().unwrap().to_string()), "{v}"); let mut g = restart(g, &mut Value::Null); g.theirs(Some(3), Some("and one more")); assert!(!hidden(&mut g, &now, "a").is_empty(), "after a restart"); assert_eq!(g.doubt.0.len(), 1);
            }
            // Not when only its text was in the list and its label was not.
            let mut g = at(true, t); let mut l = screen(&with(&[">", one])); l.push(Piece { of: 5, text: "a label".into(), ..Default::default() }); assert!(g.look(&l, "a").0.contains(&5)); let (ids, shown) = (g.doubt.0.clone(), g.keys([one])); g.settle(&ids, true, &shown); assert!(g.look(&l, "a").0.contains(&5)); let shown = g.keys(["a label"]); g.settle(&ids, true, &shown); assert!(g.look(&l, "a").0.is_empty(), "both were shown, one after the other");
        }
    }
    /// The agent knows what it wrote itself into a box that it was allowed to see. Anywhere else that would tell whether a text that it tried is the hidden one.
    #[test] fn after_a_yes_the_box_can_be_used() {
        let t = "hunter2secret"; let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&["Ana", ">"]), "a"); hidden(&mut g, &["Ana", &format!(">{t}")], "a"); let mut g = restart(g, &mut Value::Null); g.theirs(Some(2), Some("quite another thing"));
        g.wrote("my new words 1"); assert_eq!(hidden(&mut g, &["Ana", ">my new words 1"], "a"), [1], "not without a yes"); hidden(&mut g, &["Ana", ">old words"], "a"); let (ids, k) = (g.doubt.0.clone(), g.keys(["old words"])); g.settle(&ids, true, &k); assert!(hidden(&mut g, &["Ana", ">old words"], "a").is_empty());
        assert!(hidden(&mut g, &["Ana", ">my new words 1"], "a").is_empty()); assert_eq!(hidden(&mut g, &["Ana", ">my new words 12"], "a"), [1], "that is more than it wrote"); assert_eq!(hidden(&mut g, &["Ana", ">my new words 1", "my new words 1"], "a"), [0usize; 0]); g.over(); assert!(hidden(&mut g, &["Ana", ">my new words 1"], "a").is_empty(), "the next goal");
        let mut g = restart(g, &mut Value::Null); g.theirs(Some(2), Some("quite another thing")); hidden(&mut g, &["Ana", ">old words"], "a"); let ids = g.doubt.0.clone(); g.wrote("other box"); let mut l = screen(&["Ana", ">old words"]); g.settle(&ids, true, &k); assert!(g.look(&l, "a").0.is_empty()); l[1].key = "renamed".into(); l[1].text = "0other boxother".into(); g.wrote("0other boxother"); assert_eq!(g.look(&l, "a").0.len(), 1, "another box");
    }
    /// The owner said yes for their own goals. Another agent does not get to see it, and the yes is still there afterwards.
    #[test] fn a_yes_is_for_the_owners_own_goals() {
        let t = "hunter2secret"; let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&["Ana", ">"]), "a"); hidden(&mut g, &["Ana", &format!(">{t}")], "a"); let mut g = restart(g, &mut Value::Null); g.theirs(Some(2), Some("quite another thing")); let now = ["Ana", ">old words"]; hidden(&mut g, &now, "a");
        let (ids, k) = (g.doubt.0.clone(), g.keys(["old words"])); g.settle(&ids, true, &k); assert!(hidden(&mut g, &now, "a").is_empty()); for _ in 0..2 { g.own = false; g.over(); assert_eq!(hidden(&mut g, &now, "a"), [1]); g.own = true; g.over(); assert!(hidden(&mut g, &now, "a").is_empty()); }
    }
    /// The step was made, then came the break, and only then the text.
    #[test] fn a_text_that_comes_outside_of_the_boxes_after_a_break_is_hidden() {
        let t = "hunter2secret"; let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&["Ana", ">", "Send"]), "a"); let mut g = restart(g, &mut Value::Null); g.theirs(Some(1), Some(t)); let bad = ["Ana", ">", "Send", "You: hunter2secret"]; assert_eq!(hidden(&mut g, &bad, "a"), [3]); assert_eq!(hidden(&mut g, &["Chats", "Ana: hunter2secret"], "a"), [1]);
        long_ago(&mut g); assert_eq!(hidden(&mut g, &bad, "a"), [3], "as long as it can be seen"); assert_eq!(hidden(&mut g, &["Ana", ">", "Send", "Ok"], "a"), [0usize; 0], "gone");
    }
    #[test] fn what_came_after_the_end_is_known_by_the_change() {
        let last = |t: &str| { let mut g = first(); g.theirs(Some(1), Some(t)); g.before(screen(&["Note", ">hi ", "x"]), "a"); restart(g, &mut Value::Null) }; let long = "the code for the door is 4711 and more";
        for (now, h) in [(vec!["Note", ">hi ", "x"], vec![]), (vec!["Note", ">", "x"], vec![]), (vec!["Note", ">hi the code f", "x"], vec![1]), (vec!["Note", ">hi ", "x", long], vec![3]), (vec!["Note", ">hi ", "x", "another line"], vec![]), (vec!["Paste here", ">thecodeforthedooris4711andmore"], vec![1])] { let mut g = last(long); assert_eq!(hidden(&mut g, &now, "a"), h, "{now:?}"); let mut g = restart(g, &mut Value::Null); assert_eq!(hidden(&mut g, &now, "a"), h, "{now:?}, once more"); }
        // Once somebody has looked and nothing had come, nothing is kept.
        let mut g = last(long); assert_eq!(g.due(), None); hidden(&mut g, &["Note", ">hi ", "x"], "a"); assert!(g.due().is_some_and(|d| d > LATE / 2)); g.left[0].at -= 20; assert_eq!(g.due(), Some(Duration::ZERO)); hidden(&mut g, &["List"], "a"); assert_eq!((g.due(), g.left.len()), (None, 1), "another page"); hidden(&mut g, &["Note", ">hi ", "x"], "a"); assert_eq!(g.save()["list"], json!([]));
        let two = || { let mut g = first(); g.theirs(Some(1), Some(long)); g.before(screen(&["Ana", "Send", "Back", "Call", ">hi "]), "a"); let mut g = restart(g, &mut Value::Null); g.left[0].at -= 20; g };
        let mut g = two(); hidden(&mut g, &["Send", "Back", ">hi "], "a"); assert_eq!(g.left.len(), 0, "a keyboard hides the rest of the page"); let mut g = two(); hidden(&mut g, &["Bob", "Send", "Back", "Call", ">hi "], "a"); assert_eq!(g.left.len(), 1, "another chat"); assert_eq!(hidden(&mut g, &["Ana", "Send", long, "Call", ">hi "], "a"), [2], "in place of another text");
        // From an older plan6, which did not store how much there was: only for this driver what it held.
        let mut v = { let mut g = first(); g.theirs(Some(1), Some(long)); g.before(screen(&["Note", ">hi "]), "a"); g.save() }; let mut b = unhex(&v["list"][0]["late"]["boxes"]).unwrap(); b[1] = MANY; b[2] = first().hash("hi"); v["list"][0]["late"]["boxes"] = hex(b); v["list"][0]["place"] = json!(""); let old = |v: &Value| { let mut g = Guard::default(); g.load(KEY, v).unwrap(); g };
        assert!(hidden(&mut old(&v), &["Note", ">hi "], "a").is_empty()); assert_eq!(hidden(&mut old(&v), &["Note", ">hi 4711"], "a"), [1]); let v = old(&v).save(); assert!(!stored(&v).contains(&first().hash("hi"))); assert_eq!(hidden(&mut old(&v), &["Note", ">hi "], "a"), [1], "not known any more, so hidden");
    }
    /// A year, for example, is on many pages. On another one it is not what they copied.
    #[test] fn a_short_text_is_hidden_only_where_it_came_up() {
        let page = |t: &str, l: &[&str]| { let mut v = screen(l); v.push(Piece { of: TITLE, text: t.into(), ..Default::default() }); v }; let site = ["Back", "Reload", "Bookmarks", ">", "Order of a table", "Year"]; let with = ["Back", "Reload", "Bookmarks", ">2026", "Order of a table", "Year", "Since 2026"]; let other = ["Back", "Reload", "Bookmarks", ">", "News of the town", "Printed 2026", "Read more"]; let own = ["Back", "Reload", "Bookmarks", ">", "2026 was a good year"];
        for (t, less) in [("2026", true), ("4711a", true), ("28.12.2026", false)] {
            let c = |l: &[&str]| l.iter().map(|x| x.replace("2026", t)).collect::<Vec<_>>(); let p = |title: &str, l: &[&str]| page(title, &c(l).iter().map(String::as_str).collect::<Vec<_>>()); let see = |g: &mut Guard, title: &str, l: &[&str]| { let mut h: Vec<_> = g.look(&p(title, l), "a").0.into_iter().collect(); h.sort(); h }; let none: &[usize] = &[]; let not = |h: &'static [usize]| if less { none } else { h };
            let start = || { let mut g = first(); g.theirs(Some(1), Some(t)); g.named(Some(7)); g.before(p("Shop", &site), "a"); assert_eq!(see(&mut g, "Shop", &with), [3, 6], "{t}: the box and what came up beside it"); g.over(); g };
            for mut g in [start(), { let mut g = restart(start(), &mut Value::Null); g.theirs(Some(1), Some(t)); g.named(Some(7)); g }] {
                assert_eq!(see(&mut g, "Shop", &with), [3, 6]); assert_eq!(see(&mut g, "Paper", &other), not(&[5]), "{t}: another site"); assert_eq!(see(&mut g, "Shop - more", &own), not(&[4]), "{t}: another title"); assert_eq!(see(&mut g, "Shop", &with), [3, 6], "{t}: back again");
                // The next tap leads to another page that says it. They were asked about this text already.
                g.before(p("Shop", &with), "a"); assert_eq!(see(&mut g, "Paper", &other), not(&[5]), "{t}: after a tap"); assert!(!less || !g.came, "{t}: nothing to ask about"); g.over(); g.before(p("Paper", &site), "a"); assert_eq!(see(&mut g, "Paper", &with), [3, 6], "{t}: put in again somewhere else");
            }
            // Something else was copied, so it is not known any more.
            if less { let mut g = restart(start(), &mut Value::Null); g.theirs(Some(1), Some("something else")); g.named(Some(8)); for _ in 0..2 { assert_eq!(see(&mut g, "Shop", &with), [3, 6]); assert_eq!(see(&mut g, "Paper", &other), none, "{t}: another site"); } }
            // The page scrolls bit by bit, and what came up goes with it.
            let mut g = start(); for l in [&["Back", "Order of a table", "Year", "Since 2026", "Colour"][..], &["Order of a table", "Year", "Since 2026", "Colour", "Size"], &["Since 2026", "Colour", "Size", "Order"]] { let h = see(&mut g, "Shop", l); assert_eq!(h, [l.iter().position(|x| x.contains("2026")).unwrap()], "{t}: {l:?}"); }
            let mut g = start(); assert_eq!(see(&mut g, "Shop", &["Back", "Size", "Since 2026", "Order"]), [2], "{t}: scrolled far, with the same title");
        }
        // The next page is there before its title is.
        let bar = ["Back", "Reload", "Bookmarks", ">", "Order", "Size", "Colour", "Year"]; let mut g = first(); g.theirs(Some(1), Some("2026")); g.before(page("Shop", &bar), "a"); g.look(&page("Shop", &["Back", "Reload", "Bookmarks", ">2026", "Order", "Size", "Colour", "Year"]), "a"); g.over(); g.before(page("Shop", &bar), "a"); assert!(g.look(&page("Shop", &["Back", "Reload", ">", "News of the town", "Printed 2026", "Read more"]), "a").0.len() < 2); assert!(!g.came, "nothing to ask about");
        // A box that is on every page, such as the one for searching, still holds it on the next one.
        let mut g = first(); g.theirs(Some(1), Some("2026")); g.before(page("Shop", &bar), "a"); g.look(&page("Shop", &["Back", "Reload", "Bookmarks", ">2026", "Order", "Size", "Colour", "Year"]), "a"); g.over(); for l in [&["Back", "Reload", "Bookmarks", ">2026", "News"][..], &["Back", "Reload", "Bookmarks", ">2026", "News", "Printed 2026", "Read more"]] { let h = g.look(&page("News", l), "a").0; assert_eq!(h, HashSet::from([3]), "only the box: {l:?}"); }
        let mut g = first(); g.theirs(Some(1), Some("4711")); g.before(screen(&["Pay", ">"]), "a"); assert_eq!(hidden(&mut g, &["Paste this?", "4711"], "a"), [1], "the first time it counts wherever it comes up");
    }
    #[test] fn a_very_long_text_takes_no_more_room_than_a_short_one() {
        let t = "some words of 9 letters or so. ".repeat(10_000); let mut g = first(); g.theirs(Some(1), Some(&t)); g.before(screen(&["Note", ">hi "]), "a"); hidden(&mut g, &["Note", &format!(">hi {t}")], "a"); g.before(screen(&["Note", ">hi "]), "a"); let v = g.save().to_string(); assert!(v.len() < 1000, "{}", v.len());
    }
    #[test] fn what_the_agent_wrote_itself_is_no_secret() { let mut g = Guard::default(); g.theirs(Some(1), Some("https://x.y/post")); for k in 0..60 { g.wrote(&format!("word {k}")); } g.wrote("open https://x.y/post now"); g.before(vec![], "my.app"); assert_eq!(g.look(&screen(&["https://x.y/post"]), "my.app").0.len(), 0); g.over(); g.before(vec![], "my.app"); assert_eq!(g.look(&screen(&["https://x.y/post"]), "my.app").0.len(), 1); assert!(g.was_theirs("https://x.y/post") && !g.was_theirs("https://x.y/pos")); assert_eq!(g.hash("A b"), g.hash("ab")); assert_ne!(Guard::default().hash("ab"), Guard::default().hash("ab"), "salted"); }
}
