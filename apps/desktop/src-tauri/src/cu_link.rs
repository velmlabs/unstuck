//! Between the rules in `cu_remote.rs`, the engine of this computer, and the process that holds the connections of other
//! devices. Nothing here may log a goal, a question or a message.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use crate::cloud::{cloud_origin, HttpClient};
use crate::computer_use::{tell_again, ComputerUseManager, CuEngines, CU_EVENT_NAME, HERE};
use crate::cu_remote::{Effect, Goal, Owner, RemoteControl};
use crate::cu_settings::{self, GOAL_UNDER_WAY};
use crate::devices::{DeviceKind, DevicesState, DEVICES_CHANGED};
use crate::runs::{self, CloudRuns, RunMeter, RunRefusal};
use crate::secrets::SecretsState;
use crate::sidecar::{KeepAwakeController, SidecarManager};
use crate::windows::MAIN_WINDOW_LABEL;

pub const TICK: Duration = Duration::from_secs(30);
/// When the list of devices could not be read.
const NO_NAME: &str = "Another device";
const NOT_OPEN: &str = "that question is no longer open";

/// What can take a while, so it is done without the lock.
#[cfg_attr(test, derive(Debug, PartialEq))]
enum Later {
    /// For the process that holds the connections.
    Line(Value),
    Start(Goal),
    /// Whether a goal of another device keeps the computer awake.
    Awake(bool),
    /// What `for_windows` adds to the last status has changed.
    TellAgain,
}

#[derive(Clone, Default)]
struct Seen {
    /// Its id.
    goal: Option<String>,
    /// The engine did not show it yet.
    starting: bool,
    /// It keeps the computer awake.
    awake: bool,
}

/// The rules behind their one lock. Whatever goes to the engine is given to it under that lock, which does not block:
/// so a stop can never reach a later goal than the one it was meant for. Everything else is done in order by a thread
/// of its own (`run`), without the lock.
pub struct CuRemote {
    control: Mutex<RemoteControl>,
    /// The goal that the engine got from another device, when Unstuck Cloud counts it. Only used under the lock of
    /// `control`.
    counted: Mutex<Option<(Goal, RunMeter<CloudRuns>)>>,
    /// Of the goal of another device, when something changed last. Only used under the lock of `control`.
    seen: Mutex<Seen>,
    /// What the person calls the devices that were connected, also after they were removed.
    names: Mutex<HashMap<String, String>>,
    /// Held while the windows are told something, so that they never get an older status last.
    telling: Mutex<()>,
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
            seen: Mutex::default(),
            names: Mutex::default(),
            telling: Mutex::default(),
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
        self.goal_changed(control);
    }

    /// Leaves for later what follows from a goal of another device that began, is over, or was paused or resumed.
    fn goal_changed(&self, control: &RemoteControl) {
        let theirs = |goal: &&Goal| goal.owner != Owner::Desktop;
        let mut next = Seen {
            goal: control
                .goal_under_way()
                .filter(theirs)
                .map(|g| g.id.clone()),
            starting: control.goal_about_to_start().is_some(),
            awake: false,
        };
        next.awake = next.goal.is_some() && control.keeps_awake();
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let before = std::mem::replace(&mut *seen, next.clone());
        if before.awake != next.awake {
            let _ = self.later.send(Later::Awake(next.awake));
        }
        // Once the engine shows the goal, it says itself how that ends.
        if before.goal != next.goal && (before.starting || next.starting) {
            let _ = self.later.send(Later::TellAgain);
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

    /// `name` is from the list of devices on this computer. A device that is no longer in it keeps the name it had.
    fn named(&self, device: &str, name: Option<String>) {
        if let Some(name) = name {
            self.names().insert(device.into(), name);
        }
    }

    /// Looks up what the person calls this agent, unless that is known already.
    pub fn know<R: Runtime>(&self, app: &AppHandle<R>, device: &str) {
        if !self.names().contains_key(device) {
            let devices = app.try_state::<DevicesState>();
            self.named(device, devices.and_then(|devices| devices.name(device)));
        }
    }

    fn name_of(&self, device: &str) -> String {
        let name = self.names().get(device).cloned();
        name.unwrap_or(NO_NAME.into())
    }

    fn names(&self) -> MutexGuard<'_, HashMap<String, String>> {
        self.names.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn telling(&self) -> MutexGuard<'_, ()> {
        self.telling.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the windows get for an event of this computer's engine: with who started the goal, which the engine does
    /// not know, and with a goal that it does not show yet. Permissions, of any engine, get the names of their agents.
    pub fn for_windows(&self, mut ev: Value) -> Value {
        if ev["t"] == "permits" {
            for permit in ev["permits"].as_array_mut().into_iter().flatten() {
                let name = permit["from"].as_str().map(|from| self.name_of(from));
                permit["name"] = name.into();
            }
            return ev;
        }
        let is_status = ev["t"] == "status";
        if !is_status && ev["t"] != "approve_request" && ev["t"] != "needs_you" {
            return ev;
        }
        let control = self.control.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(goal) = control.goal_about_to_start().filter(|_| is_status) {
            ev["goal"] = goal.text.clone().into();
        }
        let Some(goal) = control.goal_under_way() else {
            return ev;
        };
        if is_status && ev["goal"].is_null() {
            return ev;
        }
        ev["owner"] = self.owner(goal);
        ev
    }

    /// The result of this computer's engine with who started that goal. For before `engine_said`: right after it,
    /// another goal can have begun.
    pub fn with_owner(&self, ev: &Value) -> Value {
        let mut ev = ev.clone();
        let control = self.control.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(goal) = control.goal_under_way().filter(|_| ev["t"] == "result") {
            ev["owner"] = self.owner(goal);
        }
        ev
    }

    fn owner(&self, goal: &Goal) -> Value {
        match &goal.owner {
            Owner::Desktop => json!({ "kind": "desktop" }),
            Owner::Device(id) => {
                json!({ "kind": "device", "name": self.name_of(id) })
            }
        }
    }

    fn connected(&self) -> BTreeSet<String> {
        let control = self.control.lock().unwrap_or_else(PoisonError::into_inner);
        control.connected()
    }

    fn sessions_lost(&self, engine: &ComputerUseManager) {
        self.lock(engine).all_closed();
    }

    /// What the engine of this computer said, after its manager has recorded it.
    pub fn engine_said(&self, engine: &ComputerUseManager, ev: &Value) {
        self.act(engine, |control| {
            // What still comes after a stop costs nothing.
            let counted = &mut *self.counted();
            if let Some((_, run)) = counted.as_mut().filter(|_| !control.stop_asked()) {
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
                    .inspect_err(|_| control.not_paused_here(before))?;
                // The engine says nothing when it was paused already.
                self.goal_changed(&control);
                Ok(())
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
                let mut cmd = json!({ "t": "goal", "goal": goal.text });
                // The id that this computer gave to the key of the device, so no message can choose it. A new key gets a
                // new one.
                if let Owner::Device(id) = &goal.owner {
                    cmd["from"] = id.clone().into();
                }
                let sent = engine.send(cmd);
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

    fn agreed(&self, engine: &ComputerUseManager) {
        self.act(engine, |control| {
            let mut effects = control.switched(true);
            // It runs already, and nobody listened to it.
            for ev in engine.snapshot().iter().filter(|ev| ev["t"] == "status") {
                effects.extend(control.engine_event(ev));
            }
            effects
        });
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
    let remote = app.state::<CuRemote>();
    if let ("cu_open", Some(device)) = (ev["t"].as_str().unwrap_or(""), ev["deviceId"].as_str()) {
        let name = app
            .try_state::<DevicesState>()
            .and_then(|devices| devices.name(device));
        remote.named(device, name);
    }
    remote.sidecar_said(&here(app), ev);
    if let Ok(data_dir) = app.path().app_data_dir() {
        tell_of_consent(app, &data_dir, ev);
    }
    if matches!(ev["t"].as_str(), Some("cu_open" | "cu_close")) {
        let _ = app.emit(DEVICES_CHANGED, ());
    }
}

/// Tells the main window when a goal was refused only because the person has not agreed yet to what is sent now. Its
/// device hears no more than that computer use is off.
fn tell_of_consent<R: Runtime>(app: &AppHandle<R>, data_dir: &Path, ev: &Value) {
    let (Some("cu_in"), Some(session)) = (ev["t"].as_str(), ev["sessionId"].as_str()) else {
        return;
    };
    let remote = app.state::<CuRemote>();
    let refused = {
        let control = remote.lock(&here(app));
        control.off_for_goal(session, &ev["m"]).map(String::from)
    };
    let Some(device) = refused.filter(|_| cu_settings::waits_for_consent(data_dir)) else {
        return;
    };
    let ev = json!({ "device": HERE, "t": "consent_needed", "name": remote.name_of(&device) });
    let _ = app.emit_to(MAIN_WINDOW_LABEL, CU_EVENT_NAME, ev);
}

/// The process that holds the connections has ended.
pub fn sessions_lost<R: Runtime>(app: &AppHandle<R>) {
    app.state::<CuRemote>().sessions_lost(&here(app));
    let _ = app.emit(DEVICES_CHANGED, ());
}

/// Before the engine is started or stopped for it.
pub fn switched<R: Runtime>(app: &AppHandle<R>, on: bool) {
    app.state::<CuRemote>().switched(&here(app), on);
}

/// The person has agreed to what is sent, with the engine already running.
pub fn agreed<R: Runtime>(app: &AppHandle<R>) {
    app.state::<CuRemote>().agreed(&here(app));
}

/// The folder of the engine of this computer is gone, and with it the file that holds a pause.
pub fn runs_deleted<R: Runtime>(app: &AppHandle<R>) {
    app.state::<CuRemote>().lock(&here(app)).runs_deleted();
}

pub fn device_removed<R: Runtime>(app: &AppHandle<R>, device: &str) {
    app.state::<CuRemote>().device_removed(&here(app), device);
    app.state::<CuEngines>().forget_agent(device);
}

/// The devices that are connected for computer use.
pub fn connected<R: Runtime>(app: &AppHandle<R>) -> BTreeSet<String> {
    app.state::<CuRemote>().connected()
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
        let awake = KeepAwakeController::default();
        serve(
            waiting,
            |later| match later {
                // Without that process there is no connection either.
                Later::Line(line) => drop(app.state::<SidecarManager>().send(line)),
                Later::Awake(on) => awake.set_active(on),
                Later::TellAgain => tell_again(&app, HERE),
                Later::Start(_) => {}
            },
            move |goal| start_goal(&starter, &goal),
            || drop(app.state::<CuRemote>().lock(&here(&app))),
        );
    });
}

/// `start` may take its time; meanwhile everything else goes on. `due` is called at least every `TICK`.
fn serve(
    waiting: Receiver<Later>,
    now: impl Fn(Later),
    start: impl Fn(Goal) + Send + Sync + 'static,
    due: impl Fn(),
) {
    let start = Arc::new(start);
    loop {
        match waiting.recv_timeout(TICK) {
            Ok(Later::Start(goal)) => {
                let start = Arc::clone(&start);
                thread::spawn(move || start(goal));
            }
            Ok(later) => now(later),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        due();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::computer_use::{tell, CuSpawn, Files};
    use crate::cu_devices::cu_devices;
    use crate::cu_devices::tests::{save_phone, save_storage};
    use crate::cu_remote::tests::{approval, goal, message, with_id, AGENT, PHONE};
    use crate::cu_remote::PausedBy;
    use crate::cu_storage::Storage;
    use crate::secrets::tests::with_own_relay;
    use crate::test_app::{stand_in, until, TestApp};
    use tauri::Listener;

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

        pub fn engine_says(&self, ev: &Value) {
            self.remote.engine_said(&self.engine(), ev);
        }

        pub fn remove(&self, device: &str) {
            self.remote.device_removed(&self.engine(), device);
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
                _ => None,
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
                    Ok(Later::Awake(_) | Later::TellAgain) => {}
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
            blocked: Vec::new,
            log: None,
            runs: None,
            state: crate::test_app::state(),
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
    fn a_permission_is_for_one_agent_and_no_other_device_hears_of_it() {
        if !has_node() {
            return;
        }
        const OTHER: &str = "bcdefghi";
        let live = Live::new();
        live.switch_on();
        for (session, device, kind) in [
            ("a", AGENT, "agent"),
            ("b", OTHER, "agent"),
            ("p", PHONE, "phone"),
        ] {
            live.open(session, device, kind);
            live.wait(session, json!({ "state": "ready" }));
        }
        let run = |session: &str, id: &str| live.goal(session, id, "write a note and save it");
        run("a", "goal-0001");
        let question = live.wait("p", json!({ "t": "question" }));
        assert!(question.get("always").is_none(), "{question}");
        let id = &question["question"];
        // Only the person at this computer can say it.
        for decision in ["always", "once"] {
            let m = message("approve", json!({ "question": id, "decision": decision }));
            live.send("a", m);
        }
        live.send(
            "p",
            message("approve", json!({ "question": id, "decision": "always" })),
        );
        live.wait("p", json!({ "t": "refused", "error": "bad_message" }));
        live.desktop(json!({ "t": "approve", "id": id, "decision": "always", "most": 20 }))
            .unwrap();
        live.wait("a", json!({ "t": "result", "ok": true }));
        live.wait("p", json!({ "state": "ready" }));

        // The same goal is not asked again, and its agent is not told why.
        run("a", "goal-0002");
        let mut said = vec![];
        loop {
            let m = live.wait("a", json!({}));
            let over = m["t"] == "result";
            said.push(m.to_string());
            if over {
                assert_eq!(m["ok"], true);
                break;
            }
        }
        let said = said.join("\n");
        assert!(
            !said.contains("permission") && !said.contains("waiting"),
            "{said}"
        );
        // Another agent's is, and so is the person's own.
        live.wait("b", json!({ "state": "ready" }));
        run("b", "goal-0003");
        live.wait("b", json!({ "state": "waiting" }));
        live.desktop(json!({ "t": "stop_agent" })).unwrap();
        live.wait("b", json!({ "t": "result" }));
        live.desktop(json!({ "t": "goal", "goal": "save it" }))
            .unwrap();
        live.wait("p", json!({ "t": "question" }));
        for t in ["permits", "permit_remove", "permits_forget"] {
            live.send("a", message(t, json!({ "id": 1, "from": AGENT })));
        }
        live.desktop(json!({ "t": "stop_agent" })).unwrap();
    }

    #[test]
    fn a_permission_shows_the_name_of_its_agent() {
        let remote = CuRemote::default();
        remote.named(AGENT, Some("Posting agent".into()));
        let permit = |from: Value| json!({ "id": 1, "from": from, "text": "x" });
        let shown = remote.for_windows(json!({ "t": "permits",
            "permits": [permit(json!(AGENT)), permit(json!("zzzzzzzz")), permit(Value::Null)] }));
        let names: Vec<_> = (0..3)
            .map(|i| shown["permits"][i]["name"].clone())
            .collect();
        assert_eq!(names, [json!("Posting agent"), json!(NO_NAME), Value::Null]);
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
    fn before_the_person_agreed_a_goal_starts_nothing_and_costs_nothing() {
        if !has_node() {
            return;
        }
        let mut live = Live::new();
        live.reserve = Box::new(|| panic!("a run was reserved"));
        // The engine runs, but for others this computer is off.
        live.switch_on();
        live.remote.switched(&live.engine(), false);
        live.open("a", AGENT, "agent");
        live.wait("a", json!({ "t": "status", "state": "off" }));
        let ready = || {
            live.engine()
                .snapshot()
                .iter()
                .any(|m| m["state"] == "ready")
        };
        let deadline = Instant::now() + PATIENCE;
        while !ready() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        live.goal("a", "goal-0001", "x");
        live.wait(
            "a",
            json!({ "t": "refused", "what": "goal", "error": "off" }),
        );
        assert!(!live.engine().goal_under_way());
        // The engine was ready before that and does not say so again.
        live.remote.agreed(&live.engine());
        live.wait("a", json!({ "t": "status", "state": "ready" }));
        live.reserve = Box::new(|| Ok(None));
        live.goal("a", "goal-0002", "x");
        live.wait("a", json!({ "t": "status", "state": "working" }));
        live.switch_off();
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
                move |later| {
                    if let Later::Line(line) = later {
                        let _ = sent.send(line);
                    }
                },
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
        app.manage(with_own_relay());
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

    /// The folders of a phone are for the person at this computer. What a paired agent or phone and the cloud get goes
    /// through `waiting`.
    #[test]
    fn no_folder_of_a_phone_leaves_this_computer() {
        if !has_node() {
            return;
        }
        const DEVICE: &str = "phone-0000000a";
        let app = TestApp::new("folders");
        save_phone(&app.data_dir, DEVICE, true);
        let storage = Storage {
            shared: None,
            media: vec!["/secret-folder".into()],
        };
        save_storage(&app.data_dir, DEVICE, storage);
        let remote = app.state::<CuRemote>();
        let waiting = remote.waiting.lock().unwrap().take().unwrap();
        let engines = app.state::<CuEngines>();
        switched(&app, true);
        engines.start(&app, HERE, "This computer", stand_in());
        engines.start(&app, DEVICE, "Phone", stand_in());
        until("both are ready", || {
            let said = engines.snapshot(&remote);
            said.iter().filter(|ev| ev["state"] == "ready").count() == 2
        });
        for (session, device, kind) in [("a", AGENT, "agent"), ("p", PHONE, "phone")] {
            sidecar_said(
                &app,
                &json!({ "t": "cu_open", "sessionId": session, "deviceId": device, "kind": kind, "name": "x" }),
            );
        }
        // No text of an engine that did not start leaves either, whatever is in it.
        engines.not_started(&app, DEVICE, "Phone", "/secret-folder is not there");
        sidecar_said(
            &app,
            &json!({ "t": "cu_in", "sessionId": "a", "m": goal("goal-0001") }),
        );
        let mut lines = vec![];
        let mut refused = false;
        while !refused {
            match waiting.recv_timeout(PATIENCE).expect("an answer") {
                Later::Line(line) => lines.push(line.to_string()),
                Later::Start(first) => {
                    remote.send_goal(&here(&app), &first, Ok(None));
                    // Another one is refused, which is the last answer of this test.
                    let second = json!({ "t": "cu_in", "sessionId": "a", "m": goal("goal-0002") });
                    sidecar_said(&app, &second);
                }
                _ => {}
            }
            refused = lines.iter().any(|line| line.contains("goal-0002"));
        }
        assert!(lines.iter().any(|line| line.contains(r#""sessionId":"p""#)));
        assert!(!lines.concat().contains("secret-folder"), "{lines:?}");
        // The person sees it on the page.
        let shown = engines.snapshot(&remote);
        assert!(json!(shown).to_string().contains("secret-folder"));
        let devices = tauri::async_runtime::block_on(cu_devices(app.clone())).unwrap();
        assert!(json!(devices).to_string().contains("secret-folder"));
    }

    /// Has names of files in all that it says.
    struct Secrets(AppHandle<tauri::test::MockRuntime>);

    impl Files for Secrets {
        fn start_again(&self, _: &dyn Fn() -> bool) -> Result<bool, String> {
            Ok(false)
        }

        fn copy(&self, _: &dyn Fn() -> bool) -> Result<Option<crate::cu_copy::Job>, String> {
            let print = "console.log('not copied: secret-file: no')";
            let spawn = CuSpawn {
                args: ["-e", print].map(String::from).into(),
                ..stand_in()
            };
            Ok(Some(crate::cu_copy::tests::job(spawn, Default::default())))
        }

        fn is_shared(&self) -> bool {
            true
        }

        fn tell(&self, ev: &Value) {
            tell(&self.0, PHONE_HERE, "Phone", ev);
        }

        fn ended_early(&self) {}
    }

    const PHONE_HERE: &str = "phone-0000000a";

    #[test]
    fn no_name_of_a_file_leaves_this_computer() {
        if !has_node() {
            return;
        }
        let app = &TestApp::new("file-names");
        let (heard, events) = channel();
        app.listen_any(CU_EVENT_NAME, move |e| {
            let _ = heard.send(serde_json::from_str::<Value>(e.payload()).unwrap());
        });
        let remote = app.state::<CuRemote>();
        let waiting = remote.waiting.lock().unwrap().take().unwrap();
        let engines = app.state::<CuEngines>();
        switched(app, true);
        engines.start(app, HERE, "This computer", stand_in());
        engines.start(app, PHONE_HERE, "Phone", stand_in());
        until("both are ready", || {
            let said = engines.snapshot(&remote);
            said.iter().filter(|ev| ev["state"] == "ready").count() == 2
        });
        engines.with_files(PHONE_HERE, Arc::new(Secrets((**app).clone())));
        for (session, device, kind) in [("a", AGENT, "agent"), ("p", PHONE, "phone")] {
            sidecar_said(
                app,
                &json!({ "t": "cu_open", "sessionId": session, "deviceId": device, "kind": kind, "name": "x" }),
            );
        }
        let goal_of_agent = json!({ "t": "goal", "goal": "models", "from": AGENT });
        engines.send(PHONE_HERE, goal_of_agent).unwrap();
        let mut result = json!(null);
        let mut names = false;
        while result["t"] != "result" {
            result = events.recv_timeout(PATIENCE).expect("a result");
            names |= result.to_string().contains("secret-file");
        }
        assert!(names, "the person sees it");
        // The last answer of this test.
        let first = json!({ "t": "cu_in", "sessionId": "a", "m": message("apps", json!({})) });
        sidecar_said(app, &first);
        let mut lines = String::new();
        while !lines.contains(r#""t":"apps""#) {
            if let Later::Line(line) = waiting.recv_timeout(PATIENCE).expect("an answer") {
                lines += &line.to_string();
            }
        }
        assert!(lines.contains(r#""sessionId":"p""#));
        assert!(
            !lines.contains("secret") && !lines.contains(r#""files""#),
            "{lines}"
        );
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

    /// What was left for later besides messages: whether to stay awake, and when to tell the windows again.
    fn left(live: &Live) -> Vec<Later> {
        let other = |later: &Later| matches!(later, Later::Awake(_) | Later::TellAgain);
        live.waiting.try_iter().filter(other).collect()
    }

    fn engine_status(state: &str, goal: Value) -> Value {
        json!({ "t": "status", "state": state, "goal": goal })
    }

    #[test]
    fn the_windows_get_who_started_the_goal() {
        let live = Live::new();
        live.remote.named(AGENT, Some("Posting agent".into()));
        live.remote.switched(&live.engine(), true);
        live.open("a", AGENT, "agent");
        let ready = engine_status("ready", Value::Null);
        assert_eq!(live.remote.for_windows(ready.clone()), ready);

        // The engine does not have it yet, but it has the computer.
        live.goal("a", "goal-0001", "Share the note");
        let agent = json!({ "kind": "device", "name": "Posting agent" });
        let mut starting = engine_status("ready", "Share the note".into());
        starting["owner"] = agent.clone();
        assert_eq!(live.remote.for_windows(ready.clone()), starting);
        // The name stays when the device is gone while its goal ends.
        live.remote.named(AGENT, None);
        for ev in [
            engine_status("agent", "Share the note".into()),
            approval("q1"),
            json!({ "t": "needs_you", "id": "q2", "kind": "question", "text": "Which?" }),
        ] {
            let mut shown = ev.clone();
            shown["owner"] = agent.clone();
            assert_eq!(live.remote.for_windows(ev), shown);
        }
        for other in ["activity", "picture", "result"] {
            let ev = json!({ "t": other });
            assert_eq!(live.remote.for_windows(ev.clone()), ev);
        }
        live.desktop(json!({ "t": "stop_agent" })).unwrap_err();
        assert_eq!(live.remote.for_windows(ready.clone()), ready);

        live.remote
            .lock(&live.engine())
            .local_goal("typed here")
            .unwrap();
        let here = live.remote.for_windows(approval("q1"));
        assert_eq!(here["owner"], json!({ "kind": "desktop" }));
        assert_eq!(live.remote.for_windows(ready.clone()), ready);
    }

    #[test]
    fn a_device_without_a_name_is_still_another_device() {
        let live = Live::new();
        live.remote.switched(&live.engine(), true);
        live.remote.named(AGENT, None);
        // The name in this line is not used.
        live.open("a", AGENT, "agent");
        live.goal("a", "goal-0001", "x");
        let owner = json!({ "kind": "device", "name": "Another device" });
        let asked = live.remote.for_windows(approval("q1"));
        assert_eq!(asked["owner"], owner);
    }

    #[test]
    fn the_computer_stays_awake_only_for_a_goal_of_another_device() {
        let live = Live::new();
        let engine = live.engine();
        live.remote.switched(&engine, true);
        live.open("a", AGENT, "agent");
        assert_eq!(left(&live), [], "a connection is no reason");

        live.goal("a", "goal-0001", "x");
        live.remote.lock(&engine).take_to_engine(&Goal {
            id: "goal-0001".into(),
            text: "x".into(),
            owner: Owner::Device(AGENT.into()),
        });
        assert_eq!(left(&live), [Later::Awake(true), Later::TellAgain]);
        // Nothing changes while it works or waits for a person.
        let working = engine_status("agent", "x".into());
        engine.record(&working);
        live.remote.engine_said(&engine, &working);
        live.remote.engine_said(&engine, &approval("q1"));
        assert_eq!(left(&live), []);
        live.remote
            .engine_said(&engine, &json!({ "t": "result", "ok": true, "text": "" }));
        assert_eq!(left(&live), [Later::Awake(false)]);

        // One that the engine never got: the windows have to hear that it is over.
        live.goal("a", "goal-0002", "x");
        live.remote.switched(&engine, false);
        let once = [Later::Awake(true), Later::TellAgain];
        let over = [Later::Awake(false), Later::TellAgain];
        assert_eq!(left(&live), Vec::from_iter(once.into_iter().chain(over)));

        live.remote.switched(&engine, true);
        live.remote.lock(&engine).local_goal("typed here").unwrap();
        live.remote.engine_said(&engine, &working);
        assert_eq!(left(&live), []);
    }

    #[test]
    fn the_pause_of_an_agent_does_not_keep_the_computer_awake() {
        let live = Live::new();
        let engine = live.engine();
        live.remote.switched(&engine, true);
        live.open("a", AGENT, "agent");
        let mut said = engine_status("agent", "x".into());
        said["paused"] = false.into();
        let status = |paused: bool| {
            let mut said = said.clone();
            said["paused"] = paused.into();
            engine.record(&said);
            live.engine_says(&said);
        };
        status(false);
        live.goal("a", "goal-0001", "x");
        live.remote.lock(&engine).take_to_engine(&Goal {
            id: "goal-0001".into(),
            text: "x".into(),
            owner: Owner::Device(AGENT.into()),
        });
        status(false);
        left(&live);
        let pause = |by| live.remote.lock(&engine).pause = by;

        // The step under way ends before the pause begins.
        pause(Some(PausedBy::Agent));
        assert_eq!(left(&live), []);
        status(true);
        assert_eq!(left(&live), [Later::Awake(false)]);
        // It waits for a person all the same.
        live.engine_says(&approval("q1"));
        assert_eq!(left(&live), [Later::Awake(true)]);
        live.engine_says(&json!({ "t": "closed", "id": "q1", "how": "resolved" }));
        assert_eq!(left(&live), [Later::Awake(false)]);
        status(false);
        assert_eq!(left(&live), [Later::Awake(true)]);
        // A person's.
        pause(Some(PausedBy::Person));
        status(true);
        assert_eq!(left(&live), []);
    }

    #[test]
    fn a_person_who_pauses_as_well_keeps_the_computer_awake() {
        if !has_node() {
            return;
        }
        let live = Live::new();
        live.switch_on();
        live.open("a", AGENT, "agent");
        live.wait("a", json!({ "state": "ready" }));
        live.goal("a", "goal-0001", "ask");
        live.wait("a", json!({ "state": "waiting" }));
        // The question is out of the way, and the step after it waits.
        live.send("a", with_id("pause", "goal-0001"));
        live.wait("a", json!({ "paused": true }));
        // The first question of the stand-in.
        let answer = json!({ "t": "needs_you_answer", "id": "fake-1", "text": "The first" });
        live.desktop(answer).unwrap();
        let awake = || live.remote.seen.lock().unwrap().awake;
        let deadline = Instant::now() + PATIENCE;
        while awake() {
            assert!(Instant::now() < deadline, "its own pause keeps it awake");
            thread::sleep(Duration::from_millis(5));
        }
        // The engine is paused already, so it says nothing new.
        live.desktop(json!({ "t": "pause" })).unwrap();
        assert!(awake());
    }

    #[test]
    fn a_result_has_the_name_of_who_started_that_goal() {
        let live = Live::new();
        live.remote.named(AGENT, Some("Posting agent".into()));
        live.remote.named(PHONE, Some("My phone".into()));
        live.remote.switched(&live.engine(), true);
        live.open("a", AGENT, "agent");
        live.open("p", PHONE, "phone");
        live.goal("a", "goal-0001", "x");
        live.remote.lock(&live.engine()).take_to_engine(&Goal {
            id: "goal-0001".into(),
            text: "x".into(),
            owner: Owner::Device(AGENT.into()),
        });
        let result = json!({ "t": "result", "ok": true, "text": "" });
        let shown = live.remote.with_owner(&result);
        live.engine_says(&result);
        live.goal("p", "goal-0002", "x");
        let owner = json!({ "kind": "device", "name": "Posting agent" });
        assert_eq!(live.remote.for_windows(shown)["owner"], owner);
        // Nothing else gets one, and nobody has it without a goal.
        let activity = json!({ "t": "activity" });
        assert_eq!(live.remote.with_owner(&activity), activity);
        live.remote.switched(&live.engine(), false);
        assert_eq!(live.remote.with_owner(&result), result);
    }

    #[test]
    fn a_goal_refused_because_the_person_did_not_agree_yet_is_told_to_the_main_window() {
        let app = tauri::test::mock_app();
        app.manage(CuRemote::default());
        app.manage(CuEngines::default());
        let app = app.handle();
        let dir = std::env::temp_dir().join(format!("unstuck-consent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = |enabled: bool, version: u64| {
            let mut raw = serde_json::to_value(crate::cu_settings::CuSettings {
                enabled,
                ..Default::default()
            })
            .unwrap();
            raw["consent_version"] = version.into();
            std::fs::write(dir.join("computer-use.json"), raw.to_string()).unwrap();
        };
        let (heard, events) = channel();
        app.listen_any(CU_EVENT_NAME, {
            move |e| drop(heard.send(serde_json::from_str::<Value>(e.payload()).unwrap()))
        });
        let remote = app.state::<CuRemote>();
        remote.named(AGENT, Some("Posting agent".into()));
        for (session, kind) in [("a", "agent"), ("b", "browser")] {
            let open =
                json!({ "t": "cu_open", "sessionId": session, "deviceId": AGENT, "kind": kind });
            remote.sidecar_said(&here(app), &open);
        }
        let ask = |session: &str, m: Value| {
            tell_of_consent(
                app,
                &dir,
                &json!({ "t": "cu_in", "sessionId": session, "m": m }),
            );
            events.try_iter().collect::<Vec<_>>()
        };
        let needed = json!({ "device": "here", "t": "consent_needed", "name": "Posting agent" });
        settings(true, 1);
        assert_eq!(ask("a", goal("goal-0001")), [needed]);
        // Only for a goal, and only of who may give one.
        assert_eq!(ask("a", message("apps", json!({}))), [] as [Value; 0]);
        assert_eq!(ask("b", goal("goal-0001")), [] as [Value; 0]);
        // Switched off by the person, or agreed.
        settings(false, 1);
        assert_eq!(ask("a", goal("goal-0001")), [] as [Value; 0]);
        settings(true, 99);
        assert_eq!(ask("a", goal("goal-0001")), [] as [Value; 0]);
        settings(true, 1);
        remote.switched(&here(app), true);
        assert_eq!(ask("a", goal("goal-0001")), [] as [Value; 0]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_app_tells_the_windows_who_started_a_goal() {
        let app = tauri::test::mock_app();
        app.manage(CuRemote::default());
        app.manage(CuEngines::default());
        let app = app.handle();
        let engine = here(app);
        let (heard, events) = channel();
        app.listen_any(CU_EVENT_NAME, {
            move |e| drop(heard.send(serde_json::from_str::<Value>(e.payload()).unwrap()))
        });
        let next = || {
            events
                .recv_timeout(PATIENCE)
                .expect("the windows heard nothing")
        };
        let changes = {
            let (heard, changes) = channel();
            app.listen_any(DEVICES_CHANGED, move |_| {
                let _ = heard.send(());
            });
            move || changes.try_iter().count()
        };

        switched(app, true);
        let mut ready = engine_status("ready", Value::Null);
        ready["device"] = "linux".into();
        engine.record(&ready);
        tell(app, HERE, "This computer", &ready);
        assert_eq!(next()["owner"], Value::Null);

        let open = json!({ "t": "cu_open", "sessionId": "a", "deviceId": AGENT, "kind": "agent", "name": "x" });
        sidecar_said(app, &open);
        assert_eq!(changes(), 1, "the list shows who is connected");
        assert_eq!(connected(app), BTreeSet::from([AGENT.to_string()]));
        let m = goal("goal-0001");
        sidecar_said(app, &json!({ "t": "cu_in", "sessionId": "a", "m": m }));
        tell_again(app, HERE);
        let shown = next();
        assert_eq!(shown["goal"], "Share the note");
        assert_eq!(shown["owner"]["kind"], "device");
        assert_eq!(shown["device"], HERE);
        assert_eq!(shown["platform"], "linux");
        let (engines, remote) = (app.state::<CuEngines>(), app.state::<CuRemote>());
        assert_eq!(engines.snapshot(&remote), [shown]);

        assert_eq!(changes(), 0);
        sessions_lost(app);
        assert_eq!(changes(), 1);
        assert!(connected(app).is_empty());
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
