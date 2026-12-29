//! Runs the computer-use engine (`plan6 host`) as a second program beside `unstuck-engine`: JSON lines on its standard
//! input and output. It gets its settings from a file named in its arguments and its keys from its environment, so
//! nothing has to be said to start it.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, EventTarget, Manager, Runtime, State};

use crate::adb::without_console;
use crate::cu_copy::{Copies, CopyError};
use crate::cu_devices;
use crate::cu_hidden;
use crate::cu_link::{self, CuRemote};
use crate::cu_permits::{self, Ask, Said};
use crate::cu_settings::{self, restart_in_background, GOAL_UNDER_WAY};
use crate::devices::{now_ms, DevicesState};
use crate::sidecar::{
    encode_json_line, exit_detail, remember_stderr, restart_backoff, JsonLineParser, QUIT_TIMEOUT,
};
use crate::windows::{
    AuxiliaryPromptState, CU_APPROVE_WINDOW_LABEL, CU_NEEDS_YOU_WINDOW_LABEL, MAIN_WINDOW_LABEL,
};

mod files;
pub(crate) use files::Files;
use files::{Folders, Preparing};

/// The device id of this computer. Those of phones are made in `cu_devices.rs`.
pub const HERE: &str = "here";
const NOT_RUNNING: &str = "computer use is not running";
const STARTING_AGAIN: &str = "computer use is starting again; try it once more";

/// Every message from an engine goes to the windows under this name, see `receiver`.
pub const CU_EVENT_NAME: &str = "plan6";

/// The engine ends with this code when its settings are wrong. Starting it again does not help until they change.
const WRONG_SETTINGS: i32 = 2;
/// How often to look whether the program has ended, in case its output stays open.
pub(crate) const POLL: Duration = Duration::from_millis(100);
/// How long to read what is left in the pipes after the program has ended.
pub(crate) const DRAIN: Duration = Duration::from_millis(500);
/// How long to wait for a killed program to be gone.
pub(crate) const KILL_WAIT: Duration = Duration::from_secs(1);
/// Commands waiting for the program to read them; more than this are refused.
const MAX_WAITING_COMMANDS: usize = 256;
/// What people read instead of the name of the engine's file.
const SETTINGS_FILE: &str = "the settings file";
/// Longest piece of a line handled at once.
const MAX_LINE: u64 = 8 * 1024;

/// How to start the engine. Not `Debug`: `env` holds model keys.
#[derive(Clone)]
pub struct CuSpawn {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// Where the engine looks for `adb`, for a phone.
    pub path: Option<OsString>,
    /// Of a phone. Taken out of what the engine says.
    pub serial: Option<String>,
    /// Why the device cannot be used, as far as the app can tell. Asked after the engine said that it cannot.
    pub blocked: fn() -> Vec<&'static str>,
    /// The folder with the engine's log, for the person to look into when `blocked` knows nothing.
    pub log: Option<PathBuf>,
    /// The folder where it puts its questions while they wait. `None` for a program that asks nothing.
    pub runs: Option<PathBuf>,
    /// Where it keeps what it hides: `state_dir` in cu_hidden.rs. Not in `env`, whose values are taken out of errors.
    pub state: PathBuf,
}

impl CuSpawn {
    /// The one place where an engine is started from, so that none uses the folder of its own default.
    pub(crate) fn command(&self) -> Command {
        cu_hidden::prepare(&self.state);
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .env("PLAN6_STATE", &self.state);
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        without_console(&mut command);
        command
    }
}

/// A panic elsewhere must not take the manager down with it.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a window that opens late needs to know.
#[derive(Default)]
pub struct CuReports(Mutex<Kept>, Condvar);

#[derive(Default)]
struct Kept {
    status: Option<Value>,
    question: Option<Value>,
    device_error: Option<Value>,
    settings_error: Option<Value>,
    /// Why the program ended by itself or could not start, until it runs again.
    failure: Option<Value>,
    goal_under_way: bool,
    /// Waits for its files. The engine does not have it yet.
    preparing: Option<Arc<Preparing>>,
    /// The last word about the copies of the shared folder.
    files: Option<Value>,
    /// A goal that the engine had is over, and the shared folder was not copied since.
    copy_due: bool,
    /// The program was started, and has not said yet whether it has reached its device.
    connecting: bool,
    /// A goal was sent and the engine has not said anything about it yet.
    goal_sent: bool,
    /// What was asked for after that goal and can get a `busy` of its own.
    asked_since: u32,
    /// The engine is about to be started again, so it gets no goal.
    restarting: bool,
    /// Models or a key changed during the goal: the engine is started again when it is over.
    restart_due: bool,
    /// The list of permissions, or why there is none to show.
    permits: Option<Value>,
    /// Whether this program knows permissions, once it has said so.
    knows_permits: Option<bool>,
    /// The list was asked for since this program started.
    permits_looked: bool,
    /// Messages about permissions without an answer.
    permits_asked: VecDeque<Ask>,
    /// Agents that this program was told to forget because they were removed.
    forgotten: BTreeSet<String>,
    /// Agents of which this program has just said that nothing is left.
    confirmed: Vec<String>,
}

impl Kept {
    /// The last status, as it is once the program is gone.
    fn go_offline(&mut self) {
        if let Some(status) = &mut self.status {
            status["state"] = json!("offline");
            status["goal"] = Value::Null;
            for flag in ["paused", "watching", "takeover"] {
                status[flag] = json!(false);
            }
        }
    }

    fn engine_has_goal(&self) -> bool {
        self.goal_under_way || self.goal_sent
    }

    fn has_goal(&self) -> bool {
        self.engine_has_goal() || self.preparing.is_some()
    }
}

impl CuReports {
    pub fn record(&self, ev: &Value) {
        let mut kept = lock(&self.0);
        self.1.notify_all();
        match ev["t"].as_str() {
            Some("status") => {
                match ev["state"].as_str() {
                    Some("agent") => kept.goal_under_way = true,
                    // Without a goal it is the person who asked for the device.
                    Some("needs_you") if !ev["goal"].is_null() => kept.goal_under_way = true,
                    // The device was reached, so an earlier error about it is out of date.
                    Some("ready") => {
                        kept.device_error = None;
                        kept.connecting = false;
                    }
                    _ => {}
                }
                kept.status = Some(ev.clone());
                kept.failure = None;
            }
            Some("approve_request" | "needs_you") => kept.question = Some(ev.clone()),
            Some("closed") if kept.question.as_ref().is_some_and(|q| q["id"] == ev["id"]) => {
                kept.question = None;
            }
            Some("result") => {
                kept.copy_due |= kept.engine_has_goal();
                kept.goal_under_way = false;
                kept.goal_sent = false;
            }
            Some("permits") => kept.permits = Some(ev.clone()),
            Some("permits_error")
                if ["list", "show", "ended"]
                    .map(Value::from)
                    .contains(&ev["about"]) =>
            {
                kept.permits = Some(ev.clone());
            }
            Some("error") => match ev["error"].as_str() {
                // The engine does one thing at a time, so this is about the last thing it was asked for.
                Some("busy") if kept.asked_since > 0 => kept.asked_since -= 1,
                // The only answers to a goal that no result follows.
                Some("busy" | "bad_message") => kept.goal_sent = false,
                Some("device") => {
                    kept.device_error = Some(ev.clone());
                    kept.connecting = false;
                }
                Some("settings") => {
                    kept.settings_error = Some(ev.clone());
                    kept.failure = None;
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// In an order in which a window can handle them like new events.
    pub fn list(&self) -> Vec<Value> {
        let kept = lock(&self.0);
        let status = kept
            .status
            .as_ref()
            .map(|ev| kept.with_goal(ev).into_owned());
        [
            &status,
            &kept.question,
            &kept.device_error,
            &kept.settings_error,
            &kept.failure,
            &kept.permits,
            &kept.files,
        ]
        .into_iter()
        .flatten()
        .cloned()
        .collect()
    }

    pub fn goal_under_way(&self) -> bool {
        lock(&self.0).has_goal()
    }

    /// The program is gone, and with it its goal and its question. Returns what the windows have to be told, in the
    /// program's own words, since it can no longer say it.
    fn program_ended(&self) -> Vec<Value> {
        let mut kept = lock(&self.0);
        kept.copy_due |= kept.engine_has_goal();
        kept.goal_under_way = false;
        kept.goal_sent = false;
        let closed = kept
            .question
            .take()
            .map(|q| json!({ "t": "closed", "id": q["id"], "how": "cancelled" }));
        kept.go_offline();
        let known = kept.knows_permits.take() == Some(true);
        let no_list = known.then(|| cu_permits::error("ended", ""));
        if no_list.is_some() {
            kept.permits.clone_from(&no_list);
        }
        kept.permits_looked = false;
        kept.permits_asked.clear();
        kept.forgotten.clear();
        let status = kept.status.clone();
        closed.into_iter().chain(status).chain(no_list).collect()
    }

    /// Before anything else hears of it. What the engine says about permissions must not be taken for an answer about a
    /// goal. `None` when it says no more than that it knows none.
    fn sort_out(&self, mut ev: Value) -> Option<Value> {
        cu_permits::offer_only_what_can_be_undone(&mut ev);
        name_the_nameless(&mut ev);
        say_in_our_words(&mut ev);
        let mut kept = lock(&self.0);
        let mut said = cu_permits::said(&ev, kept.permits_asked.front());
        if said == Said::Unknown && kept.knows_permits == Some(true) {
            said = Said::Other;
        }
        match said {
            Said::Other => return Some(ev),
            Said::Failed(error) if error["about"] == "keep" => return Some(error),
            _ => {}
        }
        let asked = kept.permits_asked.pop_front();
        kept.knows_permits = Some(said != Said::Unknown);
        if let (Said::List, Some(Ask::Forget(from))) = (&said, asked) {
            if !cu_permits::agents(&ev).contains(from.as_str()) {
                kept.confirmed.push(from);
            }
        }
        match said {
            Said::Failed(error) => Some(error),
            Said::Unknown => None,
            _ => Some(ev),
        }
    }

    /// Notes a message about permissions and sends it with `send`, while no other one can come between: the answers come
    /// in the order in which the program got them. Sends nothing when this program does not know such messages.
    fn ask_about_permits(
        &self,
        ask: Ask,
        send: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut kept = lock(&self.0);
        if kept.knows_permits == Some(false) {
            return Ok(());
        }
        send().inspect_err(|_| kept.permits_looked = false)?;
        // Its answer waits for this lock.
        kept.permits_asked.push_back(ask);
        kept.permits_looked = true;
        Ok(())
    }

    /// Those of `gone` that this program was not told to forget yet. Once is enough: it could refuse.
    fn not_forgotten(&self, gone: BTreeSet<String>) -> Vec<String> {
        let mut kept = lock(&self.0);
        let mut told = |from: &String| kept.forgotten.insert(from.clone());
        gone.into_iter().filter(|from| told(from)).collect()
    }

    /// Unlike a `failed` from the program itself, which is about one goal, this is kept for windows that open late.
    fn program_failed(&self, error: &Value) {
        lock(&self.0).failure = Some(error.clone());
    }

    /// The program is meant to be off, so it does not matter any more why it did not run.
    fn stopped(&self) {
        let mut kept = lock(&self.0);
        kept.failure = None;
        kept.restarting = false;
    }

    /// Before it is sent, since the answer can be quick.
    fn goal_sent(&self) -> Result<(), String> {
        let mut kept = lock(&self.0);
        if kept.restarting {
            return Err(STARTING_AGAIN.into());
        }
        if kept.preparing.is_some() {
            return Err(GOAL_UNDER_WAY.into());
        }
        kept.goal_sent = true;
        kept.asked_since = 0;
        Ok(())
    }

    fn goal_not_sent(&self) {
        lock(&self.0).goal_sent = false;
    }

    /// Something other than a goal that can get a `busy`. Before it is sent, as with a goal.
    fn asked(&self) {
        lock(&self.0).asked_since += 1;
    }

    fn begin_restart(&self) -> bool {
        let mut kept = lock(&self.0);
        kept.restarting = !kept.has_goal();
        kept.restarting
    }

    /// `begin_restart`, or a restart after the goal that is under way. True when it is that.
    fn restart_later(&self) -> bool {
        let mut kept = lock(&self.0);
        kept.restart_due = kept.has_goal();
        kept.restarting = !kept.restart_due;
        kept.restart_due
    }

    /// True once, when a restart waited for a goal that is over now.
    fn take_restart(&self) -> bool {
        let mut kept = lock(&self.0);
        !kept.has_goal() && std::mem::take(&mut kept.restart_due)
    }

    fn go_on(&self) {
        lock(&self.0).restarting = false;
    }

    /// For a new start of the program. A goal that waits for that goes on waiting. The windows of a phone
    /// may have seen it in the last status, so that is kept without it: the goal can end before the program says a new one,
    /// or have ended just now, and then they are told this one.
    fn clear(&self, is_phone: bool) {
        let mut kept = lock(&self.0);
        kept.go_offline();
        *kept = Kept {
            status: kept.status.take().filter(|_| is_phone),
            preparing: kept.preparing.take(),
            files: kept.files.take(),
            connecting: true,
            ..Kept::default()
        };
    }
}

struct Program {
    child: Child,
    input: SyncSender<String>,
}

/// One call of `start`: the program, and the thread that reads it and starts it again.
#[derive(Default)]
struct Run {
    program: Mutex<Option<Program>>,
    progress: Mutex<Progress>,
    changed: Condvar,
}

#[derive(Default)]
struct Progress {
    stopping: bool,
    finished: bool,
}

impl Run {
    fn is_running(&self) -> bool {
        lock(&self.program).is_some()
    }

    /// Never blocks, also when the program no longer reads its input.
    fn send(&self, cmd: &Value) -> Result<(), String> {
        let line = encode_json_line(cmd)?;
        lock(&self.program)
            .as_ref()
            .ok_or(NOT_RUNNING)?
            .input
            .try_send(line)
            .map_err(|_| "computer use does not respond".to_string())
    }

    fn stopping(&self) -> bool {
        lock(&self.progress).stopping
    }

    /// Waits until `done` or `timeout`, whichever is first.
    fn wait(&self, timeout: Duration, done: impl Fn(&Progress) -> bool) {
        let progress = lock(&self.progress);
        let _ = self
            .changed
            .wait_timeout_while(progress, timeout, |p| !done(p));
    }

    fn change(&self, change: impl FnOnce(&mut Progress)) {
        change(&mut lock(&self.progress));
        self.changed.notify_all();
    }

    fn quit(&self) {
        let _ = self.send(&json!({ "t": "quit" }));
    }

    fn stop(&self, timeout: Duration) {
        self.change(|p| p.stopping = true);
        self.quit();
        self.wait(timeout, |p| p.finished);
        if let Some(program) = lock(&self.program).as_mut() {
            let _ = program.child.kill();
        }
        self.wait(KILL_WAIT, |p| p.finished);
    }
}

#[derive(Default)]
pub struct ComputerUseManager {
    reports: Arc<CuReports>,
    run: Mutex<Option<Arc<Run>>>,
    /// Held by `start` and `stop`, so that only one of them is at work.
    changing: Mutex<()>,
    /// Those of a phone.
    folders: Mutex<Option<Arc<Folders>>>,
}

impl ComputerUseManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts the engine, and starts it again when it ends by itself, except for wrong settings. An engine from an
    /// earlier call is stopped first, which can block for some seconds. The caller gives the pause before each restart
    /// and the receiver of the events.
    #[cfg(test)]
    fn start_with(
        &self,
        spawn: CuSpawn,
        pause: impl Fn(u32) -> Duration + Send + 'static,
        emit: impl Fn(&Value) + Send + 'static,
    ) {
        let _ = self.start_if(|| true, spawn, pause, emit);
    }

    /// `may_start` is asked once nothing else can start or stop the engine any more. Returns what it said.
    fn start_if(
        &self,
        may_start: impl Fn() -> bool,
        spawn: CuSpawn,
        pause: impl Fn(u32) -> Duration + Send + 'static,
        emit: impl Fn(&Value) + Send + 'static,
    ) -> bool {
        let _changing = lock(&self.changing);
        if !may_start() {
            return false;
        }
        self.stop_run(QUIT_TIMEOUT);
        self.reports.clear(self.folders().is_some());
        let run = Arc::new(Run::default());
        *lock(&self.run) = Some(Arc::clone(&run));
        let reports = Arc::clone(&self.reports);
        let emit = self.with_copies(Arc::clone(&run), emit);
        thread::spawn(move || {
            keep_running(&run, &reports, &spawn, pause, emit);
            run.change(|p| p.finished = true);
        });
        true
    }

    /// Asks the engine to quit, waits up to `timeout`, then kills it. It is not started again, also not for a goal that
    /// waits. A copy ends too. Blocks.
    pub fn stop(&self, timeout: Duration) {
        self.stop_waiting();
        let _changing = lock(&self.changing);
        self.stop_run(timeout);
        // One that came just before the engine was gone.
        self.stop_waiting();
        self.stop_copy();
    }

    fn stop_run(&self, timeout: Duration) {
        let run = lock(&self.run).clone();
        if let Some(run) = run {
            run.stop(timeout);
            self.reports.stopped();
            *lock(&self.run) = None;
        }
    }

    pub fn send(&self, cmd: Value) -> Result<(), String> {
        let run = lock(&self.run).clone();
        let run = run.ok_or(NOT_RUNNING)?;
        match cmd["t"].as_str() {
            Some("goal") => {
                self.reports.goal_sent()?;
                run.send(&cmd).inspect_err(|_| self.reports.goal_not_sent())
            }
            Some("apps" | "takeover") => {
                self.reports.asked();
                run.send(&cmd)
            }
            _ => {
                let Some(ask) = Ask::of(&cmd) else {
                    return run.send(&cmd);
                };
                self.reports.ask_about_permits(ask, || run.send(&cmd))
            }
        }
    }

    pub fn snapshot(&self) -> Vec<Value> {
        self.reports.list()
    }

    /// After everything the engine says: asks for the list of permissions when it starts and when one was given or used,
    /// and has those forgotten that are for agents that `is_gone`, and at the start those of the agents in `left`, which
    /// were removed before. Returns the agents that are forgotten now.
    pub(crate) fn follow_permits(
        &self,
        ev: &Value,
        is_gone: impl Fn(&str) -> bool,
        left: impl FnOnce() -> Vec<String>,
    ) -> Vec<String> {
        let first = ev["t"] == "status" && !lock(&self.reports.0).permits_looked;
        if first || cu_permits::may_have_changed(ev) {
            let _ = self.send(json!({ "t": "permits" }));
        }
        let gone = cu_permits::agents(ev).into_iter().filter(|f| is_gone(f));
        let mut gone: BTreeSet<String> = gone.map(String::from).collect();
        if first {
            gone.extend(left());
        }
        for from in self.reports.not_forgotten(gone) {
            let _ = self.send(json!({ "t": "permits_forget", "from": from }));
        }
        std::mem::take(&mut lock(&self.reports.0).confirmed)
    }

    /// False while a goal is under way. Otherwise no goal is taken any more until the engine is started again, stopped,
    /// or told to `go_on`.
    pub fn begin_restart(&self) -> bool {
        self.reports.begin_restart()
    }

    /// Like `begin_restart`. With a goal under way it is true, and `take_restart` says when that goal is over.
    pub fn restart_later(&self) -> bool {
        self.reports.restart_later()
    }

    pub fn take_restart(&self) -> bool {
        self.reports.take_restart()
    }

    pub fn go_on(&self) {
        self.reports.go_on();
    }

    pub fn goal_under_way(&self) -> bool {
        self.reports.goal_under_way()
    }

    pub fn is_running(&self) -> bool {
        lock(&self.run).as_ref().is_some_and(|r| r.is_running())
    }

    /// As if the engine had said it.
    #[cfg(test)]
    pub(crate) fn record(&self, ev: &Value) {
        self.reports.record(ev);
    }
}

/// The engines of all devices, each under the id of its device.
#[derive(Default)]
pub struct CuEngines {
    engines: Mutex<BTreeMap<String, Arc<ComputerUseManager>>>,
    copies: Arc<Copies>,
    /// The app is about to end: nothing is started any more.
    closing: AtomicBool,
}

impl CuEngines {
    fn get(&self, device: &str) -> Option<Arc<ComputerUseManager>> {
        lock(&self.engines).get(device).cloned()
    }

    fn all(&self) -> Vec<(String, Arc<ComputerUseManager>)> {
        lock(&self.engines)
            .iter()
            .map(|(device, engine)| (device.clone(), Arc::clone(engine)))
            .collect()
    }

    /// The engine of a device, which may not have been started yet.
    pub fn engine(&self, device: &str) -> Arc<ComputerUseManager> {
        Arc::clone(lock(&self.engines).entry(device.into()).or_default())
    }

    /// `name` is what the question windows call the device.
    pub fn start<R: Runtime>(&self, app: &AppHandle<R>, device: &str, name: &str, spawn: CuSpawn) {
        self.start_wanted(app, device, name, spawn, || true);
    }

    /// `start`, unless `wanted` is false once nothing else can start or stop that engine any more. Whether it was
    /// started.
    pub(crate) fn start_wanted<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        device: &str,
        name: &str,
        spawn: CuSpawn,
        wanted: impl Fn() -> bool,
    ) -> bool {
        if device != HERE {
            self.with_files(device, cu_devices::files_of(app, device, name));
        }
        let (app, device_id, name) = (app.clone(), device.to_string(), name.to_string());
        self.start_if(wanted, device, spawn, restart_backoff, move |ev| {
            let engine = app.state::<CuEngines>().engine(&device_id);
            for from in cu_permits::agents(ev) {
                app.state::<CuRemote>().know(&app, from);
            }
            // Before the windows: they may answer a question as soon as they have it.
            if device_id == HERE {
                let remote = app.state::<CuRemote>();
                let shown = remote.with_owner(ev);
                remote.engine_said(&engine, ev);
                tell(&app, &device_id, &name, &shown);
            } else {
                tell(&app, &device_id, &name, ev);
            }
            let devices = app.state::<DevicesState>();
            let all = || cu_devices::all_ids(&cu_settings::data_dir(&app).ok()?);
            let is_gone = |from: &str| devices.is_forgotten(from);
            let left = || devices.to_forget(&device_id, all().as_deref());
            for from in engine.follow_permits(ev, is_gone, left) {
                devices.forgot(&from, &device_id, all().as_deref());
            }
            if engine.take_restart() {
                restart_in_background(app.clone(), device_id.clone());
            }
        })
    }

    #[cfg(test)]
    pub(crate) fn start_with(
        &self,
        device: &str,
        spawn: CuSpawn,
        pause: impl Fn(u32) -> Duration + Send + 'static,
        emit: impl Fn(&Value) + Send + 'static,
    ) {
        self.start_if(|| true, device, spawn, pause, emit);
    }

    fn start_if(
        &self,
        wanted: impl Fn() -> bool,
        device: &str,
        spawn: CuSpawn,
        pause: impl Fn(u32) -> Duration + Send + 'static,
        emit: impl Fn(&Value) + Send + 'static,
    ) -> bool {
        let may_start = || !self.closing.load(SeqCst) && wanted();
        self.engine(device).start_if(may_start, spawn, pause, emit)
    }

    /// For a phone, before its engine is started: its goals wait for the copy of its shared folder.
    pub(crate) fn with_files(&self, device: &str, files: Arc<dyn Files>) {
        let folders = Folders::new(device, files, Arc::clone(&self.copies));
        *lock(&self.engine(device).folders) = Some(Arc::new(folders));
    }

    /// Says why an engine could not even be started, when nobody waits for the answer.
    pub fn not_started<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        device: &str,
        name: &str,
        detail: &str,
    ) {
        let error = json!({ "t": "error", "error": "failed", "detail": detail });
        self.engine(device).reports.program_failed(&error);
        tell(app, device, name, &error);
    }

    /// Never blocks. A goal of a phone waits for its files, and counts as under way from now on.
    pub fn send(&self, device: &str, cmd: Value) -> Result<(), String> {
        self.get(device).ok_or(NOT_RUNNING)?.send_with_files(cmd)
    }

    /// Copies the shared folder of a phone in the background. The windows are told how that goes.
    pub fn copy_now(&self, device: &str) -> Result<(), CopyError> {
        let none = || CopyError::Failed(NOT_RUNNING.into());
        self.get(device).ok_or_else(none)?.copy_now()
    }

    /// What each engine said last, as its events were sent.
    pub(crate) fn snapshot(&self, remote: &CuRemote) -> Vec<Value> {
        self.all()
            .iter()
            .flat_map(|(device, engine)| {
                let said = engine.snapshot();
                said.into_iter().map(|ev| for_windows(remote, device, &ev))
            })
            .collect()
    }

    /// The open question of that device.
    fn question(&self, device: &str) -> Option<Value> {
        lock(&self.get(device)?.reports.0).question.clone()
    }

    /// The person removed this agent, and with it goes all that was allowed to it. An engine that does not run, or could
    /// not do it, does that when it starts: see `DeviceStore::to_forget`.
    pub fn forget_agent(&self, id: &str) {
        for (_, engine) in self.all() {
            let _ = engine.send(json!({ "t": "permits_forget", "from": id }));
        }
    }

    pub fn goal_under_way(&self) -> bool {
        self.all().iter().any(|(_, e)| e.goal_under_way())
    }

    pub fn phone_at_work(&self) -> bool {
        self.all()
            .iter()
            .any(|(device, e)| device != HERE && e.goal_under_way())
    }

    /// Stops the engine of a device that is not there any more. Blocks.
    pub fn remove(&self, device: &str) {
        if let Some(engine) = self.get(device) {
            engine.stop(QUIT_TIMEOUT);
        }
        lock(&self.engines).remove(device);
    }

    /// For the end of the app: stops all engines at the same time, and starts none until `reopen`. Blocks.
    pub fn stop_all(&self, timeout: Duration) {
        self.closing.store(true, SeqCst);
        self.copies.close(true);
        let engines = self.all();
        thread::scope(|scope| {
            for (_, engine) in &engines {
                scope.spawn(|| engine.stop(timeout));
            }
        });
    }

    pub fn reopen(&self) {
        self.copies.close(false);
        self.closing.store(false, SeqCst);
    }
}

/// For the end of the app. Other devices are told first, and can start nothing more. Blocks.
pub fn stop_all<R: Runtime>(app: &AppHandle<R>, timeout: Duration) {
    cu_link::switched(app, false);
    app.state::<CuEngines>().stop_all(timeout);
}

/// Passes on what an engine says, as `{ device, …event }`.
pub(crate) fn tell<R: Runtime>(app: &AppHandle<R>, device: &str, name: &str, ev: &Value) {
    let remote = app.state::<CuRemote>();
    let _telling = remote.telling();
    let engine = app.state::<CuEngines>().engine(device);
    let ev = for_windows(&remote, device, &engine.with_goal(ev));
    if let Some(prompts) = app.try_state::<AuxiliaryPromptState>() {
        keep_prompt(&prompts, name, &ev, engine.goal_under_way());
    }
    let _ = app.emit_to(receiver(&ev), CU_EVENT_NAME, ev);
}

/// Says the last status of a device once more, since what is added to it for the windows has changed.
pub fn tell_again<R: Runtime>(app: &AppHandle<R>, device: &str) {
    let remote = app.state::<CuRemote>();
    let _telling = remote.telling();
    let kept = app.state::<CuEngines>().engine(device).snapshot();
    if let Some(status) = kept.iter().find(|ev| ev["t"] == "status") {
        let _ = app.emit(CU_EVENT_NAME, for_windows(&remote, device, status));
    }
}

fn for_windows(remote: &CuRemote, device: &str, ev: &Value) -> Value {
    let ev = of_device(device, ev);
    if device == HERE || ev["t"] == "permits" {
        remote.for_windows(ev)
    } else {
        ev
    }
}

/// A `status` has a `device` of its own, such as `android`. That goes on as `platform`.
fn of_device(device: &str, ev: &Value) -> Value {
    let mut ev = ev.clone();
    if let Some(fields) = ev.as_object_mut() {
        if let Some(platform) = fields.insert("device".into(), device.into()) {
            fields.insert("platform".into(), platform);
        }
    }
    ev
}

/// What an app without a name is called. The engine gives the app that started it none, so it is mostly this one.
const NAMELESS: &str = "an app without a name";

/// The engine leaves a gap in its words where such an app is meant.
fn name_the_nameless(ev: &mut Value) {
    if let Some(details) = ev["details"].as_str() {
        // Its second line. What follows can come from the screen.
        if let Some((what, rest)) = details.split_once("\nin ") {
            let is_nameless = rest.is_empty() || rest.starts_with(['\n', ',']);
            if is_nameless && !what.contains('\n') {
                ev["details"] = format!("{what}\nin {NAMELESS}{rest}").into();
            }
        }
    }
    if let Some(text) = ev["text"].as_str() {
        let gaps = [
            (" is on screen", "An app without a name is on screen"),
            (
                "Planning again:  is on screen",
                "Planning again: An app without a name is on screen",
            ),
            (
                "Not done:  is on screen",
                "Not done: An app without a name is on screen",
            ),
            (
                "the answer came from another window, so  was",
                "the answer came from another window, so an app without a name was",
            ),
            (
                "Did: brought  to the front",
                "Did: brought an app without a name to the front",
            ),
        ];
        let gap = gaps
            .iter()
            .find_map(|(gap, whole)| Some((text.strip_prefix(gap)?, whole)));
        if let Some((rest, whole)) = gap {
            ev["text"] = format!("{whole}{rest}").into();
        }
    }
    if let Some(apps) = ev.get_mut("apps").and_then(Value::as_array_mut) {
        apps.retain(|app| app["name"] != "");
    }
}

/// Why the engine calls the person when the text that it hides could be a security check or a password.
const UNSEEN: &str =
    "something on this screen needs you, and its text is hidden here; look at the screen itself";
pub const HIDDEN_NEED: &str =
    "something on this screen needs you, and its text is hidden from the agent: look at the real screen";

/// Why the agent plans again, without the orders for the agent that follow it, which name its steps. `None` when it has no such order
/// that is known here. The beginning stays: what other devices see goes by it.
fn reason(text: &str) -> Option<String> {
    if let Some((why, _)) = text.split_once(". Do not write again.") {
        let why = why.replacen(": Nobody wrote within", ": No new message came within", 1);
        return Some(format!("{why}."));
    }
    for order in [
        " Open that chat, then `await`",
        " If this waits for a message, use `await` instead",
    ] {
        if let Some((why, _)) = text.split_once(order) {
            return Some(why.into());
        }
    }
    let (why, _) = text.split_once(": it is the last part of what was read")?;
    Some(format!("{}.", why.trim_end_matches(" on this screen")))
}

/// A setting has another name in the app, and what the engine asks about texts that it hides by a guess says too little.
/// Everything else stays as it is.
fn say_in_our_words(ev: &mut Value) {
    let kind = ev["t"].as_str();
    if !matches!(kind, Some("activity" | "result" | "needs_you")) {
        return;
    }
    let text = ev["text"].as_str().unwrap_or_default();
    let ours = match text {
        // Only as it says this itself: a text from the screen comes in quotes.
        _ if text.ends_with(UNSEEN) => text.replacen(UNSEEN, HIDDEN_NEED, 1),
        _ if kind == Some("needs_you") => return,
        "Asks you: stop hiding these texts" => {
            "Asks you: may the agent see texts that are hidden now?".into()
        }
        "You allowed: stop hiding these texts" => {
            "You allowed: the agent sees texts that were hidden".into()
        }
        _ if text.starts_with("Planning again: ") => match reason(text) {
            Some(ours) => ours,
            None => return,
        },
        _ => {
            let Some(limit) = text.strip_suffix("; `max_steps` in the settings allows more") else {
                return;
            };
            format!("{limit}; to allow more, change \"Most steps for each goal\" in the settings of this device")
        }
    };
    ev["text"] = ours.into();
}

/// The live picture, where its text boxes are, and names of files are for the main window only. This holds because each
/// page listens under its own label (`listenAs` in window.ts): a listener without one gets everything.
fn receiver(ev: &Value) -> EventTarget {
    match ev["t"].as_str() {
        Some("picture" | "fields" | "focus" | "files") => EventTarget::labeled(MAIN_WINDOW_LABEL),
        _ => EventTarget::any(),
    }
}

/// Keeps the open question for the window that shows it, so that its content comes from the engine and not from
/// another window. Without a goal it is no question of the agent: the person took over the device.
fn keep_prompt(prompts: &AuxiliaryPromptState, name: &str, ev: &Value, for_goal: bool) {
    let label = match ev["t"].as_str() {
        Some("approve_request") => CU_APPROVE_WINDOW_LABEL,
        // The page of the device answers it.
        Some("needs_you") if !for_goal => return,
        Some("needs_you") => CU_NEEDS_YOU_WINDOW_LABEL,
        Some("closed") => return prompts.over(&ev["device"], &ev["id"]),
        _ => return,
    };
    let mut question = ev.clone();
    question["deviceName"] = name.into();
    // It may have to wait, and its time runs all the same.
    question["askedAt"] = now_ms().into();
    prompts.ask(label, question);
}

/// Which messages each window may send to the engine. `quit` never comes from a window: Rust owns the engine's
/// lifecycle.
pub fn cu_allowed_for_window(label: &str, t: &str) -> bool {
    match label {
        MAIN_WINDOW_LABEL => matches!(
            t,
            "goal"
                | "stop_agent"
                | "stop_copy"
                | "pause"
                | "resume"
                | "apps"
                | "permits"
                | "permit_remove"
                | "watch"
                | "drawn"
                | "takeover"
                | "needs_you_answer"
                | "mouse"
                | "wheel"
                | "key"
                | "text"
        ),
        CU_APPROVE_WINDOW_LABEL => t == "approve",
        CU_NEEDS_YOU_WINDOW_LABEL => t == "needs_you_answer",
        _ => false,
    }
}

fn check_command(label: &str, device: &str, cmd: &Value) -> Result<(), String> {
    let t = cmd["t"].as_str().ok_or("missing message type")?;
    if !cu_allowed_for_window(label, t) {
        return Err(format!("message '{t}' is not allowed from this window"));
    }
    // This computer is taken over by using it. Its picture contains this app.
    let on_a_phone = matches!(t, "takeover" | "mouse" | "wheel" | "key" | "text")
        || (t == "needs_you_answer" && label == MAIN_WINDOW_LABEL);
    if on_a_phone {
        if device == HERE {
            return Err("only a phone can be taken over".to_string());
        }
        // Says nothing about what was in it: that can be a password.
        if !is_input_form(t, cmd) {
            return Err(format!("this '{t}' has a wrong form"));
        }
    }
    if t == "approve" && !cu_permits::is_decision(cmd) {
        return Err(
            "decision must be 'once', 'deny', or 'always' with a number of times a day".to_string(),
        );
    }
    if t == "permit_remove" && !cmd["id"].is_u64() {
        return Err("id must be a whole number".to_string());
    }
    // Only the app says whose goal it is, when it is an agent's.
    if t == "goal" && cmd.get("from").is_some() {
        return Err("this goal has a field that is not allowed".to_string());
    }
    if t == "watch" && !cmd["on"].is_boolean() {
        return Err("on must be true or false".to_string());
    }
    if t == "drawn" && !cmd["n"].is_u64() {
        return Err("n must be a whole number".to_string());
    }
    Ok(())
}

/// Longest text in one message. The page sends a longer one in parts.
const MAX_TEXT: usize = 4000;
/// Longer than any name of a key.
const MAX_KEY: usize = 32;
/// Alt, Ctrl, Cmd or the Windows key, and Shift together.
const ALL_MODIFIERS: u64 = 15;

fn is_input_form(t: &str, cmd: &Value) -> bool {
    let numbers = |names: &[&str]| {
        names
            .iter()
            .all(|n| cmd[n].as_f64().is_some_and(f64::is_finite))
    };
    let one_of =
        |name: &str, known: &[&str]| cmd[name].as_str().is_some_and(|v| known.contains(&v));
    let fits = |v: &Value, max: usize| v.as_str().is_some_and(|s| s.chars().count() <= max);
    match t {
        "mouse" => {
            one_of("action", &["down", "up", "move"])
                && one_of("button", &["left", "right", "middle", "none"])
                && numbers(&["x", "y"])
        }
        "wheel" => numbers(&["x", "y", "dx", "dy"]),
        "key" => {
            one_of("action", &["down", "up"])
                && cmd["key"] != ""
                && fits(&cmd["key"], MAX_KEY)
                && cmd.get("text").is_none_or(|text| fits(text, MAX_TEXT))
                && cmd["modifiers"]
                    .as_u64()
                    .is_some_and(|m| m <= ALL_MODIFIERS)
        }
        "text" => fits(&cmd["text"], MAX_TEXT),
        "needs_you_answer" => {
            one_of("outcome", &["done", "cant_solve"]) && cmd.get("text").is_none()
        }
        _ => true,
    }
}

/// An answer has to be for the question that its window shows, on the device that asked it. The main window shows only
/// a takeover, which is in `asked`: the open question of the device.
fn check_answer(
    prompts: &AuxiliaryPromptState,
    label: &str,
    device: &str,
    cmd: &Value,
    asked: Option<Value>,
) -> Result<(), String> {
    if !matches!(cmd["t"].as_str(), Some("approve" | "needs_you_answer")) {
        return Ok(());
    }
    let shown = if label == MAIN_WINDOW_LABEL {
        asked.filter(|q| q["kind"] == "takeover")
    } else {
        prompts.get(label).filter(|q| q["device"] == device)
    };
    match shown.filter(|q| q["id"] == cmd["id"]) {
        None => Err("that question is no longer open".into()),
        Some(q) if cmd["decision"] == "always" && !cu_permits::is_offered(&q) => {
            Err("this can only be allowed once".into())
        }
        Some(_) => Ok(()),
    }
}

/// For the main window and the two question windows; `cu_allowed_for_window` says what each may send.
#[tauri::command]
pub fn cu_send<R: Runtime>(
    window: tauri::Window<R>,
    engines: State<'_, CuEngines>,
    prompts: State<'_, AuxiliaryPromptState>,
    remote: State<'_, CuRemote>,
    device: String,
    cmd: Value,
) -> Result<(), String> {
    check_command(window.label(), &device, &cmd)?;
    let asked = engines.question(&device);
    check_answer(&prompts, window.label(), &device, &cmd, asked)?;
    cu_devices::may_send(&cu_settings::data_dir(window.app_handle())?, &device, &cmd)?;
    if device == HERE {
        return remote.from_desktop(&engines.engine(HERE), cmd);
    }
    engines.send(&device, cmd)
}

/// What the engines said last, for a page that started listening after it was sent. For the main window only.
#[tauri::command]
pub fn cu_snapshot(engines: State<'_, CuEngines>, remote: State<'_, CuRemote>) -> Vec<Value> {
    engines.snapshot(&remote)
}

fn keep_running(
    run: &Run,
    reports: &CuReports,
    spawn: &CuSpawn,
    pause: impl Fn(u32) -> Duration,
    emit: impl Fn(&Value),
) {
    let report = |ev: &Value| {
        let ev = with_reason(without_serial(ev, spawn).into_owned(), spawn);
        let Some(ev) = reports.sort_out(ev) else {
            return;
        };
        reports.record(&ev);
        emit(&ev);
    };
    let failed = |what: &str, detail: &str| {
        let detail = without_keys(detail, &spawn.env);
        let detail = hide_serial(&detail, spawn);
        eprintln!("unstuck-desktop: computer use {what}: {detail}");
        let error = json!({ "t": "error", "error": "failed", "detail": detail });
        reports.program_failed(&error);
        emit(&error);
    };
    let mut attempt: u32 = 0;
    while !run.stopping() {
        match start_program(run, spawn) {
            Err(_) if run.stopping() => return,
            Err(e) => failed("could not start", &e.to_string()),
            Ok(output) => {
                // `stop` may have come before there was a program to say it to.
                if run.stopping() {
                    run.quit();
                }
                let mut last_stderr = String::new();
                let exit =
                    read_until_exit(run, spawn, &output, &mut last_stderr, &mut attempt, &report);
                *lock(&run.program) = None;
                reports.program_ended().iter().for_each(&emit);
                if run.stopping() {
                    return;
                }
                let code = exit.and_then(|e| e.code());
                if code == Some(WRONG_SETTINGS) {
                    let error = json!({ "t": "error", "error": "settings", "detail": last_stderr });
                    report(&error);
                    return;
                }
                let detail = exit_detail(code, exit.and_then(signal), &last_stderr);
                failed("ended", &detail);
            }
        }
        run.wait(pause(attempt), |p| p.stopping);
        attempt = attempt.saturating_add(1);
    }
}

/// The engine says of an error of the device only that there was one. This goes to the windows of this computer.
fn with_reason(mut ev: Value, spawn: &CuSpawn) -> Value {
    let is_error = ev["t"] == "error" && ev["error"] == "device";
    if let Some(says) = tells_of_hidden(&ev) {
        ev["hidden"] = cu_hidden::reason(&spawn.state, says);
    } else if is_error {
        let why = (spawn.blocked)();
        if !why.is_empty() {
            ev["why"] = json!(why);
        } else if let Some(log) = &spawn.log {
            ev["log"] = log.to_string_lossy().into();
        }
    }
    ev
}

/// What the engine says when the device can't be used, or a goal ended, because what has to stay hidden can't be read or
/// stored.
fn tells_of_hidden(ev: &Value) -> Option<&str> {
    let says = match () {
        () if ev["t"] == "error" && ev["error"] == "device" => ev["detail"].as_str(),
        () if ev["t"] == "result" && ev["ok"] == false => ev["text"].as_str(),
        () => None,
    };
    says.filter(|says| says.contains(cu_hidden::BROKEN))
}

/// The last words of a program can quote what it was given, such as a header with a key in it.
fn without_keys(detail: &str, env: &[(String, String)]) -> String {
    env.iter()
        .filter(|(_, key)| !key.is_empty())
        .fold(detail.to_string(), |detail, (_, key)| {
            detail.replace(key, "(hidden)")
        })
}

pub(crate) fn hide_serial(text: &str, spawn: &CuSpawn) -> String {
    match &spawn.serial {
        Some(serial) => text.replace(serial, "(hidden)"),
        None => text.into(),
    }
}

/// The engine and adb name the phone when something goes wrong. A question is left as it is: the person has to see all
/// that the agent saw.
fn without_serial<'a>(ev: &'a Value, spawn: &CuSpawn) -> Cow<'a, Value> {
    let field = match ev["t"].as_str() {
        Some("error") => "detail",
        Some("result" | "activity") => "text",
        _ => return Cow::Borrowed(ev),
    };
    match (&spawn.serial, ev[field].as_str()) {
        (Some(serial), Some(text)) if text.contains(serial) => {
            let mut ev = ev.clone();
            ev[field] = hide_serial(text, spawn).into();
            Cow::Owned(ev)
        }
        _ => Cow::Borrowed(ev),
    }
}

enum Output {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
}

/// The engine keeps a question in this file while it waits, with texts that can be private, and takes it away itself. One
/// that was killed could not.
fn delete_old_question(runs: &Path) {
    // Held by an engine that still runs, such as one of an app that has crashed: its question can be open.
    let lock = std::fs::File::open(runs.join("lock"));
    let is_free = match &lock {
        Ok(lock) => lock.try_lock().is_ok(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if !is_free {
        return;
    }
    // It is written under the second name first.
    for name in ["ask.json", "ask.new"] {
        match std::fs::remove_file(runs.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                eprintln!("unstuck-desktop: an old question of computer use was not deleted: {e}");
            }
            _ => {}
        }
    }
    // Windows can take a moment to free the lock of a file that is only closed, and the engine is about to need it.
    if let Ok(lock) = lock {
        let _ = lock.unlock();
    }
}

/// Starts the program and the threads at its pipes, each of which ends with its pipe.
fn start_program(run: &Run, spawn: &CuSpawn) -> std::io::Result<Receiver<Output>> {
    if let Some(runs) = &spawn.runs {
        delete_old_question(runs);
    }
    let mut command = spawn.command();
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    let (output_tx, output) = sync_channel(64);
    let (input, commands) = sync_channel(MAX_WAITING_COMMANDS);
    if let Some(stdin) = child.stdin.take() {
        thread::spawn(move || write_commands(stdin, &commands));
    }
    if let Some(stdout) = child.stdout.take() {
        let output = output_tx.clone();
        thread::spawn(move || read_stdout(stdout, &output));
    }
    if let Some(stderr) = child.stderr.take() {
        thread::spawn(move || read_stderr(stderr, &output_tx));
    }
    *lock(&run.program) = Some(Program { child, input });
    Ok(output)
}

fn write_commands(mut stdin: ChildStdin, commands: &Receiver<String>) {
    while let Ok(line) = commands.recv() {
        if stdin.write_all(line.as_bytes()).is_err() {
            break;
        }
    }
}

fn read_stdout(mut stdout: impl Read, output: &SyncSender<Output>) {
    let mut chunk = vec![0; 64 * 1024];
    while let Ok(n @ 1..) = stdout.read(&mut chunk) {
        if output.send(Output::Stdout(chunk[..n].to_vec())).is_err() {
            break;
        }
    }
}

fn read_stderr(stderr: impl Read, output: &SyncSender<Output>) {
    read_lines(stderr, |line| output.send(Output::Stderr(line)).is_ok());
}

/// Passes on whole lines, so that the last one is not cut where a read happened to end.
pub(crate) fn read_lines(from: impl Read, pass_on: impl Fn(Vec<u8>) -> bool) {
    let mut from = BufReader::new(from);
    loop {
        let mut line = Vec::new();
        match (&mut from).take(MAX_LINE).read_until(b'\n', &mut line) {
            Ok(1..) if pass_on(line) => {}
            _ => break,
        }
    }
}

/// What the engine writes for somebody who looks at it in a terminal, not why it ended.
fn is_for_a_terminal(line: &str) -> bool {
    line.starts_with("Waiting for you, at most ")
        || line.contains("`plan6 owner`")
        || line.starts_with("note: run with `RUST_BACKTRACE=")
}

/// Keeps the last error line for people, who know neither the engine's name nor its files.
fn remember_error(last: &mut String, line: &[u8], spawn: &CuSpawn) {
    let line = String::from_utf8_lossy(line);
    if is_for_a_terminal(line.trim_start()) {
        return;
    }
    let program = spawn.program.to_string_lossy();
    // It begins with its name, or the system with the whole path of it.
    let mut said = line.trim_start();
    for name in [&*program, "plan6"] {
        if let Some(rest) = said.strip_prefix(name).and_then(|r| r.strip_prefix(": ")) {
            said = rest;
            break;
        }
    }
    let mut said = said.to_string();
    if let Some(at) = spawn.args.iter().position(|arg| arg == "--config") {
        if let Some(file) = spawn.args.get(at + 1) {
            said = said.replace(file.as_str(), SETTINGS_FILE);
        }
    }
    for (name, ours) in [
        ("plan6.toml", SETTINGS_FILE),
        ("plan6-desktop", "computer use"),
        ("plan6", "computer use"),
    ] {
        said = said.replace(name, ours);
    }
    remember_stderr(last, said.as_bytes());
}

/// Reports what the program says until it has ended. The end is that of the program, not of its output: a helper that
/// it left behind can keep that open.
fn read_until_exit(
    run: &Run,
    spawn: &CuSpawn,
    output: &Receiver<Output>,
    last_stderr: &mut String,
    attempt: &mut u32,
    report: &impl Fn(&Value),
) -> Option<ExitStatus> {
    let mut parser = JsonLineParser::new();
    let mut handle = |out: Output| match out {
        Output::Stderr(line) => remember_error(last_stderr, &line, spawn),
        Output::Stdout(bytes) => {
            for parsed in parser.push_bytes(&bytes) {
                match parsed {
                    Ok(ev) => {
                        if ev.should_reset_backoff() {
                            *attempt = 0;
                        }
                        report(&ev.0);
                    }
                    Err(warning) => eprintln!("unstuck-desktop: computer use: {warning}"),
                }
            }
        }
    };
    let exit = loop {
        match output.recv_timeout(POLL) {
            Ok(out) => {
                handle(out);
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            // Both pipes are closed; the program itself ends at any moment.
            Err(RecvTimeoutError::Disconnected) => thread::sleep(Duration::from_millis(10)),
        }
        match lock(&run.program).as_mut().map(|p| p.child.try_wait()) {
            Some(Ok(None)) => {}
            Some(Ok(exit)) => break exit,
            Some(Err(_)) | None => break None,
        }
    };
    let deadline = Instant::now() + DRAIN;
    while let Ok(out) = output.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        handle(out);
    }
    if let Some(Ok(ev)) = parser.flush() {
        report(&ev.0);
    }
    exit
}

#[cfg(unix)]
pub(crate) fn signal(exit: ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(&exit)
}

#[cfg(not(unix))]
pub(crate) fn signal(_: ExitStatus) -> Option<i32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::mpsc::{channel, Receiver};

    use crate::test_app::{stand_in, until, TestApp};
    use tauri::Listener;

    const FAKE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake-plan6.mjs");
    /// Longest wait for something that should happen soon; only a failing test takes this long.
    const PATIENCE: Duration = Duration::from_secs(20);

    fn status(state: &str) -> Value {
        json!({ "t": "status", "protocol": 1, "state": state, "device": "linux", "goal": null,
            "paused": false, "watching": false, "takeover": false })
    }

    fn question(id: &str) -> Value {
        json!({ "t": "approve_request", "id": id, "text": "Allow?", "details": "…", "seconds": 600 })
    }

    fn device_error(detail: &str) -> Value {
        json!({ "t": "error", "error": "device", "detail": detail })
    }

    fn failed(detail: &str) -> Value {
        json!({ "t": "error", "error": "failed", "detail": detail })
    }

    #[test]
    fn reports_keep_the_newest_status() {
        let reports = CuReports::default();
        assert!(reports.list().is_empty());
        reports.record(&status("ready"));
        reports.record(&json!({ "t": "activity", "at": 1, "text": "x" }));
        reports.record(&json!({ "t": "from_a_later_version" }));
        reports.record(&json!("no type"));
        reports.record(&status("agent"));
        assert_eq!(reports.list(), vec![status("agent")]);
    }

    #[test]
    fn reports_keep_a_question_until_it_is_closed() {
        let reports = CuReports::default();
        reports.record(&question("1"));
        // The status says nothing about whether a question is open.
        reports.record(&status("ready"));
        reports.record(&json!({ "t": "closed", "id": "other", "how": "answered" }));
        assert_eq!(reports.list(), vec![status("ready"), question("1")]);
        reports.record(&json!({ "t": "closed", "id": "1", "how": "answered" }));
        assert_eq!(reports.list(), vec![status("ready")]);

        let help = json!({ "t": "needs_you", "id": "2", "kind": "question", "text": "Which?", "seconds": 600 });
        reports.record(&help);
        assert_eq!(reports.list(), vec![status("ready"), help]);
    }

    #[test]
    fn reports_keep_only_device_errors() {
        let reports = CuReports::default();
        for other in ["busy", "bad_message", "too_late", "models", "failed"] {
            reports.record(&json!({ "t": "error", "error": other, "detail": "x" }));
        }
        assert!(reports.list().is_empty());
        reports.record(&device_error("first"));
        reports.record(&device_error("second"));
        reports.record(&json!({ "t": "error", "error": "busy", "detail": "x" }));
        reports.record(&status("offline"));
        assert_eq!(
            reports.list(),
            vec![status("offline"), device_error("second")]
        );
        // `ready` means that the device was reached.
        reports.record(&status("ready"));
        assert_eq!(reports.list(), vec![status("ready")]);
    }

    #[test]
    fn a_failure_of_the_program_is_kept_until_it_speaks_again() {
        let reports = CuReports::default();
        reports.record(&status("agent"));
        reports.program_ended();
        reports.program_failed(&failed("first"));
        reports.program_failed(&failed("second"));
        assert_eq!(reports.list(), vec![status("offline"), failed("second")]);
        // Any status comes from a program that has started.
        reports.record(&status("offline"));
        assert_eq!(reports.list(), vec![status("offline")]);

        // It did start, and says what is wrong. A page shows only the last error.
        let settings = json!({ "t": "error", "error": "settings", "detail": "x" });
        reports.program_failed(&failed("third"));
        reports.record(&settings);
        assert_eq!(reports.list(), vec![status("offline"), settings]);
    }

    #[test]
    fn a_takeover_without_a_goal_is_no_goal() {
        let reports = CuReports::default();
        let mut taken = status("needs_you");
        taken["takeover"] = json!(true);
        reports.record(&taken);
        assert!(!reports.goal_under_way());
        assert!(reports.begin_restart());
    }

    #[test]
    fn a_goal_is_under_way_until_its_result() {
        let result = json!({ "t": "result", "ok": true });
        for state in ["agent", "needs_you"] {
            let reports = CuReports::default();
            reports.record(&status("ready"));
            assert!(!reports.goal_under_way());
            let mut working = status(state);
            working["goal"] = json!("Share the note");
            reports.record(&working);
            assert!(reports.goal_under_way(), "{state}");
            reports.record(&status("ready"));
            assert!(reports.goal_under_way(), "{state}, then ready");
            reports.record(&result);
            assert!(!reports.goal_under_way(), "{state}, then result");
        }
    }

    #[test]
    fn every_engine_is_told_where_to_keep_what_it_hides() {
        if !has_node() {
            return;
        }
        let state = crate::test_app::state().join("ünd so");
        let spawn = CuSpawn {
            args: ["-p", "process.env.PLAN6_STATE"].map(String::from).into(),
            env: vec![("PLAN6_STATE".into(), "/other".into())],
            state: state.clone(),
            ..stand_in()
        };
        let said = spawn.command().output().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&said.stdout).trim(),
            state.to_str().unwrap()
        );
    }

    #[test]
    fn the_app_adds_which_file_of_what_is_hidden_is_broken() {
        let state = crate::test_app::state().join("broken");
        std::fs::create_dir_all(&state).unwrap();
        let spawn = CuSpawn {
            blocked: || vec!["wayland"],
            log: Some("/x/runs".into()),
            state: state.clone(),
            ..stand_in()
        };
        let detail = format!("{}, so x: the file key is damaged", cu_hidden::BROKEN);
        let mut error = device_error(&detail);
        let told = with_reason(error.clone(), &spawn);
        error["hidden"] = json!({ "folder": state, "file": state.join("key") });
        assert_eq!(
            told, error,
            "neither what is known of the screen nor the log"
        );
        // A disk that gets full ends a goal with it.
        let mut over =
            json!({ "t": "result", "ok": false, "text": format!("lost the connection: {detail}") });
        let told = with_reason(over.clone(), &spawn);
        over["hidden"] = error["hidden"].clone();
        assert_eq!(told, over);
        let other = json!({ "t": "result", "ok": false, "text": "lost the connection" });
        assert_eq!(with_reason(other.clone(), &spawn), other);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn the_app_adds_why_this_computer_cannot_be_used_or_where_the_log_is() {
        let told = |ev: &Value, blocked: fn() -> Vec<&'static str>, log: Option<&str>| {
            let spawn = CuSpawn {
                blocked,
                log: log.map(PathBuf::from),
                ..stand_in()
            };
            let ev = with_reason(ev.clone(), &spawn);
            (ev["why"].clone(), ev["log"].clone())
        };
        let error = device_error("the device reported an error");
        let nothing = (Value::Null, Value::Null);
        let known: fn() -> _ = || vec!["wayland"];
        assert_eq!(
            told(&error, known, Some("/x/runs")),
            (json!(["wayland"]), Value::Null)
        );
        assert_eq!(
            told(&error, Vec::new, Some("/x/runs")),
            (Value::Null, json!("/x/runs"))
        );
        // A phone.
        assert_eq!(told(&error, Vec::new, None), nothing);
        for other in [failed("x"), status("offline")] {
            assert_eq!(told(&other, known, Some("/x/runs")), nothing);
            assert_eq!(told(&other, Vec::new, Some("/x/runs")), nothing);
        }
    }

    #[test]
    fn a_busy_for_something_else_does_not_end_a_goal_that_was_sent() {
        let error = |what: &str| json!({ "t": "error", "error": what, "detail": "x" });
        let reports = CuReports::default();
        reports.goal_sent().unwrap();
        reports.asked();
        reports.record(&error("busy"));
        assert!(reports.goal_under_way(), "it was for the other one");
        reports.record(&error("busy"));
        assert!(!reports.goal_under_way(), "it was for the goal");

        // What was asked for before the goal was taken, so the goal was not.
        reports.asked();
        reports.goal_sent().unwrap();
        reports.record(&error("busy"));
        assert!(!reports.goal_under_way());

        reports.goal_sent().unwrap();
        reports.record(&error("bad_message"));
        assert!(!reports.goal_under_way());
    }

    #[test]
    fn a_restart_waits_for_the_end_of_the_goal() {
        let reports = CuReports::default();
        assert!(!reports.restart_later());
        assert!(!reports.take_restart());
        reports.go_on();
        for end in ["result", "crash"] {
            reports.goal_sent().unwrap();
            assert!(reports.restart_later());
            assert!(!reports.take_restart());
            reports.record(&status("agent"));
            assert!(!reports.take_restart());
            if end == "result" {
                reports.record(&json!({ "t": "result", "ok": true }));
            } else {
                reports.program_ended();
            }
            assert!(reports.take_restart(), "{end}");
            assert!(!reports.take_restart(), "only once");
        }
    }

    #[test]
    fn nothing_stays_open_when_the_program_has_ended() {
        let reports = CuReports::default();
        assert!(reports.program_ended().is_empty());

        let mut working = status("needs_you");
        working["goal"] = json!("Share the note");
        working["takeover"] = json!(true);
        reports.record(&question("1"));
        reports.record(&working);
        assert_eq!(
            reports.program_ended(),
            vec![
                json!({ "t": "closed", "id": "1", "how": "cancelled" }),
                status("offline")
            ]
        );
        assert_eq!(reports.list(), vec![status("offline")]);
        assert!(!reports.goal_under_way());
    }

    fn live_events() -> [Value; 3] {
        [
            json!({ "t": "picture", "n": 1, "w": 2, "h": 3, "jpeg": "x" }),
            json!({ "t": "fields", "fields": [] }),
            json!({ "t": "focus", "kind": null }),
        ]
    }

    const WINDOWS: [&str; 7] = [
        "main",
        "approve",
        "needs-you",
        "viewer",
        "cu-approve",
        "cu-needs-you",
        "other",
    ];

    #[test]
    fn each_window_may_send_only_its_own_messages() {
        for (t, sender) in [
            ("goal", "main"),
            ("stop_agent", "main"),
            ("stop_copy", "main"),
            ("pause", "main"),
            ("resume", "main"),
            ("apps", "main"),
            ("watch", "main"),
            ("drawn", "main"),
            ("permits", "main"),
            ("permit_remove", "main"),
            ("approve", "cu-approve"),
            ("takeover", "main"),
            ("mouse", "main"),
            ("wheel", "main"),
            ("key", "main"),
            ("text", "main"),
        ] {
            for label in WINDOWS {
                assert_eq!(
                    cu_allowed_for_window(label, t),
                    label == sender,
                    "{t} from {label}"
                );
            }
        }
        for label in WINDOWS {
            assert_eq!(
                cu_allowed_for_window(label, "needs_you_answer"),
                matches!(label, "main" | "cu-needs-you"),
                "{label}"
            );
        }
        for t in ["quit", "permits_forget", "from_a_later_version", ""] {
            for label in WINDOWS {
                assert!(!cu_allowed_for_window(label, t), "{t} from {label}");
            }
        }
    }

    #[test]
    fn a_message_is_checked_before_it_is_sent() {
        for decision in ["once", "deny"] {
            let cmd = json!({ "t": "approve", "id": "1", "decision": decision });
            assert_eq!(check_command("cu-approve", "here", &cmd), Ok(()));
            assert!(check_command("main", "here", &cmd).is_err());
        }
        for decision in [json!("always"), json!("Once"), json!(["once"]), Value::Null] {
            let cmd = json!({ "t": "approve", "id": "1", "decision": decision });
            assert!(check_command("cu-approve", "here", &cmd).is_err(), "{cmd}");
        }
        let always =
            |most: Value| json!({ "t": "approve", "id": "1", "decision": "always", "most": most });
        for most in [1, 20, 200] {
            let cmd = always(json!(most));
            assert_eq!(check_command("cu-approve", "here", &cmd), Ok(()));
            assert!(check_command("main", "here", &cmd).is_err());
        }
        for most in [
            json!(0),
            json!(201),
            json!(1.5),
            json!("20"),
            json!(-1),
            Value::Null,
        ] {
            let cmd = always(most);
            assert!(check_command("cu-approve", "here", &cmd).is_err(), "{cmd}");
        }
        for id in [json!("1"), json!(-1), json!(1.5), Value::Null] {
            let cmd = json!({ "t": "permit_remove", "id": id });
            assert!(check_command("main", "here", &cmd).is_err(), "{cmd}");
        }
        let remove = json!({ "t": "permit_remove", "id": 3 });
        assert_eq!(check_command("main", "here", &remove), Ok(()));
        // Whose goal it is, is not for a window to say.
        let foreign = json!({ "t": "goal", "goal": "x", "from": "abcdefgh" });
        assert!(check_command("main", "here", &foreign).is_err());
        assert!(
            check_command("cu-approve", "here", &json!({ "t": "approve", "id": "1" })).is_err()
        );

        assert_eq!(
            check_command("main", "here", &json!({ "t": "apps" })),
            Ok(())
        );
        assert!(check_command("main", "here", &json!({ "t": "quit" })).is_err());
        for untyped in [json!({}), json!({ "t": 1 }), json!("goal"), Value::Null] {
            assert!(
                check_command("main", "here", &untyped).is_err(),
                "{untyped}"
            );
        }
    }

    #[test]
    fn the_live_picture_is_asked_for_in_the_right_form() {
        for good in [
            json!({ "t": "watch", "on": true }),
            json!({ "t": "watch", "on": false }),
            json!({ "t": "drawn", "n": 0 }),
            json!({ "t": "drawn", "n": 7 }),
        ] {
            assert_eq!(check_command("main", "here", &good), Ok(()), "{good}");
        }
        for bad in [
            json!({ "t": "watch" }),
            json!({ "t": "watch", "on": 1 }),
            json!({ "t": "watch", "on": "true" }),
            json!({ "t": "drawn" }),
            json!({ "t": "drawn", "n": -1 }),
            json!({ "t": "drawn", "n": 1.5 }),
            json!({ "t": "drawn", "n": "1" }),
        ] {
            assert!(check_command("main", "here", &bad).is_err(), "{bad}");
        }
    }

    fn mouse() -> Value {
        json!({ "t": "mouse", "action": "down", "x": 10.5, "y": 0, "button": "left" })
    }

    fn key() -> Value {
        json!({ "t": "key", "action": "down", "key": "é", "text": "é", "modifiers": 8 })
    }

    fn with(mut cmd: Value, field: &str, value: Value) -> Value {
        cmd[field] = value;
        cmd
    }

    #[test]
    fn a_phone_can_be_taken_over_and_this_computer_cannot() {
        for cmd in [
            json!({ "t": "takeover" }),
            json!({ "t": "needs_you_answer", "id": "1", "outcome": "done" }),
            json!({ "t": "needs_you_answer", "id": "1", "outcome": "cant_solve" }),
            mouse(),
            with(mouse(), "action", json!("up")),
            with(mouse(), "action", json!("move")),
            with(mouse(), "button", json!("none")),
            json!({ "t": "wheel", "x": 1, "y": 2.5, "dx": 0, "dy": -120 }),
            key(),
            json!({ "t": "key", "action": "up", "key": "Enter", "modifiers": 0 }),
            json!({ "t": "text", "text": "Selamat pagi" }),
        ] {
            assert_eq!(check_command("main", "phone-1", &cmd), Ok(()), "{cmd}");
            assert!(check_command("main", "here", &cmd).is_err(), "{cmd}");
            assert!(check_command("cu-approve", "phone-1", &cmd).is_err());
        }
    }

    #[test]
    fn input_in_another_form_is_refused_without_repeating_it() {
        let wheel = json!({ "t": "wheel", "x": 1, "y": 2, "dx": 0, "dy": 1 });
        let long = "é".repeat(4001);
        let mut bad = vec![
            with(mouse(), "action", json!("spin")),
            with(mouse(), "button", json!("fourth")),
            with(mouse(), "button", Value::Null),
            with(key(), "action", json!("move")),
            with(key(), "key", json!("")),
            with(key(), "key", json!("secret".repeat(10))),
            with(key(), "key", json!(5)),
            with(key(), "text", json!(5)),
            with(key(), "text", json!(long)),
            with(key(), "modifiers", json!(16)),
            with(key(), "modifiers", json!(-1)),
            with(key(), "modifiers", json!("secret")),
            json!({ "t": "text" }),
            json!({ "t": "text", "text": ["secret"] }),
            json!({ "t": "text", "text": long }),
            json!({ "t": "needs_you_answer", "id": "1", "text": "secret" }),
            json!({ "t": "needs_you_answer", "id": "1", "outcome": "done", "text": "secret" }),
        ];
        for number in ["x", "y", "dx", "dy"] {
            // What JSON makes of NaN and Infinity.
            bad.push(with(wheel.clone(), number, Value::Null));
            bad.push(with(wheel.clone(), number, json!("1")));
        }
        bad.push(with(mouse(), "x", Value::Null));
        bad.push(with(mouse(), "y", json!([1])));
        for cmd in bad {
            let error = check_command("main", "phone-1", &cmd).expect_err(&cmd.to_string());
            assert!(!error.contains("secret") && !error.contains('é'), "{error}");
        }
        let longest = json!({ "t": "text", "text": "é".repeat(4000) });
        assert_eq!(check_command("main", "phone-1", &longest), Ok(()));
    }

    #[test]
    fn the_main_window_answers_only_the_takeover_that_is_open() {
        let prompts = AuxiliaryPromptState::default();
        let done = json!({ "t": "needs_you_answer", "id": "1", "outcome": "done" });
        let asked =
            |id: &str, kind: &str| Some(json!({ "t": "needs_you", "id": id, "kind": kind }));
        let check = |asked| check_answer(&prompts, "main", "phone-1", &done, asked);
        assert_eq!(check(asked("1", "takeover")), Ok(()));
        assert!(check(asked("2", "takeover")).is_err());
        assert!(check(asked("1", "question")).is_err());
        assert!(check(Some(question("1"))).is_err());
        assert!(check(None).is_err());
    }

    #[test]
    fn a_takeover_that_the_person_asked_for_is_no_question_for_a_window() {
        let prompts = AuxiliaryPromptState::default();
        let help = json!({ "t": "needs_you", "id": "1", "kind": "takeover", "text": "x", "device": "phone-1" });
        keep_prompt(&prompts, "Phone", &help, false);
        assert_eq!(prompts.get("cu-needs-you"), None);
        keep_prompt(&prompts, "Phone", &help, true);
        assert!(prompts.get("cu-needs-you").is_some());
    }

    #[test]
    fn a_takeover_ends_with_its_answer_and_leaves_nothing_under_way() {
        if !has_node() {
            return;
        }
        let rig = Rig::start(&[FAKE, "host"]);
        rig.wait_state("ready");
        rig.manager.send(json!({ "t": "takeover" })).unwrap();
        let asked = rig.wait_type("needs_you");
        assert_eq!(rig.wait_state("needs_you")["takeover"], true);
        assert!(!rig.manager.goal_under_way());
        let done = json!({ "t": "needs_you_answer", "id": asked["id"], "outcome": "done" });
        rig.manager.send(done).unwrap();
        assert_eq!(rig.wait_state("ready")["takeover"], false);
        assert!(!rig.manager.goal_under_way());
    }

    #[test]
    fn the_live_picture_goes_to_the_main_window_only() {
        for live in live_events() {
            assert_eq!(receiver(&live), EventTarget::labeled("main"), "{live}");
        }
        // Has names of files.
        let files = json!({ "t": "files", "state": "done" });
        assert_eq!(receiver(&files), EventTarget::labeled("main"));
        for ev in [status("ready"), question("1"), json!("no type")] {
            assert_eq!(receiver(&ev), EventTarget::any(), "{ev}");
        }
    }

    /// The engine has no name for the app that started it, which is this one.
    #[test]
    fn an_app_without_a_name_reads_well() {
        for (field, said, shown) in [
            ("details", "The agent wants to press home\nin \n\nWhy", "The agent wants to press home\nin an app without a name\n\nWhy"),
            ("details", "The agent wants to press home\nin , on the device \"a\"\n", "The agent wants to press home\nin an app without a name, on the device \"a\"\n"),
            ("details", "The agent wants to press home\nin notes\nin \n", "The agent wants to press home\nin notes\nin \n"),
            ("text", "Planning again:  is on screen and is not an allowed app. Open an allowed app first.", "Planning again: An app without a name is on screen and is not an allowed app. Open an allowed app first."),
            ("text", " is on screen, so nothing was listened to.", "An app without a name is on screen, so nothing was listened to."),
            ("text", "Planning again: notes is on screen, so this could not be read: x", "Planning again: notes is on screen, so this could not be read: x"),
            ("text", "the answer came from another window, so  was brought back", "the answer came from another window, so an app without a name was brought back"),
            ("text", "Did: brought  to the front, whose notification says \"x\"", "Did: brought an app without a name to the front, whose notification says \"x\""),
            ("text", "Did: type \"so  was brought back\" into \"To\"", "Did: type \"so  was brought back\" into \"To\""),
        ] {
            let mut ev = json!({ "t": "x", field: said });
            name_the_nameless(&mut ev);
            assert_eq!(ev, json!({ "t": "x", field: shown }));
        }
        let mut ev = json!({ "t": "apps", "apps": [{ "name": "" }, { "name": "notes" }] });
        name_the_nameless(&mut ev);
        assert_eq!(ev["apps"], json!([{ "name": "notes" }]));
        // Everything from the engine goes through it.
        let kept = CuReports::default();
        let ev = kept.sort_out(json!({ "t": "activity", "at": 1, "text": " is on screen" }));
        assert_eq!(ev.unwrap()["text"], "An app without a name is on screen");
    }

    #[test]
    fn what_the_engine_calls_its_settings_and_questions_is_said_in_our_words() {
        let more =
            "to allow more, change \"Most steps for each goal\" in the settings of this device";
        for (t, said, shown) in [
            (
                "activity",
                "Stopped: it took more than 60 steps; `max_steps` in the settings allows more",
                format!("Stopped: it took more than 60 steps; {more}"),
            ),
            (
                "result",
                "it took more than 7 steps; `max_steps` in the settings allows more",
                format!("it took more than 7 steps; {more}"),
            ),
            (
                "activity",
                "Asks you: stop hiding these texts",
                "Asks you: may the agent see texts that are hidden now?".into(),
            ),
            (
                "activity",
                "You allowed: stop hiding these texts",
                "You allowed: the agent sees texts that were hidden".into(),
            ),
            // Orders for the agent, with the names of its steps.
            ("activity", "Planning again: Nobody wrote within 10 minutes. Do not write again. If the goal is to wait longer, `await` again.", "Planning again: No new message came within 10 minutes.".into()),
            ("activity", "Planning again: Dewi did not answer within 10 minutes. Do not write again. If the goal", "Planning again: Dewi did not answer within 10 minutes.".into()),
            ("activity", "Planning again: Something new came on this screen: it is the last part of what was read", "Planning again: Something new came.".into()),
            ("activity", "Planning again: Something new came in the chat with Dewi: it is the last part of what was read", "Planning again: Something new came in the chat with Dewi.".into()),
            ("activity", "Planning again: Nothing at the top of this screen says \"Rudi\". Open that chat, then `await` with the name", "Planning again: Nothing at the top of this screen says \"Rudi\".".into()),
            ("activity", "Planning again: The screen is the same. If this waits for a message, use `await` instead: it waits", "Planning again: The screen is the same.".into()),
            ("activity", "Did: type \"Nobody wrote within 10 minutes. Do not write again.\"", "Did: type \"Nobody wrote within 10 minutes. Do not write again.\"".into()),
            ("activity", "Planning again: Nobody wrote within 1 minute. Do not write again. x", "Planning again: No new message came within 1 minute.".into()),
            ("activity", "Planning again: Dewi did not answer within 1 minute. Do not write again. x", "Planning again: Dewi did not answer within 1 minute.".into()),
            ("activity", "Planning again: Dewi did not answer within 11 minutes. Do not write again. x", "Planning again: Dewi did not answer within 11 minutes.".into()),
            (
                "activity",
                "Needs you: something on this screen needs you, and its text is hidden here; look at the screen itself",
                format!("Needs you: {HIDDEN_NEED}"),
            ),
            (
                "result",
                "the owner did not take over: something on this screen needs you, and its text is hidden here; look at the screen itself",
                format!("the owner did not take over: {HIDDEN_NEED}"),
            ),
            (
                "needs_you",
                "something on this screen needs you, and its text is hidden here; look at the screen itself",
                HIDDEN_NEED.into(),
            ),
            // What comes from the screen or from the person stays as it is.
            (
                "activity",
                "Did: type \"something on this screen needs you, and its text is hidden here; look at the screen itself\"",
                "Did: type \"something on this screen needs you, and its text is hidden here; look at the screen itself\"".into(),
            ),
            (
                "activity",
                "Did: type \"`max_steps` in the settings allows more\"",
                "Did: type \"`max_steps` in the settings allows more\"".into(),
            ),
            (
                "activity",
                "Asks you: tap \"stop hiding these texts\"",
                "Asks you: tap \"stop hiding these texts\"".into(),
            ),
            (
                "result",
                "it took more than 7 steps",
                "it took more than 7 steps".into(),
            ),
            (
                "needs_you",
                "Asks you: stop hiding these texts",
                "Asks you: stop hiding these texts".into(),
            ),
        ] {
            let ev = CuReports::default().sort_out(json!({ "t": t, "text": said }));
            assert_eq!(ev.unwrap()["text"], shown);
        }
        let run = include_str!("../../../../computer-use/core/src/run.rs");
        assert!(run.contains("it took more than {} steps; `max_steps` in the settings allows more"));
        let rules = include_str!("../../../../computer-use/core/src/rules.rs");
        assert!(rules.contains(&format!("const UNSEEN: &str = \"{UNSEEN}\"")));
        let clip = include_str!("../../../../computer-use/core/src/clip.rs");
        assert!(clip.contains("\"stop hiding these texts\""));
        let chat = include_str!("../../../../computer-use/core/src/chat.rs");
        for part in [
            "Nobody wrote within {long}",
            "{who} did not answer within {long}",
            "{none}. Do not write again.",
            "Something new came {place}: it is the last",
            "\"on this screen\"",
            ". Open that chat, then `await`",
        ] {
            assert!(chat.contains(part), "{part}");
        }
        assert!(run.contains(" If this waits for a message, use `await` instead"));
    }

    /// The texts can be private: only the question itself has them, for as long as it is open.
    #[test]
    fn texts_that_were_hidden_are_only_in_the_question() {
        if !has_node() {
            return;
        }
        for (answer, how) in [
            (json!({ "t": "approve", "decision": "once" }), "answered"),
            (json!({ "t": "approve", "decision": "deny" }), "answered"),
            (json!({ "t": "stop_agent" }), "cancelled"),
        ] {
            let rig = Rig::start(&[FAKE, "host"]);
            rig.wait_state("ready");
            rig.goal("guess");
            let mut seen = vec![];
            let asked = loop {
                let ev = rig.wait("event", |_| true);
                if ev["t"] == "approve_request" {
                    break ev;
                }
                seen.push(ev);
            };
            assert!(asked["details"].as_str().unwrap().contains("PIN 4711"));
            rig.wait_state("needs_you");
            assert!(rig.manager.snapshot().contains(&asked));
            let mut answer = answer;
            if answer["t"] == "approve" {
                answer["id"] = asked["id"].clone();
            }
            rig.manager.send(answer).unwrap();
            loop {
                let ev = rig.wait("event", |_| true);
                let is_over = ev["t"] == "result";
                assert!(ev["t"] != "closed" || ev["how"] == how, "{ev}");
                seen.push(ev);
                if is_over {
                    break;
                }
            }
            seen.push(rig.wait_state("ready"));
            seen.extend(rig.manager.snapshot());
            for ev in seen {
                assert!(!ev.to_string().contains("4711"), "{ev}");
            }
        }
    }

    #[test]
    fn a_question_that_a_killed_engine_left_is_deleted_before_the_next_one_starts() {
        if !has_node() {
            return;
        }
        let runs = crate::test_app::state().join("old-question");
        let _ = std::fs::remove_dir_all(&runs);
        // Nothing is there yet at the first start.
        delete_old_question(&runs);
        assert!(!runs.exists());
        std::fs::create_dir_all(&runs).unwrap();
        let question = runs.join("ask.json");
        let others =
            ["ask.jpg", "answer.json", "1.jsonl", "permits.json"].map(|name| runs.join(name));
        let unfinished = runs.join("ask.new");
        for file in others.iter().chain([&question, &unfinished]) {
            std::fs::write(file, "PIN 4711").unwrap();
        }
        // An engine that still runs holds this lock.
        let engine = std::fs::File::create(runs.join("lock")).unwrap();
        engine.lock().unwrap();
        delete_old_question(&runs);
        assert!(
            question.exists() && unfinished.exists(),
            "its question is open"
        );
        drop(engine);

        let look = format!("console.log(JSON.stringify({{ t: 'up', there: require('fs').existsSync({}) }})); setInterval(() => {{}}, 1000)", json!(question));
        let spawn = CuSpawn {
            args: vec!["-e".into(), look],
            runs: Some(runs.clone()),
            ..stand_in()
        };
        let (manager, (tx, events)) = (ComputerUseManager::new(), channel());
        manager.start_with(
            spawn,
            |_| Duration::ZERO,
            move |ev| {
                let _ = tx.send(ev.clone());
            },
        );
        let up = events.recv_timeout(PATIENCE).unwrap();
        assert_eq!(up["there"], false, "deleted before it starts");
        assert!(!unfinished.exists(), "nor what it had not finished writing");
        manager.stop(Duration::from_millis(100));
        assert!(others.iter().all(|file| file.exists()));
        // The engine can open its lock afterwards.
        std::fs::File::open(runs.join("lock"))
            .unwrap()
            .try_lock()
            .unwrap();
        let _ = std::fs::remove_dir_all(&runs);
    }

    #[test]
    fn the_live_picture_is_not_kept() {
        let reports = CuReports::default();
        reports.record(&status("ready"));
        for live in live_events() {
            reports.record(&live);
        }
        assert_eq!(reports.list(), vec![status("ready")]);
    }

    #[test]
    fn a_window_that_opens_late_finds_its_question() {
        let prompts = AuxiliaryPromptState::default();
        let keep = |device: &str, ev: &Value| {
            keep_prompt(
                &prompts,
                &format!("Name of {device}"),
                &of_device(device, ev),
                true,
            );
        };
        let before = now_ms();
        let shown = |label: &str| {
            let mut question = prompts.get(label)?;
            let asked_at = question.as_object_mut().unwrap().remove("askedAt").unwrap();
            assert!((before..=now_ms()).contains(&asked_at.as_u64().unwrap()));
            Some(question)
        };
        let kept = |device: &str, ev: &Value| {
            let mut kept = of_device(device, ev);
            kept["deviceName"] = json!(format!("Name of {device}"));
            Some(kept)
        };
        let closed = |id: &str| json!({ "t": "closed", "id": id, "how": "answered" });
        let help = json!({ "t": "needs_you", "id": "2", "kind": "question", "text": "Which?", "seconds": 600 });
        keep("here", &question("1"));
        keep("here", &status("needs_you"));
        assert_eq!(shown("cu-approve"), kept("here", &question("1")));
        assert_eq!(shown("cu-needs-you"), None);

        // A late `closed` of an earlier question, or of another device, leaves the open one alone.
        keep("here", &closed("0"));
        keep("phone-1", &closed("1"));
        assert_eq!(shown("cu-approve"), kept("here", &question("1")));
        keep("phone-1", &question("1"));
        assert_eq!(shown("cu-approve"), kept("here", &question("1")));
        keep("here", &closed("1"));
        assert_eq!(shown("cu-approve"), kept("phone-1", &question("1")));
        keep("phone-1", &closed("1"));
        assert_eq!(shown("cu-approve"), None);

        keep("here", &help);
        assert_eq!(shown("cu-needs-you"), kept("here", &help));
        keep("here", &closed("2"));
        assert_eq!(shown("cu-needs-you"), None);
        // The windows of the other engine have questions of their own.
        assert_eq!(prompts.get("approve"), None);
        assert_eq!(prompts.get("needs-you"), None);
    }

    #[test]
    fn an_answer_for_another_device_or_question_is_refused() {
        let prompts = AuxiliaryPromptState::default();
        for device in ["here", "phone-1"] {
            keep_prompt(&prompts, device, &of_device(device, &question("1")), true);
        }
        let approve = |id: &str| json!({ "t": "approve", "id": id, "decision": "once" });
        let check =
            |device: &str, cmd: &Value| check_answer(&prompts, "cu-approve", device, cmd, None);
        assert_eq!(check("here", &approve("1")), Ok(()));
        // This one waits, so nobody has seen it yet.
        assert!(check("phone-1", &approve("1")).is_err());
        assert!(check("phone-2", &approve("1")).is_err());
        assert!(check("here", &approve("2")).is_err());
        assert!(check("here", &json!({ "t": "approve", "decision": "once" })).is_err());
        let done = json!({ "t": "needs_you_answer", "id": "1", "outcome": "done" });
        assert!(check_answer(&prompts, "cu-needs-you", "here", &done, None).is_err());
        assert_eq!(
            check("phone-1", &json!({ "t": "goal", "goal": "x" })),
            Ok(())
        );
        assert!(!prompts.get("cu-approve").unwrap()["deviceName"].is_null());
    }

    #[test]
    fn always_is_an_answer_only_to_a_question_that_offered_it() {
        let always = json!({ "t": "approve", "id": "1", "decision": "always", "most": 20 });
        let check = |question: &Value| {
            let prompts = AuxiliaryPromptState::default();
            keep_prompt(&prompts, "x", &of_device("here", question), true);
            check_answer(&prompts, "cu-approve", "here", &always, None)
        };
        assert!(check(&question("1")).is_err());
        let mut offered = question("1");
        offered["text"] = json!("Allow plan6 to tap \"Save\"?");
        offered["always"] = json!({ "text": "tap \"Save\" in Notes" });
        assert_eq!(check(&offered), Ok(()));
        offered["id"] = json!("2");
        assert!(check(&offered).is_err());
    }

    #[test]
    fn an_event_says_which_device_it_is_from() {
        let mut expected = status("ready");
        expected["device"] = json!("phone-1");
        expected["platform"] = json!("linux");
        assert_eq!(of_device("phone-1", &status("ready")), expected);
        assert_eq!(
            of_device("here", &json!({ "t": "closed", "id": "1" })),
            json!({ "t": "closed", "id": "1", "device": "here" })
        );
        assert_eq!(of_device("here", &json!("no type")), json!("no type"));
    }

    #[test]
    fn the_serial_is_taken_out_of_what_the_engine_says() {
        let mut phone = spawn(&[]);
        let lost = |serial: &str| json!({ "t": "error", "error": "device", "detail": format!("adb: device '{serial}' not found") });
        assert_eq!(*without_serial(&lost("R58M"), &phone), lost("R58M"));
        phone.serial = Some("R58M".into());
        assert_eq!(*without_serial(&lost("R58M"), &phone), lost("(hidden)"));
        for t in ["result", "activity"] {
            assert_eq!(
                *without_serial(&json!({ "t": t, "ok": false, "text": "lost R58M" }), &phone),
                json!({ "t": t, "ok": false, "text": "lost (hidden)" })
            );
        }
        // Whatever the agent saw there has to be shown in full, and ids have to match.
        let asked =
            json!({ "t": "approve_request", "id": "R58M", "text": "R58M", "details": "R58M" });
        assert_eq!(*without_serial(&asked, &phone), asked);
        assert_eq!(*without_serial(&json!("R58M"), &phone), json!("R58M"));
    }

    /// A manager whose events arrive in a channel instead of in windows, without pauses before a restart.
    struct Rig {
        manager: ComputerUseManager,
        events: Receiver<Value>,
        /// The attempt numbers that a pause was asked for.
        pauses: Receiver<u32>,
    }

    impl Rig {
        fn start(args: &[&str]) -> Self {
            Self::start_with_pause(args, Duration::ZERO)
        }

        fn start_with_pause(args: &[&str], pause: Duration) -> Self {
            let manager = ComputerUseManager::new();
            let (event_tx, events) = channel();
            let (pause_tx, pauses) = channel();
            manager.start_with(
                spawn(args),
                move |attempt| {
                    let _ = pause_tx.send(attempt);
                    pause
                },
                move |ev| {
                    let _ = event_tx.send(ev.clone());
                },
            );
            Self {
                manager,
                events,
                pauses,
            }
        }

        /// The next event for which `wanted` is true; events before it are passed over.
        fn wait(&self, what: &str, wanted: impl Fn(&Value) -> bool) -> Value {
            let deadline = Instant::now() + PATIENCE;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                match self.events.recv_timeout(left) {
                    Ok(ev) if wanted(&ev) => return ev,
                    Ok(_) => {}
                    Err(e) => panic!("no {what}: {e}"),
                }
            }
        }

        fn wait_type(&self, t: &str) -> Value {
            self.wait(t, |ev| ev["t"] == t)
        }

        fn wait_state(&self, state: &str) -> Value {
            self.wait(state, |ev| ev["t"] == "status" && ev["state"] == state)
        }

        /// The errors among the events that have arrived and not been looked at.
        fn errors(&self) -> Vec<Value> {
            self.events
                .try_iter()
                .filter(|ev| ev["t"] == "error")
                .collect()
        }

        fn goal(&self, goal: &str) {
            self.manager
                .send(json!({ "t": "goal", "goal": goal }))
                .expect("goal is sent");
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            self.manager.stop(Duration::from_secs(1));
        }
    }

    fn spawn(args: &[&str]) -> CuSpawn {
        CuSpawn {
            program: "node".into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            env: vec![("PLAN6_FAKE_MS".into(), "10".into())],
            path: None,
            serial: None,
            blocked: Vec::new,
            log: None,
            runs: None,
            state: crate::test_app::state(),
        }
    }

    /// False, with a message, where Node is not installed: the stand-in needs it.
    fn has_node() -> bool {
        let found = Command::new("node")
            .arg("--version")
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !found {
            eprintln!("skipped: `node` is not on the path, and the stand-in for plan6 needs it");
        }
        found
    }

    #[test]
    fn a_goal_ends_with_a_result() {
        if !has_node() {
            return;
        }
        let rig = Rig::start(&[FAKE, "host"]);
        rig.wait_state("ready");
        assert!(rig.manager.is_running());
        rig.goal("Share the note");
        let asked = rig.wait_type("approve_request");
        rig.wait_state("needs_you");
        assert!(rig.manager.goal_under_way());
        assert!(rig.manager.snapshot().contains(&asked));

        rig.manager
            .send(json!({ "t": "approve", "id": asked["id"], "decision": "once" }))
            .expect("answer is sent");
        assert_eq!(rig.wait_type("closed")["id"], asked["id"]);
        assert_eq!(rig.wait_type("result")["ok"], true);
        rig.wait_state("ready");
        assert!(!rig.manager.goal_under_way());
        assert_eq!(rig.manager.snapshot().len(), 1);
    }

    /// With what the app does about permissions after each event.
    fn rig_with_permits(program: &[&str], is_gone: fn(&str) -> bool) -> (Arc<CuEngines>, Events) {
        let (engines, events, _) = rig_with_removed(program, is_gone, &[]);
        (engines, events)
    }

    /// `left`: agents that were removed before. The last one gets those that the engine has confirmed.
    fn rig_with_removed(
        program: &[&str],
        is_gone: fn(&str) -> bool,
        left: &'static [&'static str],
    ) -> (Arc<CuEngines>, Events, Receiver<String>) {
        let engines = Arc::new(CuEngines::default());
        let (tx, events) = channel();
        let (done, confirmed) = channel();
        let left = move || left.iter().map(|id| id.to_string()).collect();
        let theirs = Arc::downgrade(&engines);
        let say = move |ev: &Value| {
            let _ = tx.send(of_device("here", ev));
            if let Some(engines) = theirs.upgrade() {
                for id in engines.engine("here").follow_permits(ev, is_gone, left) {
                    let _ = done.send(id);
                }
            }
        };
        engines.start_with("here", spawn(program), |_| Duration::ZERO, say);
        (engines, events, confirmed)
    }
    type Events = Receiver<Value>;

    fn save_for(engines: &CuEngines, from: Option<&str>) {
        let mut goal = json!({ "t": "goal", "goal": "write a note and save it" });
        if let Some(from) = from {
            goal["from"] = from.into();
        }
        engines.send("here", goal).unwrap();
    }

    fn always(engines: &CuEngines, asked: &Value) {
        let yes = json!({ "t": "approve", "id": asked["id"], "decision": "always", "most": 20 });
        engines.send("here", yes).unwrap();
    }

    #[test]
    fn the_list_of_permissions_follows_what_happens() {
        if !has_node() {
            return;
        }
        let (engines, events) = rig_with_permits(&[FAKE, "host"], |_| false);
        assert_eq!(
            wait_for(&events, "here", "permits")["permits"],
            json!([]),
            "asked for at the start"
        );
        save_for(&engines, Some("abcdefgh"));
        always(&engines, &wait_for(&events, "here", "approve_request"));
        let given = wait_for(&events, "here", "permits");
        assert_eq!(given["permits"][0]["from"], "abcdefgh");
        assert_eq!(given["permits"][0]["today"], 0);
        wait_for(&events, "here", "result");
        // Asks nobody, and counts.
        save_for(&engines, Some("abcdefgh"));
        assert_eq!(
            wait_for(&events, "here", "permits")["permits"][0]["today"],
            1
        );
        wait_for(&events, "here", "result");
        let kept = engines.snapshot(&CuRemote::default());
        assert!(kept.iter().any(|ev| ev["t"] == "permits"));
        // Another agent, and the person, are asked.
        for from in [Some("bcdefghi"), None] {
            save_for(&engines, from);
            wait_for(&events, "here", "approve_request");
            engines.send("here", json!({ "t": "stop_agent" })).unwrap();
            wait_for(&events, "here", "result");
        }
        engines.forget_agent("abcdefgh");
        assert_eq!(wait_for(&events, "here", "permits")["permits"], json!([]));
        engines.stop_all(PATIENCE);
        assert_eq!(
            wait_for(&events, "here", "permits_error"),
            json!({ "t": "permits_error", "device": "here", "about": "ended", "detail": "" })
        );
        // Nobody is there to forget it. That is done at the next start.
        engines.forget_agent("abcdefgh");
    }

    #[test]
    fn what_belongs_to_nobody_is_forgotten() {
        if !has_node() {
            return;
        }
        let (engines, events) = rig_with_permits(&[FAKE, "host"], |from| from == "abcdefgh");
        wait_for(&events, "here", "permits");
        for from in [None, Some("bcdefghi"), Some("abcdefgh")] {
            save_for(&engines, from);
            always(&engines, &wait_for(&events, "here", "approve_request"));
            if from != Some("abcdefgh") {
                wait_for(&events, "here", "result");
            }
        }
        let next = || wait_for(&events, "here", "permits")["permits"].clone();
        let len = |list: &Value| list.as_array().unwrap().len();
        while len(&next()) < 3 {}
        let left = next();
        assert_eq!(left.as_array().unwrap().len(), 2);
        assert_eq!(left[0]["from"], Value::Null);
        assert_eq!(left[1]["from"], "bcdefghi");
        engines.stop_all(PATIENCE);
    }

    /// Has one permission and can't write its file any more.
    const STUCK: &str = r#"
        const say = (m) => console.log(JSON.stringify(m));
        say({ t: 'status', protocol: 1, state: 'ready', device: 'linux', goal: null, paused: false, watching: false, takeover: false });
        require('readline').createInterface({ input: process.stdin }).on('line', (l) => {
            const { t } = JSON.parse(l);
            if (t === 'quit') process.exit(0);
            if (t === 'permits') say({ t, permits: [{ id: 3, from: 'abcdefgh', text: 'tap "Save" in Notes', most: 20, today: 0 }] });
            else say({ t: 'error', error: 'failed', detail: '/data/runs/permits.json: Read-only file system (os error 30)' });
        }).on('close', () => process.exit(0));"#;

    #[test]
    fn a_permission_that_cannot_be_removed_is_still_shown() {
        if !has_node() {
            return;
        }
        let (engines, events) = rig_with_permits(&["-e", STUCK], |_| false);
        let list = wait_for(&events, "here", "permits");
        engines
            .send("here", json!({ "t": "permit_remove", "id": 3 }))
            .unwrap();
        assert_eq!(
            wait_for(&events, "here", "permits_error"),
            json!({ "t": "permits_error", "device": "here", "about": "remove", "id": 3,
                "detail": "/data/runs/permits.json: Read-only file system (os error 30)" })
        );
        let kept = engines.snapshot(&CuRemote::default());
        let kept = kept.iter().find(|ev| ev["t"] != "status").unwrap();
        assert_eq!(kept["permits"][0]["id"], 3);
        // The truth is asked for once more.
        assert_eq!(wait_for(&events, "here", "permits"), list);
        engines.stop_all(PATIENCE);
    }

    #[test]
    fn a_removed_agent_is_forgotten_once_the_engine_says_so() {
        if !has_node() {
            return;
        }
        let (engines, events, confirmed) =
            rig_with_removed(&[FAKE, "host"], |_| false, &["abcdefgh"]);
        assert_eq!(confirmed.recv_timeout(PATIENCE).unwrap(), "abcdefgh");
        wait_for(&events, "here", "permits");
        engines.forget_agent("bcdefghi");
        assert_eq!(confirmed.recv_timeout(PATIENCE).unwrap(), "bcdefghi");
        engines.stop_all(PATIENCE);

        let (engines, events, confirmed) =
            rig_with_removed(&["-e", STUCK], |_| true, &["abcdefgh"]);
        // Asked for at the start, and again after what failed. It is tried once in each run.
        wait_for(&events, "here", "permits");
        assert_eq!(
            wait_for(&events, "here", "permits_error")["about"],
            "forget"
        );
        wait_for(&events, "here", "permits");
        engines.stop_all(PATIENCE);
        assert_eq!(wait_for(&events, "here", "permits_error")["about"], "ended");
        assert!(confirmed.try_recv().is_err());
    }

    /// Refuses to remove anything, and names what it was.
    const REFUSES: &str = r#"
        const say = (m) => console.log(JSON.stringify(m));
        say({ t: 'status', protocol: 1, state: 'ready', device: 'linux', goal: null, paused: false, watching: false, takeover: false });
        require('readline').createInterface({ input: process.stdin }).on('line', (l) => {
            const { t, id } = JSON.parse(l);
            if (t === 'quit') process.exit(0);
            say({ t: 'error', error: 'failed', detail: `permits.json: ${id}` });
        }).on('close', () => process.exit(0));"#;

    #[test]
    fn each_answer_is_for_its_own_request_when_several_come_at_once() {
        if !has_node() {
            return;
        }
        let engines = Arc::new(CuEngines::default());
        let (tx, events) = channel();
        let say = move |ev: &Value| {
            let _ = tx.send(of_device(HERE, ev));
        };
        engines.start_with(HERE, spawn(&["-e", REFUSES]), |_| Duration::ZERO, say);
        wait_for(&events, HERE, "status");
        for _ in 0..20 {
            thread::scope(|scope| {
                for one in 0..4 {
                    let engines = &engines;
                    scope.spawn(move || {
                        for id in (one * 10)..(one * 10 + 10) {
                            let remove = json!({ "t": "permit_remove", "id": id });
                            engines.send(HERE, remove).unwrap();
                        }
                    });
                }
            });
            for _ in 0..40 {
                let error = wait_for(&events, HERE, "permits_error");
                assert_eq!(error["detail"], format!("permits.json: {}", error["id"]));
            }
        }
        engines.stop_all(PATIENCE);
    }

    /// Knows nothing of permissions.
    const OLD: &str = r#"
        const say = (m) => console.log(JSON.stringify(m));
        const status = (state) => say({ t: 'status', protocol: 1, state, device: 'linux', goal: null, paused: false, watching: false, takeover: false });
        status('ready');
        require('readline').createInterface({ input: process.stdin }).on('line', (l) => {
            const { t } = JSON.parse(l);
            if (t === 'quit') process.exit(0);
            if (t === 'goal') return say({ t: 'result', ok: true, confirmed: true, cancelled: false, text: '', seconds: 0, dollars: 0 });
            say({ t: 'error', error: 'bad_message', detail: 'unknown or incomplete message' });
        }).on('close', () => process.exit(0));"#;

    #[test]
    fn an_engine_without_permissions_works_as_before() {
        if !has_node() {
            return;
        }
        let (engines, events) = rig_with_permits(&["-e", OLD], |_| false);
        wait_for(&events, "here", "status");
        engines.send("here", json!({ "t": "permits" })).unwrap();
        engines.forget_agent("abcdefgh");
        engines
            .send("here", json!({ "t": "goal", "goal": "x" }))
            .unwrap();
        assert_eq!(wait_for(&events, "here", "result")["ok"], true);
        engines
            .send("here", json!({ "t": "permit_remove", "id": 1 }))
            .unwrap();
        // The first thing it says about anything is about this one.
        engines.send("here", json!({ "t": "from_later" })).unwrap();
        assert_eq!(
            wait_for(&events, "here", "error")["detail"],
            "unknown or incomplete message"
        );
        assert!(events.try_recv().is_err(), "one error for one message");
        engines.stop_all(PATIENCE);
        let rest: Vec<Value> = events.try_iter().collect();
        assert!(rest.iter().all(|ev| ev["t"] == "status"), "{rest:?}");
    }

    #[test]
    fn an_error_about_permissions_is_told_apart_from_others() {
        let error =
            |what: &str, detail: &str| json!({ "t": "error", "error": what, "detail": detail });
        let about = |about: &str, detail: &str| json!({ "t": "permits_error", "about": about, "detail": detail });
        let unreadable = "/data/runs/permits.json cannot be read: x. Repair or delete it";
        let unwritable = "/data/runs/permits.json: Permission denied (os error 13)";
        let long = "there are too many permissions to show";
        let reports = CuReports::default();
        let ask = |cmd: Value| {
            let ask = Ask::of(&cmd).unwrap();
            reports.ask_about_permits(ask, || Ok(())).unwrap();
        };
        // Nobody asked for them.
        let other = error("failed", unreadable);
        assert_eq!(reports.sort_out(other.clone()), Some(other));
        let kept = "allowed this once, but not for good: disk full";
        assert_eq!(
            reports.sort_out(error("failed", kept)),
            Some(about("keep", "disk full"))
        );
        ask(json!({ "t": "permits" }));
        let pause = error("failed", "it could not be paused: x");
        assert_eq!(reports.sort_out(pause.clone()), Some(pause));
        let failed = about("list", unreadable);
        assert_eq!(
            reports.sort_out(error("failed", unreadable)),
            Some(failed.clone())
        );
        reports.record(&failed);
        assert!(reports.list().contains(&failed));

        // They are answered in the order in which they were sent. Only what a plain look at the list can't read counts
        // for nobody: all else leaves what was allowed as it was.
        ask(json!({ "t": "permit_remove", "id": 7 }));
        ask(json!({ "t": "permits_forget", "from": "abcdefgh" }));
        ask(json!({ "t": "permits" }));
        ask(json!({ "t": "permit_remove", "id": 8 }));
        ask(json!({ "t": "permits" }));
        let sort = |detail: &str| {
            let ev = reports.sort_out(error("failed", detail)).unwrap();
            reports.record(&ev);
            ev
        };
        let mut remove = about("remove", unreadable);
        remove["id"] = 7.into();
        assert_eq!(sort(unreadable), remove);
        assert_eq!(sort(unwritable), about("forget", unwritable));
        assert!(
            reports.list().contains(&failed),
            "neither is about the list"
        );
        // Whatever is wrong with the file, the engine finds nothing in it, so it asks each time.
        assert_eq!(sort(unwritable), about("list", unwritable));
        // It was removed, and what is left can't be shown.
        assert_eq!(sort(long), about("show", long));
        assert_eq!(sort(long), about("show", long));
        assert!(reports.list().contains(&about("show", long)));

        // It knows them, so this is about something else.
        ask(json!({ "t": "permits" }));
        let bad = error("bad_message", "unknown or incomplete message");
        assert_eq!(reports.sort_out(bad.clone()), Some(bad));
        // One that is not kept says nothing about the list.
        reports.record(&about("keep", ""));
        assert!(reports.list().contains(&about("show", long)));
    }

    #[test]
    fn nothing_is_offered_for_good_that_orders_or_deletes() {
        let reports = CuReports::default();
        let question = |text: &str, always: &str| json!({ "t": "approve_request", "id": "a1", "text": text, "always": { "text": always } });
        let trash = question(
            "Allow plan6 to tap \"Move to trash\"?",
            "tap \"Move to trash\" in Notes",
        );
        let shown = reports.sort_out(trash.clone()).unwrap();
        assert!(shown.get("always").is_none());
        assert_eq!(shown["text"], trash["text"]);
        let save = question("Allow plan6 to tap \"Save\"?", "tap \"Save\" in Notes");
        assert_eq!(reports.sort_out(save.clone()), Some(save.clone()));

        // Also when a window had it from somewhere else.
        let prompts = AuxiliaryPromptState::default();
        let yes = json!({ "t": "approve", "id": "a1", "decision": "always", "most": 20 });
        for (mut question, may) in [(trash, false), (save, true)] {
            question["device"] = "here".into();
            prompts.set("cu-approve", Some(question));
            let answer = check_answer(&prompts, "cu-approve", "here", &yes, None);
            assert_eq!(answer.is_ok(), may);
        }
    }

    #[test]
    fn the_last_words_of_the_engine_are_for_people() {
        let spawn = CuSpawn {
            program: "/opt/Unstuck App/plan6".into(),
            args: vec![
                "--config".into(),
                "/home/me/App Data/plan6.toml".into(),
                "host".into(),
            ],
            ..stand_in()
        };
        let waits = "Waiting for you, at most 10 minutes: answer in the window where `plan6 owner` runs or on your own device.";
        for (lines, shown) in [
            (vec![waits], ""),
            (
                vec!["Unstuck: gone. You can still answer in the `plan6 owner` window."],
                "",
            ),
            (vec!["plan6: no space left", waits], "no space left"),
            (vec![waits, "plan6: no space left"], "no space left"),
            (
                vec!["/opt/Unstuck App/plan6: error while loading shared libraries: libx.so"],
                "error while loading shared libraries: libx.so",
            ),
            (
                vec!["plan6: /home/me/App Data/plan6.toml: missing field `api`"],
                "the settings file: missing field `api`",
            ),
            (vec!["plan6: plan6.toml: odd"], "the settings file: odd"),
            (
                vec!["thread 'plan6' panicked, plan6-desktop is gone"],
                "thread 'computer use' panicked, computer use is gone",
            ),
            (
                vec![
                    "thread 'main' panicked at core/src/run.rs:1:2:",
                    "no such window",
                    "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace",
                ],
                "no such window",
            ),
        ] {
            let mut last = String::new();
            for line in lines {
                remember_error(&mut last, line.as_bytes(), &spawn);
            }
            assert_eq!(last, shown);
        }
        // An engine that says it in other words has to be looked at again.
        let owner = include_str!("../../../../computer-use/core/src/owner.rs");
        assert!(owner.contains(
            "\"Waiting for you, at most {} minutes: answer in the window where `plan6 owner` runs"
        ));
        assert!(owner.contains("You can still answer in the `plan6 owner` window."));
    }

    /// Killed by the system while a question is open.
    #[test]
    #[cfg(unix)]
    fn a_killed_engine_leaves_no_words_that_are_not_for_people() {
        if !has_node() {
            return;
        }
        let rig = Rig::start(&["-e", "console.log('{\"t\":\"up\"}'); console.error('Waiting for you, at most 10 minutes: answer in the window where `plan6 owner` runs.'); setTimeout(() => process.kill(process.pid, 'SIGKILL'), 200)"]);
        assert_eq!(rig.wait_type("error"), failed("killed by signal 9"));
        rig.manager.stop(PATIENCE);
    }

    #[test]
    fn a_crash_starts_the_program_again() {
        if !has_node() {
            return;
        }
        let rig = Rig::start(&[FAKE, "host"]);
        rig.wait_state("ready");
        rig.goal("crash");
        rig.wait_state("agent");
        assert_eq!(rig.wait_state("offline")["goal"], Value::Null);
        // Right after it, so that the page shows why the goal has no result.
        assert_eq!(
            rig.wait("event", |_| true),
            failed("exit code 1: made up failure")
        );
        let ready = rig.wait("event", |_| true);
        assert_eq!(ready["state"], "ready");
        // A window that opens now has nothing to worry about.
        assert_eq!(rig.manager.snapshot(), vec![ready]);
        // The first pause, since the program had been working: `restart_backoff(0)` in the app.
        assert_eq!(rig.pauses.try_iter().collect::<Vec<_>>(), vec![0]);
        assert!(!rig.manager.goal_under_way());
        rig.goal("models");
        assert_eq!(rig.wait_type("error")["error"], "models");
        rig.wait_type("result");
        rig.manager.stop(PATIENCE);
        assert!(rig.errors().is_empty());
    }

    #[test]
    fn a_program_that_is_not_there_is_reported_once_for_each_attempt() {
        let manager = ComputerUseManager::new();
        let (event_tx, events) = channel();
        let (pause_tx, pauses) = channel();
        manager.start_with(
            CuSpawn {
                program: "/no/such/program".into(),
                args: vec![],
                env: vec![],
                path: None,
                serial: None,
                blocked: Vec::new,
                log: None,
                runs: None,
                state: crate::test_app::state(),
            },
            move |attempt| {
                let _ = pause_tx.send(attempt);
                Duration::from_secs(600)
            },
            move |ev| {
                let _ = event_tx.send(ev.clone());
            },
        );
        assert_eq!(pauses.recv_timeout(PATIENCE), Ok(0));
        let events: Vec<_> = events.try_iter().collect();
        assert_eq!(events.len(), 1, "{events:?}");
        let detail = events[0]["detail"].as_str().expect("detail");
        assert!(!detail.is_empty());
        assert_eq!(events[0], failed(detail));
        // It is still true for a window that opens now, but not once it is meant to be off.
        assert_eq!(manager.snapshot(), events);
        manager.stop(PATIENCE);
        assert!(manager.snapshot().is_empty());
    }

    #[test]
    fn a_failure_does_not_show_a_model_key() {
        if !has_node() {
            return;
        }
        let mut leaky = spawn(&[
            "-e",
            "console.error(`bad header: Bearer ${process.env.SOME_API_KEY}`); process.exit(1)",
        ]);
        leaky.env = vec![
            ("SOME_API_KEY".into(), "sk-secret".into()),
            ("EMPTY_API_KEY".into(), String::new()),
        ];
        let manager = ComputerUseManager::new();
        let (tx, events) = channel();
        manager.start_with(
            leaky,
            |_| Duration::from_secs(600),
            move |ev| {
                let _ = tx.send(ev.clone());
            },
        );
        assert_eq!(
            events.recv_timeout(PATIENCE),
            Ok(failed("exit code 1: bad header: Bearer (hidden)"))
        );
        manager.stop(PATIENCE);
    }

    #[test]
    fn pauses_grow_while_the_program_cannot_start() {
        let manager = ComputerUseManager::new();
        let (tx, pauses) = channel();
        manager.start_with(
            CuSpawn {
                program: "/no/such/program".into(),
                args: vec![],
                env: vec![],
                path: None,
                serial: None,
                blocked: Vec::new,
                log: None,
                runs: None,
                state: crate::test_app::state(),
            },
            move |attempt| {
                let _ = tx.send(attempt);
                Duration::from_millis(1)
            },
            |_| {},
        );
        for expected in 0..3 {
            assert_eq!(pauses.recv_timeout(PATIENCE), Ok(expected));
        }
        assert!(!manager.is_running());
        assert!(manager.send(json!({ "t": "apps" })).is_err());
        manager.stop(PATIENCE);
    }

    #[test]
    fn wrong_settings_are_reported_and_not_tried_again() {
        if !has_node() {
            return;
        }
        let rig = Rig::start(&[FAKE, "wrong"]);
        let error = rig.wait_type("error");
        assert_eq!(
            error,
            json!({ "t": "error", "error": "settings", "detail": "usage: fake-computer use.mjs [--config file] host" })
        );
        assert_eq!(rig.manager.snapshot(), vec![error]);
        // The thread that would start it again has ended: it dropped its side of the channel.
        assert!(matches!(
            rig.events.recv_timeout(PATIENCE),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));
        assert_eq!(rig.pauses.try_iter().count(), 0);
        assert!(!rig.manager.is_running());

        // After a change, `start` tries again and the old reason is gone.
        let (tx, events) = channel();
        rig.manager.start_with(
            spawn(&[FAKE, "host"]),
            |_| Duration::ZERO,
            move |ev| {
                let _ = tx.send(ev.clone());
            },
        );
        let first = events.recv_timeout(PATIENCE).expect("first status");
        assert_eq!(first["state"], "ready");
        assert_eq!(rig.manager.snapshot(), vec![first]);
    }

    #[test]
    fn a_line_over_the_limit_is_dropped_and_the_next_one_arrives() {
        if !has_node() {
            return;
        }
        let rig = Rig::start(&[
            "-e",
            "console.log(JSON.stringify({ t: 'long', text: 'x'.repeat(1024 * 1024 + 1) }));
             console.log(JSON.stringify({ t: 'next' }));
             process.stdin.resume();",
        ]);
        assert_eq!(
            rig.wait("event", |_| true),
            json!({ "t": "next" }),
            "the long line must not arrive"
        );
        assert!(rig.manager.is_running());
    }

    #[test]
    fn stop_during_a_goal_ends_the_program() {
        if !has_node() {
            return;
        }
        let rig = Rig::start(&[FAKE, "host"]);
        rig.wait_state("ready");
        rig.goal("Share the note");
        let asked = rig.wait_type("approve_request");
        rig.wait_state("needs_you");

        let begun = Instant::now();
        rig.manager.stop(Duration::from_secs(5));
        // It said goodbye by itself; it did not have to be killed at the end of the 5 seconds.
        assert!(begun.elapsed() < Duration::from_secs(5));
        assert!(!rig.manager.is_running());
        assert!(!rig.manager.goal_under_way());
        assert_eq!(rig.wait_type("closed")["id"], asked["id"]);
        rig.wait_state("offline");
        assert!(rig.errors().is_empty(), "it was meant to end");
        assert_eq!(rig.pauses.try_iter().count(), 0, "it must not start again");
        assert!(rig.manager.send(json!({ "t": "apps" })).is_err());
        rig.manager.stop(Duration::from_secs(5));
    }

    #[test]
    fn stop_does_not_wait_for_a_pause_before_a_restart() {
        if !has_node() {
            return;
        }
        let rig = Rig::start_with_pause(&["-e", "process.exit(1)"], Duration::from_secs(600));
        assert_eq!(rig.pauses.recv_timeout(PATIENCE), Ok(0));
        let begun = Instant::now();
        rig.manager.stop(PATIENCE);
        assert!(begun.elapsed() < PATIENCE);
    }

    #[test]
    fn a_program_that_hangs_blocks_neither_send_nor_stop() {
        if !has_node() {
            return;
        }
        // Never reads its input, so the pipe fills up.
        let rig = Rig::start(&[
            "-e",
            "console.log('{\"t\":\"up\"}'); setInterval(() => {}, 1000)",
        ]);
        rig.wait_type("up");
        let line = json!({ "t": "goal", "goal": "x".repeat(10_000) });
        let refused = (0..10_000).any(|_| rig.manager.send(line.clone()).is_err());
        assert!(refused, "send must say that nothing is read any more");

        let begun = Instant::now();
        rig.manager.stop(Duration::from_millis(200));
        assert!(begun.elapsed() < Duration::from_secs(5));
        assert!(!rig.manager.is_running());
        assert!(rig.errors().is_empty(), "it was meant to be killed");
    }

    #[test]
    fn a_leftover_helper_does_not_hide_that_the_program_ended() {
        if !has_node() {
            return;
        }
        // The helper keeps standard output open for longer than this test waits.
        let rig = Rig::start(&[
            "-e",
            "const helper = require('node:child_process').spawn(process.execPath,
               ['-e', 'setTimeout(() => {}, 25000)'], { stdio: 'inherit', detached: true });
             helper.on('spawn', () => process.exit(1));",
        ]);
        assert_eq!(rig.pauses.recv_timeout(PATIENCE), Ok(0));
    }

    #[test]
    fn a_phone_that_fails_does_not_show_its_serial() {
        if !has_node() {
            return;
        }
        let manager = ComputerUseManager::new();
        for (code, error) in [(1, "failed"), (2, "settings")] {
            let mut phone = spawn(&[
                "-e",
                "console.error(`bad line: serial = \"R58M\" ${process.env.PATH}`); process.exit(+process.argv[1])",
                &code.to_string(),
            ]);
            // A full name, since `node` would be looked for in that path.
            phone.program = node();
            phone.path = Some("/adb/folder".into());
            phone.serial = Some("R58M".into());
            let (tx, events) = channel();
            manager.start_with(
                phone,
                |_| Duration::from_secs(600),
                move |ev| {
                    let _ = tx.send(ev.clone());
                },
            );
            let ev = events.recv_timeout(PATIENCE).expect("error");
            assert_eq!(ev["error"], error);
            let detail = ev["detail"].as_str().unwrap();
            assert!(
                detail.ends_with("serial = \"(hidden)\" /adb/folder"),
                "{detail}"
            );
            assert_eq!(manager.snapshot(), vec![ev]);
        }
        manager.stop(PATIENCE);
    }

    fn node() -> PathBuf {
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|folder| folder.join(if cfg!(windows) { "node.exe" } else { "node" }))
            .find(|node| node.is_file())
            .expect("node")
    }

    #[test]
    fn a_goal_counts_from_when_it_is_sent() {
        if !has_node() {
            return;
        }
        let rig = Rig::start(&[
            "-e",
            "console.log('{\"t\":\"up\"}'); setInterval(() => {}, 1000)",
        ]);
        rig.wait_type("up");
        rig.goal("x");
        assert!(rig.manager.goal_under_way());
        assert!(!rig.manager.begin_restart());
        // The engine did not take it, and no result will come.
        for error in ["busy", "bad_message"] {
            rig.goal("x");
            rig.manager
                .record(&json!({ "t": "error", "error": error, "detail": "x" }));
            assert!(!rig.manager.goal_under_way(), "{error}");
        }
        // Not when that is about something else than the goal under way.
        rig.manager.record(&status("agent"));
        rig.manager
            .record(&json!({ "t": "error", "error": "busy", "detail": "x" }));
        assert!(rig.manager.goal_under_way());
        rig.manager.record(&json!({ "t": "result", "ok": true }));

        assert!(rig.manager.begin_restart());
        let goal = json!({ "t": "goal", "goal": "too late" });
        assert!(rig.manager.send(goal.clone()).is_err());
        assert!(!rig.manager.goal_under_way());
        assert_eq!(rig.manager.send(json!({ "t": "apps" })), Ok(()));
        rig.manager.go_on();
        assert_eq!(rig.manager.send(goal), Ok(()));
        rig.manager.stop(Duration::from_millis(100));
        assert!(!rig.manager.goal_under_way());
    }

    #[test]
    fn a_start_that_waited_for_its_turn_sees_that_the_app_ends() {
        let engines = CuEngines::default();
        let engine = engines.engine("here");
        let (tx, tried) = channel();
        thread::scope(|scope| {
            let turn = lock(&engine.changing);
            scope.spawn(|| {
                engines.start_with(
                    "here",
                    CuSpawn {
                        program: "/no/such/program".into(),
                        ..spawn(&[])
                    },
                    |_| Duration::from_secs(600),
                    move |ev| {
                        let _ = tx.send(ev.clone());
                    },
                );
            });
            thread::sleep(Duration::from_millis(100));
            engines.closing.store(true, SeqCst);
            drop(turn);
        });
        assert!(tried.recv_timeout(Duration::from_millis(500)).is_err());
        engine.stop(PATIENCE);
    }

    /// Two devices with the stand-in, and their events as the windows get them.
    fn two_devices() -> (CuEngines, Receiver<Value>) {
        let engines = CuEngines::default();
        let (tx, events) = channel();
        for device in ["here", "phone-1"] {
            let tx = tx.clone();
            engines.start_with(
                device,
                spawn(&[FAKE, "host"]),
                |_| Duration::ZERO,
                move |ev| {
                    let _ = tx.send(of_device(device, ev));
                },
            );
        }
        // Both are ready, whichever was first.
        for _ in ["here", "phone-1"] {
            let ready = events.recv_timeout(PATIENCE).expect("status");
            assert_eq!(ready["state"], "ready");
        }
        (engines, events)
    }

    fn wait_for(events: &Receiver<Value>, device: &str, t: &str) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let ev = events.recv_timeout(left).expect(t);
            if ev["device"] == device && ev["t"] == t {
                return ev;
            }
        }
    }

    #[test]
    fn two_engines_work_side_by_side_and_one_can_be_stopped() {
        if !has_node() {
            return;
        }
        let (engines, events) = two_devices();
        let send = |device: &str, cmd: Value| engines.send(device, cmd).expect("sent");
        assert!(!engines.goal_under_way());
        send("here", json!({ "t": "goal", "goal": "a" }));
        let here = wait_for(&events, "here", "approve_request");
        assert!(engines.goal_under_way() && !engines.phone_at_work());
        send("phone-1", json!({ "t": "goal", "goal": "b" }));
        let phone = wait_for(&events, "phone-1", "approve_request");
        assert!(engines.phone_at_work());
        assert_eq!(here["id"], phone["id"], "ids alone tell nothing");
        let snapshot = engines.snapshot(&CuRemote::default());
        assert!(snapshot.contains(&here) && snapshot.contains(&phone));

        send("here", json!({ "t": "stop_agent" }));
        assert_eq!(wait_for(&events, "here", "result")["cancelled"], true);
        assert!(engines.engine("phone-1").goal_under_way());
        send(
            "phone-1",
            json!({ "t": "approve", "id": phone["id"], "decision": "once" }),
        );
        assert_eq!(wait_for(&events, "phone-1", "result")["ok"], true);
        assert!(engines.send("phone-2", json!({ "t": "apps" })).is_err());

        engines.remove("phone-1");
        assert!(engines
            .snapshot(&CuRemote::default())
            .iter()
            .all(|ev| ev["device"] == "here"));
        assert!(engines.engine("here").is_running());
        engines.stop_all(PATIENCE);
    }

    #[test]
    fn the_end_of_the_app_ends_all_engines_and_starts_none() {
        if !has_node() {
            return;
        }
        let (engines, events) = two_devices();
        for device in ["here", "phone-1"] {
            engines
                .send(device, json!({ "t": "goal", "goal": "x" }))
                .unwrap();
            wait_for(&events, device, "approve_request");
        }
        engines.stop_all(PATIENCE);
        let start = |device: &str| {
            engines.start_with(device, spawn(&[FAKE, "host"]), |_| Duration::ZERO, |_| {});
        };
        // A start that was still under way comes too late.
        start("phone-2");
        for device in ["here", "phone-1", "phone-2"] {
            assert!(!engines.engine(device).is_running(), "{device}");
        }
        // An update that could not be installed goes back to work.
        engines.reopen();
        start("here");
        let deadline = Instant::now() + PATIENCE;
        while !engines.engine("here").is_running() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        engines.stop_all(PATIENCE);
    }

    #[test]
    fn a_window_sends_only_what_it_may_and_only_after_the_person_agreed() {
        let app = TestApp::new("send");
        let (main, viewer) = (app.window("main"), app.window("viewer"));
        let send = |window: &tauri::Window<_>, device: &str, cmd: Value| {
            let states = (app.state(), app.state(), app.state());
            let (engines, prompts, remote) = states;
            cu_send(window.clone(), engines, prompts, remote, device.into(), cmd)
        };
        let goal = || json!({ "t": "goal", "goal": "x" });
        assert!(send(&viewer, HERE, goal()).is_err());
        assert!(send(&main, HERE, json!({ "t": "quit" })).is_err());
        let late = json!({ "t": "approve", "id": "q", "decision": "once" });
        let approve = app.window(CU_APPROVE_WINDOW_LABEL);
        let closed = Err("that question is no longer open".to_string());
        assert_eq!(send(&approve, HERE, late), closed);

        let no_consent = send(&main, HERE, goal());
        assert_ne!(no_consent, Err(NOT_RUNNING.into()));
        assert!(no_consent.is_err());
        cu_settings::agree(&app.data_dir).unwrap();
        assert_eq!(send(&main, HERE, goal()), Err(NOT_RUNNING.into()));
        assert!(send(&main, "phone-0000000a", goal()).is_err());
        let stop = json!({ "t": "stop_agent" });
        assert_eq!(send(&main, "phone-0000000a", stop), Err(NOT_RUNNING.into()));
    }

    #[test]
    fn an_engine_of_the_app_asks_the_window_and_forgets_a_removed_agent() {
        if !has_node() {
            return;
        }
        let app = TestApp::new("engine");
        // An agent that was removed while no engine ran.
        let removed = app.data_dir.join("devices-removed.json");
        std::fs::write(&removed, r#"{"abcdefgh":[]}"#).unwrap();
        let devices = app.state::<DevicesState>();
        devices.load_from(app.data_dir.join(crate::devices::DEVICES_FILE));
        assert!(devices.is_forgotten("abcdefgh"));
        cu_settings::agree(&app.data_dir).unwrap();
        let engines = app.state::<CuEngines>();
        cu_link::switched(&app, true);
        engines.start(&app, HERE, "This computer", stand_in());
        until("the agent is forgotten", || {
            !devices.is_forgotten("abcdefgh")
        });

        let (main, approve) = (app.window("main"), app.window(CU_APPROVE_WINDOW_LABEL));
        let send = |window: &tauri::Window<_>, cmd: Value| {
            let states = (app.state(), app.state(), app.state());
            let (engines, prompts, remote) = states;
            cu_send(window.clone(), engines, prompts, remote, HERE.into(), cmd)
        };
        send(&main, json!({ "t": "goal", "goal": "share" })).unwrap();
        let prompts = app.state::<AuxiliaryPromptState>();
        let shown = || prompts.get(CU_APPROVE_WINDOW_LABEL);
        until("the window has the question", || shown().is_some());
        let question = shown().unwrap();
        assert_eq!(question["deviceName"], "This computer");
        let answer =
            |decision: &str| json!({ "t": "approve", "id": question["id"], "decision": decision });
        // The engine did not offer it.
        let always =
            json!({ "t": "approve", "id": question["id"], "decision": "always", "most": 5 });
        assert!(send(&approve, always).is_err());
        assert!(shown().is_some());
        let (tell, told) = channel();
        app.listen_any(CU_EVENT_NAME, move |ev| {
            let _ = tell.send(serde_json::from_str(ev.payload()).unwrap());
        });
        send(&approve, answer("once")).unwrap();
        let mut said = std::iter::from_fn(|| told.recv_timeout(PATIENCE).ok());
        let result: Value = said.find(|ev: &Value| ev["t"] == "result").unwrap();
        assert_eq!(
            (&result["device"], &result["ok"]),
            (&json!(HERE), &json!(true))
        );
        assert!(shown().is_none());
        assert!(send(&approve, answer("once")).is_err());

        stop_all(&app, Duration::from_secs(5));
        assert!(!engines.engine(HERE).is_running());
        // The app is closing: nothing starts any more.
        engines.start(&app, HERE, "This computer", stand_in());
        assert!(!engines.engine(HERE).is_running());
    }
}
