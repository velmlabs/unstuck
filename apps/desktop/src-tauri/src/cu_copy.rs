//! Copies the shared folder of a phone with the engine's own `plan6 files`, one copy per phone at a time. What that
//! program says holds names of files and folders: it is for the person only and never goes into a log.

use std::collections::BTreeMap;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::adb::without_console;
use crate::computer_use::{hide_serial, lock, read_lines, signal, CuSpawn, DRAIN, KILL_WAIT, POLL};
use crate::sidecar::{exit_detail, remember_stderr};

/// A copy that takes longer is ended.
const MOST_TIME: Duration = Duration::from_secs(30 * 60);
const TOO_LONG: &str =
    "Copying took longer than 30 minutes, so it was ended. The rest is copied next time.";
/// So many files that were left out are named; the others are counted.
const MOST_SKIPPED: usize = 100;
/// Letters of one of those.
const MOST_LETTERS: usize = 300;

/// What a copy did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Copied {
    pub to_phone: u32,
    pub from_phone: u32,
    /// Files that had changed on both sides.
    pub kept_both: u32,
    /// Which files were left out, and why.
    pub skipped: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum CopyError {
    Cancelled,
    /// A copy or a goal is under way.
    Busy,
    /// Why, for the person only.
    Failed(String),
}

/// What `plan6 files` says when it has ended well.
pub fn parse(output: &str) -> Copied {
    let mut copied = Copied::default();
    let mut left_out = 0;
    for line in output.lines() {
        if line.starts_with("sent ") {
            copied.to_phone += 1;
        } else if line.starts_with("fetched ") {
            copied.from_phone += 1;
        } else if line.starts_with("changed on both sides, kept both: ") {
            copied.kept_both += 1;
        } else if let Some(what) = line.strip_prefix("not copied: ") {
            left_out += 1;
            if left_out <= MOST_SKIPPED {
                copied
                    .skipped
                    .push(what.chars().take(MOST_LETTERS).collect());
            }
        }
    }
    if left_out > MOST_SKIPPED {
        let more = left_out - MOST_SKIPPED;
        copied.skipped.push(format!("and {more} more"));
    }
    copied
}

/// The copies that are under way, by the ids of their phones.
#[derive(Default)]
pub struct Copies {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    turns: BTreeMap<String, Arc<Current>>,
    /// The app is about to end: nothing is copied any more.
    closed: bool,
}

/// One copy, for whoever may end it.
#[derive(Default)]
pub(crate) struct Current {
    cancelled: AtomicBool,
    /// While it runs.
    program: Mutex<Option<Child>>,
}

impl Current {
    /// Does not wait until the program is gone.
    pub fn cancel(&self) {
        self.cancelled.store(true, SeqCst);
        if let Some(program) = lock(&self.program).as_mut() {
            kill(program);
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(SeqCst)
    }
}

/// With its `adb`, which could go on for as long as a large file takes. adb's own server is not in its group.
#[cfg(unix)]
fn kill(program: &mut Child) {
    use rustix::process::{kill_process_group, Pid, Signal};
    if let Some(group) = i32::try_from(program.id()).ok().and_then(Pid::from_raw) {
        let _ = kill_process_group(group, Signal::KILL);
    }
    let _ = program.kill();
}

/// As with the engine, an `adb` that it has just started ends by itself.
#[cfg(not(unix))]
fn kill(program: &mut Child) {
    let _ = program.kill();
}

/// The right to copy for one phone, until it is dropped.
pub(crate) struct Turn {
    copies: Arc<Copies>,
    device: String,
    pub current: Arc<Current>,
}

impl Copies {
    /// Blocks until the copy has ended. `spawn` runs `plan6 --config copy.toml files`.
    pub fn run(self: &Arc<Self>, device: &str, spawn: &CuSpawn) -> Result<Copied, CopyError> {
        self.begin(device).ok_or(CopyError::Busy)?.run(spawn)
    }

    /// `None` while another copy for this phone is under way.
    pub(crate) fn begin(self: &Arc<Self>, device: &str) -> Option<Turn> {
        self.wait(device, || false)
    }

    /// Waits for the copy that is under way, as long as `wanted`; `wake` has that asked again.
    pub(crate) fn wait(self: &Arc<Self>, device: &str, wanted: impl Fn() -> bool) -> Option<Turn> {
        let is_taken = |state: &mut State| !state.closed && state.turns.contains_key(device);
        let mut state = self
            .changed
            .wait_while(lock(&self.state), |state| is_taken(state) && wanted())
            .unwrap_or_else(PoisonError::into_inner);
        if state.closed || is_taken(&mut state) {
            return None;
        }
        let current = Arc::<Current>::default();
        state.turns.insert(device.into(), Arc::clone(&current));
        Some(Turn {
            copies: Arc::clone(self),
            device: device.into(),
            current,
        })
    }

    pub(crate) fn wake(&self) {
        // Whoever waits has either not asked yet, or waits by now.
        let _state = lock(&self.state);
        self.changed.notify_all();
    }

    fn current(&self, device: &str) -> Option<Arc<Current>> {
        lock(&self.state).turns.get(device).cloned()
    }

    /// Ends the copy of that phone, without waiting for it.
    pub fn cancel(&self, device: &str) {
        if let Some(current) = self.current(device) {
            current.cancel();
        }
    }

    /// `cancel`, then waits a little until its program is gone.
    pub(crate) fn stop(&self, device: &str) {
        let Some(current) = self.current(device) else {
            return;
        };
        current.cancel();
        let runs = |_: &mut State| lock(&current.program).is_some();
        let _ = self
            .changed
            .wait_timeout_while(lock(&self.state), KILL_WAIT, runs);
    }

    pub fn is_running(&self, device: &str) -> bool {
        self.current(device).is_some()
    }

    pub(crate) fn is_closed(&self) -> bool {
        lock(&self.state).closed
    }

    /// With `true` nothing is copied any more, and what is under way ends.
    pub(crate) fn close(&self, closed: bool) {
        let mut state = lock(&self.state);
        state.closed = closed;
        if closed {
            state.turns.values().for_each(|current| current.cancel());
        }
        self.changed.notify_all();
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        lock(&self.copies.state).turns.remove(&self.device);
        self.copies.changed.notify_all();
    }
}

enum Said {
    Output(Vec<u8>),
    Error(Vec<u8>),
}

fn start(spawn: &CuSpawn) -> std::io::Result<(Child, Receiver<Said>)> {
    let mut command = Command::new(&spawn.program);
    command
        .args(&spawn.args)
        .envs(spawn.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(path) = &spawn.path {
        command.env("PATH", path);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    without_console(&mut command);
    let mut child = command.spawn()?;
    let (tx, said) = sync_channel(64);
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        thread::spawn(move || read_lines(stdout, |line| tx.send(Said::Output(line)).is_ok()));
    }
    if let Some(stderr) = child.stderr.take() {
        thread::spawn(move || read_lines(stderr, |line| tx.send(Said::Error(line)).is_ok()));
    }
    Ok((child, said))
}

impl Turn {
    pub fn is_cancelled(&self) -> bool {
        self.current.is_cancelled()
    }

    /// Blocks until the copy has ended.
    pub fn run(&self, spawn: &CuSpawn) -> Result<Copied, CopyError> {
        self.run_within(spawn, MOST_TIME)
    }

    fn run_within(&self, spawn: &CuSpawn, limit: Duration) -> Result<Copied, CopyError> {
        let failed = |why: &str| Err(CopyError::Failed(hide_serial(why, spawn)));
        let said = {
            let mut program = lock(&self.current.program);
            // Under that lock, so that `cancel` finds either the program or nobody who starts one.
            if self.is_cancelled() {
                return Err(CopyError::Cancelled);
            }
            match start(spawn) {
                Ok((child, said)) => {
                    *program = Some(child);
                    said
                }
                Err(e) => return failed(&e.to_string()),
            }
        };
        let (mut output, mut last_error) = (String::new(), String::new());
        let mut hear = |said: Said| match said {
            Said::Output(line) => output += &String::from_utf8_lossy(&line),
            Said::Error(line) => remember_stderr(&mut last_error, &line),
        };
        let deadline = Instant::now() + limit;
        let mut gone_by = None;
        let exit = loop {
            match said.recv_timeout(POLL) {
                Ok(said) => hear(said),
                Err(RecvTimeoutError::Timeout) => {}
                // Both pipes are closed; the program itself ends at any moment.
                Err(RecvTimeoutError::Disconnected) => thread::sleep(Duration::from_millis(10)),
            }
            let mut program = lock(&self.current.program);
            let Some(child) = program.as_mut() else {
                break None;
            };
            match child.try_wait() {
                Ok(None) => {}
                // No longer there for `cancel`: its number can belong to another program soon.
                exit => {
                    *program = None;
                    break exit.ok().flatten();
                }
            }
            let now = Instant::now();
            if gone_by.is_none() && (now >= deadline || self.is_cancelled()) {
                kill(child);
                gone_by = Some(now + KILL_WAIT);
            }
            if gone_by.is_some_and(|gone_by| now >= gone_by) {
                // It hangs in a disk that does not answer. Nobody waits for it but this.
                if let Some(mut child) = program.take() {
                    thread::spawn(move || child.wait());
                }
                break None;
            }
        };
        self.copies.wake();
        if self.is_cancelled() {
            return Err(CopyError::Cancelled);
        }
        if gone_by.is_some() {
            return failed(TOO_LONG);
        }
        // A program that it left behind can keep the pipes open.
        let deadline = Instant::now() + DRAIN;
        while let Ok(said) = said.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            hear(said);
        }
        if !exit.is_some_and(|exit| exit.success()) {
            if last_error.is_empty() {
                last_error = exit_detail(exit.and_then(|e| e.code()), exit.and_then(signal), "");
            }
            return failed(&last_error);
        }
        Ok(parse(&hide_serial(&output, spawn)))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::channel;

    use crate::cu_link::tests::has_node;

    const PATIENCE: Duration = Duration::from_secs(20);
    /// Tells the test that it runs, and ends as the test says. The connection is closed when the program is gone.
    const PROGRAM: &str = "const s = require('node:net').connect(+process.argv[1]); let t = '';
        if (process.argv[2]) require('node:child_process').spawn(process.execPath,
            ['-e', 'require(\"node:net\").connect(+process.argv[1])', process.argv[1]], { stdio: 'inherit' });
        s.on('data', (d) => (t += d));
        s.on('end', () => { const { out, err, code } = JSON.parse(t);
            process.stdout.write(out); process.stderr.write(err); process.exitCode = code; });
        s.on('error', () => process.exit(9));";

    /// Stands in for `plan6 files`.
    pub struct Copier {
        port: u16,
        started: Receiver<TcpStream>,
    }

    /// A stand-in that runs.
    pub struct Copying(TcpStream);

    impl Copier {
        pub fn new() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let (tx, started) = channel();
            thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    if tx.send(stream).is_err() {
                        break;
                    }
                }
            });
            Self { port, started }
        }

        pub fn spawn(&self) -> CuSpawn {
            CuSpawn {
                program: "node".into(),
                args: ["-e", PROGRAM, &self.port.to_string()]
                    .map(String::from)
                    .into(),
                env: vec![],
                path: None,
                serial: Some("SERIAL1".into()),
            }
        }

        pub fn started(&self) -> Copying {
            let stream = self.started.recv_timeout(PATIENCE).expect("a copy");
            stream.set_read_timeout(Some(PATIENCE)).unwrap();
            Copying(stream)
        }

        pub fn none_started(&self) -> bool {
            self.started.try_recv().is_err()
        }
    }

    impl Copying {
        pub fn end(self, out: &str, err: &str, code: i32) {
            let end = serde_json::json!({ "out": out, "err": err, "code": code });
            let mut stream = self.0;
            stream.write_all(end.to_string().as_bytes()).unwrap();
            stream.shutdown(std::net::Shutdown::Write).unwrap();
        }

        /// Waits until the program is gone.
        pub fn wait_gone(mut self) {
            match self.0.read(&mut [0; 1]) {
                Ok(0) => {}
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                other => panic!("it still runs: {other:?}"),
            }
        }
    }

    #[test]
    fn what_the_program_says_is_counted() {
        let said = "sent Unstuck/a b.jpg\r\nsent Unstuck/c\nfetched Unstuck/d\n\
            changed on both sides, kept both: Unstuck/n.txt and Unstuck/n (phone).txt\n\
            not copied: \"Unstuck/we:ird\": its name does not work on every system\n\
            sentences are no files\neverything is the same already\n\u{fffd}\n";
        let copied = Copied {
            to_phone: 2,
            from_phone: 1,
            kept_both: 1,
            skipped: vec!["\"Unstuck/we:ird\": its name does not work on every system".into()],
        };
        assert_eq!(parse(said), copied);
        assert_eq!(parse("everything is the same already\n"), Copied::default());
        assert_eq!(parse(""), Copied::default());

        let many = parse(&"not copied: a: b\n".repeat(MOST_SKIPPED + 7));
        assert_eq!(many.skipped.len(), MOST_SKIPPED + 1);
        assert_eq!(many.skipped[MOST_SKIPPED], "and 7 more");
        let long = parse(&format!("not copied: {}\n", "é".repeat(5000)));
        assert_eq!(long.skipped[0].chars().count(), MOST_LETTERS);
    }

    #[test]
    fn a_long_output_is_read_to_its_end() {
        if !has_node() {
            return;
        }
        let (copies, copier) = (Arc::new(Copies::default()), Copier::new());
        let spawn = copier.spawn();
        let copied = thread::scope(|scope| {
            let copy = scope.spawn(|| copies.run("phone-1", &spawn));
            let copying = copier.started();
            assert!(copies.is_running("phone-1") && !copies.is_running("phone-2"));
            // One at a time for each phone.
            assert_eq!(copies.run("phone-1", &spawn), Err(CopyError::Busy));
            assert!(copies.begin("phone-2").is_some());
            let lines = "sent Unstuck/a photo with a long name.jpg\nwhat is this\n".repeat(5000);
            copying.end(&format!("{lines}fetched last"), "", 0);
            copy.join().unwrap().unwrap()
        });
        assert_eq!((copied.to_phone, copied.from_phone), (5000, 1));
        assert!(!copies.is_running("phone-1"));
        assert!(copier.none_started());
    }

    #[test]
    fn an_error_is_told_without_the_serial() {
        if !has_node() {
            return;
        }
        let (copies, copier) = (Arc::new(Copies::default()), Copier::new());
        let spawn = copier.spawn();
        thread::scope(|scope| {
            let copy = scope.spawn(|| copies.run("phone-1", &spawn));
            let error = "first\nplan6: adb: device 'SERIAL1' not found\n";
            copier.started().end("sent Unstuck/a\n", error, 2);
            let error = "plan6: adb: device '(hidden)' not found";
            assert_eq!(copy.join().unwrap(), Err(CopyError::Failed(error.into())));

            // Without a word.
            let copy = scope.spawn(|| copies.run("phone-1", &spawn));
            copier.started().end("", "", 3);
            assert_eq!(
                copy.join().unwrap(),
                Err(CopyError::Failed("exit code 3".into()))
            );

            let copy = scope.spawn(|| copies.run("phone-1", &spawn));
            let named = "not copied: Unstuck/a: SERIAL1 offline\n";
            copier.started().end(named, "", 0);
            assert_eq!(
                copy.join().unwrap().unwrap().skipped,
                ["Unstuck/a: (hidden) offline"]
            );
        });
        let missing = CuSpawn {
            program: "/no/such/program".into(),
            ..copier.spawn()
        };
        assert!(matches!(
            copies.run("phone-1", &missing),
            Err(CopyError::Failed(_))
        ));
    }

    #[test]
    fn a_copy_is_ended_with_the_programs_that_it_started() {
        if !has_node() {
            return;
        }
        let (copies, copier) = (Arc::new(Copies::default()), Copier::new());
        let spawn = copier.spawn();
        thread::scope(|scope| {
            // On Windows, as with the engine, only the program itself.
            let mut two = copier.spawn();
            if cfg!(unix) {
                two.args.push("with another one".into());
            }
            let copies = &copies;
            let copy = scope.spawn(move || copies.run("phone-1", &two));
            let copying = copier.started();
            let other = cfg!(unix).then(|| copier.started());
            copies.stop("phone-1");
            assert_eq!(copy.join().unwrap(), Err(CopyError::Cancelled));
            copying.wait_gone();
            if let Some(other) = other {
                other.wait_gone();
            }
        });
        // One that was ended before its program started starts none.
        let turn = copies.begin("phone-1").unwrap();
        copies.cancel("phone-1");
        assert!(turn.is_cancelled());
        assert_eq!(turn.run(&spawn), Err(CopyError::Cancelled));
        assert!(copier.none_started());
        drop(turn);

        let turn = copies.begin("phone-1").unwrap();
        let ended = turn.run_within(&spawn, Duration::ZERO);
        assert_eq!(ended, Err(CopyError::Failed(TOO_LONG.into())));
    }

    #[test]
    fn who_waits_gets_the_next_turn_or_gives_up() {
        let copies = Arc::new(Copies::default());
        let wanted = AtomicBool::new(true);
        // Waits with `wanted`, and does `meanwhile` once it was asked for that.
        let wait = |meanwhile: &dyn Fn()| {
            let (asked, was_asked) = channel();
            thread::scope(|scope| {
                let (copies, wanted) = (&copies, &wanted);
                let next = scope.spawn(move || {
                    let wants = || {
                        let _ = asked.send(());
                        wanted.load(SeqCst)
                    };
                    copies.wait("phone-1", wants).is_some()
                });
                was_asked.recv_timeout(PATIENCE).expect("it waits");
                meanwhile();
                next.join().unwrap()
            })
        };
        let first = Mutex::new(copies.begin("phone-1"));
        assert!(wait(&|| *lock(&first) = None));
        let _first = copies.begin("phone-1").unwrap();
        let give_up = || {
            wanted.store(false, SeqCst);
            copies.wake();
        };
        assert!(!wait(&give_up));
    }

    #[test]
    fn nothing_is_copied_when_the_app_ends() {
        let copies = Arc::new(Copies::default());
        let turn = copies.begin("phone-1").unwrap();
        copies.close(true);
        assert!(turn.is_cancelled());
        drop(turn);
        assert!(copies.begin("phone-1").is_none());
        assert!(copies.wait("phone-1", || true).is_none());
        copies.close(false);
        assert!(copies.begin("phone-1").is_some());
    }
}
