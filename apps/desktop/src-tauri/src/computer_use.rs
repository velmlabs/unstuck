//! Runs the computer-use engine (`plan6 host`) as a second program beside `unstuck-engine`: JSON lines on its standard
//! input and output. It gets its settings from a file named in its arguments and its keys from its environment, so
//! nothing has to be said to start it.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, EventTarget, Manager, State};

use crate::sidecar::{
    encode_json_line, exit_detail, remember_stderr, restart_backoff, JsonLineParser, QUIT_TIMEOUT,
};
use crate::windows::{
    AuxiliaryPromptState, CU_APPROVE_WINDOW_LABEL, CU_NEEDS_YOU_WINDOW_LABEL, MAIN_WINDOW_LABEL,
};

/// Every message from the engine goes to the windows under this name, see `receiver`.
pub const CU_EVENT_NAME: &str = "plan6";

/// The engine ends with this code when its settings are wrong. Starting it again does not help until they change.
const WRONG_SETTINGS: i32 = 2;
/// How often to look whether the program has ended, in case its output stays open.
const POLL: Duration = Duration::from_millis(100);
/// How long to read what is left in the pipes after the program has ended.
const DRAIN: Duration = Duration::from_millis(500);
/// How long to wait for a killed program to be gone.
const KILL_WAIT: Duration = Duration::from_secs(1);
/// Commands waiting for the program to read them; more than this are refused.
const MAX_WAITING_COMMANDS: usize = 256;
/// Longest piece of standard error handled at once.
const MAX_STDERR_LINE: u64 = 8 * 1024;

/// How to start the engine. Not `Debug`: `env` holds model keys.
#[derive(Clone)]
pub struct CuSpawn {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// A panic elsewhere must not take the manager down with it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a window that opens late needs to know.
#[derive(Default)]
pub struct CuReports(Mutex<Kept>);

#[derive(Default)]
struct Kept {
    status: Option<Value>,
    question: Option<Value>,
    device_error: Option<Value>,
    settings_error: Option<Value>,
    /// Why the program ended by itself or could not start, until it runs again.
    failure: Option<Value>,
    goal_under_way: bool,
}

impl CuReports {
    pub fn record(&self, ev: &Value) {
        let mut kept = lock(&self.0);
        match ev["t"].as_str() {
            Some("status") => {
                match ev["state"].as_str() {
                    Some("agent" | "needs_you") => kept.goal_under_way = true,
                    // The device was reached, so an earlier error about it is out of date.
                    Some("ready") => kept.device_error = None,
                    _ => {}
                }
                kept.status = Some(ev.clone());
                kept.failure = None;
            }
            Some("approve_request" | "needs_you") => kept.question = Some(ev.clone()),
            Some("closed") if kept.question.as_ref().is_some_and(|q| q["id"] == ev["id"]) => {
                kept.question = None;
            }
            Some("result") => kept.goal_under_way = false,
            Some("error") => match ev["error"].as_str() {
                Some("device") => kept.device_error = Some(ev.clone()),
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
        [
            &kept.status,
            &kept.question,
            &kept.device_error,
            &kept.settings_error,
            &kept.failure,
        ]
        .into_iter()
        .flatten()
        .cloned()
        .collect()
    }

    pub fn goal_under_way(&self) -> bool {
        lock(&self.0).goal_under_way
    }

    /// The program is gone, and with it its goal and its question. Returns what the windows have to be told, in the
    /// program's own words, since it can no longer say it.
    fn program_ended(&self) -> Vec<Value> {
        let mut kept = lock(&self.0);
        kept.goal_under_way = false;
        let closed = kept
            .question
            .take()
            .map(|q| json!({ "t": "closed", "id": q["id"], "how": "cancelled" }));
        if let Some(status) = &mut kept.status {
            status["state"] = json!("offline");
            status["goal"] = Value::Null;
            for flag in ["paused", "watching", "takeover"] {
                status[flag] = json!(false);
            }
        }
        closed.into_iter().chain(kept.status.clone()).collect()
    }

    /// Unlike a `failed` from the program itself, which is about one goal, this is kept for windows that open late.
    fn program_failed(&self, error: &Value) {
        lock(&self.0).failure = Some(error.clone());
    }

    /// The program is meant to be off, so it does not matter any more why it did not run.
    fn stopped(&self) {
        lock(&self.0).failure = None;
    }

    fn clear(&self) {
        *lock(&self.0) = Kept::default();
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
            .ok_or("computer use is not running")?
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
}

impl ComputerUseManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts the engine, and starts it again when it ends by itself, except for wrong settings. An engine from an
    /// earlier call is stopped first, which can block for some seconds.
    pub fn start(&self, app: AppHandle, spawn: CuSpawn) {
        self.start_with(spawn, restart_backoff, move |ev| {
            if let Some(prompts) = app.try_state::<AuxiliaryPromptState>() {
                keep_prompt(&prompts, ev);
            }
            let _ = app.emit_to(receiver(ev), CU_EVENT_NAME, ev);
        });
    }

    /// `start` with the pause before each restart and the receiver of the events given by the caller.
    fn start_with(
        &self,
        spawn: CuSpawn,
        pause: impl Fn(u32) -> Duration + Send + 'static,
        emit: impl Fn(&Value) + Send + 'static,
    ) {
        let _changing = lock(&self.changing);
        self.stop_run(QUIT_TIMEOUT);
        self.reports.clear();
        let run = Arc::new(Run::default());
        *lock(&self.run) = Some(Arc::clone(&run));
        let reports = Arc::clone(&self.reports);
        thread::spawn(move || {
            keep_running(&run, &reports, &spawn, pause, emit);
            run.change(|p| p.finished = true);
        });
    }

    /// Asks the engine to quit, waits up to `timeout`, then kills it. It is not started again. Blocks.
    pub fn stop(&self, timeout: Duration) {
        let _changing = lock(&self.changing);
        self.stop_run(timeout);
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
        run.ok_or("computer use is not running")?.send(&cmd)
    }

    pub fn snapshot(&self) -> Vec<Value> {
        self.reports.list()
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

/// The live picture, and where its text boxes are, is for the main window only. This holds because each page listens
/// under its own label (`listenAs` in window.ts): a listener without one gets everything.
fn receiver(ev: &Value) -> EventTarget {
    match ev["t"].as_str() {
        Some("picture" | "fields" | "focus") => EventTarget::labeled(MAIN_WINDOW_LABEL),
        _ => EventTarget::any(),
    }
}

/// Keeps the open question for the window that shows it, so that its content comes from the engine and not from
/// another window.
fn keep_prompt(prompts: &AuxiliaryPromptState, ev: &Value) {
    match ev["t"].as_str() {
        Some("approve_request") => prompts.set(CU_APPROVE_WINDOW_LABEL, Some(ev.clone())),
        Some("needs_you") => prompts.set(CU_NEEDS_YOU_WINDOW_LABEL, Some(ev.clone())),
        Some("closed") => {
            for label in [CU_APPROVE_WINDOW_LABEL, CU_NEEDS_YOU_WINDOW_LABEL] {
                if prompts.get(label).is_some_and(|q| q["id"] == ev["id"]) {
                    prompts.clear(label);
                }
            }
        }
        _ => {}
    }
}

/// Which messages each window may send to the engine. `quit` never comes from a window: Rust owns the engine's
/// lifecycle.
pub fn cu_allowed_for_window(label: &str, t: &str) -> bool {
    match label {
        MAIN_WINDOW_LABEL => matches!(
            t,
            "goal" | "stop_agent" | "pause" | "resume" | "apps" | "watch" | "drawn"
        ),
        CU_APPROVE_WINDOW_LABEL => t == "approve",
        CU_NEEDS_YOU_WINDOW_LABEL => t == "needs_you_answer",
        _ => false,
    }
}

fn check_command(label: &str, cmd: &Value) -> Result<(), String> {
    let t = cmd["t"].as_str().ok_or("missing message type")?;
    if !cu_allowed_for_window(label, t) {
        return Err(format!("message '{t}' is not allowed from this window"));
    }
    // There is no "always": every action is asked for on its own.
    if t == "approve" && !matches!(cmd["decision"].as_str(), Some("once" | "deny")) {
        return Err("decision must be 'once' or 'deny'".to_string());
    }
    if t == "watch" && !cmd["on"].is_boolean() {
        return Err("on must be true or false".to_string());
    }
    if t == "drawn" && !cmd["n"].is_u64() {
        return Err("n must be a whole number".to_string());
    }
    Ok(())
}

#[tauri::command]
pub fn cu_send(
    window: tauri::Window,
    manager: State<'_, ComputerUseManager>,
    cmd: Value,
) -> Result<(), String> {
    check_command(window.label(), &cmd)?;
    manager.send(cmd)
}

/// What the engine said last, for a window that started listening after it was sent.
#[tauri::command]
pub fn cu_snapshot(manager: State<'_, ComputerUseManager>) -> Vec<Value> {
    manager.snapshot()
}

fn keep_running(
    run: &Run,
    reports: &CuReports,
    spawn: &CuSpawn,
    pause: impl Fn(u32) -> Duration,
    emit: impl Fn(&Value),
) {
    let report = |ev: &Value| {
        reports.record(ev);
        emit(ev);
    };
    let failed = |what: &str, detail: &str| {
        let detail = without_keys(detail, &spawn.env);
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
                let exit = read_until_exit(run, &output, &mut last_stderr, &mut attempt, &report);
                *lock(&run.program) = None;
                reports.program_ended().iter().for_each(&emit);
                if run.stopping() {
                    return;
                }
                let code = exit.and_then(|e| e.code());
                if code == Some(WRONG_SETTINGS) {
                    report(&json!({ "t": "error", "error": "settings", "detail": last_stderr }));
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

/// The last words of a program can quote what it was given, such as a header with a key in it.
fn without_keys(detail: &str, env: &[(String, String)]) -> String {
    env.iter()
        .filter(|(_, key)| !key.is_empty())
        .fold(detail.to_string(), |detail, (_, key)| {
            detail.replace(key, "(hidden)")
        })
}

enum Output {
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
}

/// Starts the program and the threads at its pipes, each of which ends with its pipe.
fn start_program(run: &Run, spawn: &CuSpawn) -> std::io::Result<Receiver<Output>> {
    let mut command = Command::new(&spawn.program);
    command
        .args(&spawn.args)
        .envs(spawn.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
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

/// Passes on whole lines, so that the last one is not cut where a read happened to end.
fn read_stderr(stderr: impl Read, output: &SyncSender<Output>) {
    let mut stderr = BufReader::new(stderr);
    loop {
        let mut line = Vec::new();
        match (&mut stderr)
            .take(MAX_STDERR_LINE)
            .read_until(b'\n', &mut line)
        {
            Ok(1..) if output.send(Output::Stderr(line)).is_ok() => {}
            _ => break,
        }
    }
}

/// Reports what the program says until it has ended. The end is that of the program, not of its output: a helper that
/// it left behind can keep that open.
fn read_until_exit(
    run: &Run,
    output: &Receiver<Output>,
    last_stderr: &mut String,
    attempt: &mut u32,
    report: &impl Fn(&Value),
) -> Option<ExitStatus> {
    let mut parser = JsonLineParser::new();
    let mut handle = |out: Output| match out {
        Output::Stderr(line) => remember_stderr(last_stderr, &line),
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
fn signal(exit: ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(&exit)
}

#[cfg(not(unix))]
fn signal(_: ExitStatus) -> Option<i32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::mpsc::{channel, Receiver};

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
    fn a_goal_is_under_way_until_its_result() {
        let result = json!({ "t": "result", "ok": true });
        for state in ["agent", "needs_you"] {
            let reports = CuReports::default();
            reports.record(&status("ready"));
            assert!(!reports.goal_under_way());
            reports.record(&status(state));
            assert!(reports.goal_under_way(), "{state}");
            reports.record(&status("ready"));
            assert!(reports.goal_under_way(), "{state}, then ready");
            reports.record(&result);
            assert!(!reports.goal_under_way(), "{state}, then result");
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
            ("pause", "main"),
            ("resume", "main"),
            ("apps", "main"),
            ("watch", "main"),
            ("drawn", "main"),
            ("approve", "cu-approve"),
            ("needs_you_answer", "cu-needs-you"),
        ] {
            for label in WINDOWS {
                assert_eq!(
                    cu_allowed_for_window(label, t),
                    label == sender,
                    "{t} from {label}"
                );
            }
        }
        for t in [
            "quit",
            "takeover",
            "mouse",
            "wheel",
            "key",
            "text",
            "from_a_later_version",
            "",
        ] {
            for label in WINDOWS {
                assert!(!cu_allowed_for_window(label, t), "{t} from {label}");
            }
        }
    }

    #[test]
    fn a_message_is_checked_before_it_is_sent() {
        for decision in ["once", "deny"] {
            let cmd = json!({ "t": "approve", "id": "1", "decision": decision });
            assert_eq!(check_command("cu-approve", &cmd), Ok(()));
            assert!(check_command("main", &cmd).is_err());
        }
        for decision in [json!("always"), json!("Once"), json!(["once"]), Value::Null] {
            let cmd = json!({ "t": "approve", "id": "1", "decision": decision });
            assert!(check_command("cu-approve", &cmd).is_err(), "{cmd}");
        }
        assert!(check_command("cu-approve", &json!({ "t": "approve", "id": "1" })).is_err());

        assert_eq!(check_command("main", &json!({ "t": "apps" })), Ok(()));
        assert!(check_command("main", &json!({ "t": "quit" })).is_err());
        for untyped in [json!({}), json!({ "t": 1 }), json!("goal"), Value::Null] {
            assert!(check_command("main", &untyped).is_err(), "{untyped}");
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
            assert_eq!(check_command("main", &good), Ok(()), "{good}");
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
            assert!(check_command("main", &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_live_picture_goes_to_the_main_window_only() {
        for live in live_events() {
            assert_eq!(receiver(&live), EventTarget::labeled("main"), "{live}");
        }
        for ev in [status("ready"), question("1"), json!("no type")] {
            assert_eq!(receiver(&ev), EventTarget::any(), "{ev}");
        }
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
        let help = json!({ "t": "needs_you", "id": "2", "kind": "question", "text": "Which?", "seconds": 600 });
        keep_prompt(&prompts, &question("1"));
        keep_prompt(&prompts, &status("needs_you"));
        assert_eq!(prompts.get("cu-approve"), Some(question("1")));
        assert_eq!(prompts.get("cu-needs-you"), None);

        // A late `closed` of an earlier question leaves the open one alone.
        keep_prompt(
            &prompts,
            &json!({ "t": "closed", "id": "0", "how": "answered" }),
        );
        assert_eq!(prompts.get("cu-approve"), Some(question("1")));
        keep_prompt(
            &prompts,
            &json!({ "t": "closed", "id": "1", "how": "answered" }),
        );
        assert_eq!(prompts.get("cu-approve"), None);

        keep_prompt(&prompts, &help);
        assert_eq!(prompts.get("cu-needs-you"), Some(help));
        keep_prompt(
            &prompts,
            &json!({ "t": "closed", "id": "2", "how": "timed_out" }),
        );
        assert_eq!(prompts.get("cu-needs-you"), None);
        // The windows of the other engine have questions of their own.
        assert_eq!(prompts.get("approve"), None);
        assert_eq!(prompts.get("needs-you"), None);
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
            failed("exit code 1: plan6: made up failure")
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
            json!({ "t": "error", "error": "settings", "detail": "usage: fake-plan6.mjs [--config file] host" })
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
}
