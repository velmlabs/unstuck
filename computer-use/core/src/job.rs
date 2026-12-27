//! Work that takes more than one run. What a run has done is kept while it works, so that another one can go on where it ended.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::{BTreeSet, HashSet}, path::{Path, PathBuf}};

/// The folder for unfinished work, in the folder with the logs, and the most of it that is kept.
const DIR: &str = "unfinished"; const MOST: usize = 20;
/// After so many runs without anything new, work only goes on when the owner names it. Otherwise a schedule could pay for it forever.
const IDLE: usize = 3;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Job {
    pub goal: String, /** When it was last worked on, in microseconds since 1970. */ pub touched: u64, /** How many runs have worked on it. */ pub parts: usize, pub dollars: f64, /** Why the last one ended. Empty when it broke off. */ pub why: String,
    pub done: Vec<String>, /** Watched posts. */ pub posts: Vec<Value>, pub sent: HashSet<String>, pub unfit: HashSet<String>, /** Texts of posts that were watched, so that they can be passed by. */ pub seen: BTreeSet<String>,
    /// Approved actions, which never run twice, and those whose result was not seen.
    pub once: HashSet<String>, pub open: Vec<String>, /** What was written for posts. */ pub drafts: Vec<crate::run::Draft>,
    /// Runs in a row that brought nothing new.
    pub idle: usize,
    #[serde(skip)] file: PathBuf, /** What the runs before this one cost. */ #[serde(skip)] pub before: f64, #[serde(skip)] had: usize,
}
fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64) }
/// Only these ends are final. After any other the work may go on.
fn over(why: &str) -> bool { ["the owner did not approve", "the agent gave up"].iter().any(|w| why.starts_with(w)) }

impl Job {
    /// `dir` is the folder with the logs. Nothing is written before something was done.
    pub fn new(dir: &Path, goal: &str) -> Job { Job { goal: goal.into(), parts: 1, file: dir.join(DIR).join(format!("{}.json", now())), ..Default::default() } }
    /// All unfinished work, that which waited longest first. A file that cannot be read is left alone.
    pub fn all(dir: &Path) -> Vec<Job> {
        let mut l: Vec<Job> = std::fs::read_dir(dir.join(DIR)).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "json"))
            .filter_map(|p| Some(Job { file: p.clone(), ..serde_json::from_str(&std::fs::read_to_string(&p).ok()?).ok()? })).collect(); l.sort_by_key(|j| j.touched); l
    }
    /// The work with this number in the list, or without a number that which waited longest. None when nothing is left.
    pub fn find(dir: &Path, n: Option<&str>) -> Result<Option<Job>, String> {
        let mut l = Job::all(dir); if n.is_none() { l.retain(|j| j.idle < IDLE); } let i = match n { None => 0, Some(n) => n.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|i| *i < l.len()).ok_or(format!("there is no unfinished work {n}; `plan6 unfinished` lists it"))? };
        Ok(if l.is_empty() { None } else { let mut j = l.swap_remove(i); j.parts += 1; j.before = j.dollars; j.had = j.got(); Some(j) })
    }
    /// Watched, sent and approved so far.
    fn got(&self) -> usize { self.posts.len() + self.sent.len() + self.once.len() }
    pub fn save(&mut self) -> Result<(), String> {
        if self.done.is_empty() && self.posts.is_empty() { return Ok(()); } self.touched = now(); let dir = self.file.parent().unwrap(); let new = self.file.with_extension("new"); let fresh = !self.file.exists();
        std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&new, serde_json::to_string(self).unwrap())).and_then(|_| std::fs::rename(&new, &self.file)).map_err(|e| format!("{}: {e}", self.file.display()))?;
        if fresh { let l = Job::all(dir.parent().unwrap()); for j in l.iter().take(l.len().saturating_sub(MOST)) { j.drop(); } } Ok(())
    }
    pub fn drop(&self) { let _ = std::fs::remove_file(&self.file); }
    /// The run has ended. True when there is something to go on with.
    pub fn end(&mut self, stopped: Option<&str>) -> Result<bool, String> { match stopped { Some(w) if !over(w) && !(self.done.is_empty() && self.posts.is_empty()) => { self.why = w.into(); self.idle = if self.got() > self.had { 0 } else { self.idle + 1 }; self.save().map(|_| true) } _ => { self.drop(); Ok(false) } } }
    pub fn list(dir: &Path) -> String {
        let l = Job::all(dir); if l.is_empty() { return "Nothing is unfinished.".into(); }
        l.iter().enumerate().map(|(i, j)| format!("{}. {}\n   {}{} run{} so far, ${:.3}; {}", i + 1, j.goal.lines().next().unwrap_or(""), if j.posts.is_empty() { String::new() } else { format!("{} posts watched, ", j.posts.len()) }, j.parts, if j.parts == 1 { "" } else { "s" }, j.dollars, if j.why.is_empty() { "it broke off" } else { &j.why }) + if j.idle >= IDLE { "\n   The last runs brought nothing new, so it goes on only when you give its number." } else { "" }).collect::<Vec<_>>().join("\n")
    }
    pub fn forget(dir: &Path, n: &str) -> Result<String, String> { let l = Job::all(dir); if n == "all" { l.iter().for_each(Job::drop); return Ok(format!("forgot {}", l.len())); } let j = Job::find(dir, Some(n))?.ok_or("Nothing is unfinished.")?; j.drop(); Ok(format!("forgot: {}", j.goal)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("plan6-job-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
    fn job(d: &Path, goal: &str) -> Job { let mut j = Job::new(d, goal); j.done.push("open app".into()); std::thread::sleep(std::time::Duration::from_millis(3)); j.save().unwrap(); j }

    #[test] fn nothing_done_leaves_nothing_behind() { let d = dir("none"); let mut j = Job::new(&d, "g"); j.save().unwrap(); assert!(!j.end(Some("the spending limit is reached")).unwrap()); assert!(!d.join(DIR).exists()); assert_eq!(Job::find(&d, None).unwrap(), None); assert_eq!(Job::list(&d), "Nothing is unfinished."); }
    #[test] fn the_next_run_gets_everything_and_what_it_cost() {
        let d = dir("next"); let mut j = job(&d, "g"); j.posts.push(serde_json::json!({"id": "1"})); j.sent.insert("sheet 1".into()); j.once.insert("share".into()); j.open.push("tap share".into()); j.dollars = 0.2; assert!(j.end(Some("the spending limit is reached ($0.2)")).unwrap());
        assert!(Job::list(&d).contains("1. g\n   1 posts watched, 1 run so far, $0.200; the spending limit"), "{}", Job::list(&d)); let n = Job::find(&d, None).unwrap().unwrap(); assert_eq!((n.parts, n.before, &n.posts, &n.sent, &n.once, &n.open), (2, 0.2, &j.posts, &j.sent, &j.once, &j.open));
    }
    #[test] fn done_refused_and_given_up_are_over() { for (w, more) in [(None, false), (Some("the owner did not approve: tap \"Share\""), false), (Some("the agent gave up: x"), false), (Some("nobody answered, so this was not done: x"), true), (Some("lost the connection"), true), (Some("cancelled"), true)] { let d = dir("over"); assert_eq!(job(&d, "g").end(w).unwrap(), more, "{w:?}"); assert_eq!(Job::all(&d).len(), usize::from(more)); } }
    #[test] fn what_waited_longest_comes_first_and_takes_turns() {
        let d = dir("turns"); job(&d, "a"); job(&d, "b"); let mut a = Job::find(&d, None).unwrap().unwrap(); assert_eq!(a.goal, "a"); a.end(Some("cancelled")).unwrap(); assert_eq!(Job::find(&d, None).unwrap().unwrap().goal, "b"); assert_eq!(Job::find(&d, Some("2")).unwrap().unwrap().goal, "a");
        for bad in ["0", "3", "x"] { assert!(Job::find(&d, Some(bad)).is_err() && Job::forget(&d, bad).is_err()); } assert_eq!(Job::forget(&d, "1").unwrap(), "forgot: b"); assert_eq!(Job::forget(&d, "all").unwrap(), "forgot 1"); assert!(Job::all(&d).is_empty());
    }
    #[test] fn old_work_makes_room_and_broken_files_are_left_alone() { let d = dir("many"); std::fs::create_dir_all(d.join(DIR)).unwrap(); std::fs::write(d.join(DIR).join("x.json"), "{").unwrap(); for i in 0..MOST + 2 { job(&d, &format!("g{i}")); } let l = Job::all(&d); assert_eq!((l.len(), l[0].goal.as_str()), (MOST, "g2")); assert!(d.join(DIR).join("x.json").exists()); assert!(Job::list(&d).contains("it broke off")); }
    #[test] fn work_that_does_not_get_further_waits_for_the_owner() {
        let d = dir("idle"); job(&d, "g").end(Some("stuck")).unwrap(); for _ in 1..IDLE { Job::find(&d, None).unwrap().unwrap().end(Some("stuck")).unwrap(); } assert_eq!(Job::find(&d, None).unwrap(), None); assert!(Job::list(&d).contains("nothing new"));
        let mut j = Job::find(&d, Some("1")).unwrap().unwrap(); j.posts.push(serde_json::json!({})); j.end(Some("the spending limit is reached")).unwrap(); assert!(Job::find(&d, None).unwrap().is_some());
    }
}
