//! Notices when a step of the agent put on the screen what the person had copied. Of their text only salted hashes are kept, and only in memory.
use std::{collections::{HashMap, HashSet}, hash::{BuildHasher, RandomState}, rc::Rc, time::{Duration, Instant}};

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

/// What was copied: the hash of all, and of each run of letters.
struct Mark { long: usize, run: usize, whole: u64, runs: HashSet<u64>, /** Its beginnings, which is what a box for short texts keeps. */ starts: HashSet<u64>, /** Runs of `SHORT`, to know single lines of it. */ bits: HashSet<u64>, digits: bool, bare: bool, /** A word such as "Jakarta", which many screens say by themselves. */ common: bool }
impl Mark {
    fn of(&self, t: &str) -> Vec<char> { if self.bare { signs(t) } else { letters(t) } }
    /// It counts wherever it comes up, not only in a text box that took exactly it.
    fn plain(&self) -> bool { !self.common && (self.long >= SHORT || self.long >= 4 && self.digits) }
}
/// One or two short words, written as words are. Codes and passwords mostly have digits, signs or capitals in the middle.
fn common(t: &str) -> bool {
    let l: Vec<&str> = t.trim().split([' ', '-']).collect(); letters(t).len() < LINE && l.len() <= 2 && l.iter().all(|w| { let mut c = w.chars().filter(|c| !matches!(c, '\'' | '’')); c.next().is_some_and(|c| c.is_lowercase() || c.is_uppercase()) && c.all(char::is_lowercase) })
}
/// Something of theirs that a step brought up and that may still be there.
struct Seen { mark: Rc<Mark>, /** The text boxes, and the hash of what they held before. */ keys: HashMap<String, u64>, app: String }
#[derive(Default)]
pub struct Guard { salt: RandomState, /** What they copied last, and the number of that copy. */ theirs: Option<(Option<u64>, Option<Rc<Mark>>)>, /** Every text of theirs so far. */ past: HashSet<u64>, /** What the agent typed itself. */ wrote: Vec<Vec<char>>, /** The screen before the last step, and what must not come up now. */ watch: Option<(Vec<Piece>, Rc<Mark>, Instant)>, seen: Vec<Seen>, /** They said yes to this one. */ lent: Option<u64>, /** A step brought it up, and nobody has dealt with that yet. */ pub came: bool }

/// Only letters and digits, so that another way of writing it makes no difference.
fn letters(t: &str) -> Vec<char> { t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect() }
/// For what has no letters, such as an emoji.
fn signs(t: &str) -> Vec<char> { t.chars().filter(|c| !c.is_whitespace()).collect() }
/// What was put into `old`.
fn put<'a>(old: &[char], new: &'a [char]) -> &'a [char] {
    let a = old.iter().zip(new).take_while(|(x, y)| x == y).count(); let most = old.len().min(new.len()) - a; let b = old.iter().rev().zip(new.iter().rev()).take(most).take_while(|(x, y)| x == y).count(); &new[a..new.len() - b]
}
impl Guard {
    pub fn hash(&self, t: &str) -> u64 { let l = letters(t); self.salt.hash_one(if l.is_empty() { signs(t) } else { l }) }
    /// Whether what they copied has to be read again.
    pub fn unknown(&self, number: Option<u64>) -> bool { number.is_none() || self.theirs.as_ref().is_none_or(|t| t.0 != number) }
    /// What is in the clipboard and not from the agent. None: nothing, or it cannot be read, which then nobody can paste either.
    pub fn theirs(&mut self, number: Option<u64>, text: Option<&str>) {
        let t = text.unwrap_or_default(); let mut l = letters(t); let bare = l.is_empty(); if bare { l = signs(t); } let run = if l.len() < SHORT { l.len() } else { (l.len() * 6 / 10).clamp(SHORT, RUN) };
        self.theirs = Some((number, (!l.is_empty()).then(|| Rc::new(Mark { long: l.len(), run, whole: self.salt.hash_one(&l), runs: l.windows(run).map(|w| self.salt.hash_one(w)).collect(), starts: (4..=l.len().min(RUN)).map(|n| self.salt.hash_one(&l[..n])).collect(), bits: l.windows(SHORT).map(|w| self.salt.hash_one(w)).collect(), digits: l.iter().any(|c| c.is_numeric()), bare, common: common(t) })))); if let Some(m) = self.theirs.as_ref().and_then(|t| t.1.as_ref()) { self.past.insert(m.whole); }
    }
    /// The same text as something of theirs since this began.
    pub fn was_theirs(&self, t: &str) -> bool { self.past.contains(&self.hash(t)) }
    /// The agent knows this text already.
    pub fn wrote(&mut self, t: &str) { if self.wrote.len() == 50 { self.wrote.remove(0); } self.wrote.push(letters(t)); }
    /// They allowed what they copied last to be used.
    pub fn lend(&mut self) { self.lent = self.theirs.as_ref().and_then(|t| t.1.as_ref()).map(|m| m.whole); self.watch = None; self.came = false; let l = self.lent; self.seen.retain(|s| Some(s.mark.whole) != l); }
    /// A new goal or a person at the device. What was already found stays hidden.
    pub fn over(&mut self) { self.watch = None; self.came = false; self.lent = None; self.wrote.clear(); }
    /// Before a step: from now on it must not come up.
    pub fn before(&mut self, now: Vec<Piece>) {
        let m = self.theirs.as_ref().and_then(|t| t.1.clone()).filter(|m| self.lent != Some(m.whole) && !self.wrote.iter().any(|w| w.len() >= m.long && w.windows(m.long).any(|w| self.salt.hash_one(w) == m.whole))); self.watch = m.map(|m| (now, m, Instant::now()));
    }
    /// Before a step that brings up nothing itself. What the one before did can still come.
    pub fn other(&mut self) { if self.watch.as_ref().is_some_and(|w| w.2.elapsed() > LATE) { self.watch = None; } }
    /// The driver before this one ended, and its last steps are not known. What is there now is hidden, and what comes later is found.
    pub fn again(&mut self, now: Vec<Piece>, app: &str) {
        self.before(vec![]); let Some((_, m, at)) = self.watch.take() else { return }; let hit = self.come(&m, &[], &now);
        if !hit.is_empty() { let keys = now.iter().filter(|p| p.edit && hit.contains(&p.of)).map(|p| (p.key.clone(), self.salt.hash_one(m.of("")))).collect(); self.seen.push(Seen { mark: m.clone(), keys, app: app.into() }); } self.watch = Some((now, m, at));
    }
    /// The step was taken back, and all that still holds it did so before. That was no secret then.
    pub fn undone(&mut self) { self.seen.pop(); }
    pub fn free(&mut self) { self.watch = None; }
    /// The elements that hold it now. The second is true when it has just come up.
    pub fn look(&mut self, now: &[Piece], app: &str) -> (HashSet<usize>, bool) {
        let mut new = false;
        if let Some((was, m, at)) = self.watch.take() { let hit = self.come(&m, &was, now); if hit.is_empty() { self.watch = Some((was, m, at)); } else { new = true; self.came = true; let keys = now.iter().filter(|p| p.edit && hit.contains(&p.of)).map(|p| (p.key.clone(), self.salt.hash_one(m.of(was.iter().find(|o| o.edit && o.key == p.key).map_or("", |o| &o.text))))).collect(); self.seen.push(Seen { mark: m, keys, app: app.into() }); } }
        let mut out = HashSet::new(); let mut seen = std::mem::take(&mut self.seen); seen.retain(|s| { let hit = self.there(s, now); let keep = !hit.is_empty() || s.app != app; out.extend(hit); keep }); self.seen = seen; (out, new)
    }
    /// All runs of these pieces that belong to it: first of the text boxes alone, because a code can be split over some of them, then of everything.
    fn runs(&self, m: &Mark, l: &[&Piece]) -> Vec<(u64, Vec<usize>)> {
        let mut out = vec![]; for boxes in [true, false] { let (mut c, mut of) = (vec![], vec![]); for p in l.iter().filter(|p| p.edit || !boxes) { let t = m.of(&p.text); of.resize(of.len() + t.len(), p.of); c.extend(t); } if m.run == 0 || c.len() < m.run { continue; }
            for (k, w) in c.windows(m.run).enumerate() { let h = self.salt.hash_one(w); if m.runs.contains(&h) { let mut o = of[k..k + m.run].to_vec(); o.dedup(); out.push((h, o)); } } } out
    }
    /// A short word that could be seen before the step is no secret: the agent may have put it in itself, by a suggestion.
    fn says(&self, m: &Mark, p: &Piece) -> bool { let w: Vec<Vec<char>> = p.text.split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '’')).map(letters).filter(|w| !w.is_empty()).collect(); (1..=2).any(|n| w.windows(n).any(|w| self.salt.hash_one(w.concat()) == m.whole)) }
    fn come(&self, m: &Mark, was: &[Piece], now: &[Piece]) -> HashSet<usize> {
        if !m.plain() && !m.digits && !m.bare && was.iter().any(|p| self.says(m, p)) { return HashSet::new(); }
        let mut had: HashMap<(bool, &str), i32> = HashMap::new(); for p in was { *had.entry((p.edit, &p.text)).or_default() += 1; }
        let new: Vec<&Piece> = now.iter().filter(|p| !p.text.is_empty() && had.get_mut(&(p.edit, p.text.as_str())).is_none_or(|n| { *n -= 1; *n < 0 })).collect(); let mut out = HashSet::new();
        if m.plain() {
            let count = |l: &[Piece]| { let mut n: HashMap<u64, i32> = HashMap::new(); for (h, _) in self.runs(m, &l.iter().collect::<Vec<_>>()) { *n.entry(h).or_default() += 1; } n }; let hits = self.runs(m, &new);
            if !hits.is_empty() { let (a, b) = (count(was), count(now)); for (h, of) in hits { if b.get(&h).copied().unwrap_or(0).max(1) > a.get(&h).copied().unwrap_or(0) { out.extend(of); } } }
        }
        // Exactly it, put into a text box, or spread over several.
        let mut nth: HashMap<&str, usize> = HashMap::new(); let mut all = vec![]; let mut boxes = vec![];
        for p in now.iter().filter(|p| p.edit) {
            let k = nth.entry(&p.key).or_default(); let old = was.iter().filter(|o| o.edit && o.key == p.key).nth(*k).map(|o| m.of(&o.text)).unwrap_or_default(); *k += 1; let w = m.of(&p.text); if w == old || w.is_empty() { continue; }
            let d = put(&old, &w); if [d, &w[..]].iter().any(|x| x.len() == m.long && self.salt.hash_one(*x) == m.whole || m.long >= SHORT && !m.common && m.starts.contains(&self.salt.hash_one(*x))) { out.insert(p.of); } all.extend_from_slice(d); boxes.push(p.of);
        }
        if all.len() == m.long && self.salt.hash_one(&all) == m.whole { out.extend(boxes); }
        if !out.is_empty() || new.iter().any(|p| { let l = m.of(&p.text); l.len() >= LINE && self.line(m, p) && !was.iter().any(|o| m.of(&o.text) == l) }) { out.extend(new.iter().filter(|p| self.line(m, p)).map(|p| p.of)); } out
    }
    /// A line of it. Fewer letters could be anything.
    fn line(&self, m: &Mark, p: &Piece) -> bool { let l = m.of(&p.text); l.len() >= 2 * SHORT && l.windows(SHORT).all(|w| m.bits.contains(&self.salt.hash_one(w))) }
    /// Where it still is.
    fn there(&self, s: &Seen, now: &[Piece]) -> HashSet<usize> {
        let m = &s.mark; if m.plain() { let mut o: HashSet<usize> = self.runs(m, &now.iter().collect::<Vec<_>>()).into_iter().flat_map(|r| r.1).collect(); o.extend(now.iter().filter(|p| self.line(m, p) || p.edit && s.keys.contains_key(&p.key) && m.starts.contains(&self.salt.hash_one(m.of(&p.text)))).map(|p| p.of)); return o; }
        now.iter().filter(|p| p.edit && s.keys.get(&p.key).is_some_and(|h| *h != self.salt.hash_one(m.of(&p.text))) && !p.text.is_empty()).map(|p| p.of).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen(l: &[&str]) -> Vec<Piece> { l.iter().enumerate().map(|(of, t)| { let edit = t.starts_with('>'); Piece { of, text: t.trim_start_matches('>').into(), edit, key: if edit { "box".into() } else { String::new() } } }).collect() }
    /// The elements that are hidden after a step.
    fn step(copied: &str, was: &[&str], now: &[&str]) -> Vec<usize> { let mut g = Guard::default(); g.theirs(Some(1), Some(copied)); g.before(screen(was)); let (h, new) = g.look(&screen(now), "a"); assert_eq!(new, !h.is_empty(), "{copied}"); assert_eq!(g.came, new); let mut h: Vec<_> = h.into_iter().collect(); h.sort(); h }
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
    #[test] fn it_stays_hidden_until_it_is_gone_or_allowed() {
        let mut g = Guard::default(); g.theirs(Some(1), Some("hunter2secret")); assert!(!g.unknown(Some(1)) && g.unknown(Some(2)) && g.unknown(None)); g.before(screen(&[">"])); assert_eq!(g.look(&screen(&[">"]), "a").0.len(), 0); let bad = screen(&["title hunter2secret", ">hunter2secret"]);
        assert_eq!((g.look(&bad, "a").0.len(), g.came), (2, true), "also when it comes late"); g.over(); assert!(!g.came); let (h, new) = g.look(&bad, "a"); assert_eq!((h.len(), new, g.came), (2, false, false), "the next goal does not see it either");
        g.look(&screen(&["x"]), "b"); assert_eq!(g.look(&bad, "a").0.len(), 2, "another app was in front"); g.look(&screen(&[">"]), "a"); assert_eq!(g.look(&bad, "a").0.len(), 0, "it was gone, so this is somebody else's doing");
        g.before(screen(&[">"])); g.look(&bad, "a"); assert!(g.came); g.lend(); assert_eq!((g.look(&bad, "a").0.len(), g.came), (0, false)); g.before(screen(&[">"])); assert_eq!(g.look(&bad, "a").0.len(), 0, "allowed"); g.theirs(Some(2), Some("another one")); g.before(screen(&[">"])); assert_eq!(g.look(&screen(&[">another one"]), "a").0.len(), 1, "a yes is for one text only");
        let mut g = Guard::default(); g.theirs(Some(1), Some("ok")); g.before(screen(&[">"])); assert_eq!(g.look(&screen(&[">ok", "ok"]), "a").0.into_iter().collect::<Vec<_>>(), [0]); assert_eq!(g.look(&screen(&[">ok"]), "a").0.len(), 1);
    }
    #[test] fn a_common_word_counts_only_where_it_was_put_in() {
        for t in ["Jakarta", "jakarta", "New York", "Saint-Denis"] { assert_eq!(step(t, &["Q"], &["Q", t, &format!("Weather in {t} today")]), [0usize; 0], "{t} elsewhere"); assert_eq!(step(t, &["Q", ">"], &["Q", &format!(">{t}")]), [1], "{t} in a box"); assert_eq!(step(t, &["Q", ">to "], &["Q", &format!(">to {t}")]), [1]); assert_eq!(step(t, &[t, ">"], &[t, &format!(">{t}")]), [0usize; 0], "{t} could be seen before"); assert_eq!(step(t, &[&format!("From {t} to Bali"), ">"], &[&format!(">{t}")]), [0usize; 0]); }
        assert_eq!(step("ok", &["Save?", "OK", ">"], &["Save?", "OK", ">ok"]), [0usize; 0]); assert_eq!(step("Jakarta", &[">"], &[">Jaka"]), [0usize; 0]); assert_eq!(step("Jakarta", &["Jakartans", ">"], &["Jakartans", ">Jakarta"]), [1], "another word");
        for t in ["Jakarta7", "hunterSecret", "XKCDQZWV", "ab_cdefg", "correcthorsebattery", "one two three", "暗証番号秘密"] { assert_eq!(step(t, &["Q"], &["Q", t]), [1], "{t} is no common word"); }
    }
    #[test] fn a_text_that_comes_late_is_found_after_another_step() {
        let late = |ago: u64| { let mut g = Guard::default(); g.theirs(Some(1), Some("hunter2secret")); g.before(screen(&["a"])); g.look(&screen(&["a"]), "a"); g.watch.as_mut().unwrap().2 = Instant::now().checked_sub(Duration::from_secs(ago)).unwrap(); g.other(); g.look(&screen(&["b", "hunter2secret"]), "a").0.len() }; assert_eq!((late(3), late(30)), (1, 0));
    }
    #[test] fn a_new_driver_hides_it_and_goes_on_watching() {
        let bad = screen(&["x", ">hunter2secret"]); let mut g = Guard::default(); g.theirs(Some(1), Some("hunter2secret")); g.again(bad.clone(), "a"); let (h, new) = g.look(&bad, "a"); assert_eq!((h.len(), new, g.came), (1, false, false), "nobody knows whether a step did that"); assert_eq!(g.look(&screen(&["x", ">hunter2secret", "hunter2secret"]), "a"), (HashSet::from([1, 2]), true));
        let mut g = Guard::default(); g.theirs(Some(1), None); g.again(bad.clone(), "a"); assert_eq!(g.look(&bad, "a").0.len(), 0);
    }
    #[test] fn what_the_agent_wrote_itself_is_no_secret() { let mut g = Guard::default(); g.theirs(Some(1), Some("https://x.y/post")); for k in 0..60 { g.wrote(&format!("word {k}")); } g.wrote("open https://x.y/post now"); g.before(vec![]); assert_eq!(g.look(&screen(&["https://x.y/post"]), "a").0.len(), 0); g.over(); g.before(vec![]); assert_eq!(g.look(&screen(&["https://x.y/post"]), "a").0.len(), 1); assert!(g.was_theirs("https://x.y/post") && !g.was_theirs("https://x.y/pos")); assert_eq!(g.hash("A b"), g.hash("ab")); assert_ne!(Guard::default().hash("ab"), Guard::default().hash("ab"), "salted"); }
}
