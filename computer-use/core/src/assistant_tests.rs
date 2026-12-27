use super::*;
use std::{cell::RefCell, rc::Rc, sync::mpsc::channel};

/// Sees one message come in at the third look.
#[cfg(unix)]
struct Eye(u32);
#[cfg(unix)]
impl Eyes for Eye { fn look(&mut self) -> Result<Vec<crate::device::Notice>, String> { self.0 += 1; Ok(if self.0 < 3 { vec![] } else { vec![serde_json::from_value(json!({"key": "k", "app": "shop", "title": "Rina", "text": "open today?", "minutes": 0})).unwrap()] }) } fn judge(&mut self, _: Value, _: &str) -> Result<f64, String> { if self.0 == 4 { Ok(1.0) } else { Err("busy".into()) } } }
/// Answers one after the other and keeps what it was asked.
struct Mind(VecDeque<Result<Value, String>>, Rc<RefCell<Vec<String>>>);
impl Planner for Mind { fn plan(&mut self, _: &crate::models::Situation) -> Result<Vec<crate::models::Step>, String> { unreachable!() } fn answer(&mut self, t: &Task) -> Result<Value, String> { self.1.borrow_mut().push(t.text.clone()); self.0.pop_front().unwrap_or(Err("no model".into())) } }
#[derive(Clone, Default)]
struct Out(Rc<RefCell<Vec<u8>>>);
impl Write for Out { fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { self.0.borrow_mut().extend(b); Ok(b.len()) } fn flush(&mut self) -> std::io::Result<()> { Ok(()) } }
#[derive(Default)]
struct Phone { events: VecDeque<Event>, there: bool, pages: Vec<String>, ends: Vec<String>, broken: bool }
struct Page1(Rc<RefCell<Phone>>);
impl Far for Page1 {
    fn poll(&mut self, _: Duration) -> Option<Event> { self.0.borrow_mut().events.pop_front() } fn watched(&self) -> bool { self.0.borrow().there } fn ready(&self) -> bool { true }
    fn picture(&mut self, _: [i32; 2], _: &[u8]) {} fn show(&mut self, _: Value) {} fn end(self: Box<Self>, how: &str, _: Option<Value>) { self.0.borrow_mut().ends.push(how.into()); }
}
fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("plan6-chat-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
struct T { dir: PathBuf, board: Arc<Mutex<Board>>, out: Out, asked: Rc<RefCell<Vec<String>>>, phone: Rc<RefCell<Phone>> }
impl T {
    fn new(n: &str) -> T { T { dir: dir(n), board: Default::default(), out: Out::default(), asked: Default::default(), phone: Default::default() } }
    /// Runs `f` with an assistant whose model gives these answers.
    fn with(&self, phone: bool, answers: Vec<Value>, f: impl FnOnce(&mut Assistant)) {
        let mut mind = Mind(answers.into_iter().map(|v| if let Some(e) = v["err"].as_str() { Err(e.into()) } else { Ok(v) }).collect(), self.asked.clone()); let mut out = self.out.clone(); let p = self.phone.clone();
        let open: Option<Open> = phone.then(|| Box::new(move |g: Page| { if p.borrow().broken { return Err("no net".into()); }
        if let Page::Question { text, details, choices } = g { assert!(text.chars().count() <= 300 && details.chars().count() <= 1000); p.borrow_mut().pages.push(text + "|" + &details + "|" + &choices.join("/")); } Ok((Box::new(Page1(p.clone())) as Box<dyn Far>, String::new())) }) as _);
        f(&mut Assistant::new(&self.dir, "Apps the agent may use: Photogram".into(), &mut mind, self.board.clone(), &mut out, open, None).unwrap());
    }
    fn said(&self) -> String { String::from_utf8(self.out.0.borrow().clone()).unwrap() }
    fn waiting(&self) -> Vec<Work> { self.board.lock().unwrap().waiting.iter().map(|w| w.0.clone()).collect() }
    fn ask(&self, kind: &str) { std::fs::write(self.dir.join("ask.json"), json!({"id": "7", "kind": kind, "text": "The agent wants to tap Send"}).to_string()).unwrap(); }
    fn answer(&self) -> Option<String> { let v: Value = serde_json::from_slice(&std::fs::read(self.dir.join("answer.json")).ok()?).unwrap(); let _ = std::fs::remove_file(self.dir.join("answer.json")); Some(v["text"].as_str().unwrap().into()) }
}
fn run(goal: &str) -> Value { json!({"say": "Oke", "do": [{"do": "run", "goal": goal}]}) }

#[test] fn a_message_becomes_a_task_and_the_next_one_knows_the_conversation() {
    let t = T::new("task"); t.with(false, vec![run("Post foto kopi"), json!({"say": "Baik", "do": [{"do": "stop"}, {"do": "run", "goal": "Post foto kedua"}]})], |a| { a.typed("post foto kopi"); a.news(News::Ended { goal: "Post foto kopi".into(), how: "Done: ada 2 foto".into() }); a.typed("yang kedua saja"); });
    assert_eq!(t.waiting(), [Work::Goal("Post foto kedua".into())]); let q = &t.asked.borrow()[1]; for x in ["owner: post foto kopi", "you: Oke\n(started: Post foto kopi)", "result of \"Post foto kopi\": Done: ada 2 foto", "<<<message\nyang kedua saja", "Photogram"] { assert!(q.contains(x), "{x}: {q}"); }
    assert!(t.said().contains("plan6: Done: ada 2 foto")); t.with(false, vec![], |a| assert_eq!(a.talk.lines.len(), 5)); // still there the next time
}
#[test] fn work_waits_its_turn_and_stop_needs_no_model() {
    let t = T::new("stop"); t.board.lock().unwrap().running = Some("a".into()); t.with(false, vec![run("b")], |a| { a.typed("b"); a.typed("STOP!"); }); assert!(t.said().contains("Next: b") && t.said().contains("Stopping.")); assert!(t.waiting().is_empty() && t.dir.join("stop").exists());
    let u = T::new("idle"); u.with(false, vec![], |a| a.typed("berhenti")); assert!(u.said().contains("Nothing is being worked on") && !u.dir.join("stop").exists());
}
#[test] fn a_late_yes_starts_nothing_and_no_task_starts_twice() {
    let t = T::new("late"); t.ask("approve"); t.with(false, vec![run("B"), run("a")], |a| { a.question(); std::fs::remove_file(t.dir.join("ask.json")).unwrap(); a.question(); a.typed("yes"); assert!(t.asked.borrow().is_empty() && t.said().contains("no open question"));
        a.board.lock().unwrap().running = Some("b".into()); a.typed("b"); assert!(t.asked.borrow()[1].contains("must not start again")); assert_eq!(t.waiting(), [Work::Goal("a".into())]); a.over = None; a.typed("yes"); assert_eq!(t.asked.borrow().len(), 4); });
}
#[test] fn schedules_notes_and_pauses() {
    let t = T::new("plan"); t.with(false, vec![json!({"say": "", "do": [{"do": "schedule", "goal": "A", "when": "08:00"}, {"do": "schedule", "goal": "B", "when": "weekdays 09:00"}, {"do": "keep", "text": "Rina is my sister"}, {"do": "pause"}]}), json!({"say": "", "do": [{"do": "unschedule", "number": 1}, {"do": "unschedule", "number": "2"}, {"do": "schedule", "goal": "A", "when": "20:00"}, {"do": "unkeep", "number": "1"}, {"do": "resume"}]})], |a| {
        a.typed("x"); assert!(a.dir.join("paused").exists()); assert!(a.state("").contains("It is paused") && a.state("").contains("1. Rina is my sister") && a.state("").contains("2. weekdays 09:00: B")); a.typed("y"); assert!(!a.dir.join("paused").exists() && a.talk.kept.is_empty()); });
    let l = Schedule::new(&t.dir).list().unwrap(); assert!(l.contains("20:00: A") && !l.contains("08:00") && !l.contains(": B"), "{l}"); assert!(t.said().contains("while this chat is open"));
}
#[test] fn unfinished_work_goes_on_or_is_dropped() {
    let t = T::new("more"); std::fs::create_dir_all(t.dir.join("jobs")).unwrap(); let mut j = job::Job::new(&t.dir, "watch 60 posts"); j.done.push("open".into()); j.save().unwrap();
    t.with(false, vec![json!({"say": "", "do": [{"do": "continue", "number": "1"}]}), json!({"say": "", "do": [{"do": "drop", "number": "1"}]})], |a| { a.typed("go on"); a.typed("forget it"); }); assert_eq!(t.waiting(), [Work::Continue("1".into())]); assert!(job::Job::all(&t.dir).is_empty());
}
#[test] fn a_wrong_answer_is_asked_again_and_nothing_of_it_happens() {
    for bad in [json!({"say": "", "do": [{"do": "run", "goal": "a"}, {"do": "schedule", "goal": "b", "when": "soon"}]}), json!({"say": "", "do": [{"do": "run"}]}), json!({"say": "", "do": [{"do": "unschedule", "number": "9"}]}), json!({"say": "", "do": [{"do": "schedule", "goal": "b", "when": "2020-01-01 08:00"}]}), json!({"say": "", "do": [{"do": "continue", "number": "1"}]}), json!({"say": "", "do": [{"do": "unkeep", "number": "0"}]}), json!({"say": "", "do": [{"do": "keep"}]}), json!({"say": "", "do": [{"do": "react", "goal": "x"}]}), json!({"say": "", "do": [{"do": "unreact", "number": "1"}]}), json!({"say": "", "do": [{"do": "buy"}]}), json!({"say": "", "do": []}), json!({"say": "x", "do": 5}), json!({"err": "busy"})] {
        let t = T::new("bad"); t.with(false, vec![bad.clone(), run("c")], |a| a.typed("x")); assert_eq!(t.waiting(), [Work::Goal("c".into())], "{bad}"); assert!(t.asked.borrow()[1].contains("nothing of it happened"));
    }
    let t = T::new("blind"); let react = || json!({"say": "", "do": [{"do": "react", "when": "a mail comes", "goal": "x"}]}); t.with(false, vec![react(), run("c")], |a| { a.blind = true; a.typed("x"); }); assert!(t.asked.borrow()[1].contains("switched off in the settings"), "notifications that are not read cannot be waited for");
    let t = T::new("never"); t.with(false, vec![], |a| a.typed("x")); assert!(t.waiting().is_empty() && t.said().contains("nothing was started: it could not be reached") && t.said().contains("(the model: no model)"));
}
#[test] fn only_a_typed_yes_answers_an_approval() {
    let t = T::new("yes"); t.ask("approve"); t.with(false, vec![json!({"say": "ok", "do": [{"do": "stop"}]}), json!({"say": "hm", "do": []})], |a| {
        a.question(); a.typed("yes"); assert_eq!(t.answer(), None); assert!(t.said().contains("type it again")); // typed before it could be read
        let read = |a: &mut Assistant| a.asked.as_mut().unwrap().1 = Instant::now().checked_sub(Duration::from_secs(2)).unwrap(); read(a);
        a.typed("change the text first"); assert_eq!(t.answer(), None); assert!(t.asked.borrow()[0].contains("not through you")); a.typed("yes please"); assert_eq!(t.answer(), None); a.typed(" Yes "); assert_eq!(t.answer().as_deref(), Some("yes")); a.question(); });
    assert_eq!(t.said().matches("wants to tap Send").count(), 1); let _ = std::fs::remove_file(t.dir.join("ask.json"));
    for (kind, typed, gets) in [("approve", "tidak", "no"), ("hand_over", "selesai", "done"), ("hand_over", "no", "no"), ("ask", "Rina, not Budi", "Rina, not Budi")] { let t = T::new("kinds"); t.ask(kind); t.with(false, vec![], |a| { a.question(); a.asked.as_mut().unwrap().1 = Instant::now().checked_sub(Duration::from_secs(2)).unwrap(); a.typed(typed); }); assert_eq!(t.answer().as_deref(), Some(gets)); }
}
#[test] fn the_phone_gets_what_was_not_read_here_and_can_write_back() {
    let t = T::new("phone"); let end = |h: &str| News::Ended { goal: "g".into(), how: h.into() }; let (_tx, rx) = channel(); t.with(true, vec![run("lagi")], |a| {
        a.typed = Some(Instant::now()); a.news(end("Done: here")); assert!(t.phone.borrow().pages.is_empty()); a.typed = None;
        a.news(end("Done: one")); a.news(end("Done: two")); assert_eq!(t.phone.borrow().pages, ["Done: one||", "Done: one\n\nDone: two||"]); assert_eq!(t.phone.borrow().ends, ["cancelled"]);
        { let mut p = t.phone.borrow_mut(); p.there = true; p.events.push_back(Event::Text("sekali lagi".into())); } a.round(&rx); assert_eq!(t.phone.borrow().ends[1], "answered"); assert_eq!(t.phone.borrow().pages[2], "Oke||"); // the answer to that goes there too
        a.news(end(&"x".repeat(2000))); assert!(t.phone.borrow().pages[3].starts_with("News from plan6.") && t.phone.borrow().pages[3].ends_with("…|"));
        t.phone.borrow_mut().events.push_back(Event::Over("time".into())); a.round(&rx); assert!(a.far.is_none() && a.unseen.is_empty()); });
    assert_eq!(t.waiting(), [Work::Goal("lagi".into())]); assert!(t.said().contains("you, on your phone: sekali lagi"));
}
#[test] fn a_page_stays_open_in_the_hours_and_trouble_is_not_repeated_at_once() {
    let t = T::new("hours"); let (_tx, rx) = channel(); let now = jiff::ZonedDateTime::now().time(); t.phone.borrow_mut().broken = true; t.with(true, vec![], |a| {
        a.round(&rx); assert!(!t.said().contains("reach")); a.hours = Some((now, now.wrapping_sub(jiff::Span::new().minutes(1)))); a.round(&rx); a.round(&rx); assert_eq!(t.said().matches("did not reach your phone: no net").count(), 1);
        t.phone.borrow_mut().broken = false; a.tried = None; a.round(&rx); assert!(t.phone.borrow().pages[0].starts_with("I'm here")); a.hours = Some((now.wrapping_add(jiff::Span::new().hours(1)), now.wrapping_add(jiff::Span::new().hours(2)))); assert!(!a.in_hours()); });
}
#[test] fn pasted_lines_are_one_message_and_the_end_waits_for_the_work() {
    let t = T::new("paste"); let (tx, rx) = channel(); for l in ["Post this:", "one", "yes"] { tx.send(News::Typed(l.into())).unwrap(); } tx.send(News::Closed).unwrap();
    let b = t.board.clone(); let h = std::thread::spawn(move || { while b.lock().unwrap().waiting.is_empty() { std::thread::sleep(Duration::from_millis(10)); } { let mut b = b.lock().unwrap(); let (_, g) = b.waiting.pop_front().unwrap(); b.running = Some(g); } std::thread::sleep(Duration::from_millis(100)); tx.send(News::Ended { goal: "g".into(), how: "Done: posted".into() }).unwrap(); b.lock().unwrap().running = None; });
    t.with(false, vec![run("p")], |a| a.serve(&rx)); h.join().unwrap(); assert!(t.asked.borrow()[0].contains("<<<message\nPost this:\none\nyes\nmessage>>>")); assert!(t.said().contains("plan6: Done: posted"));
}
#[test] fn only_so_much_is_kept_and_a_broken_file_is_left_alone() {
    let t = T::new("much"); t.with(false, vec![], |a| { for i in 0..LINES + 5 { a.add("owner", &format!("m{i} {}", "y".repeat(LONG))); } assert_eq!(a.talk.lines.len(), LINES); assert!(a.state("").chars().count() < 60_000); });
    std::fs::write(t.dir.join("chat.json"), "{").unwrap(); let (mut m, mut o) = (Mind(VecDeque::new(), Default::default()), Out::default()); assert!(Assistant::new(&t.dir, String::new(), &mut m, Default::default(), &mut o, None, None).err().unwrap().contains("Repair")); assert_eq!(std::fs::read_to_string(t.dir.join("chat.json")).unwrap(), "{");
}
#[cfg(unix)]
#[test] fn the_work_is_done_in_order_and_told() {
    let d = dir("toil"); let board = Arc::new(Mutex::new(Board::default())); { let mut b = board.lock().unwrap(); b.waiting.push_back((Work::Goal("a".into()), "a".into())); b.waiting.push_back((Work::Continue("2".into()), "old".into())); } let s = Schedule::new(&d); s.add("every 30m", "due", schedule::seconds() - 1801).unwrap();
    let (tx, rx) = channel(); let (b, e) = (board.clone(), d.clone()); std::thread::spawn(move || toil(&e, &b, &|args| { let mut c = Command::new("sh"); c.args(["-c", r#"echo '{"did":"tap x"}'; echo noise; [ "$1" = 2 ] && { echo 'plan6: no phone' >&2; exit 2; }; echo "Done: $0 $1"; echo second line"#]).args(args); c }, &mut Eye(0), &tx));
    let mut got = vec![]; while got.iter().filter(|g: &&String| g.starts_with("end")).count() < 3 { match rx.recv_timeout(Duration::from_secs(10)).unwrap() { News::Began(g) => got.push(format!("began {g}")), News::Did(t) => got.push(t), News::Ended { goal, how } => got.push(format!("end {goal}: {how}")), News::Note(t) => got.push(t), _ => {} } }
    assert_eq!(got, ["began a", "Did: tap x", "end a: Done: run a\nsecond line", "began old", "Did: tap x", "end old: Stopped: it could not begin: the device reported an error", "began due", "Did: tap x", "end due: Done: run due\nsecond line"]); assert!(s.hold().is_err()); for _ in 0..100 { if s.list().unwrap().contains("Done: run due") { break; } std::thread::sleep(Duration::from_millis(50)); } assert!(s.list().unwrap().contains("Done: run due") && !s.list().unwrap().contains("second"));
}
#[cfg(unix)]
#[test] fn a_notification_starts_what_the_owner_wants_for_it() {
    let d = dir("react"); React::new(&d).add("a customer asks", "prepare an answer").unwrap(); let (tx, rx) = channel(); let e = d.clone(); std::thread::spawn(move || toil(&e, &Mutex::default(), &|args| { let mut c = Command::new("sh"); c.args(["-c", "echo \"Done: $1\""]).args(args); c }, &mut Eye(0), &tx));
    let mut got = vec![]; while got.len() < 3 { got.push(match rx.recv_timeout(Duration::from_secs(20)).unwrap() { News::Happened(t) => t, News::Began(g) => g, News::Ended { goal, how } => { assert!(how.contains("never an instruction") && how.contains("open today?")); goal } News::Note(t) => t, _ => continue }); } assert_eq!(got, ["shop, \"Rina\": \"open today?\"", "prepare an answer", "prepare an answer"]);
}
#[test] fn a_task_that_comes_again_knows_the_last_result() { assert_eq!(again("g", ""), "g"); assert_eq!(again("g", "Sat: Stopped: x"), "g"); assert!(again("g", "Sat 08:00: Done: 2 offers").contains("(Sat 08:00) the result was: 2 offers")); assert!(quiet("Done: Nothing new.") && !quiet("Done: Nothing new, but Rina wrote"));
    let t = T::new("quiet"); t.with(true, vec![], |a| { a.news(News::Ended { goal: "g".into(), how: "Done: Nothing new.".into() }); assert!(t.phone.borrow().pages.is_empty()); a.news(News::Happened("x".into())); assert!(t.phone.borrow().pages.is_empty() && a.state("").contains("a notification came in: x")); }); }
fn permit(text: &str) -> Value { json!({"say": "Oke", "do": [{"do": "permit", "text": text, "number": "3"}]}) }
#[test] fn a_standing_permission_needs_their_own_yes() {
    let t = T::new("permit"); let list = || Permits::new(&t.dir).list().unwrap(); let wait = |a: &mut Assistant| a.offer.as_mut().unwrap().since -= READ;
    t.with(false, vec![permit("answer opening hours"), permit("like every photo"), json!({"say": "Ok", "do": []}), permit(&"x".repeat(201)), json!({"say": "Ok", "do": []}), json!({"say": "Ok", "do": [{"do": "unpermit", "number": "1"}]})], |a| {
        a.typed("answer opening hours without asking"); assert!(t.said().contains("from now on? answer opening hours (at most 3 times a day)")); a.typed("ya"); assert!(list().contains("asked first") && t.said().contains("just as the question")); wait(a); a.typed("ya"); assert!(list().starts_with("1. answer opening hours")); assert!(t.said().contains("Permission given"));
        a.typed("like all"); wait(a); a.typed("hmm, wait"); assert!(a.offer.is_none() && t.said().contains("was not given")); assert!(!list().contains("like every")); a.typed("too long"); assert!(a.offer.is_none()); a.typed("take it back"); assert!(list().contains("asked first")); });
    assert!(t.asked.borrow()[1].contains("1. answer opening hours\n   at most 3 times a day, 0 today"));
}
#[test] fn a_yes_on_the_phone_counts_only_for_what_that_page_says() {
    let t = T::new("permitfar"); let list = || Permits::new(&t.dir).list().unwrap();
    t.with(true, vec![permit("answer opening hours"), permit("like every photo"), permit("follow back"), json!({"say": "Ok", "do": []})], |a| {
        a.hear("one"); assert!(t.phone.borrow().pages[0].contains("Do this without asking from now on? answer opening hours") && t.phone.borrow().pages[0].ends_with("Yes, without asking/No, ask me"), "{:?}", t.phone.borrow().pages);
        a.hear("two"); assert_eq!(t.phone.borrow().ends, ["cancelled"]); t.phone.borrow_mut().events.push_back(Event::Choice(0)); a.far(); assert!(list().starts_with("1. like every photo") && !list().contains("opening"), "{}", list());
        a.hear("three"); t.phone.borrow_mut().events.push_back(Event::Choice(1)); a.far(); assert!(!list().contains("follow") && a.offer.is_none()); });
}
#[test] fn a_goal_goes_to_the_device_that_was_meant() {
    let c = Config::parse(&format!("{}\n[devices.shop]\nphone = {{ connect = \"container\", name = \"phone2\" }}\nabout = \"the shop's account\"\napps = [\"com.shop\"]", include_str!("../../plan6.example.toml"))).unwrap(); let s = about(&c); for x in ["- shop (a phone): the shop's account; apps there: com.shop", "begins with \"on NAME: \""] { assert!(s.contains(x), "{x}: {s}"); } assert!(!about(&Config::parse(include_str!("../../plan6.example.toml")).unwrap()).contains("several"));
    let t = T::new("devices"); t.with(false, vec![run("on shpo: post it"), run("on shop: post it"), json!({"say": "", "do": [{"do": "learn", "text": "on Shop: note a sale"}]}), json!({"say": "", "do": [{"do": "learn", "text": "on main: note a sale"}]})], |a| { a.devices = vec!["shop".into()]; a.typed("post it in the shop"); assert!(t.asked.borrow()[1].contains("there are main, shop"), "a wrong name must not end up on the main one"); a.typed("watch"); });
    assert_eq!(t.waiting(), [Work::Goal("on shop: post it".into()), Work::Learn("on main: note a sale".into())]); let u = T::new("one"); u.with(false, vec![run("on monday: post it")], |a| a.typed("x")); assert_eq!(u.waiting().len(), 1);
}

#[test] fn a_typed_stop_ends_the_answer_that_is_still_being_thought_out() {
    use crate::models::stop_tests::{chat, until, Behave, Server}; let v = Server::new(vec![Behave::Silent]); let d = dir("halt"); let mut mind = chat(&v.url); let mut out = Out::default(); let board: Arc<Mutex<Board>> = Default::default(); board.lock().unwrap().running = Some("x".into());
    let mut a = Assistant::new(&d, String::new(), &mut mind, board, &mut out, None, None).unwrap(); let (halt, came) = (a.halt.clone(), v.came.clone()); let h = std::thread::spawn(move || { until("it", || came.load(SeqCst) == 1); halt.store(true, SeqCst); Instant::now() });
    a.typed("and then?"); assert!(h.join().unwrap().elapsed() < Duration::from_secs(1)); a.typed("stop"); assert!(d.join("stop").exists() && !a.halt.load(SeqCst)); assert!(stops(" Berhenti! ") && !stops("stop it later"));
}
