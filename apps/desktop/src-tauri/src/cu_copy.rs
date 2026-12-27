//! Copies the shared folder of a phone with the engine's own `plan6 files`, one copy per phone at a time. What that
//! program says holds names of files and folders: it is for the person only and never goes into a log.

use std::collections::BTreeMap;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::adb::without_console;
use crate::computer_use::{hide_serial, lock, read_lines, signal, CuSpawn, DRAIN, KILL_WAIT, POLL};
use crate::sidecar::{exit_detail, remember_stderr};

pub mod record;
pub mod sides;
mod tree;
mod trouble;

use record::Record;
use sides::{Look, Sides};
use tree::Tree;
pub use trouble::Trouble;
pub(crate) use trouble::{odd_reason, trouble};

/// How often to look whether a copy goes on, and whether there is space. That is asked of the phone, too.
const LOOK: Duration = Duration::from_secs(5);
/// A copy in which nothing has moved for this long is ended.
const STILL: Duration = Duration::from_secs(5 * 60);
/// So long a phone that is there may not say whether anything moves, however long that is in the end.
const UNSURE: Duration = Duration::from_secs(30 * 60);
/// So long both sides are asked after a copy that did not end well, before nobody can know what is true.
const ASK: Duration = Duration::from_secs(3);
/// The program puts this into its list of files that were left out, but none was.
const NOT_LISTED: &str =
    "the phone could not list the new files yet; apps may show them only later";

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
    Because(Trouble),
    /// Why, in the words of the program, for the person only.
    Failed(String),
}

/// How to copy a shared folder.
pub struct Job {
    pub spawn: CuSpawn,
    /// What is on both sides. The program does not notice everything.
    pub sides: Arc<dyn Sides>,
    pub record: Record,
}

/// What `plan6 files` says when it has ended well.
pub fn parse(output: &str) -> Copied {
    let mut copied = Copied::default();
    for line in output.lines() {
        if line.starts_with("sent ") {
            copied.to_phone += 1;
        } else if line.starts_with("fetched ") {
            copied.from_phone += 1;
        } else if line.starts_with("changed on both sides, kept both: ") {
            copied.kept_both += 1;
        } else if let Some(what) = line
            .strip_prefix("not copied: ")
            .filter(|what| *what != NOT_LISTED)
        {
            copied.skipped.push(what.into());
        }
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
    program: Mutex<Option<Tree>>,
}

impl Current {
    /// Does not wait until the program is gone.
    pub fn cancel(&self) {
        self.cancelled.store(true, SeqCst);
        if let Some(program) = lock(&self.program).as_mut() {
            program.kill();
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(SeqCst)
    }
}

/// The right to copy for one phone, until it is dropped.
pub(crate) struct Turn {
    copies: Arc<Copies>,
    device: String,
    pub current: Arc<Current>,
    forgot: AtomicBool,
}

/// How long a copy may go on.
struct Limits {
    look: Duration,
    still: Duration,
    unsure: Duration,
}

const LIMITS: Limits = Limits {
    look: LOOK,
    still: STILL,
    unsure: UNSURE,
};

impl Copies {
    /// Blocks until the copy has ended.
    pub fn run(self: &Arc<Self>, device: &str, job: Job) -> Result<Copied, CopyError> {
        self.begin(device).ok_or(CopyError::Busy)?.run(job)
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
            forgot: AtomicBool::new(false),
        })
    }

    pub(crate) fn wake(&self) {
        // Whoever waits has either not asked yet, or waits by now.
        let _state = lock(&self.state);
        self.changed.notify_all();
    }

    pub(crate) fn current(&self, device: &str) -> Option<Arc<Current>> {
        lock(&self.state).turns.get(device).cloned()
    }

    /// Ends the copy of that phone, and waits a little until its program is gone.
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

fn start(spawn: &CuSpawn) -> std::io::Result<(Tree, Receiver<Said>)> {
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
    without_console(&mut command);
    let mut tree = Tree::start(&mut command)?;
    let child = tree.program();
    let (tx, said) = sync_channel(64);
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        thread::spawn(move || read_lines(stdout, |line| tx.send(Said::Output(line)).is_ok()));
    }
    if let Some(stderr) = child.stderr.take() {
        thread::spawn(move || read_lines(stderr, |line| tx.send(Said::Error(line)).is_ok()));
    }
    Ok((tree, said))
}

/// Looks at both sides until nobody listens. A look can hang in a disk that does not answer, so nobody waits for it.
fn watch(sides: &Arc<dyn Sides>, every: Duration) -> Receiver<Look> {
    let sides = Arc::clone(sides);
    let (tx, looks) = sync_channel(1);
    thread::spawn(move || {
        while tx.send(sides.look()).is_ok() {
            thread::sleep(every);
        }
    });
    looks
}

impl Turn {
    pub fn is_cancelled(&self) -> bool {
        self.current.is_cancelled()
    }

    /// Whether something that was known of the files was forgotten: then one that was deleted on one side may come back.
    pub fn has_forgotten(&self) -> bool {
        self.forgot.load(SeqCst)
    }

    /// Blocks until the copy has ended. Then what the program noted about it counts only if it can be true.
    pub fn run(&self, job: Job) -> Result<Copied, CopyError> {
        self.run_within(job, &LIMITS)
    }

    fn run_within(&self, job: Job, limits: &Limits) -> Result<Copied, CopyError> {
        let Job {
            spawn,
            sides,
            record,
        } = job;
        let wanted = || !self.is_cancelled();
        let because = |why| match self.is_cancelled() {
            true => CopyError::Cancelled,
            false => CopyError::Because(why),
        };
        if let Err(why) = sides.before(&wanted) {
            record.end(true);
            return Err(because(why));
        }
        self.forgot.fetch_or(record.is_anew, SeqCst);

        let mut copied = self.copy(&spawn, &sides, limits);
        let checked = match &copied {
            Ok(done) => {
                let sent = done.to_phone + done.kept_both > 0 || !done.skipped.is_empty();
                trouble::went_away(done).map_or_else(|| sides.after(sent, &wanted), Err)
            }
            // Nothing was noted, so what is known from before is still true.
            Err(_) if !record.is_changed() => {
                record.end(true);
                return copied;
            }
            Err(CopyError::Because(why @ (Trouble::PhoneFull | Trouble::ComputerFull))) => {
                Err(*why)
            }
            Err(_) => {
                let since = Instant::now();
                sides.after(true, &|| since.elapsed() < ASK)
            }
        };
        match checked {
            Ok(doubtful) => {
                let is_cut = record.forget_cut();
                let mut named = record.forget_files(&doubtful);
                if let Ok(done) = &mut copied {
                    record.told();
                    // First, since not all of them are shown.
                    let left_out = |file: &mut String| *file += &format!(": {}", trouble::DOUBTFUL);
                    named.iter_mut().for_each(left_out);
                    done.skipped.splice(0..0, named);
                    if is_cut {
                        copied = Err(because(Trouble::Cut));
                    }
                }
                record.end(true);
            }
            Err(why) => {
                let is_true = !record.is_changed();
                self.forgot.fetch_or(!is_true, SeqCst);
                record.end(is_true);
                copied = copied.and(Err(because(why)));
            }
        }
        if self.is_cancelled() {
            return Err(CopyError::Cancelled);
        }
        copied
    }

    fn copy(
        &self,
        spawn: &CuSpawn,
        sides: &Arc<dyn Sides>,
        limits: &Limits,
    ) -> Result<Copied, CopyError> {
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
        let looks = watch(sides, limits.look);
        let (mut signs, mut moved) = ([None, None], Instant::now());
        // When it was sure that something moved. `moved` is later while the phone does not say.
        let mut sure = moved;
        let (mut is_unsure, mut why, mut gone_by) = (false, None, None);
        let exit = loop {
            match said.recv_timeout(POLL) {
                Ok(said) => hear(said),
                Err(RecvTimeoutError::Timeout) => {}
                // Both pipes are closed; the program itself ends at any moment.
                Err(RecvTimeoutError::Disconnected) => thread::sleep(Duration::from_millis(10)),
            }
            for look in looks.try_iter() {
                why = why.or(look.trouble);
                is_unsure = look.is_unsure;
                if is_unsure && sure.elapsed() < limits.unsure {
                    moved = Instant::now();
                }
                for (sign, new) in signs.iter_mut().zip(look.signs) {
                    if new.is_some() && *sign != new {
                        if sign.is_some() {
                            moved = Instant::now();
                            sure = moved;
                        }
                        *sign = new;
                    }
                }
            }
            if is_unsure && sure.elapsed() >= limits.unsure {
                why = why.or(Some(Trouble::NoSign));
            } else if moved.elapsed() >= limits.still {
                why = why.or(Some(Trouble::StoodStill));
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
            if gone_by.is_none() && (why.is_some() || self.is_cancelled()) {
                child.kill();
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
        if let (Some(_), Some(why)) = (gone_by, why) {
            return Err(CopyError::Because(why));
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
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicU32;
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
        started: Mutex<Receiver<TcpStream>>,
    }

    /// A stand-in that runs.
    pub struct Copying(TcpStream);

    type Looks = Box<dyn Fn() -> Look + Send + Sync>;

    /// Both sides of a copy, as a test wants them. All is well with them.
    pub struct Fake {
        /// What is remembered is in here.
        folder: Own,
        before: Result<(), Trouble>,
        look: Looks,
        after: Result<Vec<String>, Trouble>,
        sent: Mutex<Option<bool>>,
    }

    impl Default for Fake {
        fn default() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = format!(
                "copies {} {}",
                std::process::id(),
                NEXT.fetch_add(1, SeqCst)
            );
            Self {
                folder: Own(std::env::temp_dir().join(name)),
                before: Ok(()),
                look: Box::new(Look::default),
                after: Ok(vec![]),
                sent: Mutex::default(),
            }
        }
    }

    /// A folder that goes away with the test.
    struct Own(PathBuf);

    impl std::ops::Deref for Own {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Own {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Sides for Fake {
        fn before(&self, _: &dyn Fn() -> bool) -> Result<(), Trouble> {
            self.before
        }

        fn look(&self) -> Look {
            (self.look)()
        }

        fn after(&self, sent: bool, _: &dyn Fn() -> bool) -> Result<Vec<String>, Trouble> {
            *lock(&self.sent) = Some(sent);
            self.after.clone()
        }
    }

    pub fn job(spawn: CuSpawn, sides: Fake) -> Job {
        with(spawn, &Arc::new(sides))
    }

    fn with(spawn: CuSpawn, sides: &Arc<Fake>) -> Job {
        Job {
            spawn,
            record: Record::begin(&sides.folder, true).unwrap(),
            sides: sides.clone(),
        }
    }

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
            Self {
                port,
                started: Mutex::new(started),
            }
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

        pub fn job(&self) -> Job {
            job(self.spawn(), Fake::default())
        }

        pub fn started(&self) -> Copying {
            let stream = lock(&self.started).recv_timeout(PATIENCE).expect("a copy");
            stream.set_read_timeout(Some(PATIENCE)).unwrap();
            Copying(stream)
        }

        pub fn none_started(&self) -> bool {
            lock(&self.started).try_recv().is_err()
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

        // All of them are looked at, however many.
        assert_eq!(parse(&"not copied: a: b\n".repeat(777)).skipped.len(), 777);
        // Nothing was left out.
        let said = format!("sent Unstuck/a\nnot copied: {NOT_LISTED}\n");
        let sent = Copied {
            to_phone: 1,
            ..Copied::default()
        };
        assert_eq!(parse(&said), sent);
    }

    #[test]
    fn a_long_output_is_read_to_its_end() {
        if !has_node() {
            return;
        }
        let (copies, copier) = (Arc::new(Copies::default()), Copier::new());
        let copied = thread::scope(|scope| {
            let copy = scope.spawn(|| copies.run("phone-1", copier.job()));
            let copying = copier.started();
            assert!(copies.is_running("phone-1") && !copies.is_running("phone-2"));
            // One at a time for each phone.
            assert_eq!(copies.run("phone-1", copier.job()), Err(CopyError::Busy));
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
        thread::scope(|scope| {
            let copy = scope.spawn(|| copies.run("phone-1", copier.job()));
            let error = "first\nplan6: adb: device 'SERIAL1' not found\n";
            copier.started().end("sent Unstuck/a\n", error, 2);
            let error = "plan6: adb: device '(hidden)' not found";
            assert_eq!(copy.join().unwrap(), Err(CopyError::Failed(error.into())));

            // Without a word.
            let copy = scope.spawn(|| copies.run("phone-1", copier.job()));
            copier.started().end("", "", 3);
            assert_eq!(
                copy.join().unwrap(),
                Err(CopyError::Failed("exit code 3".into()))
            );

            let copy = scope.spawn(|| copies.run("phone-1", copier.job()));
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
            copies.run("phone-1", job(missing, Fake::default())),
            Err(CopyError::Failed(_))
        ));
    }

    #[test]
    fn a_copy_is_ended_with_the_programs_that_it_started() {
        if !has_node() {
            return;
        }
        let (copies, copier) = (Arc::new(Copies::default()), Copier::new());
        thread::scope(|scope| {
            let mut two = copier.spawn();
            two.args.push("with another one".into());
            let copies = &copies;
            let copy = scope.spawn(move || copies.run("phone-1", job(two, Fake::default())));
            let copying = copier.started();
            let other = copier.started();
            copies.stop("phone-1");
            assert_eq!(copy.join().unwrap(), Err(CopyError::Cancelled));
            copying.wait_gone();
            other.wait_gone();
        });
        // One that was ended before its program started starts none.
        let turn = copies.begin("phone-1").unwrap();
        turn.current.cancel();
        assert!(turn.is_cancelled());
        assert_eq!(turn.run(copier.job()), Err(CopyError::Cancelled));
        assert!(copier.none_started());
    }

    /// So often in a test.
    const SOON: Duration = Duration::from_millis(5);
    /// A copy that stands still for so long is ended in a test.
    const SHORT: Duration = Duration::from_millis(500);

    const IN_TEST: Limits = Limits {
        look: SOON,
        still: SHORT,
        unsure: Duration::from_secs(2),
    };

    fn signs(here: Option<u32>, there: Option<u32>) -> Look {
        Look {
            signs: [here, there].map(|sign| sign.map(|sign| sign.to_string())),
            ..Look::default()
        }
    }

    fn run(copier: &Copier, sides: Fake) -> Result<Copied, CopyError> {
        let turn = Arc::new(Copies::default()).begin("phone-1").unwrap();
        turn.run_within(job(copier.spawn(), sides), &IN_TEST)
    }

    #[test]
    fn a_copy_goes_on_for_as_long_as_something_moves() {
        if !has_node() {
            return;
        }
        let copier = Copier::new();
        // It moves here, or on the phone, which does not always answer.
        for is_here in [true, false] {
            let looks = Arc::new(AtomicU32::new(0));
            let seen = Arc::clone(&looks);
            let look = move || {
                let n = seen.fetch_add(1, SeqCst);
                let moves = (!n.is_multiple_of(3)).then_some(n);
                if is_here {
                    signs(moves, Some(7))
                } else {
                    signs(Some(7), moves)
                }
            };
            let sides = Fake {
                look: Box::new(look),
                ..Fake::default()
            };
            thread::scope(|scope| {
                let copy = scope.spawn(|| run(&copier, sides));
                let copying = copier.started();
                thread::sleep(SHORT * 3);
                assert!(looks.load(SeqCst) > 3);
                copying.end("sent Unstuck/a\n", "", 0);
                assert_eq!(copy.join().unwrap().unwrap().to_phone, 1);
            });
        }
    }

    #[test]
    fn a_copy_that_stands_still_is_ended() {
        if !has_node() {
            return;
        }
        let copier = Copier::new();
        let odd = AtomicBool::new(false);
        let looks: [Looks; 3] = [
            Box::new(|| signs(Some(7), Some(7))),
            // A phone that answers only now and then does not move.
            Box::new(move || signs(None, (!odd.fetch_xor(true, SeqCst)).then_some(7))),
            // A disk that does not answer.
            Box::new(|| {
                thread::sleep(PATIENCE);
                Look::default()
            }),
        ];
        for look in looks {
            let sides = Fake {
                look,
                ..Fake::default()
            };
            thread::scope(|scope| {
                let copy = scope.spawn(|| run(&copier, sides));
                copier.started().wait_gone();
                let still = Err(CopyError::Because(Trouble::StoodStill));
                assert_eq!(copy.join().unwrap(), still);
            });
        }
    }

    #[test]
    fn a_phone_that_is_there_but_does_not_say_is_given_longer() {
        if !has_node() {
            return;
        }
        let copier = Copier::new();
        let unsure = || Look {
            is_unsure: true,
            ..signs(Some(7), None)
        };
        let sides = |look: Looks| Fake {
            look,
            ..Fake::default()
        };
        thread::scope(|scope| {
            let copy = scope.spawn(|| run(&copier, sides(Box::new(unsure))));
            let copying = copier.started();
            thread::sleep(SHORT * 2);
            copying.end("sent Unstuck/a\n", "", 0);
            assert_eq!(copy.join().unwrap().unwrap().to_phone, 1);
        });
        // But not for good.
        thread::scope(|scope| {
            let since = Instant::now();
            let copy = scope.spawn(|| run(&copier, sides(Box::new(unsure))));
            copier.started().wait_gone();
            let no_sign = Err(CopyError::Because(Trouble::NoSign));
            assert_eq!(copy.join().unwrap(), no_sign);
            assert!(since.elapsed() >= IN_TEST.unsure);
        });
        // One that says after a while that nothing moves.
        let n = AtomicU32::new(0);
        let look = move || match n.fetch_add(1, SeqCst) {
            0..10 => unsure(),
            _ => signs(Some(7), Some(7)),
        };
        thread::scope(|scope| {
            let copy = scope.spawn(|| run(&copier, sides(Box::new(look))));
            copier.started().wait_gone();
            let still = Err(CopyError::Because(Trouble::StoodStill));
            assert_eq!(copy.join().unwrap(), still);
        });
    }

    #[test]
    fn stop_works_while_the_app_looks_at_both_sides() {
        if !has_node() {
            return;
        }
        let (copies, copier) = (Arc::new(Copies::default()), Copier::new());
        let (tx, looks) = channel();
        let tx = Mutex::new(tx);
        let look = move || {
            let _ = lock(&tx).send(());
            thread::sleep(PATIENCE);
            Look::default()
        };
        let sides = Fake {
            look: Box::new(look),
            ..Fake::default()
        };
        let turn = copies.begin("phone-1").unwrap();
        let limits = Limits {
            still: PATIENCE,
            ..IN_TEST
        };
        thread::scope(|scope| {
            let copy = scope.spawn(|| turn.run_within(job(copier.spawn(), sides), &limits));
            let copying = copier.started();
            looks.recv_timeout(PATIENCE).expect("it looks");
            let since = Instant::now();
            copies.stop("phone-1");
            assert_eq!(copy.join().unwrap(), Err(CopyError::Cancelled));
            assert!(since.elapsed() < PATIENCE / 4);
            copying.wait_gone();
        });
    }

    #[test]
    fn a_copy_ends_when_there_is_no_space_left() {
        if !has_node() {
            return;
        }
        let copier = Copier::new();
        let n = AtomicU32::new(0);
        let look = move || Look {
            trouble: Some(Trouble::PhoneFull),
            ..signs(Some(n.fetch_add(1, SeqCst)), None)
        };
        let sides = Fake {
            look: Box::new(look),
            ..Fake::default()
        };
        thread::scope(|scope| {
            let copy = scope.spawn(|| run(&copier, sides));
            copier.started().wait_gone();
            let full = Err(CopyError::Because(Trouble::PhoneFull));
            assert_eq!(copy.join().unwrap(), full);
        });
    }

    fn note(folder: &Path, here: u64, there: u64) {
        let notes = serde_json::json!({ "Unstuck": {
            "a.jpg": { "here": [5, 100], "there": [5, 200] },
            "b.mp4": { "here": [here, 100], "there": [there, 200] },
        } });
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("files-phone-SERIAL1.json"), notes.to_string()).unwrap();
    }

    const NOTES: &str = "files-phone-SERIAL1.json";

    /// The files that are known, in both ways to note them.
    fn known(folder: &Path) -> Vec<String> {
        let Ok(text) = std::fs::read_to_string(folder.join(NOTES)) else {
            return vec![];
        };
        let noted: serde_json::Value = serde_json::from_str(&text).unwrap();
        let folders = noted.get("known").unwrap_or(&noted);
        let files = folders["Unstuck"].as_object().unwrap();
        files.keys().cloned().collect()
    }

    #[test]
    fn a_cut_file_is_forgotten_however_the_program_notes_it() {
        let sides = Fake::default();
        let left = |notes: serde_json::Value| {
            std::fs::create_dir_all(&*sides.folder).unwrap();
            std::fs::write(sides.folder.join(NOTES), notes.to_string()).unwrap();
            let record = Record::begin(&sides.folder, true).unwrap();
            let is_cut = record.forget_cut();
            record.end(true);
            (is_cut, known(&sides.folder))
        };
        let files = |here: u64| {
            serde_json::json!({ "Unstuck": {
                "a": { "here": [here, -1], "there": [5, 2] },
                "b": { "here": [7, 1], "there": [7, 2] },
            } })
        };
        for here in [3, 5, u64::MAX] {
            let expected = match here {
                3 => (true, vec!["b".to_string()]),
                _ => (false, vec!["a".into(), "b".into()]),
            };
            assert_eq!(left(files(here)), expected);
            // A newer one also says which folder it is about.
            let newer =
                serde_json::json!({ "folder": "/x", "unlisted": true, "known": files(here) });
            assert_eq!(left(newer), expected);
            let text = std::fs::read_to_string(sides.folder.join(NOTES)).unwrap();
            assert!(text.contains("\"/x\"") && text.contains("unlisted"));
        }
    }

    /// What one copy left behind.
    struct Left {
        copied: Result<Copied, CopyError>,
        /// In what is remembered.
        known: Vec<String>,
        has_forgotten: bool,
    }

    /// `a.jpg` and `b.mp4` are known from before. The program notes `c` too and `b.mp4` with new sizes, if any, and then
    /// ends as the test says.
    fn one_copy(
        sides: &Arc<Fake>,
        sizes: Option<(u64, u64)>,
        end: impl FnOnce(&Copies, Copying),
    ) -> Left {
        let (copies, copier) = (Arc::new(Copies::default()), Copier::new());
        let job = with(copier.spawn(), sides);
        let turn = copies.begin("phone-1").unwrap();
        let copied = thread::scope(|scope| {
            let copy = scope.spawn(|| turn.run(job));
            let copying = copier.started();
            if let Some((here, there)) = sizes {
                let notes = serde_json::json!({ "Unstuck": {
                    "a.jpg": { "here": [5, 100], "there": [5, 200] },
                    "b.mp4": { "here": [here, 100], "there": [there, 200] },
                    "c": { "here": [1, 1], "there": [1, 1] },
                } });
                std::fs::write(sides.folder.join(NOTES), notes.to_string()).unwrap();
            }
            end(&copies, copying);
            copy.join().unwrap()
        });
        Left {
            copied,
            known: known(&sides.folder),
            has_forgotten: turn.has_forgotten(),
        }
    }

    fn noted(sides: Fake, sizes: Option<(u64, u64)>, end: impl FnOnce(&Copies, Copying)) -> Left {
        note(&sides.folder, 9, 9);
        one_copy(&Arc::new(sides), sizes, end)
    }

    fn after(after: Result<Vec<String>, Trouble>) -> Fake {
        Fake {
            after,
            ..Fake::default()
        }
    }

    fn ends(said: &'static str, code: i32) -> impl FnOnce(&Copies, Copying) {
        move |_, copying| copying.end(said, "", code)
    }

    const OLD: [&str; 2] = ["a.jpg", "b.mp4"];
    const ALL: [&str; 3] = ["a.jpg", "b.mp4", "c"];
    const FETCHED: &str = "fetched Unstuck/b.mp4\n";

    #[test]
    fn only_what_can_be_true_is_remembered() {
        if !has_node() {
            return;
        }
        let because = |why| Err(CopyError::Because(why));
        // Also one that grew while it was copied: it is copied again next time.
        for sizes in [(20, 20), (25, 20)] {
            let left = noted(Fake::default(), Some(sizes), ends(FETCHED, 0));
            assert_eq!(left.copied.unwrap().from_phone, 1);
            assert_eq!(left.known, ALL);
            assert!(!left.has_forgotten);
        }
        // The phone went away in the middle of the last file, and the program saw nothing.
        let left = noted(Fake::default(), Some((3, 20)), ends(FETCHED, 0));
        assert_eq!(left.copied, because(Trouble::Cut));
        assert_eq!(left.known, ["a.jpg", "c"]);
        for why in [
            Trouble::NotConnected,
            Trouble::PhoneFull,
            Trouble::ComputerFull,
        ] {
            let left = noted(after(Err(why)), Some((3, 20)), ends(FETCHED, 0));
            assert_eq!(left.copied, because(why));
            assert_eq!(left.known, [""; 0]);
            assert!(left.has_forgotten);
        }
        // Nothing was noted: what was known before is still true.
        let gone = "not copied: Unstuck/x: adb: device offline\n";
        let left = noted(Fake::default(), None, ends(gone, 0));
        assert_eq!(left.copied, because(Trouble::NotConnected));
        assert_eq!(left.known, OLD);
        // It failed, or was stopped.
        let stop = |copies: &Copies, _: Copying| copies.stop("phone-1");
        for (sizes, checked, known) in [
            (None, Ok(vec![]), &OLD[..]),
            (None, Err(Trouble::PhoneFull), &OLD),
            (Some((20, 20)), Ok(vec![]), &ALL),
            (Some((20, 20)), Err(Trouble::PhoneFull), &[]),
            (Some((3, 20)), Ok(vec![]), &["a.jpg", "c"]),
        ] {
            let left = noted(after(checked.clone()), sizes, ends("", 1));
            assert!(matches!(left.copied, Err(CopyError::Failed(_))));
            assert_eq!(left.known, known, "{sizes:?} {checked:?}");
            let left = noted(after(checked.clone()), sizes, stop);
            assert_eq!(left.copied, Err(CopyError::Cancelled));
            assert_eq!(left.known, known, "{sizes:?} {checked:?}");
        }
    }

    #[test]
    fn files_that_the_phone_may_not_have_all_of_are_named_and_the_others_copied() {
        if !has_node() {
            return;
        }
        let doubtful = || {
            Ok(vec![
                "b.mp4".to_string(),
                ".hidden".into(),
                "not copied".into(),
            ])
        };
        let sides = Arc::new(after(doubtful()));
        note(&sides.folder, 9, 9);
        // However often: the same file is never the end of all copies.
        for _ in 0..3 {
            let said = "sent Unstuck/c\nnot copied: Unstuck/x: larger than 500 MB\n";
            let left = one_copy(&sides, Some((20, 20)), ends(said, 0));
            let copied = left.copied.unwrap();
            assert_eq!(copied.to_phone, 1);
            let named = format!("Unstuck/b.mp4: {}", trouble::DOUBTFUL);
            assert_eq!(copied.skipped, [&*named, "Unstuck/x: larger than 500 MB"]);
            assert_eq!(left.known, ["a.jpg", "c"]);
            assert!(!left.has_forgotten);
        }
    }

    #[test]
    fn what_was_forgotten_is_said_until_a_copy_has_ended_well() {
        let sides = Fake::default();
        let notes = sides.folder.join(NOTES);
        let begin = |is_same| Record::begin(&sides.folder, is_same);
        note(&sides.folder, 9, 9);
        assert!(!begin(true).unwrap().is_anew);
        // The app ended in between.
        assert!(begin(true).unwrap().is_anew && !notes.exists());
        let failed = begin(true).unwrap();
        assert!(failed.is_anew);
        failed.end(false);
        let good = begin(true).unwrap();
        assert!(good.is_anew);
        good.told();
        good.end(true);
        assert!(!begin(true).unwrap().is_anew);

        // Another folder.
        note(&sides.folder, 9, 9);
        assert!(begin(false).unwrap().is_anew && !notes.exists());
        // One that could not be forgotten is not used either.
        std::fs::create_dir(&notes).unwrap();
        assert!(begin(true).is_err());
    }

    #[test]
    fn a_first_copy_has_nothing_to_forget() {
        let sides = Fake::default();
        assert!(!Record::begin(&sides.folder, false).unwrap().is_anew);
    }

    #[test]
    fn nothing_is_copied_when_one_side_is_full_already() {
        let (copies, copier) = (Arc::new(Copies::default()), Copier::new());
        let sides = Arc::new(Fake {
            before: Err(Trouble::ComputerFull),
            ..Fake::default()
        });
        note(&sides.folder, 9, 9);
        for _ in 0..2 {
            let refused = copies.run("phone-1", with(copier.spawn(), &sides));
            assert_eq!(refused, Err(CopyError::Because(Trouble::ComputerFull)));
        }
        assert!(copier.none_started());
        assert!(sides.folder.join("files-phone-SERIAL1.json").exists());
    }

    #[test]
    fn whether_something_went_to_the_phone_is_told() {
        if !has_node() {
            return;
        }
        for (said, sent) in [
            ("fetched Unstuck/a\n", false),
            ("sent Unstuck/a\n", true),
            (
                "changed on both sides, kept both: Unstuck/a and Unstuck/a (phone)\n",
                true,
            ),
            ("not copied: Unstuck/a: odd\n", true),
        ] {
            let (copies, copier) = (Arc::new(Copies::default()), Copier::new());
            let sides = Arc::new(Fake::default());
            thread::scope(|scope| {
                let copy = scope.spawn(|| copies.run("phone-1", with(copier.spawn(), &sides)));
                copier.started().end(said, "", 0);
                copy.join().unwrap().unwrap();
            });
            assert_eq!(*lock(&sides.sent), Some(sent), "{said}");
        }
    }

    #[test]
    fn a_phone_that_went_away_is_noticed_behind_many_other_files() {
        let mut copied = parse(&"not copied: Unstuck/a: larger than 500 MB\n".repeat(150));
        assert_eq!(trouble::went_away(&copied), None);
        copied.skipped.push("Unstuck/b: adb: device offline".into());
        let gone = trouble::went_away(&copied);
        assert_eq!(gone, Some(Trouble::NotConnected));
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
