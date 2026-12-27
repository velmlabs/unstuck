//! A stop that counts at once, also while something is waited for. Whoever works on a goal says so with `during`; what waits on the same thread then looks for the stop by itself.
use std::{cell::RefCell, path::PathBuf, sync::{atomic::{AtomicBool, Ordering::SeqCst}, Arc}, time::{Duration, Instant}};

/// What a call that was broken off says instead of an answer.
pub const CANCELLED: &str = "cancelled";
/// How often is looked.
pub(crate) const TICK: Duration = Duration::from_millis(50);

/// The two ways a stop can come: a flag in this program, and a file that another window writes.
#[derive(Clone)]
pub struct Stop { pub flag: Arc<AtomicBool>, pub file: Option<PathBuf> }
impl Stop { pub fn came(&self) -> bool { self.flag.load(SeqCst) || self.file.as_ref().is_some_and(|f| f.exists()) } }

thread_local! { static NOW: RefCell<Option<Stop>> = const { RefCell::new(None) }; static BROKEN: RefCell<Vec<bool>> = const { RefCell::new(vec![]) }; }
/// Until this is dropped, the stop counts for everything that this thread waits for.
pub struct During(Option<Stop>);
pub fn during(s: Option<Stop>) -> During { BROKEN.with(|b| b.borrow_mut().clear()); During(NOW.with(|n| n.replace(s))) }
impl Drop for During { fn drop(&mut self) { NOW.with(|n| *n.borrow_mut() = self.0.take()); } }

/// For a thread that helps with the same work.
pub fn now() -> Option<Stop> { NOW.with(|n| n.borrow().clone()) }
pub fn came() -> bool { NOW.with(|n| n.borrow().as_ref().is_some_and(Stop::came)) }
/// Waits. False when a stop came first.
pub fn nap(t: Duration) -> bool { let end = Instant::now() + t; loop { if came() { return false; } let left = end.saturating_duration_since(Instant::now()); if left.is_zero() { return true; } std::thread::sleep(left.min(TICK)); } }

/// A request was broken off. `told` says whether the server had reported what it used until then.
pub(crate) fn broke(told: bool) { BROKEN.with(|b| b.borrow_mut().push(told)); }
/// What the log has to say about the costs of requests that were broken off.
pub fn unknown_costs() -> Option<&'static str> { let b = BROKEN.with(|b| std::mem::take(&mut *b.borrow_mut())); if b.is_empty() { None } else if b.contains(&false) { Some("a request to a model was broken off by the stop before it said what it used, so its cost is unknown") } else { Some("a request to a model was broken off by the stop; what it had reported by then is counted, the rest of its cost is unknown") } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_nap_ends_with_the_stop_and_only_on_this_thread() {
        let s = Stop { flag: Default::default(), file: Some(std::env::temp_dir().join(format!("plan6-stop-{}", std::process::id()))) }; let file = s.file.clone().unwrap(); let f = s.flag.clone(); assert!(nap(Duration::from_millis(1)));
        let d = during(Some(s.clone())); assert!(!came() && nap(Duration::from_millis(1))); std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(80)); f.store(true, SeqCst); }); let t = Instant::now(); assert!(!nap(Duration::from_secs(20)) && t.elapsed() < Duration::from_secs(1)); assert!(!std::thread::spawn(came).join().unwrap());
        { let _inner = during(None); assert!(!came()); } assert!(came()); s.flag.store(false, SeqCst); assert!(!came()); std::fs::write(&file, "").unwrap(); assert!(came(), "the file alone is enough"); std::fs::remove_file(&file).unwrap(); drop(d); s.flag.store(true, SeqCst); assert!(!came());
    }
    #[test] fn costs_that_nobody_knows_are_said() { let _d = during(None); assert_eq!(unknown_costs(), None); broke(true); assert!(unknown_costs().unwrap().contains("counted")); broke(true); broke(false); assert!(unknown_costs().unwrap().contains("before it said")); assert_eq!(unknown_costs(), None); }
}
