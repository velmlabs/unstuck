use super::*;
use crate::{ears::Heard, owner::Approval};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

/// A small feed: `at` is the post on the screen, `open` its comments. Every tap and move is in `acts`.
#[derive(Default)]
struct Feed { at: usize, open: bool, unfolded: bool, replies: bool, loud: bool, slide: usize, n: u64, acts: Vec<String>, films: Vec<u64>, draft: bool, away: bool, sounds: VecDeque<f64> }
fn e(i: usize, text: &str, y: i32, h: i32) -> Element { Element { i, kind: "TextView".into(), text: text.into(), area: [0, y, 600, y + h], ..Default::default() } }
fn button(i: usize, text: &str, y: i32) -> Element { Element { tap: true, ..e(i, text, y, 50) } }
fn picture(shade: u8, dot: u8) -> Shot {
    use base64::Engine; let mut p = image::RgbImage::from_pixel(300, 600, image::Rgb([shade; 3])); for x in 100..200 { for y in 100..200 { p.put_pixel(x, y, image::Rgb([dot; 3])); } }
    let mut j = vec![]; image::codecs::jpeg::JpegEncoder::new(&mut j).encode_image(&p).unwrap(); Shot { jpeg: base64::engine::general_purpose::STANDARD.encode(j), size: [300, 600] }
}
impl Feed {
    fn screen(&self) -> Screen {
        let mut v = vec![];
        if self.away { v.push(e(1, "Inbox", 0, 50)); } else if self.open {
            v.push(e(1, "dewi  Can you grind them?", 100, 50)); v.push(button(2, "Reply", 150)); if self.replies { v.push(Element { area: [90, 200, 600, 250], ..e(3, "kopi  Yes, for free", 200, 50) }); } else { v.push(button(3, "View 1 reply", 200)); }
            v.push(Element { edit: true, tap: true, hint: "Add a comment...".into(), text: if self.draft { "half a thought".into() } else { String::new() }, ..e(4, "", 1100, 50) });
        } else if self.at < 3 {
            v.push(e(1, ["kopi", "roti", "cat"][self.at], 0, 50)); v.push(Element { kind: "ImageView".into(), label: format!("Photo {}", self.slide), ..e(2, "", 100, 500) }); v.push(e(3, if self.unfolded { "kopi  Beans are back, roasted on Friday" } else { "kopi  Beans are…" }, 620, 50));
            if !self.unfolded { v.push(button(4, "more", 680)); } v.push(button(5, "View all 2 comments", 740)); v.push(button(6, "Turn sound on", 800)); v.push(button(7, "Follow", 860));
        } else { v.push(e(1, "You have seen everything", 0, 50)); }
        Screen { number: self.n, app: if self.away { "mail" } else { "app" }.into(), size: [600, 1200], elements: v, ..Default::default() }
    }
}
#[derive(Clone)] struct Phone(Rc<RefCell<Feed>>);
impl Device for Phone {
    fn look(&mut self, _: bool) -> Result<(Screen, Option<Shot>), DeviceError> { let f = self.0.borrow(); Ok((f.screen(), Some(picture(100, f.slide as u8 * 80)))) }
    fn wait(&mut self, _: u64) -> Result<Screen, DeviceError> { Ok(self.0.borrow().screen()) }
    fn text(&mut self, _: usize, _: u64) -> Result<String, DeviceError> { unreachable!() }
    fn act(&mut self, a: &Act, _: u64, _: bool) -> Result<Acted, DeviceError> {
        let mut f = self.0.borrow_mut(); let name = |i: usize| f.screen().get(i).unwrap().name().to_string(); let before = f.screen();
        let what = match a { Act::Tap { i } => name(*i), Act::Scroll { i, dir } => format!("{dir}{}", if i.is_some() { " on the picture" } else { "" }), Act::Key { key } => key.clone(), a => format!("{a:?}") };
        match what.as_str() { "more" => f.unfolded = true, "View all 2 comments" => f.open = true, "View 1 reply" => f.replies = true, "Turn sound on" => f.loud = true, "back" => { f.open = false; f.replies = false; }
            "right on the picture" => f.slide = (f.slide + 1).min(2), "down" if !f.open => { f.at = (f.at + 1).min(3); f.slide = 0; f.unfolded = false; } _ => {} }
        f.acts.push(what); if f.screen() != before { f.n += 1; } Ok(Acted { changed: f.screen() != before, screen: f.screen(), typed: None, copied: None, same: false })
    }
    fn film(&mut self, ms: u64, _: u64, _: bool) -> Result<Film, DeviceError> { let mut f = self.0.borrow_mut(); f.films.push(ms); let peak = f.sounds.pop_front(); Ok(Film { shots: if ms > 5000 { vec![picture(100, 0), picture(100, 255), picture(100, 250)] } else { vec![picture(100, 0); 2] }, sound: peak.map(|peak| Sound { wav: "WAV".into(), peak }) }) }
}
/// Answers "posts" and "post" from two lists and keeps what it was asked.
#[derive(Default)] struct Eyes { spots: VecDeque<Result<Value, String>>, posts: VecDeque<Result<Value, String>>, asked: Vec<(String, usize)>, cost: f64 }
impl Planner for Eyes {
    fn plan(&mut self, _: &Situation) -> Result<Vec<Step>, String> { unreachable!() } fn spent(&self) -> f64 { self.cost }
    fn answer(&mut self, t: &Task) -> Result<Value, String> { assert!(t.quick && t.rules.contains("gnore")); self.asked.push((t.text.clone(), t.shots.len())); self.cost += 0.01; if t.name == "posts" { self.spots.pop_front() } else { self.posts.pop_front() }.unwrap_or(Err("nothing".into())) }
}
struct Voice(VecDeque<Result<Said, String>>);
impl Ears for Voice { fn theme(&self) -> &str { "" } fn long(&self) -> u64 { 1 } fn enough(&self) -> f64 { 0.5 } fn hear(&mut self, _: &str, _: &str) -> Result<Heard, String> { unreachable!() } fn said(&mut self, _: &str) -> Result<Said, String> { self.0.pop_front().unwrap_or(Ok(Said::default())) } }
struct Nobody; impl Owner for Nobody { fn approve(&mut self, a: &Approval) -> bool { panic!("watching asks for nothing: {a:?}") } fn hand_over(&mut self, _: &str, _: &mut dyn Device) -> Result<bool, String> { unreachable!() } fn ask(&mut self, _: &str) -> Option<String> { unreachable!() } }
struct T { phone: Phone, eyes: Eyes, ears: Option<Voice>, rules: Rules, log: Vec<Value>, st: Session }
fn spot(author: &str, more: Value) -> Value { let mut s = json!({"author": author, "words": "", "known": false, "whole": true, "media": 2}); for (k, v) in more.as_object().unwrap() { s[k] = v.clone(); } json!({"posts": [s]}) }
fn t(spots: Vec<Value>, posts: Vec<Value>) -> T { T { phone: Phone(Default::default()), eyes: Eyes { spots: spots.into_iter().map(Ok).collect(), posts: posts.into_iter().map(Ok).collect(), ..Default::default() }, ears: None, rules: Rules { apps: vec!["app".into()], ..Default::default() }, log: vec![], st: Session::default() } }
impl T { fn go(&mut self, count: usize) -> String {
    self.st.screen = self.phone.0.borrow().screen(); let mut phone = self.phone.clone(); let log = &mut self.log;
    let r = Agent { rules: &self.rules, device: &mut phone, planner: &mut self.eyes, decider: None, ears: self.ears.as_mut().map(|e| e as &mut dyn Ears), owner: &mut Nobody, log: &mut |v| log.push(v), memory: None, job: None, pause: Default::default() }.watch(Step { what: Do::Watch, target: "the price".into(), count, ..Default::default() }, &mut self.st);
    match r.unwrap() { Next::Replan(w) => w, Next::Again(_) => "again".into(), _ => panic!() } }
    fn acts(&self) -> Vec<String> { self.phone.0.borrow().acts.clone() } }
fn simple(by: &str) -> Value { json!({"author": by, "kind": "photo", "ad": false, "about": "x", "caption": "kopi  Beans are…"}) }

#[test] fn it_unfolds_everything_of_a_post_and_writes_down_only_what_was_there() {
    let mut t = t(vec![spot("kopi", json!({"slides": 3, "more": 4, "comments": 5}))], vec![json!({"author": "kopi", "kind": "slides", "ad": true, "about": "beans", "caption": "kopi  Beans are back, roasted on Friday", "in_pictures": ["SALE"],
        "comments": [{"by": "dewi", "text": "Can you grind them?", "replies": [{"by": "kopi", "text": "Yes, for free"}, {"by": "kopi", "text": "made up"}]}, {"by": "x", "text": "never written"}, {"by": "y", "text": " "}]})]);
    let w = t.go(1); assert!(w.contains("1 posts were watched"), "{w}"); assert_eq!(t.acts(), ["right on the picture", "right on the picture", "more", "View all 2 comments", "View 1 reply", "down", "back"]);
    let p = &t.st.posts[0]; assert_eq!(p["caption"], "Beans are back, roasted on Friday"); assert!(p["caption_unsure"].is_null()); assert_eq!(p["comments"], json!([{"by": "dewi", "text": "Can you grind them?", "replies": [{"by": "kopi", "text": "Yes, for free"}]}]));
    let (asked, pictures) = &t.eyes.asked[1]; assert_eq!(*pictures, 3); assert!(asked.contains("find out: the price") && asked.contains("90: \"kopi  Yes, for free\"") && asked.contains("roasted on Friday"), "{asked}"); assert!(t.st.read[0].contains("grind") && t.log.iter().any(|v| v["post"]["app"] == "app"));
}
#[test] fn a_video_is_listened_to_until_it_starts_over() {
    let mut t = t(vec![spot("roti", json!({"video": true, "sound": 6}))], vec![simple("roti")]); t.phone.0.borrow_mut().sounds = [0.5; 4].into(); let said = |w: &str| Ok(Said { words: Some(w.into()), music: 0.7 });
    t.ears = Some(Voice([said("We open our new shop in Bandung on Saturday"), said("at eight in the morning, come early all of you"), said("early. We open our new shop in Bandung on Sat"), said("not heard")].into())); t.go(1);
    let p = &t.st.posts[0]; assert_eq!(p["said"], "We open our new shop in Bandung on Saturday at eight in the morning, come early all of you"); assert_eq!((&p["music"], &p["silent"]), (&json!(true), &Value::Null)); assert_eq!(t.phone.0.borrow().films, [15_000; 3]); assert_eq!(t.acts()[0], "Turn sound on"); assert_eq!(t.eyes.asked[1].1, 6, "the first look and the moments that differ from the one before");
}
#[test] fn a_silent_video_is_only_looked_at() {
    for (sound, ears) in [(Some(0.0), true), (None, true), (Some(0.5), false)] { let mut t = t(vec![spot("roti", json!({"video": true}))], vec![simple("roti")]); t.phone.0.borrow_mut().sounds = sound.into_iter().collect(); t.ears = ears.then(|| Voice([].into())); t.go(1); assert_eq!((t.phone.0.borrow().films.len(), &t.st.posts[0]["silent"]), (1, &json!(true))); }
    let mut t = self::t(vec![spot("roti", json!({"video": true}))], vec![simple("roti")]); t.phone.0.borrow_mut().sounds = [0.5].into(); t.ears = Some(Voice([Err("down".into())].into())); t.go(1); assert!(t.log.iter().any(|v| v["not_done"].as_str().is_some_and(|n| n.contains("could not understand the sound: it could not be reached")))); assert_eq!(t.st.posts.len(), 1);
}
#[test] fn it_goes_from_post_to_post_and_stops_where_the_feed_ends() {
    let known = |a: &str| { let mut s = spot(a, json!({})); s["posts"][0]["known"] = json!(true); s }; let mut t = t(vec![spot("kopi", json!({})), spot("roti", json!({})), spot("cat", json!({})), known("cat"), known("cat"), known("cat")], vec![simple("kopi"), simple("roti"), simple("cat")]);
    let w = t.go(9); assert!(w.contains("3 posts were watched. There are no more posts"), "{w}"); assert_eq!(t.st.posts.iter().map(|p| p["number"].as_u64().unwrap()).collect::<Vec<_>>(), [1, 2, 3]); assert!(t.eyes.asked[2].0.contains("- kopi: "), "it is told what was watched"); let ids: HashSet<_> = t.st.posts.iter().map(|p| p["id"].to_string()).collect(); assert_eq!(ids.len(), 3);
    // asked for more at the end: there are none, and that is an answer
    t.eyes.spots = (0..4).map(|_| Ok(known("cat"))).collect(); let w = t.go(2); assert!(w.contains("all 3") && w.contains("`done`") && !w.contains("Is this a screen"), "{w}");
}
#[test] fn a_post_that_is_cut_off_waits_until_it_is_whole() {
    let half = || spot("kopi", json!({"whole": false})); let mut a = t(vec![half(), spot("kopi", json!({}))], vec![simple("kopi")]); a.go(1); assert_eq!(a.acts()[0], "down");
    let mut b = t(vec![half(), half(), half()], vec![simple("kopi")]); b.go(1); assert_eq!((b.acts()[..2].to_vec(), b.st.posts.len()), (vec!["down".to_string(); 2], 1), "one that never fits is taken as it is");
    let s = |y: i32, below: bool| { let mut v = vec![Element { area: [0, y, 600, 1200], ..e(2, "", y, 1) }]; if below { v.push(e(3, "caption", 1199, 1)); } Screen { size: [600, 1200], elements: v, ..Default::default() } };
    for (y, below, whole) in [(700, false, false), (700, true, true), (0, false, true)] { let mut t = t(vec![spot("kopi", json!({}))], vec![]); t.st.screen = s(y, below); let mut phone = t.phone.clone(); let got = Agent { rules: &t.rules, device: &mut phone, planner: &mut t.eyes, decider: None, ears: None, owner: &mut Nobody, log: &mut |_| {}, memory: None, job: None, pause: Default::default() }.spots(None, &t.st).unwrap(); assert_eq!(got[0].whole, whole, "{y} {below}"); }
}
#[test] fn it_only_taps_what_shows_more() {
    for (n, yes) in [("View 3 replies", true), ("Lihat 2 balasan", true), ("3 replies", true), ("Reply", false), ("Balas", false), ("View profile", false)] { assert_eq!(unfolds_replies(n), yes, "{n}"); }
    let mut t = t(vec![spot("kopi", json!({"comments": 7, "more": 99}))], vec![simple("kopi")]); t.go(1); assert!(!t.acts().contains(&"Follow".to_string()), "{:?}", t.acts()); assert!(t.log.iter().any(|v| v["left_alone"] == "Follow"));
    let mut d = self::t(vec![], vec![]); d.phone.0.borrow_mut().open = true; d.phone.0.borrow_mut().draft = true; d.st.screen = d.phone.0.borrow().screen(); let mut phone = d.phone.clone(); assert!(!Agent { rules: &d.rules, device: &mut phone, planner: &mut d.eyes, decider: None, ears: None, owner: &mut Nobody, log: &mut |_| {}, memory: None, job: None, pause: Default::default() }.unfold(3, &mut d.st).unwrap(), "not while a text waits to be sent");
}
#[test] fn it_stops_for_money_other_apps_and_models_that_fail() {
    let mut a = t(vec![spot("kopi", json!({})), spot("roti", json!({}))], vec![simple("kopi")]); a.rules.max_dollars = 0.015; assert!(a.go(3).contains("spending limit")); assert_eq!(a.st.posts.len(), 1);
    let mut b = t(vec![], vec![]); b.phone.0.borrow_mut().away = true; assert!(b.go(3).contains("mail is on screen")); assert!(b.eyes.asked.is_empty(), "nothing of another app goes to a model");
    let mut c = t(vec![], vec![]); let w = c.go(3); assert!(w.contains("No post could be watched") && w.contains("could not judge the screen"), "{w}"); assert_eq!(c.eyes.asked.len(), 2, "asked twice");
    let mut d = t(vec![spot("kopi", json!({}))], vec![]); d.go(1); assert_eq!((&d.st.posts[0]["author"], &d.st.posts[0]["incomplete"]), (&json!("kopi"), &json!(true)), "a post without a description is still counted");
}
#[test] fn pictures_are_cut_to_the_post_and_compared_there() {
    let (a, b) = (picture(100, 0), picture(100, 255)); let dot = [200, 200, 400, 400]; assert!(change(&a, &b, dot, [600, 1200]).unwrap() > 200.0); assert!(change(&a, &b, [0, 800, 600, 1200], [600, 1200]).unwrap() < OTHER); assert_eq!(cut(&a, dot, [600, 1200]).size, [100, 100]);
    let bad = Shot { jpeg: "x".into(), size: [1, 1] }; assert_eq!((change(&a, &bad, dot, [600, 1200]), cut(&bad, dot, [600, 1200])), (None, bad.clone())); assert_eq!(cut(&a, [0, 0, 5, 5], [600, 1200]), a);
}
#[test] fn a_comment_that_lost_a_piece_of_a_word_is_put_right() {
    let l: Vec<String> = ["ana  Mochi7", "Rp 70.000 only", "budi  What is its name?"].map(String::from).into(); assert_eq!(cut_word(&l, "ana", "Mochi"), Some("Mochi7")); assert_eq!(cut_word(&l, "", "0.000 only"), Some("Rp 70.000 only"));
    for right in ["Mochi7", "what is its NAME", "Luna", "", "\u{2615}"] { assert_eq!(cut_word(&l, "ana", right), None, "{right}"); }
    let bad = json!({"author": "kopi", "kind": "photo", "ad": false, "about": "x", "comments": [{"by": "dewi", "text": "Can you grind the", "replies": [{"by": "kopi", "text": "Yes, for fre"}]}]});
    for again in [vec![], vec![json!({"author": "kopi", "about": "y", "comments": [{"by": "dewi", "text": "Can you grind them?"}]})]] { let n = again.len(); let mut posts = vec![bad.clone()]; posts.extend(again); let mut t = t(vec![spot("kopi", json!({"comments": 5}))], posts); t.go(1); let c = &t.st.posts[0]["comments"][0];
        assert_eq!(c["text"], "Can you grind them?"); if n == 0 { assert_eq!(c["replies"][0]["text"], "Yes, for free"); } let q = &t.eyes.asked[2].0; assert!(q.contains("a comment says \"Yes, for free\", not \"Yes, for fre\""), "{q}"); }
}
struct Judge { fits: f64, told: f64, asked: usize }
impl Decider for Judge {
    fn pick(&mut self, _: &str, _: &Step, _: &Screen, _: &[usize]) -> Result<Pick, String> { unreachable!() } fn check(&mut self, _: &str, _: &Screen, _: Option<&Shot>) -> Result<f64, String> { unreachable!() }
    fn judge(&mut self, s: Value, q: &str) -> Option<Result<f64, String>> { if q == POSTS { self.asked += 1; assert_eq!(s["posts"][0]["author"], "kopi"); Some(Ok(self.fits)) } else if q == TOLD || q == SENT { assert_eq!(q == SENT, s["sent"] != json!([])); Some(Ok(self.told)) } else { Some(Ok(0.1)) } } }
#[test] fn the_answer_is_compared_with_the_posts() {
    for (fits, told, right, again) in [(0.9, 0.9, true, false), (0.01, 0.9, false, true), (0.7, 0.01, false, false)] {
        let mut t = t(vec![spot("kopi", json!({}))], vec![simple("kopi")]); t.go(1); let mut j = Judge { fits, told, asked: 0 }; let mut phone = t.phone.clone();
        let r = Agent { rules: &t.rules, device: &mut phone, planner: &mut t.eyes, decider: Some(&mut j), ears: None, owner: &mut Nobody, log: &mut |_| {}, memory: None, job: None, pause: Default::default() }.answer("watch one post", "Beans are back", &mut t.st).unwrap();
        assert_eq!((t.st.checked, matches!(r, Some(Next::Replan(_))), j.asked), (right, again, 1), "{fits} {told}");
    }
}

/// A server that keeps what it gets and gives these answers: status, one header, text.
fn place(answers: Vec<(u16, &'static str, &'static str)>) -> (String, std::thread::JoinHandle<Vec<(String, Value)>>) {
    use std::io::{Read, Write}; let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); let url = format!("http://{}/in", l.local_addr().unwrap());
    (url, std::thread::spawn(move || answers.into_iter().map(|(code, header, text)| { let (mut c, _) = l.accept().unwrap(); let mut b = vec![]; let mut x = [0; 4096];
        let (head, body) = loop { let n = c.read(&mut x).unwrap(); b.extend(&x[..n]); let t = String::from_utf8_lossy(&b).to_string(); if let Some((h, d)) = t.split_once("\r\n\r\n") { let long: usize = h.to_lowercase().split("content-length: ").nth(1).unwrap().lines().next().unwrap().parse().unwrap(); if d.len() >= long { break (h.to_string(), d.to_string()); } } };
        write!(c, "HTTP/1.1 {code} X\r\n{header}content-length: {}\r\nconnection: close\r\n\r\n{text}", text.len()).unwrap(); (head, serde_json::from_str(&body).unwrap()) }).collect()))
}
fn to(url: &str) -> SendConfig { SendConfig { url: url.into(), ..Default::default() } }
use crate::{config::SendConfig, run::send::deliver};
struct Fits(Vec<f64>); impl Decider for Fits { fn pick(&mut self, _: &str, _: &Step, _: &Screen, _: &[usize]) -> Result<Pick, String> { unreachable!() } fn check(&mut self, _: &str, _: &Screen, _: Option<&Shot>) -> Result<f64, String> { unreachable!() } fn judge(&mut self, s: Value, _: &str) -> Option<Result<f64, String>> { assert_eq!(s["rule"], "has a price"); Some(if self.0.is_empty() { Err("down".into()) } else { Ok(self.0.remove(0)) }) } }
impl T { fn send(&mut self, name: &str, rule: &str, mut d: Option<Fits>) -> String { let mut phone = self.phone.clone(); let log = &mut self.log;
    let r = Agent { rules: &self.rules, device: &mut phone, planner: &mut self.eyes, decider: d.as_mut().map(|d| d as &mut dyn Decider), ears: None, owner: &mut Nobody, log: &mut |v| log.push(v), memory: None, job: None, pause: Default::default() }.send(Step { what: Do::Send, target: name.into(), text: rule.into(), ..Default::default() }, &mut self.st);
    match r.unwrap() { Next::Replan(w) => w, _ => panic!() } } }
fn with_posts(n: usize, url: &str) -> T { let mut t = t(vec![], vec![]); t.st.posts = (1..=n).map(|k| json!({"author": format!("a{k}"), "id": format!("id{k}"), "number": k})).collect(); t.rules.send.insert("sheet".into(), to(url)); t }

#[test] fn posts_that_fit_are_sent_once_and_unclear_ones_are_told() {
    let (u, h) = place(vec![(200, "", "{}"), (200, "", "")]); let mut t = with_posts(4, &u); let w = t.send("sheet", "has a price", Some(Fits(vec![0.9, 0.1, 0.5, 0.8])));
    assert!(w.contains("sent 2 of 4") && w.contains("a1 (1), a4 (4)") && w.contains("not clear whether they fit: a3 (3)") && !w.contains("a2"), "{w}"); let got = h.join().unwrap(); assert_eq!(got[0].1, json!({"post": {"author": "a1", "id": "id1", "number": 1}, "rule": "has a price"})); assert!(!got[0].0.to_lowercase().contains("authorization"));
    let w = t.send("sheet", "has a price", Some(Fits(vec![0.0, 0.0]))); assert!(w.contains("sent 0 of 4") && w.contains("2 were there already"), "{w}"); assert_eq!(t.st.done.len(), 2);
    t.st.posts.truncate(1); t.st.posts[0]["id"] = json!("new"); assert!(t.send("sheet", "has a price", Some(Fits(vec![]))).contains("not clear"), "a judge that fails sends nothing");
}
#[test] fn without_a_model_for_decisions_the_planner_judges() {
    for (said, n) in [("yes", 1), ("no", 0), ("unclear", 0)] { let (u, _h) = place(vec![(200, "", ""); n]); let mut t = with_posts(1, &u); t.eyes.posts.push_back(Ok(json!({"fits": said}))); assert_eq!(t.send("sheet", "has a price", None).contains("sent 1 of 1"), n == 1, "{said}"); }
}
#[test] fn nothing_is_sent_to_unknown_places_or_without_posts_or_a_rule() {
    let mut t = with_posts(1, "http://127.0.0.1:1/"); assert!(t.send("other", "x", None).contains("There are: sheet")); assert!(t.send("sheet", " ", None).contains("needs `text`")); t.st.posts.clear(); assert!(t.send("sheet", "x", None).contains("`watch` first")); t.rules.send.clear(); assert!(t.send("sheet", "x", None).contains("has set up none"));
}
#[test] fn what_was_not_taken_is_said() {
    let one = json!({"id": "x"}); let try_ = |a: Vec<(u16, &'static str, &'static str)>| { let (u, h) = place(a); let r = deliver(&to(&u), &one, "r"); (r, h.join().unwrap().len()) };
    assert_eq!(try_(vec![(500, "", "busy"), (200, "", "{\"ok\": true}")]), (Ok(()), 2)); let (r, n) = try_(vec![(400, "", "bad key")]); assert_eq!((r.unwrap_err().contains("400: bad key"), n), (true, 1)); assert!(try_(vec![(200, "", "{\"ok\": false, \"error\": \"no sheet\"}")]).0.unwrap_err().contains("no sheet")); assert!(try_(vec![(302, "location: http://x/\r\n", "")]).0.unwrap_err().contains("elsewhere")); assert_eq!(try_(vec![(503, "", ""); 3]).1, 3);
    let (u, h) = place(vec![(400, "", ""); 2]); let mut t = with_posts(5, &u); let w = t.send("sheet", "has a price", Some(Fits(vec![1.0; 5]))); assert!(w.contains("NOT sent: a1 (1), a2 (2), and maybe more"), "{w}"); assert!(t.st.sent.is_empty()); h.join().unwrap();
}
#[test] fn the_key_goes_where_the_owner_says_and_never_into_the_log() {
    std::env::set_var("PLAN6_TEST_SEND", "s3cret"); let (u, h) = place(vec![(200, "", ""), (200, "", ""), (400, "", "s3cret is wrong")]); let mut p = SendConfig { key_env: "PLAN6_TEST_SEND".into(), ..to(&u) };
    deliver(&p, &json!({}), "r").unwrap(); p.key_in_body = true; deliver(&p, &json!({}), "r").unwrap(); let e = deliver(&p, &json!({}), "r").unwrap_err(); assert!(e.contains("***") && !e.contains("s3cret")); let g = h.join().unwrap();
    assert!(g[0].0.contains("Bearer s3cret") && g[0].1["key"].is_null()); assert!(!g[1].0.contains("s3cret")); assert_eq!(g[1].1["key"], "s3cret"); p.key_env = "PLAN6_TEST_NONE".into(); assert!(deliver(&p, &json!({}), "r").unwrap_err().contains("is not set"));
}

#[test] fn a_later_run_passes_by_what_was_watched_without_asking() {
    let d = std::env::temp_dir().join(format!("plan6-watch-job-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); let mut a = t(vec![spot("kopi", json!({})), spot("roti", json!({}))], vec![simple("kopi"), simple("roti")]); a.go(2);
    assert!(!a.st.seen.is_empty());
    let mut b = t(vec![spot("cat", json!({}))], vec![simple("cat")]); (b.st.posts, b.st.seen, b.st.passing) = (a.st.posts.clone(), a.st.seen.clone(), true); let w = b.go(1);
    assert!(w.contains("1 posts were watched, 3 in all"), "{w}"); assert_eq!(b.eyes.asked.len(), 2, "one look for posts and one post: {:?}", b.eyes.asked); assert_eq!((&b.st.posts[2]["author"], &b.st.posts[2]["number"]), (&json!("cat"), &json!(3))); assert!(!b.st.passing);
}
#[test] fn the_planner_gets_older_posts_in_short() {
    let mut a = t(vec![], vec![]); a.st.posts = vec![json!({"number": 1, "author": "kopi", "ad": true, "about": "beans\nfor sale", "facts": [{"name": "price", "value": "20"}]}), json!({"number": 2, "author": "roti"})]; a.st.read = vec![format!("{WATCHED}\n{{}}\n")];
    let e = earlier(&a.st); assert!(e.contains("# 1 posts") && e.contains("1. kopi (ad): beans for sale | price: 20") && !e.contains("roti"), "{e}"); a.st.read.push(format!("{WATCHED}\n{{}}\n")); assert_eq!(earlier(&a.st), "");
}
