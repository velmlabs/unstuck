//! Reaches a person wherever they are, through Unstuck: a link opens a question or the live phone on their own device.
//! This is Unstuck's own wire protocol (`protocol/src` there), spoken directly. The relay between the two only sees sealed bytes.
//! What the person types is never logged; that is also why the messages here cannot be printed.
use crate::{config::UnstuckConfig, screen::Kind};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ring::{aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM}, agreement, hkdf, rand::{SecureRandom, SystemRandom}};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::{HashMap, VecDeque}, io::{ErrorKind, Read, Write}, net::{TcpStream, ToSocketAddrs}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tungstenite::{client::IntoClientRequest, stream::MaybeTlsStream, Message, WebSocket};

/// Someone who left the page can come back this long.
const COME_BACK: Duration = Duration::from_secs(300);
const PATIENCE: Duration = Duration::from_secs(8);
const HELLO: Duration = Duration::from_secs(10);
/// Pictures on their way that the person's device has not drawn yet.
const AHEAD: u32 = 3;

/// What the person gets to see.
#[derive(Clone)]
pub enum Page { /** A question with buttons, or a line to write. */ Question { text: String, details: String, choices: Vec<String> }, /** The live device. */ Live { reason: String, kind: Kind } }
pub enum Event { Choice(usize), /** Yes, and so many times a day without asking. Only the app that started us can say this. */ Always(usize), Text(String), Input(Input), Done, CannotSolve, /** The link is dead. */ Over(String) }
/// A person somewhere else who was asked something, whatever carries it there.
pub trait Far {
    /// The next thing they did, waiting at most this long. Call it often.
    fn poll(&mut self, wait: Duration) -> Option<Event>;
    /// Whether anyone looks at the pictures, and can take another one.
    fn watched(&self) -> bool;
    fn ready(&self) -> bool;
    /// The pictures come from elsewhere already.
    fn painted(&self) -> bool { false }
    fn picture(&mut self, size: [i32; 2], jpeg: &[u8]);
    fn show(&mut self, v: Value);
    /// How many letters still wait. They are forgotten.
    fn unwritten(&mut self) -> usize { 0 }
    /// `status` is one of Unstuck's: resolved, answered, cancelled, timed_out.
    fn end(self: Box<Self>, status: &str, answer: Option<Value>);
}
impl Far for Session {
    fn poll(&mut self, wait: Duration) -> Option<Event> { Session::poll(self, wait) }
    fn watched(&self) -> bool { Session::watched(self) }
    fn ready(&self) -> bool { Session::ready(self) }
    fn picture(&mut self, size: [i32; 2], jpeg: &[u8]) { Session::picture(self, size, jpeg) }
    fn show(&mut self, v: Value) { Session::show(self, v) }
    fn end(self: Box<Self>, status: &str, answer: Option<Value>) { Session::end(*self, status, answer) }
}
/// What a person wrote, as one line.
pub fn line(text: &str) -> String { text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(500).collect::<String>().trim().into() }
/// What a person does on the live device, in its own pixels.
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Input { Mouse { action: String, x: f64, y: f64, button: String }, Wheel { x: f64, y: f64, dx: f64, dy: f64 }, Key { action: String, key: String, #[serde(default)] text: Option<String>, modifiers: f64 }, Text { text: String } }
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum Control { Hello { token: String, #[serde(rename = "resumeKey")] resume: Option<String>, vn: Option<String> }, Done, CantSolve, Ping, Answer { choice: Option<usize>, text: Option<String> }, Credit, Ack { seq: u32 } }

pub fn b64(b: &[u8]) -> String { URL_SAFE_NO_PAD.encode(b) }
fn random<const N: usize>() -> [u8; N] { let mut b = [0; N]; SystemRandom::new().fill(&mut b).expect("the system gives no random numbers"); b }
fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }
fn same(a: &str, b: &str) -> bool { a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0 }
fn key(raw: &[u8]) -> LessSafeKey { LessSafeKey::new(UnboundKey::new(&AES_256_GCM, raw).expect("32 bytes")) }
/// Random start value, ciphertext, tag.
fn seal(k: &LessSafeKey, about: &str, plain: &[u8]) -> Vec<u8> { let iv = random::<12>(); let mut b = plain.to_vec(); k.seal_in_place_append_tag(Nonce::assume_unique_for_key(iv), Aad::from(about), &mut b).expect("small enough"); [&iv[..], &b].concat() }
fn unseal(k: &LessSafeKey, about: &str, b: &[u8]) -> Option<Vec<u8>> { let (iv, rest) = b.split_at_checked(12)?; let mut rest = rest.to_vec(); let n = k.open_in_place(Nonce::try_assume_unique_for_key(iv).ok()?, Aad::from(about), &mut rest).ok()?.len(); rest.truncate(n); Some(rest) }

fn host_of(url: &str) -> &str { let r = url.split_once("://").map_or(url, |u| u.1); r.split('/').next().unwrap_or("").rsplit('@').next().unwrap_or("") }
fn local(host: &str) -> bool { matches!(host.split(':').next(), Some("127.0.0.1" | "localhost")) }
/// Asks a proxy for a way through to the relay.
fn tunnel(s: &mut TcpStream, host: &str, port: u16) -> Result<(), String> {
    s.write_all(format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n").as_bytes()).map_err(|e| e.to_string())?; let (mut a, mut b) = (vec![], [0]);
    while !a.ends_with(b"\r\n\r\n") { if a.len() > 8000 || s.read(&mut b).map_err(|e| e.to_string())? == 0 { return Err("nothing useful".into()); } a.push(b[0]); }
    let a = String::from_utf8_lossy(&a).lines().next().unwrap_or("").to_string(); if a.split(' ').nth(1) == Some("200") { Ok(()) } else { Err(a) }
}

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;
/// One device that opened the link. Its messages are bound to its nonce and numbered, so none can be repeated or left out unnoticed.
struct Device { nonce: String, sent: u32, got: u32, greeted: bool, since: Instant, credit: bool, frames: u32, drawn: u32, last_frame: Instant }

/// One link. Works once, for one device, until its time is up. Ends when dropped.
pub struct Session {
    cfg: UnstuckConfig, agent_key: String, page: Page, id: String, token: String, raw: [u8; 32], key: LessSafeKey, secret: String, expires: u64,
    ws: Option<(Socket, TcpStream)>, devices: HashMap<u32, Device>, holder: Option<u32>, used: bool, resume: String, left: Option<Instant>, retry: Instant, wait: Duration, over: bool, events: VecDeque<Event>, alerted: bool, start: Instant,
}
impl Session {
    pub fn open(cfg: &UnstuckConfig, agent_key: &str, page: Page, time: Duration) -> Result<Session, String> {
        let (id, raw) = (b64(&random::<16>()), random::<32>()); let expires = now() + time.min(Duration::from_secs(3600)).as_millis() as u64; let token = format!("{}.{}", b64(format!("{id}.{expires}").as_bytes()), b64(&random::<32>()));
        let mut s = Session { cfg: cfg.clone(), agent_key: agent_key.into(), page, id, token, key: key(&raw), raw, secret: b64(&random::<16>()), expires, ws: None, devices: HashMap::new(), holder: None, used: false, resume: String::new(), left: None, retry: Instant::now(), wait: Duration::from_millis(500), over: false, events: VecDeque::new(), alerted: false, start: Instant::now() };
        s.connect()?; Ok(s)
    }
    fn question(&self) -> bool { matches!(self.page, Page::Question { .. }) }
    fn title(&self) -> &str { match &self.page { Page::Question { text, .. } => text, Page::Live { reason, .. } => reason } }
    fn place(&self) -> String {
        let relay = self.cfg.relay.trim_end_matches('/');
        match self.cfg.viewer() { Some(v) => format!("{}/s/{}?r={}", v.trim_end_matches('/'), self.id, relay.replace(':', "%3A").replace('/', "%2F")), None => format!("{}/s/{}", relay.replacen("ws", "http", 1), self.id) }
    }
    /// Whoever has this can answer. The part after # never reaches a server.
    pub fn link(&self) -> String { format!("{}#t={}&k={}{}", self.place(), self.token, b64(&self.raw), if self.question() { "&m=q" } else { "" }) }

    fn connect(&mut self) -> Result<(), String> {
        let url = format!("{}/agent/{}", self.cfg.relay.trim_end_matches('/'), self.id); let mut r = url.as_str().into_client_request().map_err(|e| format!("bad relay address: {e}"))?;
        r.headers_mut().insert("sec-websocket-protocol", format!("unstuck-relay.1, key.{}", self.agent_key).parse().map_err(|_| "the Unstuck key has characters that cannot be sent")?);
        let u = r.uri(); let host = u.host().unwrap_or("").trim_matches(['[', ']']).to_string(); let port = u.port_u16().unwrap_or(if u.scheme_str() == Some("wss") { 443 } else { 80 });
        let far = |e: String| format!("the relay {host} cannot be reached: {e}"); let mut tcp = Err("no address".to_string());
        let proxy = ["HTTPS_PROXY", "https_proxy"].iter().find_map(|v| std::env::var(v).ok()).filter(|_| !local(&host)).map(|p| host_of(&p).to_string());
        let (h, p) = match &proxy { Some(p) => p.rsplit_once(':').and_then(|(h, p)| Some((h.to_string(), p.parse().ok()?))).ok_or("HTTPS_PROXY needs a host and a port")?, None => (host.clone(), port) };
        for a in (h.as_str(), p).to_socket_addrs().map_err(|e| far(e.to_string()))? { tcp = TcpStream::connect_timeout(&a, PATIENCE).map_err(|e| e.to_string()); if tcp.is_ok() { break; } }
        let mut tcp = tcp.map_err(far)?; let t = tcp.try_clone().map_err(|e| e.to_string())?; let io = |e: std::io::Error| e.to_string(); t.set_nodelay(true).map_err(io)?; t.set_read_timeout(Some(PATIENCE)).map_err(io)?; t.set_write_timeout(Some(PATIENCE)).map_err(io)?;
        if proxy.is_some() { tunnel(&mut tcp, &host, port).map_err(|e| far(format!("the proxy says {e}")))?; }
        let mut ws = tungstenite::client_tls(r, tcp).map_err(|e| match e { tungstenite::HandshakeError::Failure(tungstenite::Error::Http(r)) => refused(r.status().as_u16()), e => far(e.to_string()) })?.0;
        let mut hello = json!({"t": "hello", "expiresAt": self.expires, "secret": self.secret}); if self.question() { hello["mode"] = json!("question"); }
        ws.send(Message::text(hello.to_string())).map_err(|e| far(e.to_string()))?;
        loop { match ws.read() {
            Ok(Message::Text(m)) if serde_json::from_str::<Value>(&m).is_ok_and(|m| m["t"] == "registered") => break,
            Ok(Message::Close(c)) => { let code = c.map_or(0, |c| c.code.into()); if code == 4409 { self.over = true; } return Err(refused(code.saturating_sub(4000))); }
            Ok(_) => {} Err(e) => return Err(far(e.to_string())),
        } }
        self.ws = Some((ws, t)); Ok(())
    }
    fn write(&mut self, m: Message) { if let Some((ws, _)) = &mut self.ws { match ws.send(m) { Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {} Err(_) => self.lost(), Ok(()) => {} } } }
    fn lost(&mut self) { self.ws = None; self.devices.clear(); if self.holder.take().is_some() { self.left = Some(Instant::now()); } self.retry = Instant::now() + self.wait; self.wait = (self.wait * 2).min(Duration::from_secs(30)); }
    fn tell(&mut self, c: u32, plain: &[u8]) {
        let Some(d) = self.devices.get_mut(&c) else { return }; d.sent += 1; let (n, about) = (d.sent, format!("unstuck/1|{}|e2v|{}|{}", self.id, d.nonce, d.sent));
        let b = [&c.to_be_bytes()[..], &n.to_be_bytes(), &seal(&self.key, &about, plain)].concat(); self.write(Message::binary(b));
    }
    fn say(&mut self, c: u32, v: Value) { self.tell(c, v.to_string().as_bytes()); }
    fn close(&mut self, c: u32, code: u16) { self.write(Message::text(json!({"t": "close", "c": c, "code": code}).to_string())); self.gone(c); }
    fn gone(&mut self, c: u32) { self.devices.remove(&c); if self.holder == Some(c) { self.holder = None; self.left = Some(Instant::now()); } }
    fn refuse(&mut self, c: u32, code: &str, text: &str, close: bool) { self.say(c, json!({"t": "error", "code": code, "message": text})); if close { self.close(c, 1008); } }

    /// The next thing the person did, waiting at most this long. Also keeps the connection alive, so call it often.
    pub fn poll(&mut self, wait: Duration) -> Option<Event> {
        if let Some(e) = crate::hands::next(&mut self.events) { return Some(e); }
        if self.over { return Some(Event::Over("the link was closed".into())); }
        if now() >= self.expires { return Some(Event::Over("the time is up".into())); }
        if self.ws.is_some() && self.left.is_some_and(|t| t.elapsed() > COME_BACK) { return Some(Event::Over("the person left the page".into())); }
        let Some((ws, tcp)) = &mut self.ws else {
            if Instant::now() < self.retry { std::thread::sleep(wait); } else if self.connect().is_err() { self.retry = Instant::now() + self.wait; self.wait = (self.wait * 2).min(Duration::from_secs(30)); }
            else { self.wait = Duration::from_millis(500); if self.left.is_some() { self.left = Some(Instant::now()); } } return None;
        };
        // Never a read that times out: on Windows it can swallow what arrives at that moment.
        let _ = tcp.set_nonblocking(true); let end = Instant::now() + wait;
        let got = loop { match ws.read() { Err(tungstenite::Error::Io(e)) if e.kind() == ErrorKind::WouldBlock && Instant::now() < end => std::thread::sleep(Duration::from_millis(5).min(end - Instant::now().min(end))), r => break r } };
        let _ = tcp.set_nonblocking(false);
        match got {
            Ok(Message::Text(m)) => self.relay(&m), Ok(Message::Binary(b)) => if b.len() > 4 { let c = u32::from_be_bytes([b[0], b[1], b[2], b[3]]); self.sealed(c, &b[4..]); },
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Ok(Message::Close(c)) => { self.over |= c.is_some_and(|c| u16::from(c.code) == 4409); self.lost(); } Err(_) => self.lost(), Ok(_) => {}
        }
        let late: Vec<u32> = self.devices.iter().filter(|(_, d)| !d.greeted && d.since.elapsed() > HELLO).map(|(c, _)| *c).collect(); for c in late { self.close(c, 1008); }
        crate::hands::next(&mut self.events)
    }
    fn relay(&mut self, m: &str) {
        let Ok(m) = serde_json::from_str::<Value>(m) else { return }; let c = m["c"].as_u64().unwrap_or(0) as u32;
        match m["t"].as_str() {
            Some("ping") => self.write(Message::text(r#"{"t":"pong"}"#)), Some("close") => self.gone(c),
            Some("open") => {
                let nonce = b64(&random::<16>()); let b = seal(&self.key, &format!("unstuck/1|{}|e2v||0", self.id), json!({"t": "challenge", "n": nonce, "v": 2}).to_string().as_bytes()); let t = Instant::now();
                self.devices.insert(c, Device { nonce, sent: 0, got: 0, greeted: false, since: t, credit: false, frames: 0, drawn: 0, last_frame: t - Duration::from_secs(9) });
                self.write(Message::binary([&c.to_be_bytes()[..], &[0; 4], &b].concat()));
            }
            _ => {} // also quick answers from outside the page: they are only for questions that others may read
        }
    }
    fn sealed(&mut self, c: u32, b: &[u8]) {
        let Some(d) = self.devices.get_mut(&c) else { return }; let Some((n, rest)) = b.split_at_checked(4) else { return self.close(c, 1008) }; let n = u32::from_be_bytes([n[0], n[1], n[2], n[3]]);
        let Some(plain) = unseal(&self.key, &format!("unstuck/1|{}|v2e|{}|{n}", self.id, d.nonce), rest).filter(|_| n == d.got + 1) else { return self.close(c, 1008) }; d.got = n; let greeted = d.greeted;
        let Ok(v) = serde_json::from_slice::<Value>(&plain) else { return self.refuse(c, "bad_message", "Unexpected message.", !greeted) };
        match (serde_json::from_value::<Control>(v.clone()), greeted) {
            (Ok(Control::Hello { token, resume, vn }), false) => self.greet(c, &token, resume.as_deref(), vn),
            (_, false) => self.refuse(c, "bad_message", "Unexpected message.", true),
            (Ok(Control::Ping), _) => self.say(c, json!({"t": "pong"})),
            _ if self.holder != Some(c) => {}
            (Ok(Control::Credit), _) => { let d = self.devices.get_mut(&c).unwrap(); d.credit = true; }
            (Ok(Control::Ack { seq }), _) => { let d = self.devices.get_mut(&c).unwrap(); if seq <= d.frames { d.drawn = d.drawn.max(seq); } }
            (Ok(Control::Done), _) if !self.question() => self.events.push_back(Event::Done), (Ok(Control::CantSolve), _) if !self.question() => self.events.push_back(Event::CannotSolve),
            (Ok(Control::Answer { choice, text }), _) => {
                let n = match &self.page { Page::Question { choices, .. } => choices.len(), _ => 0 }; let text = line(&text.unwrap_or_default());
                match choice { Some(i) if i < n => self.events.push_back(Event::Choice(i)), None if self.question() && n == 0 && !text.is_empty() => self.events.push_back(Event::Text(text)), _ => self.refuse(c, "bad_message", "Unexpected message.", false) }
            }
            _ => match serde_json::from_value::<Input>(v) { Ok(i) if !self.question() => self.events.push_back(Event::Input(i)), _ => self.refuse(c, "bad_message", "Unexpected message.", false) },
        }
    }
    fn greet(&mut self, c: u32, token: &str, resume: Option<&str>, vn: Option<String>) {
        if !same(token, &self.token) { return self.refuse(c, "token_invalid", "This link is not valid.", true); }
        if self.used && !resume.is_some_and(|r| same(r, &self.resume)) { return self.refuse(c, "token_used", "This link is already in use on another device.", true); }
        if let Some(old) = self.holder.replace(c) { self.write(Message::text(json!({"t": "close", "c": old, "code": 1000}).to_string())); self.devices.remove(&old); }
        self.used = true; self.left = None; self.resume = b64(&random::<16>()); self.devices.get_mut(&c).unwrap().greeted = true;
        let mut r = json!({"t": "ready", "reason": self.title(), "site": match self.page { Page::Question { .. } => "", Page::Live { kind: Kind::Android, .. } => "Android phone", Page::Live { kind: Kind::Macos, .. } => "Mac", Page::Live { kind: Kind::Windows, .. } => "Windows computer", _ => "Linux computer" }, "expiresAt": self.expires, "resumeKey": self.resume}); if let Some(v) = vn { r["vn"] = json!(v); }
        if !self.question() { r["credit"] = json!(1); }
        self.say(c, r);
        if let Page::Question { text, details, choices } = &self.page {
            let mut q = json!({"text": text, "allowText": choices.is_empty()}); if !choices.is_empty() { q["choices"] = json!(choices); }
            if !details.is_empty() { q["details"] = json!(details); }
            let m = json!({"t": "mode", "mode": "question", "reason": text, "site": "", "agentName": self.cfg.name, "question": q}); self.say(c, m);
        }
    }
    pub fn watched(&self) -> bool { self.holder.is_some() }
    /// Whether the person's device can take another picture. A lost receipt must not stop the pictures for good.
    pub fn ready(&self) -> bool { self.holder.and_then(|c| self.devices.get(&c)).is_some_and(|d| if d.credit { d.frames - d.drawn < AHEAD || d.last_frame.elapsed() > Duration::from_secs(1) } else { d.last_frame.elapsed() > Duration::from_millis(250) }) }
    pub fn picture(&mut self, size: [i32; 2], jpeg: &[u8]) {
        let Some((c, d)) = self.holder.and_then(|c| self.devices.get_mut(&c).map(|d| (c, d))) else { return }; d.last_frame = Instant::now(); let mut b = vec![if d.credit { 2 } else { 1 }];
        if d.credit { d.frames += 1; b.extend(d.frames.to_be_bytes()); } for v in size { b.extend((v as u16).to_be_bytes()); } b.extend(jpeg); self.tell(c, &b);
    }
    pub fn show(&mut self, v: Value) {
        if v["t"] == "error" { return eprintln!("On the phone: {}.", v["detail"].as_str().unwrap_or("")); } // its page knows no such message
        if let Some(c) = self.holder { self.say(c, v); } }
    /// Tells the person how it ended and closes the link. `status` is one of Unstuck's: resolved, answered, cancelled, timed_out.
    pub fn end(mut self, status: &str, answer: Option<Value>) { self.finish(status, answer); }
    fn finish(&mut self, status: &str, answer: Option<Value>) {
        if let Some(c) = self.holder { let mut m = json!({"t": "state", "status": status}); if let Some(a) = answer { m["answer"] = a; } self.say(c, m); self.close(c, 1000); }
        self.write(Message::text(r#"{"t":"end"}"#)); if let Some((mut ws, _)) = self.ws.take() { let _ = ws.close(None); let _ = ws.flush(); }
        if std::mem::take(&mut self.alerted) { let _ = self.post("/api/v1/alerts/end", json!({"sessionId": self.id, "status": status, "durationS": self.start.elapsed().as_secs()})); }
    }

    // ---- alerts on the person's paired phones, through Unstuck Cloud ----
    fn http(&self, method: &str, path: &str) -> Option<ureq::Request> { let api = self.cfg.api()?; Some(ureq::AgentBuilder::new().try_proxy_from_env(!local(host_of(api))).timeout(PATIENCE).build().request(method, &format!("{}{path}", api.trim_end_matches('/'))).set("Authorization", &format!("Bearer {}", self.agent_key))) }
    fn post(&self, path: &str, v: Value) -> Result<(), String> { self.http("POST", path).ok_or("no alerts")?.send_json(v).map(|_| ()).map_err(|e| match e { ureq::Error::Status(c, _) => format!("Unstuck answered {c}"), _ => "Unstuck cannot be reached".into() }) }
    /// Sends the link to every paired phone, sealed for each. Gives back how many got it.
    pub fn alert(&mut self) -> Result<usize, String> {
        let Some(r) = self.http("GET", "/api/v1/agent/devices") else { return Err("alerts need Unstuck Cloud".into()) };
        let list: Value = match r.call() { Ok(r) => r.into_json().map_err(|_| "an unreadable answer from Unstuck")?, Err(ureq::Error::Status(401, _)) => return Err("Unstuck does not know this key".into()), Err(ureq::Error::Status(403, _)) => return Err("alerts are not turned on for this key in the Unstuck dashboard".into()), Err(ureq::Error::Status(c, _)) => return Err(format!("Unstuck answered {c}")), Err(_) => return Err("Unstuck cannot be reached".into()) };
        let title: String = self.title().chars().take(200).collect(); let mut p = json!({"t": self.token, "k": b64(&self.raw), "reason": title, "site": "", "expiresAt": self.expires});
        if self.question() { p["mode"] = json!("question"); p["question"] = json!(title); }
        let sealed: Vec<Value> = list["devices"].as_array().into_iter().flatten().filter_map(|d| { let id = d["id"].as_str()?; Some(json!({"device": id, "blob": seal_for(d["publicKey"].as_str()?, id, &self.id, p.to_string().as_bytes())?})) }).collect();
        if sealed.is_empty() { return Err("no phone is paired in the Unstuck dashboard".into()); }
        let n = sealed.len();
        self.post("/api/v1/agent/notify", json!({"sessionId": self.id, "viewerUrl": self.place(), "sealed": sealed, "kind": if self.question() { "question" } else { "other" }, "agentName": self.cfg.name, "expiresAt": self.expires}))?; self.alerted = true; Ok(n)
    }
}
impl Drop for Session { fn drop(&mut self) { if self.ws.is_some() { self.finish("cancelled", None); } } }
fn refused(status: u16) -> String { match status { 401 | 403 => "Unstuck does not know this key".into(), 402 => "the takeovers of your Unstuck plan are used up".into(), 429 => "too many requests to Unstuck; try again later".into(), c => format!("the relay refused ({c})") } }

/// Seals a link so that only this phone can read it: a one-time P-256 key, HKDF, AES-GCM.
fn seal_for(public: &str, device: &str, session: &str, plain: &[u8]) -> Option<String> {
    let rng = SystemRandom::new(); let mine = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).ok()?; let my_public = mine.compute_public_key().ok()?; let theirs = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, URL_SAFE_NO_PAD.decode(public).ok()?);
    let mut raw = [0; 32]; let info = format!("unstuck/notify/1|{device}");
    agreement::agree_ephemeral(mine, &theirs, |s| hkdf::Salt::new(hkdf::HKDF_SHA256, session.as_bytes()).extract(s).expand(&[info.as_bytes()], hkdf::HKDF_SHA256).and_then(|o| o.fill(&mut raw))).ok()?.ok()?;
    Some(b64(&[my_public.as_ref(), &seal(&key(&raw), &format!("unstuck/notify/1|{session}|{device}"), plain)].concat()))
}

#[cfg(test)]
#[path = "unstuck_tests.rs"]
mod tests;
