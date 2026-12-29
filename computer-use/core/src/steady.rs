//! Keeps a device within reach: when the connection breaks or the driver fails, it is made again.
use crate::{device::*, screen::{Kind, Screen, Shot}, stop};
use std::{sync::{Arc, Mutex}, time::Duration};

type Connect = Box<dyn FnMut() -> Result<Box<dyn Device>, String>>;
/// Seconds before each try to connect again.
const WAITS: [u64; 6] = [0, 1, 2, 5, 10, 20];
/// How often one question may break the connection.
const TRIES: usize = 3;
/// The eyes of whichever connection there is now.
#[derive(Default)] struct Slot(Mutex<Option<Arc<dyn Eyes>>>);
impl Eyes for Slot { fn peek(&self, fresh: bool) -> Result<Option<([i32; 2], String)>, String> { let e = self.0.lock().unwrap().clone(); e.ok_or("the connection is broken")?.peek(fresh) } }
pub struct Steady { eyes: Arc<Slot>, /** What the cameras see, for a new driver too. */ sight: Option<String>, connect: Connect, device: Option<Box<dyn Device>>, kind: Kind, /** A new driver counts its screens from 1. These two keep an old number from meaning a new screen. */ base: u64, top: u64, second: Duration, /** A person holds a finger or a mouse button down. True when the connection broke since then. */ down: Option<bool> }

impl Steady {
    pub fn new(mut connect: Connect) -> Result<Steady, String> { let mut d = connect()?; Ok(Steady { eyes: Arc::new(Slot(Mutex::new(d.eyes()))), sight: None, kind: d.kind(), device: Some(d), connect, base: 0, top: 0, second: Duration::from_secs(1), down: None }) }
    fn again(&mut self, why: &str) -> Result<(), DeviceError> {
        *self.eyes.0.lock().unwrap() = None; self.device = None; self.down = self.down.map(|_| true); let mut last = String::new(); // the old one has to be gone first
        for w in WAITS { if !stop::nap(self.second * w as u32) { return Err(DeviceError::cancelled()); } match (self.connect)() { Ok(mut d) => {
            if let Some(f) = &self.sight { let _ = d.camera(f); } *self.eyes.0.lock().unwrap() = d.eyes(); self.device = Some(d); self.base = self.top; return Ok(()); } Err(e) if e.contains(crate::marks::BROKEN) => return Err(DeviceError::Lost(e)), /* waiting repairs no file */ Err(e) => last = e } }
        Err(DeviceError::Lost(format!("{why}; connecting again failed {} times: {last}", WAITS.len())))
    }
    fn seen(&mut self, s: &mut Screen) { s.number += self.base; self.top = self.top.max(s.number); }
    fn refused(&mut self, mut e: DeviceError) -> DeviceError { if let DeviceError::Refused { screen: Some(s), .. } = &mut e { self.seen(s); } e }
    /// The last look for a stop, directly before something is done.
    fn go() -> Result<(), DeviceError> { if stop::came() { Err(DeviceError::cancelled()) } else { Ok(()) } }
    /// For questions that change nothing: ask again after connecting again.
    fn ask<T>(&mut self, f: impl Fn(&mut dyn Device) -> Result<T, DeviceError>) -> Result<T, DeviceError> {
        let mut n = 0;
        loop {
            Self::go()?;
            if self.device.is_none() { self.again("the connection is broken")?; }
            match f(self.device.as_mut().unwrap().as_mut()) { Err(DeviceError::Lost(w)) => { n += 1; if n == TRIES { return Err(DeviceError::Lost(w)); } self.again(&w)?; } Err(e) => return Err(self.refused(e)), Ok(t) => return Ok(t) }
        }
    }
    fn done(&mut self, number: u64, f: impl FnOnce(&mut dyn Device, u64) -> Result<Acted, DeviceError>) -> Result<Acted, DeviceError> {
        Self::go()?; let Some(n) = self.own(number) else { return Err(old()) };
        match f(self.device.as_mut().unwrap().as_mut(), n) { Ok(mut a) => { self.seen(&mut a.screen); Ok(a) } Err(DeviceError::Lost(w)) => { self.again(&w)?; Err(DeviceError::Lost(w)) } Err(e) => Err(self.refused(e)) }
    }
    /// The driver's own number of this screen. None when an earlier driver gave it.
    fn own(&self, number: u64) -> Option<u64> { self.device.as_ref()?; number.checked_sub(self.base).filter(|n| *n > 0) }
}
impl Drop for Steady { fn drop(&mut self) { *self.eyes.0.lock().unwrap() = None; } }
fn old() -> DeviceError { DeviceError::Refused { code: "old_screen".into(), why: "the connection was made again, so look first".into(), screen: None } }

impl Device for Steady {
    fn kind(&self) -> Kind { self.kind }
    fn eyes(&mut self) -> Option<Arc<dyn Eyes>> { let has = self.eyes.0.lock().unwrap().is_some(); has.then(|| self.eyes.clone() as _) }
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { let (mut s, p) = self.ask(|d| d.look(shot))?; self.seen(&mut s); Ok((s, p)) }
    fn view(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { let (mut s, p) = self.ask(|d| d.view(shot))?; if s.number > 0 { self.seen(&mut s); } Ok((s, p)) }
    fn wait(&mut self, ms: u64) -> Result<Screen, DeviceError> { let mut s = self.ask(|d| d.wait(ms))?; self.seen(&mut s); Ok(s) }
    fn text(&mut self, i: usize, number: u64) -> Result<String, DeviceError> {
        let Some(n) = self.own(number) else { return Err(old()) };
        match self.device.as_mut().unwrap().text(i, n) { Err(DeviceError::Lost(w)) => { self.again(&w)?; Err(old()) } Err(e) => Err(self.refused(e)), r => r }
    }
    /// Never done twice: whoever asked for it hears that it is unknown whether it happened. The connection is made again all the same.
    fn act(&mut self, act: &Act, number: u64, exact: bool) -> Result<Acted, DeviceError> { self.done(number, |d, n| d.act(act, n, exact)) }
    fn apps(&mut self) -> Result<Vec<String>, DeviceError> { self.ask(|d| d.apps()) }
    fn notices(&mut self, apps: &[String]) -> Result<(Vec<Notice>, usize), DeviceError> { self.ask(|d| d.notices(apps)) }
    fn open_notice(&mut self, apps: &[String], key: &str) -> Result<Screen, DeviceError> { Self::go()?; match self.device.as_mut() { None => { self.again("the connection is broken")?; Err(DeviceError::Lost("the connection was made again".into())) } Some(d) => match d.open_notice(apps, key) { Ok(mut s) => { self.seen(&mut s); Ok(s) } Err(DeviceError::Lost(w)) => { self.again(&w)?; Err(DeviceError::Lost(w)) } Err(e) => Err(self.refused(e)) } } }
    /// A break in the middle loses what was seen, so it is never asked again.
    fn follow(&mut self, apps: Option<&[String]>) -> Result<Vec<Seen>, DeviceError> { if apps.is_some() { return self.ask(|d| d.follow(apps)); } match self.device.as_mut() { None => Err(DeviceError::Lost("the connection broke while you showed it; please show it again".into())), Some(d) => d.follow(None) } }
    /// A new driver knows of no step that copied, so after a break nothing is ours.
    fn clip(&mut self, own: Option<u64>) -> Result<Clip, DeviceError> { self.ask(|d| d.clip(own)) }
    fn ours(&mut self, own: u64) -> Result<(), DeviceError> { self.ask(|d| d.ours(own)) }
    fn lend(&mut self, number: u64) -> Result<(), DeviceError> { self.ask(|d| d.lend(number)) }
    fn unsure(&mut self) -> Result<Unsure, DeviceError> { self.ask(|d| d.unsure()) }
    fn settle(&mut self, ids: &str, yes: bool, texts: &str) -> Result<(), DeviceError> { self.ask(|d| d.settle(ids, yes, texts)) }
    fn whose(&mut self, own: bool) -> Result<(), DeviceError> { self.ask(|d| d.whose(own)) }
    fn forget_clip(&mut self) -> Result<(), DeviceError> { self.ask(|d| d.forget_clip()) }
    fn paste(&mut self, act: &Act, number: u64, exact: bool, clip: u64) -> Result<Acted, DeviceError> { self.done(number, |d, n| d.paste(act, n, exact, clip)) }
    fn quick(&mut self) -> Result<Vec<Tile>, DeviceError> { self.ask(|d| d.quick()) }
    fn switch(&mut self, name: &str, on: bool) -> Result<(Screen, bool), DeviceError> { Self::go()?; match self.device.as_mut() { None => { self.again("the connection is broken")?; Err(DeviceError::Lost("the connection was made again".into())) } Some(d) => match d.switch(name, on) { Ok((mut s, on)) => { self.seen(&mut s); Ok((s, on)) } Err(DeviceError::Lost(w)) => { self.again(&w)?; Err(DeviceError::Lost(w)) } Err(e) => Err(self.refused(e)) } } }
    fn listen(&mut self, ms: u64) -> Result<Sound, DeviceError> { self.ask(|d| d.listen(ms)) }
    fn camera(&mut self, file: &str) -> Result<(), DeviceError> { self.ask(|d| d.camera(file))?; self.sight = Some(file.into()); Ok(()) }
    /// Like a tap, never twice.
    fn hear(&mut self, i: usize, number: u64, ms: u64) -> Result<Sound, DeviceError> { Self::go()?; let Some(n) = self.own(number) else { return Err(old()) }; match self.device.as_mut().unwrap().hear(i, n, ms) { Err(DeviceError::Lost(w)) => { self.again(&w)?; Err(DeviceError::Lost(w)) } Err(e) => Err(self.refused(e)), r => r } }
    fn film(&mut self, ms: u64, every: u64, sound: bool) -> Result<Film, DeviceError> { self.ask(|d| d.film(ms, every, sound)) }
    fn tape(&mut self, ms: u64, sound: bool) -> Result<(), DeviceError> { self.ask(|d| d.tape(ms, sound)) }
    fn unheard(&mut self) { if let Some(d) = self.device.as_mut() { d.unheard(); } }
    /// A recording ends with the connection that it was made over.
    fn taped(&mut self) -> Result<Tape, DeviceError> { match self.device.as_mut() { None => Err(DeviceError::Refused { code: "no_recording".into(), why: "the connection broke during the recording".into(), screen: None }), Some(d) => match d.taped() { Err(DeviceError::Lost(w)) => { self.again(&w)?; Err(DeviceError::Refused { code: "no_recording".into(), why: "the connection broke during the recording".into(), screen: None }) } r => r } } }
    fn untape(&mut self) { if let Some(d) = self.device.as_mut() { d.untape(); } }
    fn snap(&mut self) -> Result<(Screen, Option<Shot>), DeviceError> { let (mut s, p) = self.ask(|d| d.snap())?; self.seen(&mut s); Ok((s, p)) }
    /// Never done twice. A person sees that scrolling or a movement did nothing, but not whether a letter, a key or a tap is missing, so that is told.
    fn hand(&mut self, h: &Hand) -> Result<(), DeviceError> {
        let lost = |code: &str, why: String| Err(DeviceError::Refused { code: code.into(), why, screen: None }); let broke = || lost(BROKE, "the connection broke".into());
        if self.device.is_none() { self.again("the connection is broken")?; } let r = self.device.as_mut().unwrap().hand(h); let up = matches!(h, Hand::Up { .. });
        if let Err(DeviceError::Lost(w)) = &r { self.again(w)?; if up { self.down = None; } return match h { Hand::Text { text } => lost("part_typed", format!("{} letters", text.chars().count())), Hand::Move { .. } | Hand::Wheel { .. } => Ok(()), _ => broke() }; }
        // What went down on the connection before is no tap when it goes up on this one.
        if up && self.down.take() == Some(true) { return broke(); }
        if matches!(h, Hand::Down { .. }) && r.is_ok() { self.down = Some(false); } r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    /// What each new connection does: how many calls work before it breaks. Everything that was done, by connection.
    #[derive(Default)] struct Log { works: Vec<usize>, starts: usize, acts: Vec<(usize, u64)>, shown: Vec<(usize, String)> }
    struct Fake { log: Rc<RefCell<Log>>, me: usize, left: usize, n: u64 }
    impl Fake { fn go(&mut self) -> Result<Screen, DeviceError> { if self.left == 0 { return Err(DeviceError::Lost("gone".into())); } self.left -= 1; self.n += 1; Ok(Screen { number: self.n, ..Default::default() }) } }
    struct One(usize); impl Eyes for One { fn peek(&self, _: bool) -> Result<Option<([i32; 2], String)>, String> { Ok(Some(([1, 1], self.0.to_string()))) } }
    #[test] fn eyes_go_on_with_the_new_connection() { let (mut s, _) = steady(&[1, 9]); let e = s.eyes().unwrap(); let see = || e.peek(true).unwrap().unwrap().1; assert_eq!(see(), "0"); s.wait(1).unwrap(); s.wait(1).unwrap(); assert_eq!(see(), "1"); drop(s); assert!(e.peek(true).is_err()); }
    #[test] fn after_a_stop_nothing_is_done() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst}; let flag = std::sync::Arc::new(AtomicBool::new(false)); let _d = stop::during(Some(stop::Stop { flag: flag.clone(), file: None })); let (mut s, log) = steady(&[99, 99]); let n = s.wait(1).unwrap().number; flag.store(true, SeqCst);
        let no = |r: Result<(), DeviceError>| assert!(r.unwrap_err().is_cancelled()); no(s.act(&Act::Tap { i: 1 }, n, true).map(|_| ())); no(s.wait(1).map(|_| ())); no(s.hear(1, n, 1).map(|_| ())); no(s.switch("wifi", true).map(|_| ())); no(s.open_notice(&[], "k").map(|_| ())); no(s.camera("x")); assert!(log.borrow().acts.is_empty());
        flag.store(false, SeqCst); assert!(s.act(&Act::Tap { i: 1 }, n, true).is_ok());
    }
    impl Device for Fake {
        fn eyes(&mut self) -> Option<Arc<dyn Eyes>> { Some(Arc::new(One(self.me))) }
        fn look(&mut self, _: bool) -> Result<(Screen, Option<Shot>), DeviceError> { Ok((self.go()?, None)) }
        fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { self.go() }
        fn text(&mut self, _: usize, n: u64) -> Result<String, DeviceError> { self.go()?; Ok(n.to_string()) }
        fn act(&mut self, _: &Act, n: u64, _: bool) -> Result<Acted, DeviceError> { self.log.borrow_mut().acts.push((self.me, n)); if n != self.n { return Err(DeviceError::Refused { code: "old_screen".into(), why: String::new(), screen: Some(Box::new(self.go()?)) }); } Ok(Acted { screen: self.go()?, changed: true, typed: None, copied: None, same: false }) }
        fn apps(&mut self) -> Result<Vec<String>, DeviceError> { self.go()?; Ok(vec!["app".into()]) }
        fn hand(&mut self, _: &Hand) -> Result<(), DeviceError> { self.go().map(|_| ()) }
        fn lend(&mut self, _: u64) -> Result<(), DeviceError> { Ok(()) }
        fn camera(&mut self, f: &str) -> Result<(), DeviceError> { self.log.borrow_mut().shown.push((self.me, f.into())); Ok(()) }
        fn hear(&mut self, _: usize, n: u64, _: u64) -> Result<Sound, DeviceError> { self.log.borrow_mut().acts.push((self.me, n)); self.go()?; Ok(Sound { wav: "W".into(), peak: 0.1 }) }
    }
    /// 0 means that this connection cannot be made.
    fn steady(works: &[usize]) -> (Steady, Rc<RefCell<Log>>) {
        let log = Rc::new(RefCell::new(Log { works: works.into(), ..Default::default() })); let l = log.clone();
        let mut s = Steady::new(Box::new(move || { let mut g = l.borrow_mut(); let me = g.starts; g.starts += 1; match g.works.get(me) { Some(0) | None => Err("not there".into()), Some(n) => Ok(Box::new(Fake { log: l.clone(), me, left: *n, n: 0 })) } })).unwrap(); s.second = Duration::ZERO; (s, log)
    }
    const TAP: Act = Act::Tap { i: 1 };
    #[test] fn reading_goes_on_after_a_break_with_new_numbers() {
        let (mut s, log) = steady(&[2, 0, 0, 5]); assert_eq!((s.wait(1).unwrap().number, s.look(false).unwrap().0.number), (1, 2)); assert_eq!(s.wait(1).unwrap().number, 3); assert_eq!(log.borrow().starts, 4); assert_eq!(s.apps().unwrap(), ["app"]);
    }
    #[test] fn an_action_is_never_done_twice() {
        let (mut s, log) = steady(&[1, 5]); let n = s.wait(1).unwrap().number; assert!(matches!(s.act(&TAP, n, true), Err(DeviceError::Lost(w)) if w == "gone")); assert_eq!((log.borrow().acts.len(), log.borrow().starts), (1, 2));
        assert!(matches!(s.act(&TAP, n, true), Err(DeviceError::Refused { code, .. }) if code == "old_screen")); assert_eq!(log.borrow().acts.len(), 1, "an old number never reaches the new driver");
        let n = s.wait(1).unwrap().number; assert_eq!(n, 2); assert_eq!(s.act(&TAP, n, false).unwrap().screen.number, 3); assert_eq!(log.borrow().acts[1], (1, 1), "the new driver gets its own number");
        assert!(matches!(s.act(&TAP, 9, false), Err(DeviceError::Refused { screen: Some(s), .. }) if s.number == 4)); assert_eq!(s.text(1, 3).unwrap(), "2");
    }
    #[test] fn a_text_from_an_old_screen_is_not_read() { let (mut s, _) = steady(&[1, 5]); let n = s.wait(1).unwrap().number; for _ in 0..2 { assert!(matches!(s.text(1, n), Err(DeviceError::Refused { code, .. }) if code == "old_screen")); } }
    #[test] fn it_does_not_try_forever() {
        let (mut s, log) = steady(&[1]); s.wait(1).unwrap(); assert!(matches!(s.wait(1), Err(DeviceError::Lost(w)) if w.contains("6 times") && w.contains("not there"))); assert_eq!(log.borrow().starts, 1 + WAITS.len());
        let (mut s, log) = steady(&[1; 20]); s.wait(1).unwrap(); s.wait(1).unwrap(); // each connection answers once
        for d in 0..3 { log.borrow_mut().works[d + 3] = 1; } assert!(s.wait(1).is_ok()); assert!(Steady::new(Box::new(|| Err("no".into()))).is_err());
    }
    #[test] fn a_damaged_file_is_told_at_once() {
        // Nobody repairs it by waiting. The connection works once, and then the file is damaged.
        let (n, m) = (Rc::new(RefCell::new(0)), format!("{}: /home/ana/.local/state/plan6/all.marks: it is damaged", crate::marks::BROKEN)); let (c, e) = (n.clone(), m.clone()); let mut s = Steady::new(Box::new(move || { *c.borrow_mut() += 1; if *c.borrow() > 1 { return Err(e.clone()); } Ok(Box::new(Fake { log: Default::default(), me: 0, left: 1, n: 0 })) })).unwrap(); s.wait(1).unwrap();
        let t = std::time::Instant::now(); assert!(matches!(s.wait(1), Err(DeviceError::Lost(w)) if w == m)); assert!(t.elapsed() < Duration::from_millis(900)); assert_eq!(*n.borrow(), 2);
    }
    #[test] fn a_new_driver_shows_the_camera_the_same_and_a_message_is_not_played_twice() {
        let (mut s, log) = steady(&[1, 5]); s.camera("f").unwrap(); let n = s.wait(1).unwrap().number; assert!(matches!(s.hear(1, n, 9), Err(DeviceError::Lost(_)))); assert_eq!(log.borrow().shown, [(0, "f".to_string()), (1, "f".into())]); assert!(matches!(s.hear(1, n, 9), Err(DeviceError::Refused { code, .. }) if code == "old_screen")); assert_eq!(log.borrow().acts.len(), 1);
        let n = s.wait(1).unwrap().number; assert_eq!(s.hear(1, n, 9).unwrap().wav, "W");
    }
    #[test] fn letters_lost_in_a_break_are_told() { let (mut s, log) = steady(&[1, 3]); let h = Hand::Text { text: "abc".into() }; s.hand(&h).unwrap(); let e = s.hand(&h).unwrap_err(); assert!(matches!(&e, DeviceError::Refused { code, why, .. } if code == "part_typed" && why.starts_with("3 ")), "{e:?}"); s.hand(&h).unwrap(); assert_eq!(log.borrow().starts, 2); }
    #[test] fn hands_go_on_after_a_break() {
        // Never pressed twice, but told: nobody can say whether the message was sent.
        let broke = |r: Result<(), DeviceError>| matches!(r, Err(DeviceError::Refused { code, .. }) if code == BROKE); let at = |k: &str| { let (x, y, button) = (1, 2, None); match k { "down" => Hand::Down { x, y, button }, "up" => Hand::Up { x, y, button }, "move" => Hand::Move { x, y }, _ => Hand::Key { key: k.into() } } };
        for h in [Hand::Key { key: "enter".into() }, Hand::Keys { keys: "ctrl+s".into() }, at("down")] { let (mut s, log) = steady(&[1, 3]); assert_eq!([s.hand(&h), s.hand(&h), s.hand(&h)].map(broke), [false, true, false]); assert_eq!(log.borrow().starts, 2); }
        // The finger was down when it broke, so it is no tap, whatever noticed the break first. A movement alone is seen.
        for (works, l) in [([2, 9], ["wait", "down", "up", "down", "up"]), ([2, 9], ["wait", "down", "move", "up", "enter"]), ([2, 9], ["wait", "down", "wait", "up", "enter"])] { let (mut s, _) = steady(&works); let r: Vec<_> = l.iter().map(|k| if *k == "wait" { s.wait(1).unwrap(); false } else { broke(s.hand(&at(k))) }).collect(); let lost = l.iter().position(|k| *k == "up").unwrap(); assert_eq!(r, (0..5).map(|k| k == lost).collect::<Vec<_>>(), "{l:?}"); }
        let (mut s, _) = steady(&[1, 9]); s.wait(1).unwrap(); assert!(s.hand(&at("move")).is_ok() && s.hand(&at("up")).is_ok());
        // A connection that was gone before is made first, and then nothing is lost.
        let (mut s, _) = steady(&[1, 9]); s.wait(1).unwrap(); s.device = None; assert!(s.hand(&at("enter")).is_ok());
    }
}
