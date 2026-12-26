use plan6::{driver::connect, ears::{Ears, Omni}, config::*, host, mcp, models::*, owner::{self, Files}, run::{Agent, Outcome}, tools::{DeviceTools, State}};
use std::{fs::OpenOptions, io::Write, path::Path, process::ExitCode, sync::{Arc, Mutex}, time::Duration};

const HELP: &str = "plan6 [--config plan6.toml] <command>
  run \"<goal>\"   work on a goal
  apps           list the apps, with the names for rules.apps
  mcp            let other agents use the device (MCP over standard input and output)
  host           let an app such as Unstuck Desktop control it (see docs/unstuck-desktop.md)
  owner          answer the agent's questions; keep this open in a second window
  look [file]    list what is on screen, and save a picture
  takeover       use the phone or desktop yourself from elsewhere (see docs/unstuck.md)
  files          copy new and changed files between this computer and the phone or separate desktop ([files])
  pause, resume  hold the agent, let it go on";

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

fn go() -> Result<ExitCode, String> {
    let mut a: Vec<String> = std::env::args().skip(1).collect(); let mut file = "plan6.toml".to_string();
    if a.first().is_some_and(|x| x == "--config") { if a.len() < 2 { return Err(HELP.into()); } file = a.remove(1); a.remove(0); }
    let args: Vec<&str> = a.iter().map(|s| s.as_str()).collect(); if !matches!(args[..], ["run", _] | ["mcp"] | ["host"] | ["apps"] | ["owner"] | ["look"] | ["look", _] | ["takeover"] | ["pause"] | ["resume"] | ["files"]) { println!("{HELP}"); return Ok(ExitCode::from(2)); }
    let cfg = Config::parse(&std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?).map_err(|e| format!("{file}: {e}"))?;
    let dir = Path::new(&cfg.runs); let mut files = Files::new(dir, cfg.rules.approval_minutes as f64).map_err(|e| format!("{}: {e}", cfg.runs))?; let io = |e: std::io::Error| e.to_string();
    if let Some(u) = cfg.unstuck.as_ref().filter(|_| matches!(args[..], ["run", _] | ["mcp"] | ["host"] | ["takeover"])) { files.unstuck = Some((u.clone(), key(&u.key_env)?)); }
    if matches!(args[..], ["run", _] | ["host"]) { for p in cfg.send.values().filter(|p| !p.key_env.is_empty()) { key(&p.key_env)?; } }
    match args[..] {
        ["files"] => { let _lock = files.lock()?; for l in plan6::files::sync(&cfg, dir)?.lines() { println!("{}", owner::plain(&l)); } }
        ["pause"] => { std::fs::write(dir.join("paused"), "").map_err(io)?; println!("paused: the agent stops before its next step"); }
        ["resume"] => { let _ = std::fs::remove_file(dir.join("paused")); println!("resumed"); }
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
        ["run", goal] => {
            let _lock = files.lock()?; let mut planner = Chat::new(cfg.planner.clone(), key(&cfg.planner.key_env)?); let mut jev = match &cfg.decider { Some(d) => Some(Jev::new(d.clone(), key(&d.key_env)?)), None => None };
            let share = || if cfg.files.is_some() { match plan6::files::sync(&cfg, dir) { Ok(r) => if r != Default::default() { for l in r.lines() { println!("files: {}", owner::plain(&l)); } }, Err(e) => println!("files: could not be copied: {}", owner::plain(&e)) } };
            let mut ears = Omni::of(&cfg)?; let mut phone = connect(&cfg)?; share(); let start = std::time::Instant::now();
            let (name, mut write) = journal(dir)?; let mut note = |v: serde_json::Value| { let v = write(v); println!("{}", owner::plain(&v.to_string())); };
            let o = Agent { rules: &cfg.rules, device: phone.as_mut(), planner: &mut planner, decider: jev.as_mut().map(|j| j as &mut dyn Decider), ears: ears.as_mut().map(|e| e as &mut dyn Ears), owner: &mut files, log: &mut note, pause: Duration::from_secs(1) }.run(goal);
            share();
            println!("\n{:.0} s, ${:.4}, log: {}", start.elapsed().as_secs_f64(), planner.spent() + jev.map_or(0.0, |j| j.spent()) + ears.map_or(0.0, |e| e.spent()), name.display());
            return Ok(match o { Outcome::Done { summary, confirmed } => { println!("Done{}: {}", if confirmed { "" } else { ", but the result was not confirmed. Look at the device" }, owner::plain(&summary)); ExitCode::SUCCESS } Outcome::Stopped(w) => { println!("Stopped: {}", owner::plain(&w)); ExitCode::FAILURE } });
        }
        _ => unreachable!(),
    }
    Ok(ExitCode::SUCCESS)
}
