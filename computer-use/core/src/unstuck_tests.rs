use super::*;
use std::{net::TcpListener, sync::mpsc, thread};
use tungstenite::handshake::server::{Request, Response};

fn question(choices: &[&str]) -> Page { Page::Question { text: "Allow this?".into(), details: "a long text ".repeat(300), choices: choices.iter().map(|c| c.to_string()).collect() } }
fn phone() -> Page { Page::Live { reason: "a sign-in".into(), kind: Kind::Android } }
/// The relay and the devices of people, in one. It knows the link, as a person does.
struct Net { ws: WebSocket<TcpStream>, id: String, token: String, key: LessSafeKey, hello: Value, conns: HashMap<u32, (String, u32, u32)> }
impl Net {
    fn send(&mut self, v: Value) { self.ws.send(Message::text(v.to_string())).unwrap(); }
    /// What the relay is told next: its own text, or a device's opened message.
    fn next(&mut self) -> (u32, Value, Vec<u8>) {
        loop { match self.ws.read() {
            Ok(Message::Text(t)) => { let v: Value = serde_json::from_str(&t).unwrap(); return (0, v, vec![]); }
            Ok(Message::Binary(b)) => {
                let c = u32::from_be_bytes(b[..4].try_into().unwrap()); let n = u32::from_be_bytes(b[4..8].try_into().unwrap()); let d = self.conns.get_mut(&c).unwrap();
                let p = unseal(&self.key, &format!("unstuck/1|{}|e2v|{}|{n}", self.id, d.0), &b[8..]).expect("sealed for this device"); assert_eq!(n, d.2, "numbered without gaps"); d.2 += 1;
                return (c, serde_json::from_slice(&p).unwrap_or(Value::Null), p);
            }
            Ok(_) => {} Err(e) => panic!("{e}"),
        } }
    }
    fn open(&mut self, c: u32) { self.conns.insert(c, (String::new(), 0, 0)); self.send(json!({"t": "open", "c": c})); let (_, v, _) = self.next(); assert_eq!(v["t"], "challenge"); self.conns.get_mut(&c).unwrap().0 = v["n"].as_str().unwrap().into(); }
    fn sealed(&mut self, c: u32, v: Value) -> Vec<u8> { let d = self.conns.get_mut(&c).unwrap(); d.1 += 1; let about = format!("unstuck/1|{}|v2e|{}|{}", self.id, d.0, d.1); [&c.to_be_bytes()[..], &d.1.to_be_bytes(), &seal(&self.key, &about, v.to_string().as_bytes())].concat() }
    fn say(&mut self, c: u32, v: Value) { let b = self.sealed(c, v); self.ws.send(Message::binary(b)).unwrap(); }
    fn join(&mut self, c: u32) -> Value { self.open(c); let t = self.token.clone(); self.say(c, json!({"t": "hello", "token": t, "vn": "x"})); let (_, r, _) = self.next(); assert_eq!((&r["t"], &r["vn"]), (&json!("ready"), &json!("x"))); r }
}
/// Runs `f` as relay and people while the agent waits. Gives back what the agent heard.
fn with<T: Send + 'static>(page: Page, shots: bool, f: impl FnOnce(&mut Net) -> T + Send + 'static) -> (T, Vec<Event>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap(); let port = l.local_addr().unwrap().port(); let (tx, rx) = mpsc::channel::<String>();
    let h = thread::spawn(move || {
        let check = |r: &Request, mut a: Response| { assert!(r.uri().path().starts_with("/agent/")); assert_eq!(r.headers()["sec-websocket-protocol"], "unstuck-relay.1, key.KEY"); a.headers_mut().insert("sec-websocket-protocol", "unstuck-relay.1".parse().unwrap()); Ok(a) };
        #[allow(clippy::result_large_err)] let mut ws = tungstenite::accept_hdr(l.accept().unwrap().0, check).unwrap(); let Message::Text(m) = ws.read().unwrap() else { panic!() }; ws.send(Message::text(r#"{"t":"registered"}"#)).unwrap();
        let link = rx.recv().unwrap(); let (at, secret) = link.split_once('#').unwrap(); let part = |p: &str| secret.split('&').find_map(|s| s.strip_prefix(p)).unwrap().to_string();
        let mut n = Net { ws, id: at.rsplit('/').next().unwrap().into(), token: part("t="), key: key(&URL_SAFE_NO_PAD.decode(part("k=")).unwrap()), hello: serde_json::from_str(&m).unwrap(), conns: HashMap::new() }; f(&mut n)
    });
    let mut s = Session::open(&config(port), "KEY", page, Duration::from_secs(60)).unwrap(); tx.send(s.link()).unwrap(); let mut heard = vec![];
    while !h.is_finished() { heard.extend(s.poll(Duration::from_millis(5))); if shots && s.ready() { s.picture([720, 1280], b"JPEG"); } } heard.extend(s.events.drain(..)); (h.join().unwrap(), heard)
}
fn config(port: u16) -> UnstuckConfig { UnstuckConfig { key_env: "K".into(), relay: format!("ws://127.0.0.1:{port}"), name: "plan6".into(), alerts: Some(format!("http://127.0.0.1:{port}")) } }

#[test] fn a_question_is_shown_whole_and_answered() {
    let (_, e) = with(question(&["Allow once", "No"]), false, |n| {
        assert_eq!((&n.hello["t"], &n.hello["mode"]), (&json!("hello"), &json!("question"))); assert!(!n.hello.to_string().contains("Allow"), "the relay learns nothing");
        n.join(1); let (_, m, _) = n.next(); let q = &m["question"]; assert_eq!((&q["choices"], &q["allowText"]), (&json!(["Allow once", "No"]), &json!(false))); assert_eq!(q["details"].as_str().unwrap().len(), 3600); assert_eq!(m["agentName"], "plan6");
        n.say(1, json!({"t": "answer", "choice": 2})); assert_eq!(n.next().1["t"], "error"); n.say(1, json!({"t": "answer", "text": "yes please"})); assert_eq!(n.next().1["t"], "error"); // only the buttons count
        n.say(1, json!({"t": "done"})); assert_eq!(n.next().1["t"], "error"); n.say(1, json!({"t": "text", "text": "x"})); assert_eq!(n.next().1["t"], "error");
        n.say(1, json!({"t": "answer", "choice": 0})); n.say(1, json!({"t": "ping"})); assert_eq!(n.next().1["t"], "pong");
    });
    assert!(matches!(e[..], [Event::Choice(0)]));
}
#[test] fn an_open_question_takes_text() { let (_, e) = with(question(&[]), false, |n| { n.join(1); n.next(); n.say(1, json!({"t": "answer", "text": " the\nblue one "})); n.say(1, json!({"t": "ping"})); n.next(); }); assert!(matches!(&e[..], [Event::Text(t)] if t == "the blue one")); }
#[test] fn the_link_works_once_and_only_whole() {
    let (_, e) = with(question(&["Allow once", "No"]), false, |n| {
        n.open(1); n.say(1, json!({"t": "answer", "choice": 0})); assert_eq!(n.next().1["code"], "bad_message"); assert_eq!(n.next().1["t"], "close"); // no greeting
        n.open(2); n.say(2, json!({"t": "hello", "token": "wrong"})); assert_eq!(n.next().1["code"], "token_invalid"); n.next();
        let r = n.join(3); n.next(); n.open(4); let t = n.token.clone(); n.say(4, json!({"t": "hello", "token": t})); assert_eq!(n.next().1["code"], "token_used"); n.next();
        // The same device after a reload takes over from itself; the old page can no longer answer.
        n.open(5); n.say(5, json!({"t": "hello", "token": t, "resumeKey": r["resumeKey"]})); assert_eq!(n.next().1, json!({"t": "close", "c": 3, "code": 1000})); assert_eq!(n.next().1["t"], "ready"); n.next(); n.say(3, json!({"t": "answer", "choice": 0})); n.say(5, json!({"t": "ping"})); assert_eq!(n.next().1["t"], "pong");
    });
    assert!(e.is_empty());
}
#[test] fn a_message_cannot_be_changed_or_sent_twice() {
    for twice in [false, true] { let (_, e) = with(question(&["Allow once", "No"]), false, move |n| {
        n.join(1); n.next(); let mut b = n.sealed(1, json!({"t": "answer", "choice": 1})); if twice { n.ws.send(Message::binary(b.clone())).unwrap(); } else { *b.last_mut().unwrap() ^= 1; } n.ws.send(Message::binary(b)).unwrap(); assert_eq!(n.next().1, json!({"t": "close", "c": 1, "code": 1008}));
    }); assert_eq!(e.len(), twice as usize); }
}
#[test] fn the_live_phone_paces_its_pictures_and_takes_input() {
    let (_, e) = with(phone(), true, |n| {
        assert!(n.hello["mode"].is_null()); let r = n.join(1); assert_eq!((&r["credit"], &r["reason"]), (&json!(1), &json!("a sign-in"))); n.say(1, json!({"t": "credit", "v": 1}));
        let mut seq = 0; while seq < 3 { let (_, _, p) = n.next(); if p[0] == 1 { assert_eq!(p[1..], [&[2, 208, 5, 0][..], b"JPEG"].concat()); continue; } assert_eq!(p[0], 2); seq += 1; assert_eq!(p[1..5], [0, 0, 0, seq]); }
        n.say(1, json!({"t": "ping"})); assert_eq!(n.next().1["t"], "pong", "no fourth picture before the first is drawn"); n.say(1, json!({"t": "ack", "seq": 1})); assert_eq!(n.next().2[4], 4);
        n.say(1, json!({"t": "mouse", "action": "down", "x": 5, "y": 6, "button": "left", "clickCount": 1, "modifiers": 0})); n.say(1, json!({"t": "answer", "choice": 0})); n.say(1, json!({"t": "done"})); while n.next().1["t"] != "error" {}
        n.say(1, json!({"t": "ping"})); while n.next().1["t"] != "pong" {}
    });
    assert!(matches!(&e[..], [Event::Input(Input::Mouse { action, x, .. }), Event::Done] if action == "down" && *x == 5.0));
}
#[test] fn the_end_is_told_and_the_link_dies() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap(); let port = l.local_addr().unwrap().port();
    let h = thread::spawn(move || { let mut ws = tungstenite::accept_hdr(l.accept().unwrap().0, |_: &Request, mut a: Response| { a.headers_mut().insert("sec-websocket-protocol", "unstuck-relay.1".parse().unwrap()); Ok(a) }).unwrap(); ws.read().unwrap(); ws.send(Message::text(r#"{"t":"registered"}"#)).unwrap(); ws.read().unwrap().into_text().unwrap().to_string() });
    drop(Session::open(&config(port), "KEY", phone(), Duration::from_secs(60)).unwrap()); assert_eq!(h.join().unwrap(), r#"{"t":"end"}"#);
}
#[test] fn a_refusal_is_explained_and_never_shows_the_key() {
    for (code, says) in [(401, "does not know this key"), (402, "used up"), (429, "too many")] {
        let l = TcpListener::bind("127.0.0.1:0").unwrap(); let port = l.local_addr().unwrap().port(); thread::spawn(move || { let mut s = l.accept().unwrap().0; let _ = s.read(&mut [0; 2000]); write!(s, "HTTP/1.1 {code} No\r\ncontent-length: 0\r\n\r\n").unwrap(); });
        let e = Session::open(&config(port), "KEY", phone(), Duration::from_secs(60)).err().unwrap(); assert!(e.contains(says) && !e.contains("KEY"), "{e}");
    }
}
#[test] fn an_alert_opens_only_on_its_phone() {
    let rng = SystemRandom::new(); let private = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap(); let b = URL_SAFE_NO_PAD.decode(seal_for(&b64(private.compute_public_key().unwrap().as_ref()), "dev", "sess", b"LINK").unwrap()).unwrap(); let mut raw = [0; 32];
    agreement::agree_ephemeral(private, &agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, &b[..65]), |s| hkdf::Salt::new(hkdf::HKDF_SHA256, b"sess").extract(s).expand(&[b"unstuck/notify/1|dev"], hkdf::HKDF_SHA256).unwrap().fill(&mut raw).unwrap()).unwrap();
    assert_eq!(unseal(&key(&raw), "unstuck/notify/1|sess|dev", &b[65..]).unwrap(), b"LINK"); assert!(unseal(&key(&raw), "unstuck/notify/1|sess|other", &b[65..]).is_none()); assert!(seal_for("AAAA", "dev", "sess", b"x").is_none());
}
#[test] fn a_proxy_opens_the_way_or_says_no() {
    for (code, ok) in [("200 OK", true), ("403 Forbidden", false)] {
        let l = TcpListener::bind("127.0.0.1:0").unwrap(); let at = l.local_addr().unwrap(); let h = thread::spawn(move || { let mut s = l.accept().unwrap().0; let mut b = [0; 500]; let n = s.read(&mut b).unwrap(); write!(s, "HTTP/1.1 {code}\r\nx: y\r\n\r\nREST").unwrap(); String::from_utf8_lossy(&b[..n]).to_string() });
        let mut s = TcpStream::connect(at).unwrap(); assert_eq!(tunnel(&mut s, "relay.x", 443).is_ok(), ok); assert!(h.join().unwrap().starts_with("CONNECT relay.x:443 HTTP/1.1\r\n")); if ok { let mut r = [0; 4]; s.read_exact(&mut r).unwrap(); assert_eq!(&r, b"REST"); }
    }
    assert_eq!((host_of("http://u:p@proxy:80/x"), local("127.0.0.1:1"), local("localhost.evil")), ("proxy:80", true, false));
}
