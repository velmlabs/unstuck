//! Stops while a model is asked. The server stands in for the model.
use super::*;
use crate::stop::{during, Stop};
use std::{io::Write, net::TcpListener, sync::atomic::AtomicBool, thread::{sleep, spawn}};

/// What the server does with a request.
#[derive(Clone, Debug)]
pub enum Behave { /** Says nothing, ever. */ Silent, /** One piece every 100 ms without an end. */ Pieces, /** 503. */ Busy, /** This plan, once `go` is set. */ Later(Value), /** This plan. */ Now(Value) }
use Behave::*;
/// Does this with the first request, that with the second and so on; the last one stays.
pub struct Server { pub url: String, /** Requests that came. */ pub came: Arc<AtomicUsize>, /** Connections that are open. */ pub open: Arc<AtomicUsize>, pub go: Arc<AtomicBool> }
fn answer(steps: &Value) -> String { json!({"choices": [{"message": {"tool_calls": [{"function": {"name": "plan", "arguments": json!({"steps": steps}).to_string()}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 1000, "completion_tokens": 100}}).to_string() }
impl Server {
    pub fn new(todo: Vec<Behave>) -> Server {
        let l = TcpListener::bind("127.0.0.1:0").unwrap(); let s = Server { url: format!("http://{}", l.local_addr().unwrap()), came: Default::default(), open: Default::default(), go: Default::default() }; let (came, open, go) = (s.came.clone(), s.open.clone(), s.go.clone());
        spawn(move || for s in l.incoming() {
            let mut s = s.unwrap(); open.fetch_add(1, SeqCst); let (came, open, go, todo) = (came.clone(), open.clone(), go.clone(), todo.clone());
            spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap()); let mut n = 0; loop { let mut x = String::new(); if r.read_line(&mut x).unwrap_or(0) == 0 || x == "\r\n" { break; }
                if let Some(v) = x.to_lowercase().strip_prefix("content-length:") { n = v.trim().parse().unwrap(); } } let _ = r.read_exact(&mut vec![0; n]);
                let k = came.fetch_add(1, SeqCst); let mut whole = |v: &Value| { let b = answer(v); let _ = write!(s, "HTTP/1.1 200 X\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{b}", b.len()); };
                match &todo[k.min(todo.len() - 1)] {
                    Silent => {} Now(v) => whole(v), Later(v) => { while !go.load(SeqCst) { sleep(Duration::from_millis(1)); } whole(v) } Busy => { let _ = write!(s, "HTTP/1.1 503 X\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"); }
                    Pieces => { let _ = write!(s, "HTTP/1.1 200 X\r\nContent-Type: text/event-stream\r\n\r\n"); while write!(s, "data: {}\n\n", json!({"choices": [{"index": 0, "delta": {"reasoning": "hm"}}], "usage": {"prompt_tokens": 1000, "completion_tokens": 10}})).is_ok() { sleep(Duration::from_millis(100)); } }
                }
                let _ = s.set_read_timeout(Some(Duration::from_secs(20))); let _ = r.read(&mut [0; 1]); open.fetch_sub(1, SeqCst);
            });
        }); s
    }
    pub fn wait(&self, requests: usize) { until("the request", || self.came.load(SeqCst) >= requests); }
    pub fn closed(&self) { until("the end of all connections", || self.open.load(SeqCst) == 0); }
}
pub fn until(what: &str, f: impl Fn() -> bool) { let end = Instant::now() + Duration::from_secs(5); while !f() { assert!(Instant::now() < end, "still waiting for {what}"); sleep(Duration::from_millis(2)); } }
pub fn chat(url: &str) -> Chat { Chat::new(serde_json::from_value(json!({"api": "openai", "url": url, "model": "m", "key_env": "K", "price_in": 1.0, "price_out": 10.0})).unwrap(), "sekret".into()) }
pub fn jev(url: &str) -> Jev { Jev::new(JevConfig { url: url.into(), model: "jev".into(), key_env: "K".into(), price_in: 1.0, images: true }, "sekret".into()) }
/// An address that takes no more connections and doesn't say so.
#[cfg(target_os = "linux")]
pub struct Deaf(TcpListener, Vec<TcpStream>);
#[cfg(target_os = "linux")]
impl Deaf {
    pub fn new() -> Deaf {
        use std::os::fd::AsRawFd; unsafe extern "C" { fn listen(fd: i32, waiting: i32) -> i32; }
        let l = TcpListener::bind("127.0.0.1:0").unwrap(); assert_eq!(unsafe { listen(l.as_raw_fd(), 0) }, 0); let a = l.local_addr().unwrap(); let mut full = vec![]; while let Ok(s) = TcpStream::connect_timeout(&a, Duration::from_millis(150)) { full.push(s); } Deaf(l, full)
    }
    pub fn url(&self) -> String { assert!(!self.1.is_empty()); format!("http://{}", self.0.local_addr().unwrap()) }
}

fn task() -> Task<'static> { Task { name: "plan", about: "x", rules: "x".into(), text: "x".into(), shots: vec![], quick: false, form: json!({"type": "object"}) } }
fn stop() -> Stop { Stop { flag: Default::default(), file: None } }
/// Asks, stops after `ms`, and gives back how long the end took from then on.
fn cut<T>(s: &Stop, ms: u64, f: impl FnOnce() -> T) -> (T, Duration) {
    let _d = during(Some(s.clone())); s.flag.store(false, SeqCst); let (flag, at) = (s.flag.clone(), Arc::new(Mutex::new(None))); let a = at.clone(); let h = spawn(move || { sleep(Duration::from_millis(ms)); *a.lock().unwrap() = Some(Instant::now()); flag.store(true, SeqCst); });
    let r = f(); let end = Instant::now(); h.join().unwrap(); let at = at.lock().unwrap().unwrap(); assert!(end >= at, "it ended before the stop"); (r, end - at)
}
fn soon(what: &str, t: Duration) { println!("stop {what}: {} ms", t.as_millis()); assert!(t < Duration::from_secs(1), "{what}: {t:?}"); }

#[test] fn a_stop_ends_every_wait_for_a_model() {
    for (what, b) in [("before the first byte", Silent), ("between two pieces", Pieces), ("in the pause between two tries", Busy)] {
        let v = Server::new(vec![b.clone()]); let mut c = chat(&v.url); let (r, t) = cut(&stop(), 150, || c.answer(&task())); assert_eq!(r.unwrap_err(), stop::CANCELLED); soon(what, t); assert_eq!((v.came.load(SeqCst), c.slow), (1, false)); v.closed();
        let cost = stop::unknown_costs(); match b { Pieces => { assert!((c.spent() - 0.0011).abs() < 1e-9, "what was reported counts: {}", c.spent()); assert!(cost.unwrap().contains("counted")); } Silent => { assert_eq!(c.spent(), 0.0); assert!(cost.unwrap().contains("unknown")); } _ => assert_eq!(cost, None) } until("the thread", || leftovers() == 0);
    }
}
#[cfg(target_os = "linux")]
#[test] fn a_stop_while_connecting_leaves_only_a_few_behind() {
    let d = Deaf::new(); let mut c = chat(&d.url()); for k in 0..10 { let (r, t) = cut(&stop(), 60, || c.answer(&task())); assert_eq!(r.unwrap_err(), stop::CANCELLED); if k == 0 { soon("while connecting", t); } assert!(t < Duration::from_secs(1)); assert!(leftovers() <= LEFTOVERS); } assert!(!c.slow);
}
#[test] fn ten_stops_leave_nothing_behind() { let v = Server::new(vec![Silent]); let mut c = chat(&v.url); for _ in 0..10 { assert!(cut(&stop(), 60, || c.answer(&task())).1 < Duration::from_secs(1)); } until("the threads", || leftovers() == 0); v.closed(); assert_eq!(v.came.load(SeqCst), 10); }
#[test] fn everything_that_asks_a_model_can_be_stopped() {
    use crate::ears::{Ears, Omni}; let v = Server::new(vec![Silent]); let mut j = jev(&v.url); let mut o = Omni::new(MusicConfig { url: format!("{}/ai/run/@cf/x/clef", v.url), ..Default::default() }, "K".into());
    let (r, t) = cut(&stop(), 100, || j.judge(json!({}), "?").unwrap()); soon("of a judgement", t); assert!(r.unwrap_err().contains(stop::CANCELLED)); let (r, t) = cut(&stop(), 100, || o.hear("UklG", "calm")); soon("of listening", t); assert!(r.is_err());
    let (r, t) = cut(&stop(), 100, || o.said("UklG")); soon("of understanding speech", t); assert!(r.is_err()); let (r, t) = cut(&stop(), 100, || o.say("hello")); soon("of reading aloud", t); assert!(r.is_err()); v.closed();
}
#[test] fn an_answer_that_comes_with_the_stop_is_thrown_away_but_counted() {
    let v = Server::new(vec![Later(json!([]))]); let mut c = chat(&v.url); let s = stop(); let _d = during(Some(s.clone())); let (go, flag, came) = (v.go.clone(), s.flag.clone(), v.came.clone());
    let h = spawn(move || { until("it", || came.load(SeqCst) == 1); flag.store(true, SeqCst); go.store(true, SeqCst); }); assert_eq!(c.answer(&task()).unwrap_err(), stop::CANCELLED); h.join().unwrap(); if c.spent() == 0.0 { assert!(stop::unknown_costs().is_some()); } else { assert!((c.spent() - 0.002).abs() < 1e-9); }
    assert_eq!(c.answer(&task()).unwrap_err(), stop::CANCELLED); assert_eq!(v.came.load(SeqCst), 1, "after a stop nothing is asked"); s.flag.store(false, SeqCst); assert!(c.answer(&task()).is_ok(), "the next goal asks as usual");
}
