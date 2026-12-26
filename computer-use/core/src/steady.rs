//! Keeps a device within reach: when the connection breaks or the driver fails, it is made again.
use crate::{device::*, screen::{Kind, Screen, Shot}};
use std::time::Duration;

type Connect = Box<dyn FnMut() -> Result<Box<dyn Device>, String>>;
/// Seconds before each try to connect again.
const WAITS: [u64; 6] = [0, 1, 2, 5, 10, 20];
/// How often one question may break the connection.
const TRIES: usize = 3;
pub struct Steady { connect: Connect, device: Option<Box<dyn Device>>, kind: Kind, /** A new driver counts its screens from 1. These two keep an old number from meaning a new screen. */ base: u64, top: u64, second: Duration }

impl Steady {
    pub fn new(mut connect: Connect) -> Result<Steady, String> { let d = connect()?; Ok(Steady { kind: d.kind(), device: Some(d), connect, base: 0, top: 0, second: Duration::from_secs(1) }) }
    fn again(&mut self, why: &str) -> Result<(), DeviceError> {
        self.device = None; let mut last = String::new(); // the old one has to be gone first
        for w in WAITS { std::thread::sleep(self.second * w as u32); match (self.connect)() { Ok(d) => { self.device = Some(d); self.base = self.top; return Ok(()); } Err(e) => last = e } }
        Err(DeviceError::Lost(format!("{why}; connecting again failed {} times: {last}", WAITS.len())))
    }
    fn seen(&mut self, s: &mut Screen) { s.number += self.base; self.top = self.top.max(s.number); }
    fn refused(&mut self, mut e: DeviceError) -> DeviceError { if let DeviceError::Refused { screen: Some(s), .. } = &mut e { self.seen(s); } e }
    /// For questions that change nothing: ask again after connecting again.
    fn ask<T>(&mut self, f: impl Fn(&mut dyn Device) -> Result<T, DeviceError>) -> Result<T, DeviceError> {
        let mut n = 0;
        loop {
            if self.device.is_none() { self.again("the connection is broken")?; }
            match f(self.device.as_mut().unwrap().as_mut()) { Err(DeviceError::Lost(w)) => { n += 1; if n == TRIES { return Err(DeviceError::Lost(w)); } self.again(&w)?; } Err(e) => return Err(self.refused(e)), Ok(t) => return Ok(t) }
        }
    }
    /// The driver's own number of this screen. None when an earlier driver gave it.
    fn own(&self, number: u64) -> Option<u64> { self.device.as_ref()?; number.checked_sub(self.base).filter(|n| *n > 0) }
}
fn old() -> DeviceError { DeviceError::Refused { code: "old_screen".into(), why: "the connection was made again, so look first".into(), screen: None } }

impl Device for Steady {
    fn kind(&self) -> Kind { self.kind }
    fn look(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { let (mut s, p) = self.ask(|d| d.look(shot))?; self.seen(&mut s); Ok((s, p)) }
    fn view(&mut self, shot: bool) -> Result<(Screen, Option<Shot>), DeviceError> { let (mut s, p) = self.ask(|d| d.view(shot))?; if s.number > 0 { self.seen(&mut s); } Ok((s, p)) }
    fn wait(&mut self, ms: u64) -> Result<Screen, DeviceError> { let mut s = self.ask(|d| d.wait(ms))?; self.seen(&mut s); Ok(s) }
    fn text(&mut self, i: usize, number: u64) -> Result<String, DeviceError> {
        let Some(n) = self.own(number) else { return Err(old()) };
        match self.device.as_mut().unwrap().text(i, n) { Err(DeviceError::Lost(w)) => { self.again(&w)?; Err(old()) } Err(e) => Err(self.refused(e)), r => r }
    }
    /// Never done twice: whoever asked for it hears that it is unknown whether it happened. The connection is made again all the same.
    fn act(&mut self, act: &Act, number: u64, exact: bool) -> Result<Acted, DeviceError> {
        let Some(n) = self.own(number) else { return Err(old()) };
        match self.device.as_mut().unwrap().act(act, n, exact) { Ok(mut a) => { self.seen(&mut a.screen); Ok(a) } Err(DeviceError::Lost(w)) => { self.again(&w)?; Err(DeviceError::Lost(w)) } Err(e) => Err(self.refused(e)) }
    }
    fn apps(&mut self) -> Result<Vec<String>, DeviceError> { self.ask(|d| d.apps()) }
    fn listen(&mut self, ms: u64) -> Result<Sound, DeviceError> { self.ask(|d| d.listen(ms)) }
    fn film(&mut self, ms: u64, every: u64) -> Result<Film, DeviceError> { self.ask(|d| d.film(ms, every)) }
    /// A person sees that a touch did nothing, and touches again.
    fn hand(&mut self, h: &Hand) -> Result<(), DeviceError> { if self.device.is_none() { self.again("the connection is broken")?; } match self.device.as_mut().unwrap().hand(h) { Err(DeviceError::Lost(w)) => self.again(&w), r => r } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    /// What each new connection does: how many calls work before it breaks. Everything that was done, by connection.
    #[derive(Default)] struct Log { works: Vec<usize>, starts: usize, acts: Vec<(usize, u64)> }
    struct Fake { log: Rc<RefCell<Log>>, me: usize, left: usize, n: u64 }
    impl Fake { fn go(&mut self) -> Result<Screen, DeviceError> { if self.left == 0 { return Err(DeviceError::Lost("gone".into())); } self.left -= 1; self.n += 1; Ok(Screen { number: self.n, ..Default::default() }) } }
    impl Device for Fake {
        fn look(&mut self, _: bool) -> Result<(Screen, Option<Shot>), DeviceError> { Ok((self.go()?, None)) }
        fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { self.go() }
        fn text(&mut self, _: usize, n: u64) -> Result<String, DeviceError> { self.go()?; Ok(n.to_string()) }
        fn act(&mut self, _: &Act, n: u64, _: bool) -> Result<Acted, DeviceError> { self.log.borrow_mut().acts.push((self.me, n)); if n != self.n { return Err(DeviceError::Refused { code: "old_screen".into(), why: String::new(), screen: Some(Box::new(self.go()?)) }); } Ok(Acted { screen: self.go()?, changed: true, typed: None }) }
        fn apps(&mut self) -> Result<Vec<String>, DeviceError> { self.go()?; Ok(vec!["app".into()]) }
        fn hand(&mut self, _: &Hand) -> Result<(), DeviceError> { self.go().map(|_| ()) }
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
    #[test] fn hands_go_on_after_a_break() { let (mut s, log) = steady(&[1, 3]); let h = Hand::Key { key: "enter".into() }; for _ in 0..3 { s.hand(&h).unwrap(); } assert_eq!(log.borrow().starts, 2); }
}
