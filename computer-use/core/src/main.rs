use plan6::{assistant::{self, Assistant, News}, device::{Device, DeviceError, Notice}, learn::{self, Lessons}, permit::Permits, react::{Eyes, React, NO_NOTICES}, driver::connect, ears::{Ears, Omni}, config::*, host, job::Job, mcp, memory::Memory, models::*, owner::{self, Files}, run::{Agent, Outcome}, schedule::Schedule, tools::{DeviceTools, State}};
use std::{fs::OpenOptions, io::Write, path::Path, process::ExitCode, sync::{Arc, Mutex}, time::Duration};

const HELP: &str = "plan6 [--config plan6.toml] [--on <device>] <command>
  chat           just write what you want, now or later; it does it and tells you how it went
  run \"<goal>\"   work on a goal; \"on <device>: <goal>\" for another device than the main one
  continue [n]   go on with a goal that a limit or a lost connection ended; without a number the one that waited longest
  unfinished     list such goals; `unfinished forget <number>` or `unfinished forget all` deletes them
  apps           list the apps, with the names for rules.apps
  mcp            let other agents use the device (MCP over standard input and output)
  host           let an app such as Unstuck Desktop control it (see docs/unstuck-desktop.md)
  owner          answer the agent's questions; keep this open in a second window
  look [file]    list what is on screen, and save a picture
  takeover       use the phone or desktop yourself from elsewhere (see docs/unstuck.md)
  files          copy new and changed files between this computer and the phone or separate desktop ([files])
  schedule       list the goals that start at set times
    schedule add \"<when>\" \"<goal>\"   when: \"08:00\", \"weekdays 08:00\", \"mon,thu 18:30\", \"every 30m\", \"2027-01-31 08:00\"
    schedule remove <number>
    schedule run                    keep this open; it starts them
  when           list what it reacts to
    when add \"<what happens>\" \"<goal>\"   such as \"dewi writes to me\"; needs `plan6 chat` to be open
    when remove <number>
  learn          list what you have shown it
    learn \"<name of the task>\"      do it once on the phone; it watches and writes it down
    learn remove <number>
  permit         list your standing permissions
    permit add \"<what may be done without asking>\" [times a day]
    permit remove <number>
  memory         list what it learned about apps; `memory forget <number>` or `memory forget all` deletes it
  pause, resume  hold the agent, let it go on
  stop           end what it is working on";

fn main() -> ExitCode { match go() { Ok(c) => c, Err(e) => { eprintln!("plan6: {e}"); ExitCode::from(2) } } }
fn key(env: &str) -> Result<String, String> { std::env::var(env).ok().filter(|k| !k.is_empty()).ok_or(format!("the environment variable {env} is not set")) }

type Pair = (Option<Box<dyn Planner>>, Option<Box<dyn Decider>>);
fn models(cfg: &Config, goal: bool) -> Result<Pair, String> { Ok((if goal { Some(Box::new(Chat::new(cfg.planner.clone(), key(&cfg.planner.key_env)?)) as _) } else { None }, match &cfg.decider { Some(d) => Some(Box::new(Jev::new(d.clone(), key(&d.key_env)?)) as _), None => None })) }
/// A new log in the runs folder. Adds the time to each line. Watched posts also go to one file for all runs.
fn journal(dir: &Path) -> Result<(std::path::PathBuf, impl FnMut(serde_json::Value) -> serde_json::Value), String> {
    let start = std::time::Instant::now(); let name = dir.join(format!("{}.jsonl", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()))); let mut log = OpenOptions::new().create(true).append(true).open(&name).map_err(|e| e.to_string())?;
    let (run, posts) = (name.file_stem().unwrap_or_default().to_string_lossy().to_string(), dir.join("posts.jsonl"));
    Ok((name, move |mut v: serde_json::Value| {
        if v["post"].is_object() { let mut p = v["post"].clone(); p["run"] = serde_json::json!(run); let _ = OpenOptions::new().create(true).append(true).open(&posts).and_then(|mut f| writeln!(f, "{p}")); }
        v["t"] = serde_json::json!((start.elapsed().as_secs_f64() * 100.0).round() / 100.0); let _ = writeln!(log, "{v}"); v }))
}

/// Reads the notifications while nothing else uses the device.
struct Look<'a> { cfg: &'a Config, all: Vec<Eye>, lock: Option<std::fs::File>, files: Files, decider: Option<Jev> }
/// One device to look at. One that cannot be reached is left alone for a while, so that it does not hold up the others.
struct Eye { cfg: Config, phone: Option<(Box<dyn Device>, Option<std::fs::File>)>, bad: Option<(String, std::time::Instant)> }
impl Eye {
    fn look(&mut self) -> Result<Vec<Notice>, String> {
        if !self.cfg.rules.notifications { return Err(NO_NOTICES.into()); }
        if let Some((w, t)) = &self.bad { if t.elapsed() < Duration::from_secs(60) { return Err(w.clone()); } }
        let r = (|| { if self.phone.is_none() { let l = alone(&self.cfg)?; self.phone = Some((connect(&self.cfg)?, l)); } else if let Some((_, l @ None)) = &mut self.phone { *l = alone(&self.cfg)?; }
            let (_, l, _) = self.cfg.rules.notices(self.phone.as_mut().unwrap().0.as_mut()).map_err(|e| match e { DeviceError::Lost(w) | DeviceError::Refused { why: w, .. } => w })?; let on = if self.cfg.on.is_empty() && !self.cfg.devices.is_empty() { MAIN } else { &self.cfg.on };
            Ok(l.into_iter().map(|n| Notice { on: on.into(), ..n }).collect()) })();
        self.bad = r.as_ref().err().map(|e: &String| (e.clone(), std::time::Instant::now())); if r.is_err() { self.phone = None; } r
    }
}
/// Another device than the main one has a folder and a lock of its own, so that `--on` can work with it at the same time.
fn alone(cfg: &Config) -> Result<Option<std::fs::File>, String> { if cfg.on.is_empty() || Path::new(&cfg.runs).ends_with(&cfg.on) { return Ok(None); } Files::new(&Path::new(&cfg.runs).join(&cfg.on), 1.0).map_err(|e| e.to_string())?.lock().map(Some).map_err(|e| format!("{}: {e}", cfg.on)) }
impl Eyes for Look<'_> {
    fn look(&mut self) -> Result<Vec<Notice>, String> {
        if self.lock.is_none() { self.lock = Some(self.files.lock()?); }
        let r: Vec<_> = self.all.iter_mut().map(|e| e.look()).collect(); if r.iter().all(|r| r.is_err()) { return Err(r.into_iter().filter_map(|r| r.err()).collect::<Vec<_>>().join("; ")); } Ok(r.into_iter().flatten().flatten().collect())
    }
    /// A desktop is listened to all the time: what an app said there while a goal was worked on could not be read afterwards.
    fn close(&mut self) { for e in &mut self.all { if e.cfg.kind().desktop() { if let Some((_, l)) = &mut e.phone { *l = None; } } else { e.phone = None; } } self.lock = None; }
    fn end(&mut self) { self.close(); for e in &mut self.all { e.phone = None; } }
    fn devices(&self) -> Vec<String> { if self.cfg.devices.is_empty() { vec![] } else { [MAIN.to_string()].into_iter().chain(self.cfg.devices.keys().cloned()).collect() } }
    fn on(&self) -> Vec<String> { self.all.iter().filter(|e| e.phone.is_some()).map(|e| if e.cfg.on.is_empty() { MAIN.into() } else { e.cfg.on.clone() }).collect() }
    fn trouble(&self) -> Option<String> { let l: Vec<String> = self.all.iter().filter_map(|e| Some(format!("{}: {}", if e.cfg.on.is_empty() { MAIN } else { &e.cfg.on }, e.bad.as_ref()?.0))).collect(); (!l.is_empty()).then(|| l.join("; ")) }
    fn judge(&mut self, state: serde_json::Value, question: &str) -> Result<f64, String> {
        if let Some(d) = &self.cfg.decider { if self.decider.is_none() { self.decider = Some(Jev::new(d.clone(), key(&d.key_env)?)); } return self.decider.as_mut().unwrap().judge(state, question).unwrap_or(Err("it cannot judge".into())); }
        judge(&mut Chat::new(self.cfg.planner.clone(), key(&self.cfg.planner.key_env)?), &state, question)
    }
}

fn also(on: &str) -> Vec<&str> { if on.is_empty() { vec![] } else { vec!["--on", on] } }

fn go() -> Result<ExitCode, String> {
    let mut a: Vec<String> = std::env::args().skip(1).collect(); let mut file = "plan6.toml".to_string();
    let mut on = String::new();
    while let Some(k) = a.first().filter(|x| ["--config", "--on"].contains(&x.as_str())).cloned() { if a.len() < 2 { return Err(HELP.into()); } let v = a.remove(1); a.remove(0); if k == "--on" { on = v; } else { file = v; } }
    let args: Vec<&str> = a.iter().map(|s| s.as_str()).collect(); if !matches!(args[..], ["chat"] | ["stop"] | ["run", _] | ["continue"] | ["continue", _] | ["unfinished"] | ["unfinished", "forget", _] | ["mcp"] | ["host"] | ["apps"] | ["owner"] | ["look"] | ["look", _] | ["takeover"] | ["pause"] | ["resume"] | ["files"] | ["schedule"] | ["schedule", "run"] | ["schedule", "add", _, _] | ["schedule", "remove", _] | ["learn"] | ["learn", _] | ["learn", "remove", _] | ["permit"] | ["permit", "add", _] | ["permit", "add", _, _] | ["permit", "remove", _] | ["when"] | ["when", "add", _, _] | ["when", "remove", _] | ["memory"] | ["memory", "forget", _]) { println!("{HELP}"); return Ok(ExitCode::from(2)); }
    let mut cfg = Config::parse(&std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?).map_err(|e| format!("{file}: {e}"))?;
    // With a folder of its own, so that several devices can work at the same time.
    if !on.is_empty() && on != MAIN { cfg = cfg.device(&on)?; cfg.runs = Path::new(&cfg.runs).join(&on).to_string_lossy().into(); cfg.devices.clear(); cfg.rules.keep = cfg.kept(); }
    let runs = cfg.runs.clone(); let dir = Path::new(&runs); let mut files = Files::new(dir, cfg.rules.approval_minutes as f64).map_err(|e| format!("{}: {e}", cfg.runs))?; let io = |e: std::io::Error| e.to_string();
    if let Some(u) = cfg.unstuck.as_ref().filter(|_| matches!(args[..], ["run", _] | ["continue", ..] | ["learn", _] | ["mcp"] | ["host"] | ["takeover"] | ["chat"])) { files.unstuck = Some((u.clone(), key(&u.key_env)?)); }
    if matches!(args[..], ["run", _] | ["continue", ..] | ["host"] | ["chat"]) { for p in cfg.send.values().filter(|p| !p.key_env.is_empty()) { key(&p.key_env)?; } }
    // Only for the owner's own tasks, never for those of other agents.
    if matches!(args[..], ["run", _] | ["continue", ..]) { cfg.rules.permits = Some(dir.to_path_buf()); }
    match args[..] {
        ["files"] => { let _lock = files.lock()?; for l in plan6::files::sync(&cfg, dir)?.lines() { println!("{}", owner::plain(&l)); } }
        ["unfinished"] => println!("{}", owner::plain(&Job::list(dir))), ["unfinished", "forget", n] => { let _lock = files.lock()?; println!("{}", owner::plain(&Job::forget(dir, n)?)); }
        ["memory"] => println!("{}", owner::plain(&Memory::open(dir)?.list())), ["memory", "forget", n] => { let _lock = files.lock()?; println!("{}", Memory::open(dir)?.forget(n)?); }
        ["schedule", "run"] => { let me = std::env::current_exe().map_err(io)?; Schedule::new(dir).run(&|goal| { let mut c = std::process::Command::new(&me); c.args(["--config", &file]).args(also(&on)).args(["run", goal]); c }, &mut |t| println!("{}", owner::plain(&t)))?; }
        ["schedule", ..] => { let s = Schedule::new(dir); println!("{}", owner::plain(&match args[1..] { ["add", when, goal] => s.add(when, goal, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64))?, ["remove", n] => s.remove(n)?, _ => s.list()? })); }
        ["stop"] => if files.lock().is_ok() { println!("nothing is being worked on"); } else { owner::stop(dir).map_err(io)?; println!("stopping"); },
        ["learn"] => println!("{}", owner::plain(&Lessons::new(dir).list()?)), ["learn", "remove", n] => println!("{}", owner::plain(&Lessons::new(dir).remove(n)?)),
        ["learn", name] => {
            let _lock = files.lock()?; let (cfg, name) = cfg.aim(name)?; let _own = alone(&cfg)?; let mut planner = Chat::new(cfg.planner.clone(), key(&cfg.planner.key_env)?); let mut phone = connect(&cfg)?; let (_, mut write) = journal(dir)?;
            return Ok(match learn::teach(name, phone.as_mut(), &mut planner, &mut files, &cfg.rules, dir, &mut |v| { println!("{}", owner::plain(&write(v).to_string())); }) { Ok(t) => { println!("Done: {}", owner::plain(&t)); ExitCode::SUCCESS } Err(e) => { println!("Stopped: {}", owner::plain(&e)); ExitCode::FAILURE } });
        }
        ["permit", ..] => { let p = Permits::new(dir); println!("{}", owner::plain(&match args[1..] { ["add", t] => p.add(t, Permits::most("")?)?, ["add", t, n] => p.add(t, Permits::most(n)?)?, ["remove", n] => p.remove(n)?, _ => p.list()? })); }
        ["when", ..] => { let r = React::new(dir); println!("{}", owner::plain(&match args[1..] { ["add", when, goal] => { if !cfg.rules.notifications { return Err(NO_NOTICES.into()); } r.add(when, goal)? }, ["remove", n] => r.remove(n)?, _ => r.list()? })); }
        ["pause"] => { std::fs::write(dir.join("paused"), "").map_err(io)?; println!("paused: the agent stops before its next step"); }
        ["resume"] => { let _ = std::fs::remove_file(dir.join("paused")); println!("resumed"); }
        ["chat"] => {
            let one = std::fs::File::create(dir.join("chat.lock")).map_err(io)?; one.try_lock().map_err(|_| "`plan6 chat` is open already")?;
            if let Some(d) = &cfg.decider { key(&d.key_env)?; } let mut planner = Chat::new(cfg.planner.clone(), key(&cfg.planner.key_env)?); let me = std::env::current_exe().map_err(io)?; let (tx, rx) = std::sync::mpsc::channel(); let board = Arc::new(Mutex::new(assistant::Board::default()));
            let halt = Arc::new(std::sync::atomic::AtomicBool::new(false)); let (keys, h) = (tx.clone(), halt.clone()); std::thread::spawn(move || { for l in std::io::stdin().lines().map_while(Result::ok) { if assistant::stops(&l) { h.store(true, std::sync::atomic::Ordering::SeqCst); }
            if keys.send(News::Typed(l)).is_err() { return; } } let _ = keys.send(News::Closed); });
            let (b, d, f, cfg2, on2) = (board.clone(), dir.to_path_buf(), file.clone(), cfg.clone(), on.clone()); let all: Vec<Config> = [MAIN].into_iter().chain(cfg.devices.keys().map(|k| k.as_str())).map(|n| cfg.device(n)).collect::<Result<Vec<_>, _>>()?.into_iter().filter(|c| c.devices.is_empty() || matches!(c.kind(), plan6::screen::Kind::Android | plan6::screen::Kind::Linux)).collect(); std::thread::spawn(move || assistant::toil(&d, &b, &|args| { let mut c = std::process::Command::new(&me); c.args(["--config", &f]).args(also(&on2)).args(args); c }, &mut Look { cfg: &cfg2, all: all.into_iter().map(|cfg| Eye { cfg, phone: None, bad: None }).collect(), lock: None, files: Files::new(&d, 1.0).expect("it worked before"), decider: None }, &tx));
            let far = files.unstuck.is_some(); let open: Option<assistant::Open> = far.then(|| Box::new(|p| files.page(p, Duration::from_secs(3600))) as _); let mut out = std::io::stdout();
            let mut a = Assistant::new(dir, assistant::about(&cfg), &mut planner, board, &mut out, open, cfg.assistant.hours()?)?; a.halt = halt; a.blind = !cfg.rules.notifications; a.devices = cfg.devices.keys().cloned().collect(); a.serve(&rx);
        }
        ["takeover"] => {
            let _lock = files.lock()?; let mut phone = connect(&cfg)?; use owner::Owner;
            println!("{}", if files.hand_over("you asked for it", phone.as_mut())? { "done" } else { "ended without Done" });
        }
        ["owner"] => { println!("Waiting for the agent. Ctrl-C to leave."); loop {
            let mut end = false; owner::serve_once(dir, &mut std::io::stdout(), &mut || { let mut l = String::new(); if std::io::stdin().read_line(&mut l).unwrap_or(0) == 0 { end = true; } Some(l) }).map_err(io)?;
            if end { return Ok(ExitCode::SUCCESS); } std::thread::sleep(Duration::from_millis(200)); } }
        ["look"] | ["look", _] => { let mut p = connect(&cfg)?; let (s, shot) = p.look(args.len() == 2).map_err(|e| format!("{e:?}"))?; println!("{}\n{}", owner::plain(&s.place()), owner::plain(&s.lines()));
            if let (Some(f), Some(p)) = (args.get(1), shot) { use base64::Engine; std::fs::write(f, base64::engine::general_purpose::STANDARD.decode(p.jpeg).map_err(|e| e.to_string())?).map_err(io)?; } }
        ["apps"] => for a in connect(&cfg)?.apps().map_err(|e| format!("{e:?}"))? { println!("{}{}", owner::plain(&a), if cfg.rules.commands(&a) { "    (runs commands: asks for everything)" } else { "" }); },
        ["host"] => {
            let (_, mut write) = journal(dir)?;
            let me = host::Host { cfg: &cfg, files, log: Box::new(move |v| { write(v); }), connect: Box::new(|| connect(&cfg)), models: Box::new(|_| models(&cfg, true)) };
            host::serve(Box::new(std::io::stdin()), Box::new(std::io::stdout()), me, Box::new(|| std::process::exit(0)));
        }
        ["mcp"] => {
            let stop = files.stop.clone(); let (_, mut write) = journal(dir)?;
            let mut tools = DeviceTools { cfg: &cfg, files, goals: key(&cfg.planner.key_env).is_ok(), state: State::default(), log: Box::new(move |v| { write(v); }),
                connect: Box::new(|| connect(&cfg)),
                models: Box::new(|goal| models(&cfg, goal)) };
            mcp::serve(Box::new(std::io::stdin()), Arc::new(Mutex::new(Box::new(std::io::stdout()))), &mut tools, stop, Duration::from_secs(5));
        }
        ["run", _] | ["continue", ..] => {
            let _lock = files.lock()?;
            // The goal "continue" does the same, so that it can be scheduled.
            let mut job = if args[0] == "run" && !args[1].trim().eq_ignore_ascii_case("continue") { Job::new(dir, args[1]) } else { let Some(j) = Job::find(dir, args.get(1).copied().filter(|_| args[0] == "continue"))? else { println!("Done: nothing is unfinished."); return Ok(ExitCode::SUCCESS); }; println!("Going on with: {}", owner::plain(&j.goal)); j }; let goal = job.goal.clone(); let (cfg, goal) = cfg.aim(&goal)?; let _own = alone(&cfg)?; let mut planner = Chat::new(cfg.planner.clone(), key(&cfg.planner.key_env)?); let mut jev = match &cfg.decider { Some(d) => Some(Jev::new(d.clone(), key(&d.key_env)?)), None => None };
            let share = || if cfg.files.is_some() && !cfg.here() { match plan6::files::sync(&cfg, dir) { Ok(r) => if r != Default::default() { for l in r.lines() { println!("files: {}", owner::plain(&l)); } }, Err(e) => println!("files: could not be copied: {}", owner::plain(&e)) } };
            let (name, mut write) = journal(dir)?; let mut ears = Omni::of(&cfg)?; let mut memory = Memory::of(&cfg)?; let mut phone = connect(&cfg).inspect_err(|e| { write(serde_json::json!({"real_error": e})); })?; share(); let start = std::time::Instant::now();
            let mut note = |v: serde_json::Value| { let v = write(v); println!("{}", owner::plain(&v.to_string())); };
            let o = Agent { rules: &cfg.rules, device: phone.as_mut(), planner: &mut planner, decider: jev.as_mut().map(|j| j as &mut dyn Decider), ears: ears.as_mut().map(|e| e as &mut dyn Ears), owner: &mut files, log: &mut note, memory: memory.as_mut(), job: Some(&mut job), pause: Duration::from_secs(1) }.run(goal);
            share();
            println!("\n{:.0} s, ${:.4}, log: {}", start.elapsed().as_secs_f64(), planner.spent() + jev.map_or(0.0, |j| j.spent()) + ears.map_or(0.0, |e| e.spent()), name.display());
            return Ok(match o { Outcome::Done { summary, confirmed } => { println!("Done{}: {}", if confirmed { "" } else { ", but the result was not confirmed. Look at the device" }, owner::plain(&summary)); ExitCode::SUCCESS } Outcome::Stopped(w) => { println!("Stopped: {}", owner::plain(&w)); if job.why == w { println!("This can go on where it ended: plan6 continue"); } ExitCode::FAILURE } });
        }
        _ => unreachable!(),
    }
    Ok(ExitCode::SUCCESS)
}
