//! The folders of a phone around its goals. Before a goal the engine is started again if other media folders can be
//! used now, and the shared folder is copied; after it, it is copied once more. This computer has no such folders.

use super::*;
use crate::cu_copy::{
    cannot_check, left_out_because, odd_reason, trouble, Copied, Current, Job, Trouble, Turn,
};

/// How long an engine may take until it has reached its phone.
const READY: Duration = Duration::from_secs(30);
const STOPPED: &str = "Stopped before it began.";
const NOT_READY: &str =
    "The agent of this phone did not get ready, so the task did not begin. Try it once more.";
const WRONG_SETTINGS: &str =
    "This phone cannot start, because something in its settings is wrong. Correct it in Settings and try once more.";
const NOT_PREPARED: &str = "Something went wrong before the task began. Try it once more.";
const NOT_SENT: &str =
    "The agent of this phone is not running, so the task did not begin. Try it once more.";
const COPY_STOPPED: &str = "Copying was stopped.";
const NOT_COPIED: &str = "The files could not be copied. Try it once more.";
/// So many files that were left out are named; the others are counted.
const MOST_SKIPPED: usize = 100;
/// Letters of one of those.
const MOST_LETTERS: usize = 300;

/// What the app knows about the folders of one phone. All of it can block, except `tell` and `ended_early`.
pub(crate) trait Files: Send + Sync {
    /// Starts the engine again when other media folders can be used now than those it has read, but not once `wanted`
    /// is false. Whether it was started. The error is for the person.
    fn start_again(&self, wanted: &dyn Fn() -> bool) -> Result<bool, String>;
    /// How to copy the shared folder. `None` when none is shared, or `wanted` is false.
    fn copy(&self, wanted: &dyn Fn() -> bool) -> Result<Option<Job>, String>;
    /// Whether a folder is shared now.
    fn is_shared(&self) -> bool;
    /// Tells the windows, and nobody else.
    fn tell(&self, ev: &Value);
    /// A goal ended, after `tell`, that the engine never got: it says nothing about it itself.
    fn ended_early(&self);
    fn ready_within(&self) -> Duration {
        READY
    }
}

pub(super) struct Folders {
    device: String,
    files: Arc<dyn Files>,
    copies: Arc<Copies>,
}

/// A goal that the engine does not have yet.
pub(super) struct Preparing {
    cmd: Value,
    cancelled: AtomicBool,
    /// Its own copy, not one that it waits for.
    copy: Mutex<Option<Arc<Current>>>,
}

impl Folders {
    pub fn new(device: &str, files: Arc<dyn Files>, copies: Arc<Copies>) -> Self {
        Self {
            device: device.into(),
            files,
            copies,
        }
    }
}

impl Preparing {
    fn new(cmd: Value) -> Self {
        Self {
            cmd,
            cancelled: AtomicBool::new(false),
            copy: Mutex::default(),
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(SeqCst)
    }

    fn cancel(&self) {
        self.cancelled.store(true, SeqCst);
        if let Some(copy) = lock(&self.copy).as_ref() {
            copy.cancel();
        }
    }

    /// From now on that copy ends with this goal.
    fn owns(&self, copy: &Arc<Current>) {
        *lock(&self.copy) = Some(Arc::clone(copy));
        if self.is_cancelled() {
            copy.cancel();
        }
    }
}

impl Kept {
    fn is_preparing(&self, goal: &Arc<Preparing>) -> bool {
        let current = self.preparing.as_ref();
        current.is_some_and(|current| Arc::ptr_eq(current, goal))
    }

    /// The status for the windows: with the goal that waits. An engine that starts again says that it has none, which
    /// would mean for the page that the goal is over.
    pub(super) fn with_goal<'a>(&self, ev: &'a Value) -> Cow<'a, Value> {
        let Some(goal) = self.preparing.as_ref().filter(|_| ev["t"] == "status") else {
            return Cow::Borrowed(ev);
        };
        let mut ev = ev.clone();
        ev["goal"] = goal.cmd["goal"].clone();
        Cow::Owned(ev)
    }
}

impl CuReports {
    /// Whether the goal has to wait for its files from now on. If not, the engine is busy, and says so itself.
    fn begin_preparing(&self, goal: &Arc<Preparing>) -> Result<bool, String> {
        let mut kept = lock(&self.0);
        if kept.restarting {
            return Err(STARTING_AGAIN.into());
        }
        if kept.preparing.is_some() {
            return Err(GOAL_UNDER_WAY.into());
        }
        // The person may have taken over the phone. The engine asks for that before it says its new status.
        let needs_you = |ev: &Value| ev["state"] == "needs_you";
        let is_held = kept.question.is_some() || kept.status.as_ref().is_some_and(needs_you);
        if kept.engine_has_goal() || is_held {
            return Ok(false);
        }
        kept.preparing = Some(Arc::clone(goal));
        Ok(true)
    }

    fn is_preparing(&self) -> bool {
        lock(&self.0).preparing.is_some()
    }

    /// The goal that waits, or only `goal`. The engine never gets it then.
    fn take_preparing(&self, goal: Option<&Arc<Preparing>>) -> Option<Arc<Preparing>> {
        let mut kept = lock(&self.0);
        if goal.is_some_and(|goal| !kept.is_preparing(goal)) {
            return None;
        }
        self.1.notify_all();
        kept.preparing.take()
    }

    /// Waits until the engine has reached its phone, or knows that it cannot. False when that takes too long, or it
    /// did not start.
    fn wait_connected(&self, goal: &Arc<Preparing>, timeout: Duration) -> bool {
        let waits = |kept: &mut Kept| {
            kept.connecting && kept.settings_error.is_none() && kept.is_preparing(goal)
        };
        let waited = self.1.wait_timeout_while(lock(&self.0), timeout, waits);
        let (kept, _) = waited.unwrap_or_else(PoisonError::into_inner);
        !kept.connecting
    }

    /// True once after each goal that the engine had.
    fn take_copy(&self) -> bool {
        std::mem::take(&mut lock(&self.0).copy_due)
    }

    fn say_files(&self, ev: &Value) {
        lock(&self.0).files = Some(ev.clone());
    }
}

/// `copied` is what a copy did, or why it failed, and nothing while it goes on. `may_return`: files that were deleted on
/// one side may come back once.
fn event(copied: Option<&Result<Copied, String>>, may_return: bool) -> Value {
    let (state, detail) = match copied {
        None => ("copying", ""),
        Some(Ok(_)) => ("done", ""),
        Some(Err(why)) => ("failed", why.as_str()),
    };
    let nothing = Copied::default();
    let Copied {
        to_phone,
        from_phone,
        kept_both,
        skipped,
    } = copied.and_then(|c| c.as_ref().ok()).unwrap_or(&nothing);
    json!({ "t": "files", "state": state, "at": now_ms(), "to_phone": to_phone, "from_phone": from_phone,
        "kept_both": kept_both, "skipped": skipped, "detail": detail, "may_return": may_return })
}

/// Takes back the last word about the copies: it is about a folder that is not shared any more.
fn no_files() -> Value {
    let mut ev = event(None, false);
    ev["state"] = json!("none");
    ev
}

/// Why a copy failed. What the program said names the program and folders, so it goes nowhere.
fn in_plain_words(said: &str) -> String {
    trouble(said.strip_prefix("plan6: ").unwrap_or(said)).map_or(NOT_COPIED.into(), Trouble::text)
}

/// A file that was left out, and why.
fn why_left_out(said: &str) -> String {
    let Some((file, reason)) = odd_reason(said) else {
        return said.into();
    };
    let reason = match trouble(reason) {
        Some(Trouble::NotConnected) => "the phone was not connected",
        Some(Trouble::NotAllowed) => "the phone did not allow this computer",
        Some(Trouble::NoSpace) => "there was not enough space",
        _ if cannot_check(reason) => "this phone cannot check whether files arrive whole",
        // It can as well have been read there.
        _ => &left_out_because(reason).unwrap_or("it could not be copied".into()),
    };
    format!("{file}: {reason}")
}

/// For the page, which knows the last line. `said` can be very long.
fn left_out(said: &[String]) -> Vec<String> {
    let short = |said: &String| why_left_out(said).chars().take(MOST_LETTERS).collect();
    let mut named: Vec<String> = said.iter().take(MOST_SKIPPED).map(short).collect();
    if said.len() > MOST_SKIPPED {
        named.push(format!("and {} more", said.len() - MOST_SKIPPED));
    }
    named
}

/// What the log says of a copy that went wrong in a way that is not known here. Never the words of the program: they
/// hold names of files and folders.
fn unknown(copied: &Result<Copied, CopyError>) -> Option<&'static str> {
    let is_known =
        |why: &str| trouble(why).is_some() || cannot_check(why) || left_out_because(why).is_some();
    let is_odd = |said: &String| odd_reason(said).is_some_and(|(_, why)| !is_known(why));
    match copied {
        Err(CopyError::Failed(why)) if in_plain_words(why) == NOT_COPIED => {
            Some("copy failed: unknown")
        }
        Ok(copied) if copied.skipped.iter().any(is_odd) => Some("copy left out a file: unknown"),
        _ => None,
    }
}

impl Folders {
    /// Copies the shared folder if there is one, and tells the windows. No name and no path goes into the log.
    fn copy(&self, reports: &CuReports, turn: &Turn) {
        let say = |copied: Option<&Result<Copied, String>>| {
            let ev = event(copied, turn.has_forgotten());
            reports.say_files(&ev);
            self.files.tell(&ev);
        };
        let stopped = || COPY_STOPPED.to_string();
        let copied = match self.files.copy(&|| !turn.is_cancelled()) {
            Ok(None) if turn.is_cancelled() && self.files.is_shared() => Err(stopped()),
            Ok(None) => return,
            Err(why) => Err(why),
            Ok(Some(job)) => {
                say(None);
                let copied = turn.run(job);
                if let Some(what) = unknown(&copied) {
                    eprintln!("unstuck-desktop: {what}");
                }
                match copied {
                    Ok(copied) => Ok(Copied {
                        skipped: left_out(&copied.skipped),
                        ..copied
                    }),
                    Err(CopyError::Because(why)) => Err(why.text()),
                    Err(CopyError::Failed(why)) => Err(in_plain_words(&why)),
                    Err(CopyError::Cancelled | CopyError::Busy) => Err(stopped()),
                }
            }
        };
        say(Some(&copied));
    }
}

impl CuEngines {
    pub(crate) fn is_copying(&self, device: &str) -> bool {
        self.copies.is_running(device)
    }

    /// After the shared folder of a phone was switched off or changed.
    pub(crate) fn forget_files<R: Runtime>(&self, app: &AppHandle<R>, device: &str, name: &str) {
        if self.engine(device).forget_files() {
            tell(app, device, name, &no_files());
        }
    }

    #[cfg(test)]
    pub(crate) fn copies(&self) -> &Arc<Copies> {
        &self.copies
    }
}

/// Ends the goal when nobody works on it any more, also after a panic, unless the engine has it.
struct Waiting {
    engine: Arc<ComputerUseManager>,
    goal: Arc<Preparing>,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.engine.end_early(Some(&self.goal), NOT_PREPARED, false);
    }
}

impl ComputerUseManager {
    pub(super) fn folders(&self) -> Option<Arc<Folders>> {
        lock(&self.folders).clone()
    }

    pub(super) fn with_goal<'a>(&self, ev: &'a Value) -> Cow<'a, Value> {
        lock(&self.reports.0).with_goal(ev)
    }

    /// `send` for a phone. The engine knows nothing of a goal that waits, nor of copies. Those end by a message of their
    /// own: a stop that was meant for a goal can come when that is over already.
    pub(super) fn send_with_files(self: &Arc<Self>, cmd: Value) -> Result<(), String> {
        let Some(folders) = self.folders() else {
            return self.send(cmd);
        };
        match cmd["t"].as_str() {
            Some("goal") => self.prepare(folders, cmd),
            Some("stop_agent") if self.stop_waiting() => Ok(()),
            Some("stop_copy") => {
                self.cancel_copy(&folders);
                Ok(())
            }
            // The engine would do them, and then have no time for the goal.
            Some("apps" | "takeover") if self.reports.is_preparing() => Err(GOAL_UNDER_WAY.into()),
            _ => self.send(cmd),
        }
    }

    fn prepare(self: &Arc<Self>, folders: Arc<Folders>, cmd: Value) -> Result<(), String> {
        if !self.is_running() {
            return Err(NOT_RUNNING.into());
        }
        let goal = Arc::new(Preparing::new(cmd));
        if !self.reports.begin_preparing(&goal)? {
            return self.send(goal.cmd.clone());
        }
        let waiting = Waiting {
            engine: Arc::clone(self),
            goal,
        };
        // Without a thread it ends right here.
        let _ = thread::Builder::new().spawn(move || {
            let Waiting { engine, goal } = &waiting;
            if let Err(why) = engine.get_ready(&folders, goal) {
                engine.end_early(Some(goal), &why, false);
            }
        });
        Ok(())
    }

    /// All that comes before a goal, and then the goal. The error is for the person.
    fn get_ready(&self, folders: &Folders, goal: &Arc<Preparing>) -> Result<(), String> {
        let wanted = || !goal.is_cancelled();
        folders.files.start_again(&wanted)?;
        let within = folders.files.ready_within();
        if !self.reports.wait_connected(goal, within) {
            let is_wrong = lock(&self.reports.0).settings_error.is_some();
            return Err(if is_wrong { WRONG_SETTINGS } else { NOT_READY }.into());
        }
        if let Some(turn) = folders.copies.wait(&folders.device, wanted) {
            goal.owns(&turn.current);
            folders.copy(&self.reports, &turn);
        }
        // It was closed before the engine is told to quit.
        if folders.copies.is_closed() {
            self.end_early(Some(goal), STOPPED, true);
            return Ok(());
        }
        self.hand_over(goal)
    }

    /// Under the lock that a stop needs too: so the stop comes either before the engine has the goal, or after it.
    fn hand_over(&self, goal: &Arc<Preparing>) -> Result<(), String> {
        let run = lock(&self.run).clone();
        let mut kept = lock(&self.reports.0);
        if !kept.is_preparing(goal) {
            return Ok(());
        }
        let sent = run.is_some_and(|run| run.send(&goal.cmd).is_ok());
        if !sent {
            return Err(NOT_SENT.into());
        }
        kept.preparing = None;
        kept.goal_sent = true;
        kept.asked_since = 0;
        Ok(())
    }

    /// Ends the goal that waits for its files. False when there is none.
    pub(super) fn stop_waiting(&self) -> bool {
        self.end_early(None, STOPPED, true)
    }

    /// Ends the goal that waits, or only `goal`, with a result, since the engine will not say one. Does not wait for
    /// what is still being done for it.
    fn end_early(&self, goal: Option<&Arc<Preparing>>, text: &str, cancelled: bool) -> bool {
        let Some(folders) = self.folders() else {
            return false;
        };
        let Some(goal) = self.reports.take_preparing(goal) else {
            return false;
        };
        goal.cancel();
        folders.copies.wake();
        folders.files.tell(
            &json!({ "t": "result", "ok": false, "confirmed": false, "cancelled": cancelled, "text": text,
                "seconds": 0, "dollars": 0 }),
        );
        folders.files.ended_early();
        true
    }

    /// Ends the copy that is under way without a goal, if there is one. Never blocks.
    fn cancel_copy(&self, folders: &Folders) {
        let current = {
            // As in `copy_now`, so that no goal can come between and own it.
            let kept = lock(&self.reports.0);
            let is_free = !kept.has_goal();
            is_free.then(|| folders.copies.current(&folders.device))
        };
        if let Some(current) = current.flatten() {
            current.cancel();
        }
    }

    pub(super) fn stop_copy(&self) {
        if let Some(folders) = self.folders() {
            folders.copies.stop(&folders.device);
        }
    }

    /// Whether windows may still show what the last copy did.
    fn forget_files(&self) -> bool {
        lock(&self.reports.0).files.take().is_some()
    }

    pub(super) fn copy_now(&self) -> Result<(), CopyError> {
        let folders = self.folders();
        let folders = folders.ok_or_else(|| CopyError::Failed(NOT_RUNNING.into()))?;
        let turn = {
            // A goal that comes now waits for this copy.
            let kept = lock(&self.reports.0);
            let turn = folders.copies.begin(&folders.device);
            turn.filter(|_| !kept.has_goal()).ok_or(CopyError::Busy)?
        };
        let reports = Arc::clone(&self.reports);
        thread::spawn(move || folders.copy(&reports, &turn));
        Ok(())
    }

    /// `emit` for the engine of `run`, with a copy after each goal, however that ended. The copy has its turn before
    /// anybody hears that the goal is over, so the next goal waits for it.
    pub(super) fn with_copies(
        &self,
        run: Arc<Run>,
        emit: impl Fn(&Value) + Send + 'static,
    ) -> impl Fn(&Value) + Send + 'static {
        let (reports, folders) = (Arc::clone(&self.reports), self.folders());
        move |ev| {
            let folders = folders.as_ref().filter(|_| reports.take_copy());
            // Not when the engine was ended: the phone was switched off or removed, or the app ends.
            let copy = folders
                .filter(|_| !run.stopping())
                .and_then(|f| Some((Arc::clone(f), f.copies.begin(&f.device)?)));
            emit(ev);
            if let Some((folders, turn)) = copy {
                let reports = Arc::clone(&reports);
                thread::spawn(move || folders.copy(&reports, &turn));
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::Weak;

    use crate::cu_copy::{
        tests::{job, Copier, Copying},
        trouble::left_out_on,
    };
    use crate::cu_link::tests::has_node;
    use crate::test_app::{stand_in, until, TestApp};
    use tauri::Listener;

    const PATIENCE: Duration = Duration::from_secs(20);
    const CONNECTION_LOST: &str = "The connection to the phone was lost. Files that have arrived whole stay. Connect the phone again: the next copy goes on with the rest.";
    const NOT_CONNECTED: &str = "The phone is not connected. Connect it and try once more.";
    const A_LINK: &str = "The shared folder, or a folder that it is in, is a link on the phone or on this computer. Nothing is copied through a link, so choose another folder.";
    const NOT_ALLOWED: &str =
        "The phone does not allow this computer yet. Unlock the phone and tap Allow.";
    const NOT_WRITTEN: &str = "The folder on the phone cannot be written. Choose another one.";
    const NO_SPACE: &str = "There is not enough space on the phone or on this computer.";
    const PHONE: &str = "phone-0000000a";

    /// Stands in for what the app knows about the folders.
    struct Fake {
        device: &'static str,
        engines: Weak<CuEngines>,
        said: Mutex<Sender<Value>>,
        /// How to copy, or why that cannot be.
        copy: Mutex<Result<Option<CuSpawn>, String>>,
        /// The engine is started again with it.
        again: Mutex<Option<Result<CuSpawn, String>>>,
        /// Each check of the folders tells this that it has begun, and waits for the answer.
        slow: Mutex<Option<Sender<Sender<()>>>>,
        /// The same before a copy.
        slow_copy: Mutex<Option<Sender<Sender<()>>>>,
        shared: bool,
        ready_within: Duration,
        panics: bool,
    }

    impl Files for Fake {
        fn start_again(&self, wanted: &dyn Fn() -> bool) -> Result<bool, String> {
            assert!(!self.panics, "made up");
            check(&self.slow);
            let Some(again) = lock(&self.again).take().filter(|_| wanted()) else {
                return Ok(false);
            };
            let engines = self.engines.upgrade().ok_or("no engines")?;
            let said = lock(&self.said).clone();
            let say = move |ev: &Value| drop(said.send(ev.clone()));
            Ok(engines.start_if(wanted, self.device, again?, |_| Duration::ZERO, say))
        }

        fn copy(&self, wanted: &dyn Fn() -> bool) -> Result<Option<Job>, String> {
            check(&self.slow_copy);
            if !wanted() {
                return Ok(None);
            }
            let spawn = lock(&self.copy).clone()?;
            Ok(spawn.map(|spawn| job(spawn, Default::default())))
        }

        fn is_shared(&self) -> bool {
            self.shared
        }

        fn tell(&self, ev: &Value) {
            let _ = lock(&self.said).send(ev.clone());
        }

        fn ended_early(&self) {
            self.tell(&json!({ "t": "ended_early" }));
        }

        fn ready_within(&self) -> Duration {
            self.ready_within
        }
    }

    fn check(slow: &Mutex<Option<Sender<Sender<()>>>>) {
        let slow = lock(slow).clone();
        if let Some(slow) = slow {
            let (go_on, wait) = channel();
            slow.send(go_on).unwrap();
            let _ = wait.recv_timeout(PATIENCE);
        }
    }

    /// A phone whose engine is the stand-in, with what its windows are told.
    struct Rig {
        device: &'static str,
        engines: Arc<CuEngines>,
        files: Arc<Fake>,
        copier: Copier,
        said: Receiver<Value>,
    }

    impl Rig {
        fn new() -> Self {
            Self::with(|_| {})
        }

        fn with(change: impl FnOnce(&mut Fake)) -> Self {
            Self::of(Arc::default(), PHONE, change)
        }

        fn of(
            engines: Arc<CuEngines>,
            device: &'static str,
            change: impl FnOnce(&mut Fake),
        ) -> Self {
            let copier = Copier::new();
            let (tx, said) = channel();
            let mut files = Fake {
                device,
                engines: Arc::downgrade(&engines),
                said: Mutex::new(tx.clone()),
                copy: Mutex::new(Ok(Some(copier.spawn()))),
                again: Mutex::default(),
                slow: Mutex::default(),
                slow_copy: Mutex::default(),
                shared: true,
                ready_within: PATIENCE,
                panics: false,
            };
            change(&mut files);
            let files = Arc::new(files);
            engines.with_files(device, files.clone());
            let say = move |ev: &Value| drop(tx.send(ev.clone()));
            engines.start_with(device, stand_in(), |_| Duration::ZERO, say);
            let rig = Self {
                device,
                engines,
                files,
                copier,
                said,
            };
            rig.wait_state("ready");
            rig
        }

        fn engine(&self) -> Arc<ComputerUseManager> {
            self.engines.engine(self.device)
        }

        fn send(&self, cmd: Value) -> Result<(), String> {
            self.engines.send(self.device, cmd)
        }

        fn goal(&self, text: &str) {
            self.send(json!({ "t": "goal", "goal": text })).unwrap();
        }

        fn stop(&self) {
            self.send(json!({ "t": "stop_agent" })).unwrap();
        }

        fn stop_copy(&self) {
            self.send(json!({ "t": "stop_copy" })).unwrap();
        }

        fn next(&self) -> Value {
            self.said.recv_timeout(PATIENCE).expect("an event")
        }

        /// What the windows are told up to the first event for which `last` is true.
        fn until(&self, last: impl Fn(&Value) -> bool) -> Vec<Value> {
            let mut said = vec![];
            while !said.last().is_some_and(&last) {
                said.push(self.next());
            }
            said
        }

        fn wait(&self, t: &str) -> Value {
            self.until(|ev| ev["t"] == t).pop().unwrap()
        }

        fn wait_state(&self, state: &str) -> Value {
            let is = |ev: &Value| ev["t"] == "status" && ev["state"] == state;
            self.until(is).pop().unwrap()
        }

        /// Everything about files and the kinds of the rest, up to the next message of that kind.
        fn order(&self, last: &str) -> Vec<String> {
            let name = |ev: &Value| match ev["t"].as_str().unwrap() {
                t @ ("files" | "status") => format!("{t} {}", ev["state"].as_str().unwrap()),
                t => t.to_string(),
            };
            self.until(|ev| name(ev) == last).iter().map(name).collect()
        }

        /// The engine has got nothing but this question, so it is not at work.
        fn engine_is_idle(&self) {
            self.engine().send(json!({ "t": "permits" })).unwrap();
            let said = self.until(|ev| ev["t"] == "permits");
            assert!(said.iter().all(|ev| ev["state"] != "agent"), "{said:?}");
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            // Some of them never listen.
            self.engines.stop_all(Duration::from_secs(1));
        }
    }

    fn stopped() -> Value {
        json!({ "t": "result", "ok": false, "confirmed": false, "cancelled": true, "text": "Stopped before it began.",
            "seconds": 0, "dollars": 0 })
    }

    fn done(copying: Copying) {
        copying.end(
            "sent Unstuck/a.jpg\nnot copied: Unstuck/b: SERIAL1 is full\n",
            "",
            0,
        );
    }

    #[test]
    fn a_goal_waits_for_the_copy() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        rig.goal("models");
        // From the first moment, whatever comes now.
        assert!(rig.engines.goal_under_way() && rig.engines.phone_at_work());
        let engine = rig.engine();
        let copying = rig.copier.started();
        assert!(!engine.begin_restart());
        for refused in ["goal", "takeover", "apps"] {
            let refused = rig.send(json!({ "t": refused, "goal": "second" }));
            assert_eq!(refused, Err(GOAL_UNDER_WAY.into()));
        }
        assert_eq!(rig.engines.copy_now(PHONE), Err(CopyError::Busy));
        let began = rig.next();
        assert_eq!(
            (&began["t"], &began["state"]),
            (&json!("files"), &json!("copying"))
        );
        // For a window that opens late.
        let kept = engine.snapshot();
        assert_eq!(
            (&kept[0]["goal"], &kept[0]["state"]),
            (&json!("models"), &json!("ready"))
        );
        assert_eq!(kept.last(), Some(&began));

        done(copying);
        let mut copied = rig.next();
        assert!(copied["at"].is_u64());
        copied["at"] = json!(0);
        assert_eq!(
            copied,
            json!({ "t": "files", "state": "done", "at": 0, "to_phone": 1, "from_phone": 0, "kept_both": 0,
                "skipped": ["Unstuck/b: it could not be copied"], "detail": "", "may_return": false })
        );
        assert_eq!(rig.wait_state("agent")["goal"], "models");
        rig.wait("result");
    }

    #[test]
    fn without_sharing_nothing_is_copied() {
        if !has_node() {
            return;
        }
        let rig = Rig::with(|files| files.copy = Mutex::new(Ok(None)));
        rig.goal("models");
        assert_eq!(rig.order("result"), ["status agent", "error", "result"]);
        rig.wait_state("ready");
        rig.goal("models");
        assert_eq!(rig.order("result"), ["status agent", "error", "result"]);
        assert!(rig.copier.none_started());
        assert_eq!(rig.engine().snapshot().len(), 1, "no word about files");
    }

    #[test]
    fn a_failed_copy_does_not_stop_the_goal() {
        if !has_node() {
            return;
        }
        let why = "The folder /secret is not there. Is its drive connected?";
        let rig = Rig::with(|files| files.copy = Mutex::new(Err(why.into())));
        rig.goal("models");
        let failed = rig.next();
        assert_eq!(
            (&failed["state"], &failed["detail"]),
            (&json!("failed"), &json!(why))
        );
        assert_eq!(rig.order("result"), ["status agent", "error", "result"]);
        // Again after it.
        assert_eq!(rig.wait("files")["detail"], why);
    }

    #[test]
    fn an_unplugged_phone_ends_the_copy() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        rig.goal("permission");
        rig.copier
            .started()
            .end("", "plan6: adb: device 'SERIAL1' not found\n", 2);
        assert_eq!(rig.next()["state"], "copying");
        let failed = rig.next();
        assert_eq!(failed["detail"], NOT_CONNECTED);
        assert_eq!(rig.order("result"), ["error", "result"]);
        // It is back for the next one.
        done(rig.copier.started());
        rig.order("files done");
    }

    /// The program ends well then: every file that it still tried is only left out.
    #[test]
    fn a_copy_whose_phone_went_away_on_the_way_has_failed() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        for (adb, plain) in [
            ("adb: device 'SERIAL1' not found", CONNECTION_LOST),
            ("adb: device offline", CONNECTION_LOST),
            ("adb: device unauthorized.", NOT_ALLOWED),
        ] {
            rig.engine().copy_now().unwrap();
            let said = format!("sent Unstuck/a\nnot copied: Unstuck/big: larger than 500 MB\nnot copied: Unstuck/b: {adb}\n");
            rig.copier.started().end(&said, "", 0);
            assert_eq!(rig.next()["state"], "copying");
            let failed = rig.next();
            assert_eq!(
                (&failed["state"], &failed["detail"]),
                (&json!("failed"), &json!(plain))
            );
            assert_eq!(failed["skipped"], json!([]));
            // `begin` is refused until that copy is quite over.
            until("the copy is over", || !rig.engines.is_copying(PHONE));
        }
    }

    #[test]
    fn only_what_nobody_knows_is_logged_and_without_its_words() {
        let left_out = |said: &[&str]| {
            Ok(Copied {
                skipped: said.iter().map(|said| said.to_string()).collect(),
                ..Copied::default()
            })
        };
        let failed = |why: &str| Err(CopyError::Failed(why.into()));
        for (copied, logged) in [
            (
                failed("plan6: /home/me/Secret: odd"),
                Some("copy failed: unknown"),
            ),
            (failed("exit code 3"), Some("copy failed: unknown")),
            (failed("plan6: adb: device offline"), None),
            (
                failed("plan6: Unstuck/secret: there is not enough free space on the phone: it needs 200 MB and has 150 MB"),
                None,
            ),
            (
                left_out(&[
                    "Unstuck/a: it did not arrive whole",
                    "Unstuck/b: sh: sha256sum: not found",
                    "Unstuck/c: a folder on the way to it is a link",
                    "Unstuck/D: there is Unstuck/d too, and the names differ only in capitals",
                ]),
                None,
            ),
            (Err(CopyError::Because(Trouble::StoodStill)), None),
            (Err(CopyError::Cancelled), None),
            (left_out(&[]), None),
            (
                left_out(&[
                    "Unstuck/a: larger than 500 MB",
                    "\"a: b\": its name does not work on every system",
                    "Unstuck/b: cat: b: Permission denied",
                ]),
                None,
            ),
            (
                left_out(&["Unstuck/a: larger than 500 MB", "Unstuck/secret: odd"]),
                Some("copy left out a file: unknown"),
            ),
        ] {
            assert_eq!(unknown(&copied), logged, "{copied:?}");
        }
    }

    #[test]
    fn stop_during_the_copy_means_no_goal() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        rig.goal("x");
        let copying = rig.copier.started();
        rig.stop();
        assert!(!rig.engines.goal_under_way());
        copying.wait_gone();
        let mut said = rig.until(|ev| ev["t"] == "ended_early");
        if !said.iter().any(|ev| ev["state"] == "failed") {
            said.push(rig.wait("files"));
        }
        assert_eq!(
            said.iter().filter(|ev| **ev == stopped()).count(),
            1,
            "{said:?}"
        );
        let copy = said.iter().find(|ev| ev["state"] == "failed").unwrap();
        assert_eq!(copy["detail"], COPY_STOPPED);
        rig.engine_is_idle();
        assert!(rig.copier.none_started(), "nor a copy after it");
        // The next one works.
        rig.goal("models");
        done(rig.copier.started());
        rig.wait("result");
    }

    #[test]
    fn stop_works_while_the_folders_are_checked() {
        if !has_node() {
            return;
        }
        let (tx, checks) = channel();
        let rig = Rig::with(|files| files.slow = Mutex::new(Some(tx)));
        rig.goal("x");
        let go_on = checks.recv_timeout(PATIENCE).unwrap();
        rig.stop();
        // Without waiting for the disk.
        assert_eq!(rig.next(), stopped());
        assert!(!rig.engines.goal_under_way());
        *lock(&rig.files.slow) = None;
        rig.goal("models");
        done(rig.copier.started());
        go_on.send(()).unwrap();
        rig.wait("result");
        done(rig.copier.started());
        assert_eq!(rig.order("files done").last().unwrap(), "files done");
        assert!(rig.copier.none_started(), "the first one copies nothing");
    }

    #[test]
    fn a_copy_follows_the_end_of_every_goal() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        let start = |goal: &str| {
            rig.goal(goal);
            done(rig.copier.started());
            rig.order("files done");
        };
        let after = |copying: Copying| {
            // Told before the copy that is still going on has ended.
            assert!(!rig.engines.goal_under_way());
            assert_eq!(rig.engines.copy_now(PHONE), Err(CopyError::Busy));
            done(copying);
            rig.order("files done");
            assert!(rig.copier.none_started(), "one is enough");
        };
        start("models");
        assert_eq!(rig.wait("result")["ok"], false);
        after(rig.copier.started());

        // Stopped by the person, with a question open that closes with it.
        start("ask");
        rig.wait("needs_you");
        rig.stop();
        assert_eq!(rig.wait("result")["cancelled"], true);
        after(rig.copier.started());

        start("x");
        let id = rig.wait("approve_request")["id"].clone();
        rig.send(json!({ "t": "approve", "id": id, "decision": "once" }))
            .unwrap();
        assert_eq!(rig.wait("result")["ok"], true);
        after(rig.copier.started());

        // The engine dies, and says no result.
        start("crash");
        let copying = rig.copier.started();
        rig.wait_state("offline");
        after(copying);
    }

    #[test]
    fn a_copy_follows_an_engine_that_died_with_a_question_open() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        rig.goal("x");
        done(rig.copier.started());
        rig.wait("approve_request");
        lock(&lock(&rig.engine().run).as_ref().unwrap().program)
            .as_mut()
            .unwrap()
            .child
            .kill()
            .unwrap();
        let copying = rig.copier.started();
        rig.wait("closed");
        done(copying);
        rig.order("files done");
        assert!(rig.copier.none_started());
    }

    #[test]
    fn a_goal_for_a_phone_that_is_busy_copies_nothing() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        let is_refused = || {
            rig.goal("second");
            assert_eq!(rig.wait("error")["error"], "busy");
            assert!(rig.copier.none_started());
        };
        // The person has it. No goal, so no copy after it either.
        rig.send(json!({ "t": "takeover" })).unwrap();
        let taken = rig.wait("needs_you");
        is_refused();
        assert!(!rig.engines.goal_under_way());
        let done_with_it = json!({ "t": "needs_you_answer", "id": taken["id"], "outcome": "done" });
        rig.send(done_with_it).unwrap();
        rig.wait_state("ready");
        rig.engine_is_idle();
        assert!(rig.copier.none_started());

        // Another goal has it, and goes on.
        rig.goal("x");
        done(rig.copier.started());
        rig.wait("approve_request");
        is_refused();
        assert!(rig.engines.goal_under_way());
        rig.stop();
        assert_eq!(rig.wait("result")["cancelled"], true);
        done(rig.copier.started());
    }

    #[test]
    fn a_goal_waits_for_the_copy_after_another_one_and_then_has_its_own() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        rig.goal("models");
        done(rig.copier.started());
        rig.wait("result");
        let after = rig.copier.started();
        rig.goal("models");
        assert!(rig.engines.goal_under_way());
        assert!(rig.copier.none_started());
        done(after);
        done(rig.copier.started());
        let order = rig.order("status agent");
        let copies = [
            "files copying",
            "files done",
            "files copying",
            "files done",
            "status agent",
        ];
        let order: Vec<_> = order.into_iter().filter(|e| e != "status ready").collect();
        assert_eq!(order, copies);
        rig.wait("result");

        // Stopped while it waits: the copy of the one before goes on.
        let after = rig.copier.started();
        rig.goal("x");
        rig.stop();
        assert_eq!(rig.wait("result"), stopped());
        done(after);
        assert!(rig
            .order("files done")
            .iter()
            .all(|ev| ev != "files failed"));
        rig.engine_is_idle();
        assert!(rig.copier.none_started());
    }

    #[test]
    fn two_phones_do_not_wait_for_each_other() {
        if !has_node() {
            return;
        }
        let one = Rig::new();
        let two = Rig::of(Arc::clone(&one.engines), "phone-0000000b", |_| {});
        one.goal("models");
        two.goal("models");
        let copying = [&one, &two].map(|rig| rig.copier.started());
        one.stop();
        assert_eq!(one.wait("result"), stopped());
        let [of_one, of_two] = copying;
        of_one.wait_gone();
        assert!(!one.engine().goal_under_way() && two.engine().goal_under_way());
        done(of_two);
        assert_eq!(two.wait_state("agent")["goal"], "models");
        two.wait("result");
        done(two.copier.started());
        one.engine_is_idle();
        assert!(one.copier.none_started());
    }

    #[test]
    fn a_goal_ends_when_its_preparation_panics() {
        if !has_node() {
            return;
        }
        let rig = Rig::with(|files| files.panics = true);
        rig.goal("x");
        let result = rig.wait("result");
        assert_eq!(
            (&result["ok"], &result["cancelled"]),
            (&json!(false), &json!(false))
        );
        assert!(!rig.engines.goal_under_way());
    }

    #[test]
    fn no_goal_begins_once_the_app_ends() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        rig.goal("x");
        let copying = rig.copier.started();
        // As `stop_all` does before it stops the engines.
        rig.engines.copies.close(true);
        copying.wait_gone();
        assert_eq!(rig.wait("result"), stopped());
        rig.engine_is_idle();
    }

    #[test]
    fn copy_now_is_a_copy_of_its_own() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        rig.engines.copy_now(PHONE).unwrap();
        let copying = rig.copier.started();
        assert_eq!(rig.engines.copy_now(PHONE), Err(CopyError::Busy));
        assert!(!rig.engines.goal_under_way());
        done(copying);
        assert_eq!(rig.order("files done"), ["files copying", "files done"]);
        assert!(matches!(
            rig.engines.copy_now(HERE),
            Err(CopyError::Failed(_))
        ));
        rig.goal("x");
        done(rig.copier.started());
        rig.wait("approve_request");
        assert_eq!(rig.engines.copy_now(PHONE), Err(CopyError::Busy));
    }

    #[test]
    fn a_copy_can_be_stopped_by_itself() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        rig.engines.copy_now(PHONE).unwrap();
        let copying = rig.copier.started();
        rig.stop_copy();
        copying.wait_gone();
        assert_eq!(rig.order("files failed"), ["files copying", "files failed"]);

        // The one of a goal goes on: that ends with its goal.
        rig.goal("models");
        let copying = rig.copier.started();
        rig.stop_copy();
        assert!(rig.engines.goal_under_way());
        done(copying);
        assert!(!rig.order("result").contains(&"files failed".to_string()));

        // The one after it.
        let copying = rig.copier.started();
        rig.stop_copy();
        copying.wait_gone();
        assert_eq!(rig.wait("files")["state"], "copying");
        assert_eq!(rig.wait("files")["detail"], COPY_STOPPED);

        // Too late. The engine never hears of it.
        rig.stop_copy();
        rig.engine().send(json!({ "t": "permits" })).unwrap();
        let said = rig.until(|ev| ev["t"] == "permits");
        assert!(said.iter().all(|ev| ev["t"] != "error"), "{said:?}");
    }

    #[test]
    fn a_late_stop_for_a_goal_leaves_the_copy_after_it_alone() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        rig.goal("models");
        done(rig.copier.started());
        rig.wait("result");
        let after = rig.copier.started();
        rig.stop();
        assert!(rig.engines.is_copying(PHONE));
        done(after);
        assert!(!rig
            .order("files done")
            .contains(&"files failed".to_string()));
    }

    #[test]
    fn a_copy_that_is_stopped_while_the_folders_are_checked_says_so() {
        if !has_node() {
            return;
        }
        for shared in [true, false] {
            let (tx, checks) = channel();
            let rig = Rig::with(|files| {
                files.slow_copy = Mutex::new(Some(tx));
                files.shared = shared;
            });
            rig.engines.copy_now(PHONE).unwrap();
            let go_on = checks.recv_timeout(PATIENCE).unwrap();
            rig.stop_copy();
            go_on.send(()).unwrap();
            if shared {
                let stopped = rig.next();
                assert_eq!(
                    (&stopped["state"], &stopped["detail"]),
                    (&json!("failed"), &json!(COPY_STOPPED))
                );
            } else {
                // Switched off meanwhile: no word about a folder that is not shared.
                until("the copy ends", || !rig.engines.is_copying(PHONE));
                assert!(rig.said.try_recv().is_err());
            }
            assert!(rig.copier.none_started());
        }
    }

    #[test]
    fn the_person_reads_plain_sentences() {
        for (said, plain) in [
            ("plan6: adb: device '(hidden)' not found", NOT_CONNECTED),
            ("plan6: error: device '(hidden)' not found", NOT_CONNECTED),
            ("plan6: adb: device offline", NOT_CONNECTED),
            ("error: device offline", NOT_CONNECTED),
            ("adb: no devices/emulators found", NOT_CONNECTED),
            ("plan6: adb: device unauthorized.", NOT_ALLOWED),
            // The last of several lines.
            (
                "Otherwise check for a confirmation dialog on your device.",
                NOT_ALLOWED,
            ),
            ("plan6: adb: device still authorizing", NOT_ALLOWED),
            (
                "plan6: mkdir: '/sdcard/Unstuck': No space left on device",
                NO_SPACE,
            ),
            (
                "plan6: /home/me/Unstuck: Disk quota exceeded (os error 122)",
                NO_SPACE,
            ),
            ("plan6: C:\\me: Kein Platz (os error 112)", NO_SPACE),
            (
                "plan6: mkdir: '/sdcard/Unstuck': Permission denied",
                NOT_WRITTEN,
            ),
            (
                "plan6: mkdir: '/sdcard/adb: device offline': Read-only file system",
                NOT_WRITTEN,
            ),
            ("plan6: mkdir: '/sdcard/Unstuck': File exists", NOT_WRITTEN),
            (
                "plan6: Unstuck/film.mp4: there is not enough free space on the phone: it needs 620 MB and has 140 MB",
                "The phone does not have enough space for the next file: 620 MB must be free, and 140 MB is. Make space on it and try once more.",
            ),
            (
                "there is not enough free space on this computer: it needs 101 MB and has 0 MB",
                "This computer's disk does not have enough space for the next file: 101 MB must be free, and 0 MB is. Make space on it and try once more.",
            ),
            // In other words than are known here.
            (
                "plan6: a: there is not enough free space on the phone: it needs much",
                NO_SPACE,
            ),
            // Not on the phone.
            (
                "plan6: /home/me/Unstuck: Permission denied (os error 13)",
                NOT_COPIED,
            ),
            // Reading, not writing.
            (
                "plan6: find: /sdcard/Unstuck/a: Permission denied",
                NOT_COPIED,
            ),
            ("plan6: bad settings", NOT_COPIED),
            (
                "plan6: /sdcard/Unstuck is a link, and nothing is written through one",
                A_LINK,
            ),
            (
                "plan6: /home/me/a: b is a link, and nothing is written through one",
                A_LINK,
            ),
            ("exit code 3", NOT_COPIED),
            ("", NOT_COPIED),
        ] {
            assert_eq!(in_plain_words(said), plain, "{said}");
        }
        for (said, plain) in [
            (
                "Unstuck/a.jpg: larger than 500 MB",
                "Unstuck/a.jpg: larger than 500 MB",
            ),
            (
                "Unstuck/a.jpg: it did not arrive whole",
                "Unstuck/a.jpg: it did not arrive whole",
            ),
            (
                "Unstuck/there is not enough free space on the phone: adb: device offline",
                "Unstuck/there is not enough free space on the phone: the phone was not connected",
            ),
            (
                "Unstuck/a.jpg: /system/bin/sh: sha256sum: inaccessible or not found",
                "Unstuck/a.jpg: this phone cannot check whether files arrive whole",
            ),
            (
                "Unstuck/a.jpg: dd: /sdcard/Unstuck/.plan6-part: Input/output error",
                "Unstuck/a.jpg: it could not be copied",
            ),
            (
                "Unstuck/a.jpg: it did not arrive whole, or changed meanwhile",
                "Unstuck/a.jpg: it did not arrive whole, or changed meanwhile",
            ),
            (
                "\"Unstuck/adb: a\": its name does not work on every system",
                "\"Unstuck/adb: a\": its name does not work on every system",
            ),
            (
                "Unstuck/a.jpg: adb: device '(hidden)' not found",
                "Unstuck/a.jpg: the phone was not connected",
            ),
            (
                "Unstuck/a.jpg: it changed or came while files were being copied, so it is left for the next time",
                "Unstuck/a.jpg: it changed during the copy. The next copy takes it along",
            ),
            (
                "Unstuck/d/a.jpg: a folder on the way to it is a link",
                "Unstuck/d/a.jpg: a folder that it is in is a link on one side, and nothing is copied through links",
            ),
            (
                "Unstuck/a.jpg: there is a link or folder in its place",
                "Unstuck/a.jpg: a link or a folder is in its place",
            ),
            (
                "Unstuck/a.jpg: there is a link or folder in its place here",
                "Unstuck/a.jpg: a link or a folder is in its place on this computer",
            ),
            (
                "Unstuck/A.jpg: there is Unstuck/a.jpg too, and the names differ only in capitals",
                "Unstuck/A.jpg: rename this file or the other one, because their names differ only in capital letters: Unstuck/a.jpg",
            ),
            (
                "Unstuck/a.jpg: it could not get its place",
                "Unstuck/a.jpg: it arrived on the phone but could not be put in its place",
            ),
            // The program says more in a second line, which nobody reads.
            (
                "Unstuck/a.jpg: mv: bad '/sdcard/Unstuck/a.jpg': Permission denied",
                "Unstuck/a.jpg: it arrived on the phone but could not be put in its place",
            ),
            (
                "Unstuck/a.jpg: mv: bad '/sdcard/Unstuck/a.jpg': No space left on device",
                "Unstuck/a.jpg: there was not enough space",
            ),
            (
                "Unstuck/a.jpg: cat: write error: No space left on device",
                "Unstuck/a.jpg: there was not enough space",
            ),
            (
                "Unstuck/a.jpg: cat: '/sdcard/Unstuck/a.jpg': Permission denied",
                "Unstuck/a.jpg: the phone does not allow Unstuck to read or write it",
            ),
        ] {
            assert_eq!(why_left_out(said), plain);
        }
        for why in [
            Trouble::PhoneFull,
            Trouble::ComputerFull,
            Trouble::StoodStill,
            Trouble::NoSign,
        ] {
            // It must be true, and helps nobody without a way out.
            assert!(!why.text().contains("The rest is copied"));
        }
    }

    #[test]
    fn what_the_person_can_do_about_a_file_is_said() {
        let folder = |side: &str| {
            format!(
                "there is a file on {side} where its folder has to be. Rename or move that file"
            )
        };
        let (phone, here) = (folder("the phone"), folder("this computer"));
        let denied = "the phone does not allow Unstuck to read or write it";
        let denied_here = "this computer does not allow Unstuck to read or write it. Check who may use the file and its folder";
        let gone = "it was deleted, moved or renamed during the copy";
        let long = "its name is too long, together with its folders. Give it a shorter one";
        let lost = "the connection to the phone was lost. Check the cable and copy once more";
        let open = "another program has it open. Close it there and copy once more";
        let odd = "it could not be copied";
        for (reason, elsewhere, on_windows) in [
            ("mkdir: '/sdcard/Unstuck/d': File exists", &*phone, &*phone),
            (
                "mkdir: '/sdcard/Unstuck/d/e': Not a directory",
                &phone,
                &phone,
            ),
            ("File exists (os error 17)", &here, odd),
            ("Not a directory (os error 20)", &here, odd),
            ("(os error 183)", odd, &here),
            (
                "dd: /sdcard/Unstuck/.plan6-part: Permission denied",
                denied,
                denied,
            ),
            (
                "dd: /sdcard/Unstuck/.plan6-part: Operation not permitted",
                denied,
                denied,
            ),
            (
                "mkdir: '/sdcard/Unstuck/d': Read-only file system",
                denied,
                denied,
            ),
            ("Permission denied (os error 13)", denied_here, odd),
            ("Operation not permitted (os error 1)", denied_here, odd),
            ("Zugriff verweigert (os error 5)", odd, denied_here),
            (
                "cat: /sdcard/Unstuck/a: No such file or directory",
                gone,
                gone,
            ),
            ("No such file or directory (os error 2)", gone, gone),
            ("Pfad nicht gefunden. (os error 3)", odd, gone),
            (
                "dd: /sdcard/Unstuck/.plan6-part: File name too long",
                long,
                long,
            ),
            ("File name too long (os error 36)", long, odd),
            ("File name too long (os error 63)", long, odd),
            ("(os error 206)", odd, long),
            ("error: closed", lost, lost),
            ("adb: error: closed", lost, lost),
            (
                "error: protocol fault (couldn't read status): Connection reset by peer",
                lost,
                lost,
            ),
            ("cat: write error: Broken pipe", lost, lost),
            // The same number is another thing on another system, and Windows says it in its own language.
            ("Broken pipe (os error 32)", lost, open),
            ("Datei wird verwendet. (os error 32)", lost, open),
            ("(os error 33)", odd, open),
            (
                "dd: /sdcard/Unstuck/.plan6-part: Input/output error",
                odd,
                odd,
            ),
        ] {
            for (is_windows, plain) in [(false, elsewhere), (true, on_windows)] {
                let why = left_out_on(reason, is_windows).unwrap_or(odd.into());
                assert_eq!(why, plain, "{reason}, Windows: {is_windows}");
            }
        }
        assert_eq!(
            why_left_out("Unstuck/a: error: closed"),
            format!("Unstuck/a: {lost}")
        );
        // No program says this any more.
        assert!(odd_reason("Unstuck/a: it is gone again").is_some());
    }

    /// An engine that outlived the app holds the lock.
    #[test]
    fn a_copy_that_still_finishes_is_named() {
        assert_eq!(
            in_plain_words("plan6: another agent is already using this device"),
            "An earlier copy with this phone is still finishing. Wait a moment and try once more."
        );
        assert!(trouble("Unstuck/another agent is already using this device: odd").is_none());
    }

    #[test]
    fn a_hundred_files_that_were_left_out_are_named_and_the_others_counted() {
        let said = vec!["Unstuck/a: larger than 500 MB".to_string(); 107];
        let named = left_out(&said);
        assert_eq!((named.len(), &*named[99]), (101, &*said[0]));
        assert_eq!(named[100], "and 7 more");
        assert_eq!(left_out(&said[..100]), said[..100]);
        let long = left_out(&[format!("Unstuck/{}: larger than 5 MB", "é".repeat(5000))]);
        assert_eq!(long[0].chars().count(), 300);
        // The reason is at the end.
        let long = left_out(&[format!("Unstuck/{}: odd", "é".repeat(5000))]);
        assert_eq!(long[0].chars().count(), 300);
    }

    #[test]
    fn removing_a_phone_or_quitting_ends_its_copy() {
        if !has_node() {
            return;
        }
        for quit in [false, true] {
            // A goal that waits, one that works, and none.
            for goal in ["waits", "works", "none"] {
                let rig = Rig::new();
                if goal == "none" {
                    rig.engines.copy_now(PHONE).unwrap();
                } else {
                    rig.goal("x");
                }
                let copying = rig.copier.started();
                let copying = if goal == "works" {
                    done(copying);
                    rig.wait("approve_request");
                    None
                } else {
                    Some(copying)
                };
                if quit {
                    rig.engines.stop_all(PATIENCE);
                } else {
                    rig.engines.remove(PHONE);
                }
                if let Some(copying) = copying {
                    copying.wait_gone();
                }
                assert!(!rig.engines.goal_under_way());
                assert!(rig.copier.none_started(), "{goal}: nor one after it");
                let said: Vec<_> = rig.said.try_iter().collect();
                let results = said.iter().filter(|ev| **ev == stopped()).count();
                assert_eq!(results, usize::from(goal == "waits"));
            }
        }
    }

    #[test]
    fn the_engine_starts_again_before_the_copy_when_the_media_folders_changed() {
        if !has_node() {
            return;
        }
        let rig = Rig::with(|files| files.again = Mutex::new(Some(Ok(stand_in()))));
        rig.goal("models");
        done(rig.copier.started());
        let mut order = rig.order("result");
        // The copy may begin while the windows are still being told that the engine is ready.
        let ready = order.iter().position(|ev| ev == "status ready").unwrap();
        order.remove(ready);
        assert_eq!(
            order,
            [
                "status offline",
                "files copying",
                "files done",
                "status agent",
                "error",
                "result"
            ]
        );
        // What was told last about files outlives a start.
        done(rig.copier.started());
        rig.order("files done");
        rig.engines
            .start_with(PHONE, stand_in(), |_| Duration::ZERO, |_| {});
        assert_eq!(rig.engine().snapshot().last().unwrap()["state"], "done");
    }

    /// Says that it runs, and never that it is ready.
    fn silent() -> CuSpawn {
        CuSpawn {
            args: vec![
                "-e".into(),
                "console.log('{\"t\":\"up\"}'); setInterval(() => {}, 1000)".into(),
            ],
            ..stand_in()
        }
    }

    #[test]
    fn a_goal_ends_when_the_engine_does_not_start_again() {
        if !has_node() {
            return;
        }
        let not_begun = |text: &str| {
            let mut result = stopped();
            (result["cancelled"], result["text"]) = (json!(false), json!(text));
            result
        };
        let rig = Rig::with(|files| {
            files.again = Mutex::new(Some(Ok(silent())));
            files.ready_within = Duration::from_millis(50);
        });
        rig.goal("x");
        assert_eq!(rig.wait("result"), not_begun(NOT_READY));
        assert!(!rig.engines.goal_under_way());
        // The next one waits for the same engine.
        rig.goal("x");
        assert_eq!(rig.wait("result"), not_begun(NOT_READY));
        assert!(rig.copier.none_started());

        *lock(&rig.files.again) = Some(Err("why".into()));
        rig.goal("x");
        assert_eq!(rig.wait("result"), not_begun("why"));

        // Wrong settings need no waiting.
        let rig = Rig::new();
        let mut wrong = stand_in();
        *wrong.args.last_mut().unwrap() = "wrong".into();
        *lock(&rig.files.again) = Some(Ok(wrong));
        rig.goal("x");
        assert_eq!(rig.wait("result"), not_begun(WRONG_SETTINGS));
        assert!(rig.copier.none_started());
    }

    #[test]
    fn stop_works_while_the_engine_starts_again() {
        if !has_node() {
            return;
        }
        let rig = Rig::with(|files| files.again = Mutex::new(Some(Ok(silent()))));
        rig.goal("x");
        rig.wait("up");
        assert!(rig.engines.goal_under_way() && !rig.engine().begin_restart());
        rig.stop();
        assert_eq!(rig.next(), stopped());
        assert!(rig.engine().is_running() && !rig.engines.goal_under_way());
        assert!(rig.copier.none_started());
        // Switched off meanwhile: nothing is started after that.
        *lock(&rig.files.again) = Some(Ok(stand_in()));
        let (tx, checks) = channel();
        *lock(&rig.files.slow) = Some(tx);
        rig.goal("x");
        let go_on = checks.recv_timeout(PATIENCE).unwrap();
        rig.engine().stop(Duration::ZERO);
        assert_eq!(rig.wait("result"), stopped());
        go_on.send(()).unwrap();
        assert!(!rig.engine().is_running());
        assert_eq!(
            rig.send(json!({ "t": "goal", "goal": "x" })),
            Err(NOT_RUNNING.into())
        );
    }

    #[test]
    fn an_unreachable_phone_gives_the_goal_its_normal_result() {
        if !has_node() {
            return;
        }
        let rig = Rig::with(|files| {
            let mut lost = silent();
            lost.args[1] = "console.log('{\"t\":\"error\",\"error\":\"device\",\"detail\":\"gone\"}');
                process.stdin.on('data', () => console.log('{\"t\":\"result\",\"text\":\"the device cannot be reached\"}'))".into();
            files.again = Mutex::new(Some(Ok(lost)));
            files.copy = Mutex::new(Ok(None));
        });
        rig.goal("x");
        assert_eq!(rig.wait("result")["text"], "the device cannot be reached");
    }

    #[test]
    fn a_restart_that_waited_for_a_goal_follows_one_that_never_began() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        rig.goal("x");
        let _copying = rig.copier.started();
        assert!(rig.engine().restart_later(), "models changed");
        assert!(!rig.engine().take_restart());
        rig.stop();
        assert!(rig.engine().take_restart());
        // No goal while it starts.
        assert!(rig.engine().begin_restart());
        assert!(rig.send(json!({ "t": "goal", "goal": "x" })).is_err());
        rig.engine().go_on();
        rig.goal("models");
    }

    #[test]
    fn a_goal_for_an_engine_that_is_gone_ends() {
        if !has_node() {
            return;
        }
        let rig = Rig::new();
        rig.goal("x");
        let copying = rig.copier.started();
        // As between two starts of a program that ended by itself.
        let run = lock(&rig.engine().run).take();
        done(copying);
        assert_eq!(rig.wait("result")["text"], NOT_SENT);
        *lock(&rig.engine().run) = run;
    }

    /// What the app does, with a check of the folders that ends when the goal does.
    struct Slow(Arc<dyn Files>);

    impl Files for Slow {
        fn start_again(&self, wanted: &dyn Fn() -> bool) -> Result<bool, String> {
            until("the goal ends", || !wanted());
            Ok(false)
        }

        fn copy(&self, _: &dyn Fn() -> bool) -> Result<Option<crate::cu_copy::Job>, String> {
            Ok(None)
        }

        fn is_shared(&self) -> bool {
            self.0.is_shared()
        }

        fn tell(&self, ev: &Value) {
            self.0.tell(ev);
        }

        fn ended_early(&self) {
            self.0.ended_early();
        }
    }

    #[test]
    fn the_windows_see_the_goal_that_waits_in_every_status() {
        if !has_node() {
            return;
        }
        let app = TestApp::new("waits");
        let (tx, said) = channel();
        app.listen_any(CU_EVENT_NAME, move |e| {
            let _ = tx.send(serde_json::from_str::<Value>(e.payload()).unwrap());
        });
        let next = |t: &str| loop {
            let ev = said.recv_timeout(PATIENCE).expect(t);
            if ev["t"] == t {
                return ev;
            }
        };
        let engines = app.state::<CuEngines>();
        engines.start(&app, PHONE, "Phone", stand_in());
        assert_eq!(next("status")["goal"], Value::Null);
        let files = cu_devices::files_of(&app, PHONE, "Phone");
        engines.with_files(PHONE, Arc::new(Slow(files)));
        engines
            .send(PHONE, json!({ "t": "goal", "goal": "x" }))
            .unwrap();
        // Without the goal, "offline" would mean for the page that nothing is under way.
        let offline = json!({ "t": "status", "state": "offline", "goal": null });
        tell(&app, PHONE, "Phone", &offline);
        assert_eq!(next("status")["goal"], "x");
        let kept = || engines.snapshot(&app.state())[0]["goal"].clone();
        assert_eq!(kept(), "x");
        engines.send(PHONE, json!({ "t": "stop_agent" })).unwrap();
        let mut result = stopped();
        result["device"] = json!(PHONE);
        assert_eq!(next("result"), result);
        assert_eq!(next("status")["goal"], Value::Null);
        assert_eq!(kept(), Value::Null);
    }

    #[test]
    fn this_computer_is_as_before() {
        if !has_node() {
            return;
        }
        let engines = CuEngines::default();
        let (tx, said) = channel();
        let say = move |ev: &Value| drop(tx.send(ev.clone()));
        engines.start_with(HERE, stand_in(), |_| Duration::ZERO, say);
        while said.recv_timeout(PATIENCE).unwrap()["state"] != "ready" {}
        engines
            .send(HERE, json!({ "t": "goal", "goal": "models" }))
            .unwrap();
        let next = || said.recv_timeout(PATIENCE).unwrap()["t"].clone();
        assert_eq!(
            [next(), next(), next(), next()],
            ["status", "error", "result", "status"]
        );
        engines.stop_all(PATIENCE);
        assert!(said.try_iter().all(|ev| ev["t"] != "files"));
    }
}
