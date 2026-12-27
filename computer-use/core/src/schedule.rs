//! Goals that are worked on at set times. `plan6 schedule run` stays open and starts each one as a run of its own.
use jiff::{civil::{DateTime, Time, Weekday}, tz::TimeZone, Span, Timestamp, ZonedDateTime};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::{Path, PathBuf}};

/// A start that was missed by more than this, because the computer was off or the device was busy, is skipped.
const LATE: i64 = 3600;
/// When a run could not even begin, it is tried again after so many seconds.
const AGAIN: i64 = 60;

#[derive(Clone, Debug, PartialEq)]
enum When { Days(Vec<Weekday>, Time), Every(i64), Once(DateTime) }
const DAYS: [(&str, Weekday); 7] = [("mon", Weekday::Monday), ("tue", Weekday::Tuesday), ("wed", Weekday::Wednesday), ("thu", Weekday::Thursday), ("fri", Weekday::Friday), ("sat", Weekday::Saturday), ("sun", Weekday::Sunday)];
const HELP: &str = "write it like \"08:00\" (every day), \"weekdays 08:00\", \"mon,thu 18:30\", \"every 30m\", \"every 2h\" or \"2027-01-31 08:00\" (once)";

impl When {
    fn parse(s: &str) -> Result<When, String> {
        let t = s.trim().to_lowercase(); let bad = || format!("\"{s}\" is not a time I understand; {HELP}");
        let clock = |c: &str| -> Option<Time> { let (h, m) = c.split_once(':')?; if h.is_empty() || h.len() > 2 || m.len() != 2 || !(h.to_string() + m).bytes().all(|b| b.is_ascii_digit()) { return None; } Time::new(h.parse().ok()?, m.parse().ok()?, 0, 0).ok() };
        if let Some(n) = t.strip_prefix("every ").map(str::trim).filter(|n| n.starts_with(|c: char| c.is_ascii_digit())) {
            let (n, unit) = n.split_at(n.find(|c: char| !c.is_ascii_digit()).ok_or_else(bad)?); let unit = match unit.trim() { "m" | "min" | "minutes" => 60, "h" | "hour" | "hours" => 3600, _ => return Err(bad()) };
            let s = n.parse::<i64>().ok().and_then(|n| n.checked_mul(unit)).ok_or_else(bad)?; return if (300..=7 * 86400).contains(&s) { Ok(When::Every(s)) } else { Err("between 5 minutes and a week, please: every run costs money".into()) };
        }
        let (day, time) = t.rsplit_once(' ').unwrap_or(("daily", &t)); let time = clock(time).ok_or_else(bad)?;
        Ok(match day.trim() {
            "daily" | "every day" => When::Days(DAYS.map(|d| d.1).to_vec(), time), "weekdays" => When::Days(DAYS[..5].iter().map(|d| d.1).collect(), time), "weekends" => When::Days(DAYS[5..].iter().map(|d| d.1).collect(), time),
            d => match d.parse::<jiff::civil::Date>() { Ok(d) => When::Once(d.to_datetime(time)), Err(_) => When::Days(d.split(',').map(|x| DAYS.iter().find(|d| d.0 == x.trim()).map(|d| d.1)).collect::<Option<_>>().ok_or_else(bad)?, time) },
        })
    }
    /// The first start after `from`, in seconds since 1970.
    fn next(&self, from: i64, tz: &TimeZone) -> Option<i64> {
        let at = |d: DateTime| d.to_zoned_datetime(tz.clone()).ok().map(|z| z.timestamp().as_second()).filter(|t| *t > from);
        match self {
            When::Every(s) => Some(from + s), When::Once(d) => at(*d),
            When::Days(days, time) => { let d = Timestamp::from_second(from).ok()?.to_zoned_datetime(tz.clone()).date(); (0..9).filter_map(|n| d.checked_add(Span::new().days(n)).ok()).filter(|d| days.contains(&d.weekday())).find_map(|d| at(d.to_datetime(*time))) }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Job { pub id: u64, pub when: String, pub goal: String, /** Starts before this are over. Seconds since 1970. */ from: i64, /** How the last one went. */ #[serde(default)] pub last: String }
/// How a run ended.
pub enum Ran { /** What it said, in one line. */ Ended(String), /** It never began: the device is busy or not there. */ NotNow(String) }
pub struct Schedule { dir: PathBuf, tz: TimeZone, /** Not before this, after a run that could not begin. */ wait: HashMap<u64, i64> }

fn held(dir: &Path, name: &str) -> Result<std::fs::File, String> { std::fs::File::create(dir.join(name)).map_err(|e| format!("{}: {e}", dir.display())) }
/// Seconds since 1970.
pub fn seconds() -> i64 { Timestamp::now().as_second() }
/// Local time, for people and for the planning model.
pub fn now() -> String { ZonedDateTime::now().strftime("%A, %Y-%m-%d %H:%M").to_string() }

impl Schedule {
    /// `dir` is the folder with the logs.
    pub fn new(dir: &Path) -> Schedule { Schedule { dir: dir.into(), tz: TimeZone::system(), wait: HashMap::new() } }
    fn file(&self) -> PathBuf { self.dir.join("schedule.json") }
    fn read(&self) -> Result<Vec<Job>, String> {
        let f = self.file(); match std::fs::read_to_string(&f) { Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{} cannot be read: {e}. Repair or delete it", f.display())), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]), Err(e) => Err(format!("{}: {e}", f.display())) }
    }
    /// Change the list while no one else does.
    fn change<R>(&self, f: impl FnOnce(&mut Vec<Job>) -> Result<R, String>) -> Result<R, String> {
        let l = held(&self.dir, "schedule.edit")?; l.lock().map_err(|e| e.to_string())?; let mut jobs = self.read()?; let r = f(&mut jobs)?; let new = self.dir.join("schedule.new");
        std::fs::write(&new, serde_json::to_string_pretty(&jobs).unwrap()).and_then(|_| std::fs::rename(&new, self.file())).map_err(|e| format!("{}: {e}", self.file().display()))?; Ok(r)
    }
    fn show(&self, t: i64) -> String { Timestamp::from_second(t).map_or(String::new(), |t| t.to_zoned_datetime(self.tz.clone()).strftime("%a %Y-%m-%d %H:%M").to_string()) }

    pub fn add(&self, when: &str, goal: &str, now: i64) -> Result<String, String> {
        let w = When::parse(when)?; if goal.trim().is_empty() { return Err("the goal is empty".into()); } let next = w.next(now, &self.tz).ok_or("that time is over")?;
        let id = self.change(|l| { let id = l.iter().map(|j| j.id).max().unwrap_or(0) + 1; l.push(Job { id, when: when.trim().into(), goal: goal.trim().into(), from: now, last: String::new() }); Ok(id) })?;
        Ok(format!("{id}. {when}: {}\nFirst start: {}, while `plan6 schedule run` is open.", goal.trim(), self.show(next)))
    }
    /// Whether `when` can be used.
    pub fn good(&self, when: &str, now: i64) -> Result<(), String> { When::parse(when)?.next(now, &self.tz).map(|_| ()).ok_or(format!("\"{when}\" is over already")) }
    pub fn has(&self, id: &str) -> Result<bool, String> { Ok(self.read()?.iter().any(|j| j.id.to_string() == id)) }
    /// Whoever has this starts the goals. Only one program can.
    pub fn hold(&self) -> Result<std::fs::File, String> { let l = held(&self.dir, "schedule.lock")?; l.try_lock().map_err(|_| "`plan6 schedule run` or `plan6 chat` is open already".to_string())?; Ok(l) }
    pub fn remove(&self, id: &str) -> Result<String, String> { self.change(|l| { let k = id.parse::<u64>().ok().and_then(|n| l.iter().position(|j| j.id == n)).ok_or(format!("there is no {id}; `plan6 schedule` lists them"))?; let j = l.remove(k); Ok(format!("removed: {}", j.goal)) }) }
    pub fn list(&self) -> Result<String, String> {
        let l = self.read()?; if l.is_empty() { return Ok("Nothing is scheduled.".into()); }
        Ok(l.iter().map(|j| format!("{}. {}: {}\n   next: {}{}", j.id, j.when, j.goal, When::parse(&j.when).ok().and_then(|w| w.next(j.from, &self.tz)).map_or("never, it is over".into(), |t| self.show(t)), if j.last.is_empty() { String::new() } else { format!("\n   last: {}", j.last) })).collect::<Vec<_>>().join("\n"))
    }

    /// Start what is due, one after the other. `clock` gives the time, `start` does the work, `say` tells the owner.
    pub fn tick(&mut self, clock: &dyn Fn() -> i64, start: &mut dyn FnMut(&Job) -> Ran, say: &mut dyn FnMut(String)) -> Result<(), String> {
        for j in self.read()? {
            let now = clock(); let Ok(w) = When::parse(&j.when) else { if self.wait.insert(j.id, i64::MAX).is_none() { say(format!("{}. {} is not a time I understand, so it never starts", j.id, j.when)); } continue };
            let Some(mut due) = w.next(j.from, &self.tz).filter(|t| *t <= now) else { continue }; if self.wait.get(&j.id).is_some_and(|t| now < *t) { continue; }
            if !matches!(w, When::Every(_)) { while let Some(t) = w.next(due, &self.tz).filter(|t| *t <= now) { due = t; } } // only the newest of several missed ones counts
            let set = |s: &Schedule, from: i64, last: Option<String>| s.change(|l| { if let Some(x) = l.iter_mut().find(|x| x.id == j.id && x.goal == j.goal) { x.from = from; if let Some(t) = last { x.last = t; } } Ok(()) });
            if now - due > LATE { let t = format!("{} was missed, because nothing ran at that time or the device was not free", self.show(due)); set(self, now, Some(t.clone()))?; self.wait.remove(&j.id); say(format!("{}. {t}: {}", j.id, j.goal)); continue; }
            // Written first: whatever happens during a run, it does not start a second time.
            set(self, now, Some(format!("started {}, and has not reported back", self.show(now))))?; say(format!("{}. {} starting: {}", j.id, self.show(now), j.goal));
            match start(&j) {
                Ran::Ended(t) => { self.wait.remove(&j.id); set(self, now, Some(format!("{}: {}", self.show(now), t.lines().next().unwrap_or("").chars().take(300).collect::<String>())))?; }
                Ran::NotNow(t) => { self.wait.insert(j.id, clock() + AGAIN); set(self, j.from, Some(format!("{}: could not begin: {t}", self.show(now))))?; say(format!("{}. could not begin, trying again in a minute: {t}", j.id)); }
            }
        }
        Ok(())
    }
    /// Stay open and start each goal at its time. `plan6` is this program with its settings.
    pub fn run(&mut self, plan6: &dyn Fn(&str) -> std::process::Command, say: &mut dyn FnMut(String)) -> Result<(), String> {
        let _l = self.hold()?;
        say(format!("It is {} here. Waiting for the next start; leave this open. Ctrl-C to leave.\n{}", now(), self.list()?));
        loop { self.tick(&|| Timestamp::now().as_second(), &mut |j| work(plan6(&j.goal), &mut |l| println!("{l}"), true), say)?; std::thread::sleep(std::time::Duration::from_secs(1)); }
    }
}
/// One run as a program of its own. `see` gets each line of its output; what it says at its end comes back. `loud` passes on its remarks too.
pub(crate) fn work(mut c: std::process::Command, see: &mut dyn FnMut(&str), loud: bool) -> Ran {
    use std::io::{BufRead, BufReader}; use std::process::Stdio;
    let mut p = match c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() { Ok(p) => p, Err(e) => return Ran::NotNow(e.to_string()) };
    let err = p.stderr.take().unwrap(); let e = std::thread::spawn(move || { let mut last = String::new(); for l in BufReader::new(err).lines().map_while(Result::ok) { if loud { eprintln!("{l}"); }
    if !l.trim().is_empty() { last = l; } } last });
    let mut end = String::new();
    for l in BufReader::new(p.stdout.take().unwrap()).lines().map_while(Result::ok) { see(&l); if ["Done", "Stopped"].iter().any(|w| l.starts_with(w)) { end = l; } else if !end.is_empty() && !l.starts_with("This can go on where it ended") { end = format!("{end}\n{l}"); } }
    let code = p.wait().ok().and_then(|s| s.code()); let e = e.join().unwrap_or_default(); let short = |t: &str| t.chars().take(300).collect::<String>();
    if code == Some(2) { Ran::NotNow(short(&crate::told::begin(e.trim_start_matches("plan6: ")))) } else if end.is_empty() { Ran::Ended("it broke off".into()) } else { Ran::Ended(end.trim_end().chars().take(4000).collect()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    fn schedule(name: &str) -> Schedule { let d = std::env::temp_dir().join(format!("plan6-schedule-{name}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); Schedule { dir: d, tz: TimeZone::get("Asia/Jakarta").unwrap(), wait: HashMap::new() } }
    /// Local time in Jakarta, which is 7 hours ahead.
    fn t(s: &str) -> i64 { s.parse::<DateTime>().unwrap().to_zoned_datetime(TimeZone::get("Asia/Jakarta").unwrap()).unwrap().timestamp().as_second() }
    /// The starts at each of these times.
    fn ticks(s: &mut Schedule, times: &[&str], ran: &dyn Fn() -> Ran) -> Vec<String> { let out = RefCell::new(vec![]); for x in times { s.tick(&|| t(x), &mut |j| { out.borrow_mut().push(format!("{} {}", &x[11..16], j.goal)); ran() }, &mut |_| ()).unwrap(); } out.into_inner() }
    fn ok() -> Ran { Ran::Ended("Done: ok".into()) }

    #[test] fn times_are_understood_or_refused() {
        let z = TimeZone::get("Asia/Jakarta").unwrap(); let now = t("2026-12-26 09:00"); // a Saturday
        for (w, next) in [("08:00", "2026-12-27 08:00"), ("9:01", "2026-12-26 09:01"), ("Daily 09:00", "2026-12-27 09:00"), ("every day 10:00", "2026-12-26 10:00"), ("weekdays 08:00", "2026-12-28 08:00"), ("weekends 08:00", "2026-12-27 08:00"), ("Mon, thu 18:30", "2026-12-28 18:30"), ("sat 08:00", "2027-01-02 08:00"), ("every 30m", "2026-12-26 09:30"), ("every 2 hours", "2026-12-26 11:00"), ("2027-01-31 00:00", "2027-01-31 00:00")] { assert_eq!(When::parse(w).unwrap().next(now, &z), Some(t(next)), "{w}"); }
        for w in ["", "8", "25:00", "08:60", "8:0", "+8:00", "noon", "someday 08:00", "every 1m", "every 9999999999999999999h", "every 30", "every 3 weeks", "2026-13-01 08:00", "2026-12-26"] { assert!(When::parse(w).is_err(), "{w}"); } assert_eq!(When::parse("2026-12-26 08:00").unwrap().next(now, &z), None);
    }
    #[test] fn the_clock_may_change_in_between() { let z = TimeZone::get("Europe/Berlin").unwrap(); let at = |s: &str| s.parse::<DateTime>().unwrap().to_zoned_datetime(z.clone()).unwrap().timestamp().as_second(); let w = When::parse("08:00").unwrap(); assert_eq!(w.next(at("2027-03-27 08:00"), &z), Some(at("2027-03-28 08:00"))); assert_eq!(at("2027-03-28 08:00") - at("2027-03-27 08:00"), 23 * 3600); assert!(When::parse("02:30").unwrap().next(at("2027-03-28 00:00"), &z).unwrap() < at("2027-03-28 04:00")); }
    #[test] fn starts_once_at_its_time_each_day() {
        let mut s = schedule("daily"); assert!(s.add("08:00", " offers ", t("2026-12-26 09:00")).unwrap().contains("First start: Sun 2026-12-27 08:00"));
        assert_eq!(ticks(&mut s, &["2026-12-26 09:01", "2026-12-27 07:59", "2026-12-27 08:00", "2026-12-27 08:01", "2026-12-27 09:30", "2026-12-28 08:00"], &ok), ["08:00 offers", "08:00 offers"]); assert!(s.list().unwrap().contains("next: Tue 2026-12-29 08:00\n   last: Mon 2026-12-28 08:00: Done: ok"), "{}", s.list().unwrap());
    }
    #[test] fn a_little_late_still_counts_and_much_too_late_does_not() {
        let mut s = schedule("late"); s.add("08:00", "a", t("2026-12-20 09:00")).unwrap(); assert_eq!(ticks(&mut s, &["2026-12-26 08:40", "2026-12-26 08:41"], &ok), ["08:40 a"], "only once, however many were missed");
        assert!(ticks(&mut s, &["2026-12-27 12:00"], &ok).is_empty()); assert!(s.list().unwrap().contains("last: Sun 2026-12-27 08:00 was missed")); assert_eq!(ticks(&mut s, &["2026-12-28 08:00"], &ok), ["08:00 a"]);
    }
    #[test] fn once_is_once_and_every_counts_from_the_last() {
        let mut s = schedule("once"); s.add("2026-12-26 10:00", "a", t("2026-12-26 09:00")).unwrap(); s.add("every 30m", "b", t("2026-12-26 09:50")).unwrap(); assert_eq!(ticks(&mut s, &["2026-12-26 10:00", "2026-12-26 10:10", "2026-12-26 10:25", "2026-12-26 10:50", "2026-12-26 10:55"], &ok), ["10:00 a", "10:25 b", "10:55 b"]);
        assert!(s.list().unwrap().contains("never, it is over")); assert!(s.add("2026-12-26 08:00", "x", t("2026-12-26 09:00")).is_err());
    }
    #[test] fn a_run_that_could_not_begin_is_tried_again_each_minute_for_an_hour() {
        let mut s = schedule("busy"); s.add("08:00", "a", t("2026-12-26 07:00")).unwrap(); let n = Cell::new(0); let busy = || { n.set(n.get() + 1); if n.get() < 3 { Ran::NotNow("busy".into()) } else { ok() } };
        assert_eq!(ticks(&mut s, &["2026-12-26 08:00:00", "2026-12-26 08:00:30", "2026-12-26 08:01:00", "2026-12-26 08:02:00", "2026-12-26 08:03:00"], &busy), ["08:00 a", "08:01 a", "08:02 a"]);
        assert_eq!(ticks(&mut s, &["2026-12-27 08:00", "2026-12-27 09:01", "2026-12-27 09:05"], &|| Ran::NotNow("off".into())), ["08:00 a"]); assert!(s.list().unwrap().contains("was missed"));
    }
    #[test] fn a_run_that_dies_halfway_does_not_start_again() {
        let mut s = schedule("dies"); s.add("08:00", "post it", t("2026-12-26 07:00")).unwrap(); let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.tick(&|| t("2026-12-26 08:00"), &mut |_| panic!("power cut"), &mut |_| ()))); assert!(r.is_err());
        s.wait.clear(); assert!(ticks(&mut s, &["2026-12-26 08:01", "2026-12-26 08:30"], &ok).is_empty()); assert!(s.list().unwrap().contains("has not reported back"));
    }
    #[test] fn the_list_can_change_while_something_runs() {
        let mut s = schedule("edit"); let now = t("2026-12-26 07:00"); s.add("08:00", "a", now).unwrap(); s.add("08:00", "b", now).unwrap(); let other = Schedule { dir: s.dir.clone(), tz: s.tz.clone(), wait: HashMap::new() };
        s.tick(&|| t("2026-12-26 08:00"), &mut |j| { if j.goal == "a" { other.remove("1").unwrap(); other.add("09:00", "c", now).unwrap(); } ok() }, &mut |_| ()).unwrap(); let l = s.list().unwrap(); assert!(!l.contains(": a") && l.contains("2. 08:00: b") && l.contains("3. 09:00: c"), "{l}"); for bad in ["1", "x", "9"] { assert!(s.remove(bad).is_err()); }
    }
    #[test] fn bad_files_and_empty_goals_are_refused() { let mut s = schedule("bad"); assert!(s.add("08:00", " ", 0).is_err()); assert_eq!(s.list().unwrap(), "Nothing is scheduled."); std::fs::write(s.file(), "[{").unwrap(); assert!(s.add("08:00", "x", 0).unwrap_err().contains("Repair or delete")); assert_eq!(std::fs::read_to_string(s.file()).unwrap(), "[{");
        std::fs::write(s.file(), r#"[{"id":1,"when":"soon","goal":"x","from":0}]"#).unwrap(); let mut said = vec![]; for _ in 0..3 { s.tick(&|| 99, &mut |_| panic!(), &mut |t| said.push(t)).unwrap(); } assert_eq!(said.len(), 1); }
    #[test] fn only_one_may_be_open() { let mut s = schedule("two"); let l = held(&s.dir, "schedule.lock").unwrap(); l.try_lock().unwrap(); assert!(s.run(&|_| unreachable!(), &mut |_| ()).unwrap_err().contains("open already")); }
    #[cfg(unix)] #[test] fn the_end_of_a_run_is_told() {
        let sh = |s: &str| { let mut c = std::process::Command::new("sh"); c.args(["-c", s]); match work(c, &mut |_| (), true) { Ran::Ended(t) => format!("ended {t}"), Ran::NotNow(t) => format!("not now {t}") } };
        assert_eq!(sh("echo '{\"did\":1}'; echo; echo 'Done: 3 offers'"), "ended Done: 3 offers"); assert_eq!(sh("echo 'Stopped: no'; exit 1"), "ended Stopped: no"); assert_eq!(sh("echo 'plan6: another agent is already using this device' >&2; exit 2"), "not now another agent is already using this device"); assert_eq!(sh("kill -9 $$"), "ended it broke off");
        assert!(matches!(work(std::process::Command::new("/no/such"), &mut |_| (), true), Ran::NotNow(_)));
    }
}
