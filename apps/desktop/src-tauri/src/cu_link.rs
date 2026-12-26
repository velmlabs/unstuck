//! Between the rules in `cu_remote.rs`, the engine of this computer, and the process that holds the connections of other
//! devices. Nothing here may log a goal, a question or a message.

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Runtime};

use crate::cloud::{cloud_origin, HttpClient};
use crate::computer_use::{ComputerUseManager, CuEngines, HERE};
use crate::cu_remote::{Effect, Goal, RemoteControl};
use crate::cu_settings::GOAL_UNDER_WAY;
use crate::devices::DeviceKind;
use crate::runs::{self, CloudRuns, RunMeter, RunRefusal};
use crate::secrets::SecretsState;
use crate::sidecar::SidecarManager;

pub const TICK: Duration = Duration::from_secs(30);
const NOT_OPEN: &str = "that question is no longer open";

/// What can take a while, so it is done without the lock.
#[cfg_attr(test, derive(Debug, PartialEq))]
enum Later {
    /// For the process that holds the connections.
    Line(Value),
    Start(Goal),
}

/// The rules behind their one lock. Whatever goes to the engine is given to it under that lock, which does not block:
/// so a stop can never reach a later goal than the one it was meant for. Everything else is done in order by a thread
/// of its own (`run`), without the lock.
pub struct CuRemote {
    control: Mutex<RemoteControl>,
    /// The goal that the engine got from another device, when Unstuck Cloud counts it. Only used under the lock of
    /// `control`.
    counted: Mutex<Option<(Goal, RunMeter<CloudRuns>)>>,
    later: Sender<Later>,
    waiting: Mutex<Option<Receiver<Later>>>,
    since: Instant,
}

impl Default for CuRemote {
    fn default() -> Self {
        let (later, waiting) = channel();
        Self {
            control: Mutex::default(),
            counted: Mutex::default(),
            later,
            waiting: Mutex::new(Some(waiting)),
            since: Instant::now(),
        }
    }
}

impl CuRemote {
    /// Does first what is due by now.
    fn lock(&self, engine: &ComputerUseManager) -> MutexGuard<'_, RemoteControl> {
        let mut control = self.control.lock().unwrap_or_else(PoisonError::into_inner);
        let due = control.tick(self.since.elapsed().as_millis() as u64);
        self.carry_out(engine, &mut control, due);
        control
    }

    fn counted(&self) -> MutexGuard<'_, Option<(Goal, RunMeter<CloudRuns>)>> {
        self.counted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// In order, since the caller holds the lock. Every change of the goal under way comes through here.
    fn carry_out(
        &self,
        engine: &ComputerUseManager,
        control: &mut RemoteControl,
        effects: Vec<Effect>,
    ) {
        for effect in effects {
            let later = match effect {
                Effect::ToEngine(cmd) => {
                    if engine.send(cmd.clone()).is_err() {
                        let refused = control.not_sent(&cmd);
                        self.carry_out(engine, control, refused);
                    }
                    continue;
                }
                Effect::ToSession { session, m } => {
                    Later::Line(json!({ "t": "cu_out", "sessionId": session, "m": m }))
                }
                Effect::EndSession { session } => Later::Line(
                    json!({ "t": "cu_end", "sessionId": session, "error": "desktop_stopped" }),
                ),
                Effect::StartGoal(goal) => Later::Start(goal),
            };
            let _ = self.later.send(later);
        }
        let over =
            |(goal, _): &mut (Goal, RunMeter<CloudRuns>)| control.goal_under_way() != Some(goal);
        if let Some((_, run)) = self.counted().take_if(over) {
            run.ended();
        }
    }

    fn act(
        &self,
        engine: &ComputerUseManager,
        change: impl FnOnce(&mut RemoteControl) -> Vec<Effect>,
    ) {
        let mut control = self.lock(engine);
        let effects = change(&mut control);
        self.carry_out(engine, &mut control, effects);
    }

    /// A `cu_*` line from the process that holds the connections.
    fn sidecar_said(&self, engine: &ComputerUseManager, ev: &Value) {
        let Some(session) = ev["sessionId"].as_str() else {
            return;
        };
        self.act(engine, |control| match ev["t"].as_str() {
            Some("cu_open") => match (
                ev["deviceId"].as_str(),
                DeviceKind::deserialize(&ev["kind"]),
            ) {
                (Some(device), Ok(kind)) => control.opened(session, device, kind),
                _ => vec![],
            },
            Some("cu_in") => control.incoming(session, &ev["m"]),
            Some("cu_close") => {
                control.closed(session);
                vec![]
            }
            _ => vec![],
        });
    }

    fn sessions_lost(&self, engine: &ComputerUseManager) {
        self.lock(engine).all_closed();
    }

    /// What the engine of this computer said, after its manager has recorded it.
    pub fn engine_said(&self, engine: &ComputerUseManager, ev: &Value) {
        self.act(engine, |control| {
            if let Some((_, run)) = self.counted().as_mut() {
                run.engine_said(ev);
            }
            let mut effects = if engine.goal_under_way() {
                vec![]
            } else {
                control.engine_let_go(ev)
            };
            effects.extend(control.engine_event(ev));
            effects
        });
    }

    /// A command of the person at this computer, which was checked before.
    pub fn from_desktop(&self, engine: &ComputerUseManager, cmd: Value) -> Result<(), String> {
        let mut control = self.lock(engine);
        match cmd["t"].as_str() {
            Some("goal") => {
                let text = cmd["goal"].as_str().unwrap_or_default();
                let goal = control.local_goal(text).map_err(|_| GOAL_UNDER_WAY)?;
                let sent = engine.send(cmd);
                let effects = match sent {
                    Ok(()) => control.statuses(),
                    Err(_) => control.goal_refused(&goal.id, "off"),
                };
                self.carry_out(engine, &mut control, effects);
                sent
            }
            Some("approve" | "needs_you_answer") => {
                let id = cmd["id"].as_str().unwrap_or_default();
                control.local_answer(id).map_err(|_| NOT_OPEN)?;
                engine.send(cmd).inspect_err(|_| control.answer_again())
            }
            Some("stop_agent") => {
                let effects = control.local_stop();
                self.carry_out(engine, &mut control, effects);
                engine.send(cmd.clone()).inspect_err(|_| {
                    control.not_sent(&cmd);
                })
            }
            Some(t @ ("pause" | "resume")) => {
                let before = control.local_pause(t == "pause");
                engine
                    .send(cmd)
                    .inspect_err(|_| control.not_paused_here(before))
            }
            Some("apps") => {
                engine.send(cmd)?;
                control.local_apps();
                Ok(())
            }
            _ => engine.send(cmd),
        }
    }

    /// Gives the engine a goal from another device, unless it was stopped meanwhile or its run was refused. `run` is
    /// `None` when nobody counts it.
    fn send_goal(
        &self,
        engine: &ComputerUseManager,
        goal: &Goal,
        run: Result<Option<RunMeter<CloudRuns>>, RunRefusal>,
    ) {
        let mut control = self.lock(engine);
        if !control.take_to_engine(goal) {
            if let Ok(Some(run)) = run {
                run.ended();
            }
            return;
        }
        let sent = match run {
            Err(refusal) => Err(refusal.error()),
            Ok(run) => {
                *self.counted() = run.map(|run| (goal.clone(), run));
                let sent = engine.send(json!({ "t": "goal", "goal": goal.text }));
                // One that runs is about to be started again, or does not read.
                sent.map_err(|_| if engine.is_running() { "busy" } else { "off" })
            }
        };
        if let Err(error) = sent {
            let effects = control.goal_refused(&goal.id, error);
            self.carry_out(engine, &mut control, effects);
        }
    }

    fn switched(&self, engine: &ComputerUseManager, on: bool) {
        self.act(engine, |control| control.switched(on));
    }

    fn device_removed(&self, engine: &ComputerUseManager, device: &str) {
        self.act(engine, |control| control.device_removed(device));
    }
}

/// Before the engine gets a goal from another device. This has a thread of its own, so it can wait for the network.
fn start_goal<R: Runtime>(app: &AppHandle<R>, goal: &Goal) {
    let (secrets, http) = (app.state::<SecretsState>(), app.state::<HttpClient>());
    let run = runs::reserve(&secrets, &http.0, cloud_origin(), runs::TIMES);
    app.state::<CuRemote>().send_goal(&here(app), goal, run);
}

fn here<R: Runtime>(app: &AppHandle<R>) -> Arc<ComputerUseManager> {
    app.state::<CuEngines>().engine(HERE)
}

pub fn sidecar_said<R: Runtime>(app: &AppHandle<R>, ev: &Value) {
    app.state::<CuRemote>().sidecar_said(&here(app), ev);
}

/// The process that holds the connections has ended.
pub fn sessions_lost<R: Runtime>(app: &AppHandle<R>) {
    app.state::<CuRemote>().sessions_lost(&here(app));
}

/// Before the engine is started or stopped for it.
pub fn switched<R: Runtime>(app: &AppHandle<R>, on: bool) {
    app.state::<CuRemote>().switched(&here(app), on);
}

/// The folder of the engine of this computer is gone, and with it the file that holds a pause.
pub fn runs_deleted<R: Runtime>(app: &AppHandle<R>) {
    app.state::<CuRemote>().lock(&here(app)).runs_deleted();
}

pub fn device_removed<R: Runtime>(app: &AppHandle<R>, device: &str) {
    app.state::<CuRemote>().device_removed(&here(app), device);
}

/// Does what was left for later, until the app ends.
pub fn run<R: Runtime>(app: AppHandle<R>) {
    let waiting = &app.state::<CuRemote>().waiting;
    let taken = waiting
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(waiting) = taken else {
        return;
    };
    thread::spawn(move || {
        let starter = app.clone();
        serve(
            waiting,
            |line| {
                // Without that process there is no connection either.
                let _ = app.state::<SidecarManager>().send(line);
            },
            move |goal| start_goal(&starter, &goal),
            || drop(app.state::<CuRemote>().lock(&here(&app))),
        );
    });
}

/// `start` may take its time; meanwhile everything else goes on. `due` is called at least every `TICK`.
fn serve(
    waiting: Receiver<Later>,
    line: impl Fn(Value),
    start: impl Fn(Goal) + Send + Sync + 'static,
    due: impl Fn(),
) {
    let start = Arc::new(start);
    loop {
        match waiting.recv_timeout(TICK) {
            Ok(Later::Line(l)) => line(l),
            Ok(Later::Start(goal)) => {
                let start = Arc::clone(&start);
                thread::spawn(move || start(goal));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        due();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::computer_use::CuSpawn;
    use crate::cu_remote::tests::{approval, goal, message, with_id, AGENT, PHONE};
    use crate::secrets::tests::signed_out;

    pub const PATIENCE: Duration = Duration::from_secs(20);

    /// With an engine: the stand-in for plan6.
    pub struct Live {
        engines: CuEngines,
        remote: Arc<CuRemote>,
        waiting: Receiver<Later>,
        /// How the run of a goal is reserved. Without a change nobody counts it, as with a relay of one's own.
        pub reserve: Box<dyn Fn() -> Result<Option<RunMeter<CloudRuns>>, RunRefusal>>,
    }

    impl Live {
        pub fn new() -> Self {
            let remote = Arc::new(CuRemote::default());
            let waiting = remote.waiting.lock().unwrap().take().unwrap();
            Self {
                engines: CuEngines::default(),
                remote,
                waiting,
                reserve: Box::new(|| Ok(None)),
            }
        }

        pub fn engine(&self) -> Arc<ComputerUseManager> {
            self.engines.engine(HERE)
        }

        pub fn switch_on(&self) {
            self.remote.switched(&self.engine(), true);
            let (remote, engine) = (Arc::clone(&self.remote), self.engine());
            let say = move |ev: &Value| remote.engine_said(&engine, ev);
            self.engines
                .start_with(HERE, fake_engine(), |_| Duration::ZERO, say);
        }

        pub fn switch_off(&self) {
            self.remote.switched(&self.engine(), false);
            self.engine().stop(PATIENCE);
        }

        pub fn desktop(&self, cmd: Value) -> Result<(), String> {
            self.remote.from_desktop(&self.engine(), cmd)
        }

        fn hear(&self, line: Value) {
            self.remote.sidecar_said(&self.engine(), &line);
        }

        pub fn open(&self, session: &str, device: &str, kind: &str) {
            self.hear(json!({ "t": "cu_open", "sessionId": session, "deviceId": device, "kind": kind, "name": "x" }));
        }

        pub fn send(&self, session: &str, m: Value) {
            self.hear(json!({ "t": "cu_in", "sessionId": session, "m": m }));
        }

        pub fn goal(&self, session: &str, id: &str, text: &str) {
            let mut m = goal(id);
            m["goal"] = text.into();
            self.send(session, m);
        }

        /// The goal that is to be started next.
        pub fn starting(&self) -> impl FnOnce(Result<Option<RunMeter<CloudRuns>>, RunRefusal>) {
            let goal = self.waiting.iter().find_map(|later| match later {
                Later::Start(goal) => Some(goal),
                Later::Line(_) => None,
            });
            let (remote, engine, goal) = (Arc::clone(&self.remote), self.engine(), goal.unwrap());
            move |run| remote.send_goal(&engine, &goal, run)
        }

        /// The next message for this session with these fields. Starts goals on the way, as the app does.
        pub fn wait(&self, session: &str, fields: Value) -> Value {
            let deadline = Instant::now() + PATIENCE;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                match self.waiting.recv_timeout(left) {
                    Ok(Later::Start(goal)) => {
                        self.remote
                            .send_goal(&self.engine(), &goal, (self.reserve)())
                    }
                    Ok(Later::Line(line)) => {
                        let m = &line["m"];
                        let mut fields = fields.as_object().unwrap().iter();
                        if line["sessionId"] == session && fields.all(|(k, v)| m[k] == *v) {
                            return m.clone();
                        }
                    }
                    Err(_) => panic!("no {fields} for {session}"),
                }
            }
        }
    }

    impl Drop for Live {
        fn drop(&mut self) {
            self.engine().stop(PATIENCE);
        }
    }

    fn fake_engine() -> CuSpawn {
        let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake-plan6.mjs");
        CuSpawn {
            program: "node".into(),
            args: vec![fake.into(), "host".into()],
            env: vec![("PLAN6_FAKE_MS".into(), "10".into())],
            path: None,
            serial: None,
        }
    }

    pub fn has_node() -> bool {
        let found = std::process::Command::new("node").arg("--version").output();
        let found = found.is_ok_and(|o| o.status.success());
        if !found {
            eprintln!("skipped: `node` is not on the path, and the stand-in for plan6 needs it");
        }
        found
    }

    #[test]
    fn a_goal_from_an_agent_runs_and_a_phone_allows_it() {
        if !has_node() {
            return;
        }
        let live = Live::new();
        live.open("a", AGENT, "agent");
        live.wait("a", json!({ "state": "off" }));
        live.switch_on();
        live.open("p", PHONE, "phone");
        live.wait("p", json!({ "state": "ready" }));
        live.goal("a", "goal-0001", "Share the note");
        let question = live.wait("p", json!({ "t": "question" }));
        let typed = live.desktop(json!({ "t": "goal", "goal": "x" }));
        assert_eq!(typed, Err(GOAL_UNDER_WAY.into()));
        let id = &question["question"];
        let yes = message("approve", json!({ "question": id, "decision": "once" }));
        live.send("p", yes);
        // The window here comes too late.
        let late = live.desktop(json!({ "t": "approve", "id": id, "decision": "once" }));
        assert_eq!(late, Err(NOT_OPEN.into()));
        let result = live.wait("a", json!({ "t": "result", "goal": "goal-0001" }));
        assert_eq!(result["ok"], true);
        live.wait("a", json!({ "state": "ready" }));
    }

    #[test]
    fn a_goal_typed_here_makes_others_wait_and_any_goal_can_be_controlled_here() {
        if !has_node() {
            return;
        }
        let live = Live::new();
        live.switch_on();
        live.open("a", AGENT, "agent");
        live.open("p", PHONE, "phone");
        live.wait("a", json!({ "state": "ready" }));
        live.desktop(json!({ "t": "goal", "goal": "typed here" }))
            .unwrap();
        live.wait("a", json!({ "state": "busy" }));
        live.goal("a", "goal-0001", "x");
        live.wait("a", json!({ "t": "refused", "error": "busy" }));
        let asked = live.wait("p", json!({ "t": "question" }));
        let yes = json!({ "t": "approve", "id": asked["question"], "decision": "once" });
        live.desktop(yes).unwrap();
        live.wait("p", json!({ "t": "question_closed", "how": "answered" }));
        live.wait("p", json!({ "t": "result", "ok": true }));

        live.goal("a", "goal-0001", "x");
        live.wait("p", json!({ "t": "question" }));
        live.desktop(json!({ "t": "pause" })).unwrap();
        live.wait("a", json!({ "paused": true }));
        live.desktop(json!({ "t": "resume" })).unwrap();
        live.wait("a", json!({ "paused": false }));
        live.desktop(json!({ "t": "stop_agent" })).unwrap();
        live.wait(
            "a",
            json!({ "t": "result", "goal": "goal-0001", "cancelled": true }),
        );
        // The engine takes no empty goal, and that leaves nothing under way.
        live.desktop(json!({ "t": "goal", "goal": " " })).unwrap();
        live.wait("a", json!({ "state": "busy" }));
        live.wait("a", json!({ "state": "ready" }));
    }

    #[test]
    fn off_and_on_again_leaves_nothing_behind() {
        if !has_node() {
            return;
        }
        let live = Live::new();
        live.switch_on();
        live.open("a", AGENT, "agent");
        live.wait("a", json!({ "state": "ready" }));
        live.goal("a", "goal-0001", "x");
        live.wait("a", json!({ "state": "waiting" }));
        live.switch_off();
        live.wait(
            "a",
            json!({ "t": "result", "goal": "goal-0001", "ok": false }),
        );
        live.wait("a", json!({ "state": "off" }));
        live.goal("a", "goal-0002", "x");
        live.wait("a", json!({ "t": "refused", "error": "off" }));
        live.switch_on();
        live.wait("a", json!({ "state": "ready" }));
        live.goal("a", "goal-0002", "models");
        live.wait(
            "a",
            json!({ "t": "result", "goal": "goal-0002", "ok": false }),
        );

        // A restart for new settings.
        live.wait("a", json!({ "state": "ready" }));
        assert!(live.engine().begin_restart());
        live.goal("a", "goal-0003", "x");
        live.wait(
            "a",
            json!({ "t": "refused", "id": "goal-0003", "error": "busy" }),
        );
        live.switch_on();
        live.wait("a", json!({ "state": "offline" }));
        live.wait("a", json!({ "state": "ready" }));
        live.goal("a", "goal-0003", "models");
        live.wait("a", json!({ "t": "result", "goal": "goal-0003" }));
    }

    #[test]
    fn an_engine_that_crashes_leaves_nothing_behind() {
        if !has_node() {
            return;
        }
        let live = Live::new();
        live.switch_on();
        live.open("a", AGENT, "agent");
        live.wait("a", json!({ "state": "ready" }));
        live.goal("a", "goal-0001", "crash");
        let over = live.wait("a", json!({ "t": "result", "goal": "goal-0001" }));
        assert_eq!(over["ok"], false);
        assert_eq!(over["cancelled"], false);
        live.wait("a", json!({ "state": "offline" }));
        live.wait("a", json!({ "state": "ready" }));
        // Also when it is typed here.
        live.desktop(json!({ "t": "goal", "goal": "crash" }))
            .unwrap();
        live.wait("a", json!({ "state": "busy" }));
        live.wait("a", json!({ "state": "offline" }));
        live.wait("a", json!({ "state": "ready" }));
        live.goal("a", "goal-0002", "models");
        live.wait("a", json!({ "t": "result", "goal": "goal-0002" }));
    }

    #[test]
    fn a_pause_from_here_is_not_the_agents_to_end() {
        if !has_node() {
            return;
        }
        let live = Live::new();
        live.switch_on();
        live.open("a", AGENT, "agent");
        live.wait("a", json!({ "state": "ready" }));
        live.goal("a", "goal-0001", "x");
        live.wait("a", json!({ "state": "waiting" }));
        live.desktop(json!({ "t": "pause" })).unwrap();
        live.wait("a", json!({ "paused": true }));
        live.send("a", with_id("resume", "goal-0001"));
        live.wait(
            "a",
            json!({ "t": "refused", "what": "resume", "error": "not_yours" }),
        );
        live.desktop(json!({ "t": "resume" })).unwrap();
        live.wait("a", json!({ "paused": false }));

        // Its own ends with the goal, whoever stops that.
        live.send("a", with_id("pause", "goal-0001"));
        live.wait("a", json!({ "paused": true }));
        live.desktop(json!({ "t": "stop_agent" })).unwrap();
        live.wait("a", json!({ "t": "result", "cancelled": true }));
        live.wait("a", json!({ "state": "ready", "paused": false }));
    }

    #[test]
    fn a_pause_that_was_not_sent_from_here_does_not_count() {
        let live = Live::new();
        live.remote.switched(&live.engine(), true);
        live.open("a", AGENT, "agent");
        assert!(live.desktop(json!({ "t": "pause" })).is_err());
        let control = live.remote.lock(&live.engine());
        assert!(control.pause.is_none());
    }

    #[test]
    fn a_goal_that_takes_long_to_start_holds_up_nothing() {
        let mut live = Live::new();
        live.remote.switched(&live.engine(), true);
        live.open("a", AGENT, "agent");
        live.goal("a", "goal-0001", "x");
        let (sent, lines) = channel();
        let (go_on, wait) = channel::<()>();
        let wait = Mutex::new(wait);
        let remote = Arc::clone(&live.remote);
        let waiting = std::mem::replace(&mut live.waiting, channel().1);
        let engine = live.engine();
        let (r, e) = (Arc::clone(&remote), Arc::clone(&engine));
        thread::spawn(move || {
            serve(
                waiting,
                move |line| drop(sent.send(line)),
                move |goal| {
                    let _ = wait.lock().unwrap().recv();
                    r.send_goal(&e, &goal, Ok(None));
                },
                || {},
            )
        });
        let hear = |fields: Value| loop {
            let line = lines.recv_timeout(PATIENCE).expect("nothing was sent");
            let mut wanted = fields.as_object().unwrap().iter();
            if wanted.all(|(k, v)| line["m"][k] == *v) {
                return;
            }
        };
        hear(json!({ "state": "working" }));
        // It is still starting.
        remote.sidecar_said(
            &engine,
            &json!({ "t": "cu_in", "sessionId": "a", "m": goal("goal-0002") }),
        );
        hear(json!({ "t": "refused", "id": "goal-0002", "error": "busy" }));
        go_on.send(()).unwrap();
        hear(json!({ "t": "refused", "id": "goal-0001", "error": "off" }));
    }

    #[test]
    fn the_app_connects_all_of_it() {
        if !has_node() {
            return;
        }
        let app = tauri::test::mock_app();
        app.manage(SidecarManager::default());
        app.manage(signed_out());
        app.manage(HttpClient::default());
        app.manage(CuRemote::default());
        app.manage(CuEngines::default());
        let app = app.handle();
        run(app.clone());
        // Only one thread takes what is left for later.
        run(app.clone());
        switched(app, true);
        let (engines, engine) = (app.state::<CuEngines>(), here(app));
        let say = {
            let app = app.clone();
            move |ev: &Value| app.state::<CuRemote>().engine_said(&here(&app), ev)
        };
        engines.start_with(HERE, fake_engine(), |_| Duration::ZERO, say);
        let until = |what: &str, done: &dyn Fn() -> bool| {
            let deadline = Instant::now() + PATIENCE;
            while !done() {
                assert!(Instant::now() < deadline, "{what}");
                thread::sleep(Duration::from_millis(5));
            }
        };
        let ready = || engine.snapshot().iter().any(|m| m["state"] == "ready");
        until("the engine is ready", &ready);
        let open = json!({ "t": "cu_open", "sessionId": "a", "deviceId": AGENT, "kind": "agent", "name": "x" });
        sidecar_said(app, &open);
        sidecar_said(
            app,
            &json!({ "t": "cu_in", "sessionId": "a", "m": goal("goal-0001") }),
        );
        until("the goal starts", &|| engine.goal_under_way());
        device_removed(app, AGENT);
        until("the goal ends", &|| !engine.goal_under_way());
        let sessions = || app.state::<CuRemote>().lock(&engine).sessions.len();
        sidecar_said(
            app,
            &json!({ "t": "cu_open", "sessionId": "p", "deviceId": PHONE, "kind": "phone", "name": "x" }),
        );
        assert_eq!(sessions(), 1);
        sessions_lost(app);
        assert_eq!(sessions(), 0);
        app.state::<CuRemote>().lock(&engine).local_pause(true);
        runs_deleted(app);
        assert!(app.state::<CuRemote>().lock(&engine).pause.is_none());
        switched(app, false);
        engine.stop(PATIENCE);
    }

    #[test]
    fn what_the_person_does_here_reaches_the_rules() {
        if !has_node() {
            return;
        }
        let live = Live::new();
        assert!(live.desktop(json!({ "t": "stop_agent" })).is_err());
        assert!(live.desktop(json!({ "t": "apps" })).is_err());
        live.switch_on();
        live.open("a", AGENT, "agent");
        live.wait("a", json!({ "state": "ready" }));
        live.desktop(json!({ "t": "apps" })).unwrap();
        live.send("a", message("apps", json!({})));
        live.wait("a", json!({ "t": "apps" }));
        live.desktop(json!({ "t": "watch", "on": false })).unwrap();
        // Stopped before the engine had it.
        live.goal("a", "goal-0001", "x");
        live.desktop(json!({ "t": "stop_agent" })).unwrap();
        live.wait(
            "a",
            json!({ "t": "result", "goal": "goal-0001", "cancelled": true }),
        );
        assert!(!live.engine().goal_under_way());
    }

    #[test]
    fn without_an_engine_nothing_waits_for_one() {
        let live = Live::new();
        live.remote.switched(&live.engine(), true);
        live.open("a", AGENT, "agent");
        live.open("wrong", AGENT, "window");
        live.wait("a", json!({ "state": "offline" }));
        live.goal("a", "goal-0001", "x");
        live.wait(
            "a",
            json!({ "t": "refused", "what": "goal", "error": "off" }),
        );
        live.send("a", message("apps", json!({})));
        live.wait(
            "a",
            json!({ "t": "refused", "what": "apps", "error": "off" }),
        );
        assert!(live.desktop(json!({ "t": "goal", "goal": "x" })).is_err());
        live.remote.engine_said(&live.engine(), &approval("q1"));
        for _ in 0..2 {
            let answer = json!({ "t": "approve", "id": "q1", "decision": "once" });
            let failed = live.desktop(answer).unwrap_err();
            assert_ne!(failed, NOT_OPEN, "it can be answered again");
        }
        live.remote.device_removed(&live.engine(), AGENT);
        live.open("a2", AGENT, "agent");
        let ended = |later: &Later| matches!(later, Later::Line(l) if l["t"] == "cu_end" && l["error"] == "desktop_stopped");
        assert_eq!(live.waiting.try_iter().filter(ended).count(), 2);

        live.open("p", PHONE, "phone");
        live.hear(json!({ "t": "cu_close", "sessionId": "p" }));
        live.open("p2", PHONE, "phone");
        live.hear(json!({ "t": "cu_later", "sessionId": "p2" }));
        live.hear(json!({ "t": "cu_close" }));
        assert_eq!(live.remote.lock(&live.engine()).sessions.len(), 1);
        live.remote.sessions_lost(&live.engine());
        assert!(live.remote.lock(&live.engine()).sessions.is_empty());
    }
}
