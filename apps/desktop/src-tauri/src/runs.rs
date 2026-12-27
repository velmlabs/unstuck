//! Counts the goals that another device starts here through Unstuck Cloud. A run is reserved before the engine gets the
//! goal, is charged at its first step, and is given back when it ends or is stopped without one. All that Unstuck Cloud is told is a
//! random id: nothing about the goal. With a relay of one's own, and for goals typed on this computer, nothing is sent.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use rand_core::{OsRng, RngCore};
use serde_json::{json, Value};
use tauri::async_runtime::{block_on, spawn, JoinHandle};

use crate::cloud::{send_json, url_at};
use crate::crypto::b64url;
use crate::secrets::{SecretBackend, SecretsStore};

#[derive(Clone, Copy)]
pub struct Times {
    /// For each call.
    pub limit: Duration,
    /// Before a report is tried a second and a third time.
    pub pauses: [Duration; 2],
}

pub const TIMES: Times = Times {
    limit: Duration::from_secs(10),
    pauses: [Duration::from_secs(1), Duration::from_secs(3)],
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RunRefusal {
    NoCredits,
    Unreachable,
}

impl RunRefusal {
    /// As the device that sent the goal is told.
    pub fn error(self) -> &'static str {
        match self {
            Self::NoCredits => "no_credits",
            Self::Unreachable => "cloud_unreachable",
        }
    }
}

/// The calls about one run, by its id.
pub trait RunApi: Send + Sync + 'static {
    fn reserve(&self, run: &str) -> impl Future<Output = Result<(), RunRefusal>> + Send;
    fn started(&self, run: &str) -> impl Future<Output = Result<(), String>> + Send;
    fn ended(&self, run: &str) -> impl Future<Output = Result<(), String>> + Send;
}

/// Unstuck Cloud, as this computer was signed in when the run was reserved. The reports go there too, whatever the
/// person signs in to meanwhile.
pub struct CloudRuns {
    http: reqwest::Client,
    origin: String,
    token: String,
}

/// One run that was reserved.
pub struct RunMeter<A: RunApi> {
    api: Arc<A>,
    id: String,
    times: Times,
    /// The engine has begun with the goal.
    at_work: bool,
    /// The report of the first step.
    started: Option<JoinHandle<()>>,
}

const RUNS: &str = "/api/v1/desktop/runs";
/// Says nothing about the run or the account.
const GIVEN_UP: &str = "unstuck-desktop: a report about a run did not reach Unstuck Cloud";

impl CloudRuns {
    async fn post(&self, path: &str, body: Option<&Value>) -> Result<u16, String> {
        let url = url_at(&self.origin, path)?;
        let res = send_json(&self.http, "POST", url, Some(&self.token), body).await?;
        Ok(res.status)
    }

    async fn report(&self, run: &str, what: &str) -> Result<(), String> {
        match self.post(&format!("{RUNS}/{run}/{what}"), None).await? {
            200..300 => Ok(()),
            status => Err(format!("status {status}")),
        }
    }
}

impl RunApi for CloudRuns {
    async fn reserve(&self, run: &str) -> Result<(), RunRefusal> {
        match self.post(RUNS, Some(&json!({ "id": run }))).await {
            Ok(200) => Ok(()),
            Ok(402) => Err(RunRefusal::NoCredits),
            _ => Err(RunRefusal::Unreachable),
        }
    }

    async fn started(&self, run: &str) -> Result<(), String> {
        self.report(run, "started").await
    }

    async fn ended(&self, run: &str) -> Result<(), String> {
        self.report(run, "ended").await
    }
}

/// Before the engine gets a goal from another device. `None` when nobody counts it. Waits for the network.
pub fn reserve<B: SecretBackend>(
    secrets: &SecretsStore<B>,
    http: &reqwest::Client,
    origin: &str,
    times: Times,
) -> Result<Option<RunMeter<CloudRuns>>, RunRefusal> {
    let token = secrets.cloud_desktop_token();
    let Some(token) = token.map_err(|_| RunRefusal::Unreachable)? else {
        return Ok(None);
    };
    let cloud = CloudRuns {
        http: http.clone(),
        origin: origin.into(),
        token,
    };
    RunMeter::start(cloud, times).map(Some)
}

impl<A: RunApi> RunMeter<A> {
    /// Reserves a run. Waits for the answer.
    pub fn start(api: A, times: Times) -> Result<Self, RunRefusal> {
        let mut random = [0u8; 16];
        OsRng.fill_bytes(&mut random);
        let run = Self {
            api: Arc::new(api),
            id: b64url(&random),
            times,
            at_work: false,
            started: None,
        };
        let answer =
            block_on(async { tokio::time::timeout(times.limit, run.api.reserve(&run.id)).await });
        match answer.unwrap_or(Err(RunRefusal::Unreachable)) {
            Ok(()) => Ok(run),
            // Nothing was reserved.
            Err(RunRefusal::NoCredits) => Err(RunRefusal::NoCredits),
            // It may have been reserved all the same.
            Err(RunRefusal::Unreachable) => {
                run.ended();
                Err(RunRefusal::Unreachable)
            }
        }
    }

    /// For everything the engine says from when it gets the goal until somebody asks for a stop.
    pub fn engine_said(&mut self, ev: &Value) {
        if ev["t"] == "status" && ev["state"] == "agent" {
            self.at_work = true;
        } else if self.at_work && is_step(ev) {
            self.first_step();
        }
    }

    /// Reports it in the background. Only the first call counts.
    fn first_step(&mut self) {
        if self.started.is_some() {
            return;
        }
        let (api, id, times) = (Arc::clone(&self.api), self.id.clone(), self.times);
        self.started = Some(spawn(async move {
            tell_cloud(times, || api.started(&id)).await;
        }));
    }

    /// Reports it in the background, after the report of the first step has arrived or was given up.
    pub fn ended(self) {
        spawn(async move {
            if let Some(started) = self.started {
                let _ = started.await;
            }
            tell_cloud(self.times, || self.api.ended(&self.id)).await;
        });
    }
}

/// Tries up to three times. Whether it arrived.
async fn insist<F: Future<Output = Result<(), String>>>(
    times: Times,
    report: impl Fn() -> F,
) -> bool {
    let mut pauses = times.pauses.into_iter();
    loop {
        let answer = tokio::time::timeout(times.limit, report()).await;
        if matches!(answer, Ok(Ok(()))) {
            return true;
        }
        let Some(pause) = pauses.next() else {
            return false;
        };
        tokio::time::sleep(pause).await;
    }
}

async fn tell_cloud<F: Future<Output = Result<(), String>>>(times: Times, report: impl Fn() -> F) {
    if !insist(times, report).await {
        eprintln!("{GIVEN_UP}");
    }
}

/// What a run costs its credit for: the engine has made its plan, has done something, also without asking because a
/// person allowed it for good, or asks or calls a person. Any other line does not count, also one of a later engine.
fn is_step(ev: &Value) -> bool {
    match ev["t"].as_str() {
        Some("approve_request" | "needs_you") => true,
        Some("activity") => {
            let text = ev["text"].as_str().unwrap_or_default();
            [
                "Planned ",
                "Did: ",
                "Asks you: ",
                "By your standing permission: ",
                "Needs you: ",
            ]
            .iter()
            .any(|line| text.starts_with(line))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
    use std::sync::Mutex;
    use std::thread;

    use crate::cu_link::tests::{has_node, Live, PATIENCE};
    use crate::cu_remote::tests::{with_id, AGENT, PHONE};
    use crate::secrets::tests::InMemoryBackend;
    use crate::secrets::{KEY_DESKTOP_TOKEN, KEY_MODE, MODE_CLOUD, MODE_SELF_HOSTED};

    const SHORT: Times = Times {
        limit: PATIENCE,
        pauses: [Duration::from_millis(5); 2],
    };
    /// Long enough for a report that should not come.
    const QUIET: Duration = Duration::from_millis(150);

    fn step(text: &str) -> Value {
        json!({ "t": "activity", "at": 1, "text": text })
    }

    fn status(state: &str) -> Value {
        json!({ "t": "status", "state": state })
    }

    /// Says what it was called for. Each report fails as often as it is told to.
    struct Fake {
        calls: Mutex<std::sync::mpsc::Sender<(&'static str, String)>>,
        reserved: Result<(), RunRefusal>,
        hangs: bool,
        failures: Mutex<u32>,
        slow: Duration,
    }

    impl Fake {
        fn new() -> (Self, Receiver<(&'static str, String)>) {
            let (calls, called) = channel();
            let fake = Self {
                calls: Mutex::new(calls),
                reserved: Ok(()),
                hangs: false,
                failures: Mutex::new(0),
                slow: Duration::ZERO,
            };
            (fake, called)
        }

        async fn report(&self, what: &'static str, run: &str) -> Result<(), String> {
            let _ = self.calls.lock().unwrap().send((what, run.into()));
            tokio::time::sleep(self.slow).await;
            let mut failures = self.failures.lock().unwrap();
            if *failures == 0 {
                return Ok(());
            }
            *failures -= 1;
            Err("no".into())
        }
    }

    impl RunApi for Fake {
        async fn reserve(&self, run: &str) -> Result<(), RunRefusal> {
            let _ = self.calls.lock().unwrap().send(("reserve", run.into()));
            if self.hangs {
                std::future::pending::<()>().await;
            }
            self.reserved
        }

        async fn started(&self, run: &str) -> Result<(), String> {
            self.report("started", run).await
        }

        async fn ended(&self, run: &str) -> Result<(), String> {
            self.report("ended", run).await
        }
    }

    fn next(called: &Receiver<(&'static str, String)>) -> &'static str {
        called.recv_timeout(PATIENCE).expect("no call").0
    }

    fn quiet(called: &Receiver<(&'static str, String)>) {
        let more = called.recv_timeout(QUIET);
        assert!(more.is_err(), "{more:?}");
    }

    #[derive(Debug, PartialEq)]
    struct Call {
        path: String,
        token: String,
        body: String,
    }

    /// Unstuck Cloud on this computer.
    struct Cloud {
        origin: String,
        calls: Receiver<Call>,
    }

    impl Cloud {
        /// `answer` gives the status for a path; it can take its time.
        fn new(answer: impl Fn(&str) -> u16 + Send + Sync + 'static) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let (said, calls) = channel();
            let answer = Arc::new(answer);
            thread::spawn(move || {
                for stream in listener.incoming() {
                    let (mut stream, said) = (stream.unwrap(), said.clone());
                    let answer = Arc::clone(&answer);
                    thread::spawn(move || {
                        let mut input = BufReader::new(stream.try_clone().unwrap());
                        let mut lines = vec![];
                        loop {
                            let mut line = String::new();
                            if input.read_line(&mut line).unwrap() == 0 {
                                return;
                            }
                            if line.trim().is_empty() {
                                break;
                            }
                            lines.push(line.trim().to_string());
                        }
                        let header = |name: &str| {
                            lines.iter().find_map(|l| {
                                let (n, v) = l.split_once(": ")?;
                                n.eq_ignore_ascii_case(name).then(|| v.to_string())
                            })
                        };
                        let length = header("content-length").map_or(0, |n| n.parse().unwrap());
                        let mut body = vec![0; length];
                        input.read_exact(&mut body).unwrap();
                        let mut first = lines[0].split(' ');
                        assert_eq!(first.next(), Some("POST"));
                        let path = first.next().unwrap().to_string();
                        let call = Call {
                            path: path.clone(),
                            token: header("authorization").unwrap_or_default(),
                            body: String::from_utf8(body).unwrap(),
                        };
                        let _ = said.send(call);
                        let status = answer(&path);
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status} x\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                        );
                    });
                }
            });
            Self { origin, calls }
        }

        fn working() -> Self {
            Self::new(|path| if path == RUNS { 200 } else { 204 })
        }

        fn next(&self) -> Call {
            self.calls.recv_timeout(PATIENCE).expect("no call")
        }

        /// The next call is to reserve a run: its id.
        fn reserved(&self) -> String {
            let call = self.next();
            assert_eq!(call.path, RUNS);
            let body: Value = serde_json::from_str(&call.body).unwrap();
            let id = body["id"].as_str().unwrap().to_string();
            assert_eq!(body, json!({ "id": id }));
            id
        }

        fn told(&self, run: &str, what: &str) {
            let call = self.next();
            let path = format!("{RUNS}/{run}/{what}");
            assert_eq!((call.path, call.body), (path, String::new()));
        }

        fn quiet(&self) {
            let more = self.calls.recv_timeout(QUIET);
            assert_eq!(more, Err(RecvTimeoutError::Timeout));
        }
    }

    type Store = SecretsStore<InMemoryBackend>;

    fn signed_in(mode: &str) -> Arc<Store> {
        let store = Store::new("test", InMemoryBackend::default());
        sign_in(&store, mode, "usdt_1");
        Arc::new(store)
    }

    fn sign_in(store: &Store, mode: &str, token: &str) {
        let entries = [(KEY_MODE, mode), (KEY_DESKTOP_TOKEN, token)];
        store.replace_all(&entries).unwrap();
    }

    /// With the stand-in for plan6 and a cloud. An agent and a phone are connected.
    fn live(cloud: &Cloud, store: &Arc<Store>) -> Live {
        let mut live = Live::new();
        let (store, origin) = (Arc::clone(store), cloud.origin.clone());
        live.reserve = Box::new(move || reserve(&store, &client(), &origin, SHORT));
        live.switch_on();
        live.open("a", AGENT, "agent");
        live.open("p", PHONE, "phone");
        live.wait("a", json!({ "state": "ready" }));
        live
    }

    fn client() -> reqwest::Client {
        crate::cloud::HttpClient::default().0
    }

    /// Has it approve the only question of a goal.
    fn approve(live: &Live) {
        let asked = live.wait("p", json!({ "t": "question" }));
        let yes = json!({ "t": "approve", "id": asked["question"], "decision": "once" });
        live.desktop(yes).unwrap();
        live.wait("p", json!({ "t": "result" }));
    }

    #[test]
    fn without_a_reservation_the_goal_does_not_start() {
        if !has_node() {
            return;
        }
        for (status, error) in [
            (402, "no_credits"),
            (400, "cloud_unreachable"),
            (401, "cloud_unreachable"),
            (404, "cloud_unreachable"),
            (409, "cloud_unreachable"),
            (500, "cloud_unreachable"),
        ] {
            let cloud = Cloud::new(move |path| if path == RUNS { status } else { 204 });
            let live = live(&cloud, &signed_in(MODE_CLOUD));
            live.goal("a", "goal-0001", "Share the note");
            live.wait(
                "a",
                json!({ "t": "refused", "id": "goal-0001", "error": error }),
            );
            live.wait("a", json!({ "state": "ready" }));
            assert!(!live.engine().goal_under_way());
            let run = cloud.reserved();
            // What was not understood may have been reserved all the same.
            if status != 402 {
                cloud.told(&run, "ended");
            }
            cloud.quiet();
        }
    }

    #[test]
    fn a_cloud_that_is_not_there_or_does_not_answer_is_unreachable() {
        let nobody = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let store = signed_in(MODE_CLOUD);
        let origin = format!("http://{nobody}");
        let run = reserve(&store, &client(), &origin, SHORT);
        assert_eq!(run.err(), Some(RunRefusal::Unreachable));
        // Signed in without a token.
        store.delete(KEY_DESKTOP_TOKEN).unwrap();
        let run = reserve(&store, &client(), &origin, SHORT);
        assert_eq!(run.err(), Some(RunRefusal::Unreachable));

        let (mut fake, called) = Fake::new();
        fake.hangs = true;
        let limit = Duration::from_millis(20);
        let run = RunMeter::start(fake, Times { limit, ..SHORT });
        assert_eq!(run.err(), Some(RunRefusal::Unreachable));
        // It may have arrived.
        let (reserved, ended) = (called.recv_timeout(PATIENCE), called.recv_timeout(PATIENCE));
        assert_eq!(reserved.unwrap().1, ended.as_ref().unwrap().1);
        assert_eq!(ended.unwrap().0, "ended");
        assert_eq!(TIMES.limit, Duration::from_secs(10));
    }

    #[test]
    fn charged_once_at_the_first_step() {
        let question = json!({ "t": "approve_request", "id": "q1", "text": "Allow?" });
        let help = json!({ "t": "needs_you", "id": "q1", "kind": "question", "text": "Which?" });
        for first in [
            step("Planned 2 steps"),
            step("Did: open notes"),
            step("Asks you: tap \"Send\""),
            step("By your standing permission: tap \"Save\""),
            step("Needs you: sign in"),
            question,
            help,
        ] {
            let (fake, called) = Fake::new();
            let mut run = RunMeter::start(fake, SHORT).ok().unwrap();
            assert_eq!(next(&called), "reserve");
            // From before.
            run.engine_said(&step("Did: open notes"));
            run.engine_said(&status("ready"));
            run.engine_said(&status("agent"));
            // Nothing was done yet.
            run.engine_said(&step("Goal: Share the note"));
            for text in [
                "Waiting: no answer; trying again in 5 s",
                "Not done: tap \"Send\"",
                "The decision model failed: no answer",
                "Something that a later engine says",
            ] {
                run.engine_said(&step(text));
            }
            quiet(&called);
            run.engine_said(&first);
            assert_eq!(next(&called), "started");
            run.engine_said(&first);
            run.engine_said(&step("Did: tap \"Send\""));
            quiet(&called);
            run.ended();
            assert_eq!(next(&called), "ended");
            quiet(&called);
        }
    }

    #[test]
    fn nothing_that_comes_after_a_stop_is_charged() {
        if !has_node() {
            return;
        }
        type Stop = fn(&Live);
        let stops: [Stop; 4] = [
            |live| live.send("a", with_id("stop", "goal-0001")),
            |live| live.send("p", with_id("stop", "goal-0001")),
            |live| live.desktop(json!({ "t": "stop_agent" })).unwrap(),
            |live| live.remove(AGENT),
        ];
        for stop in stops {
            let cloud = Cloud::working();
            let live = live(&cloud, &signed_in(MODE_CLOUD));
            // The engine makes its plan, does a step and asks after the stop has reached it.
            live.goal("a", "goal-0001", "late");
            live.wait("p", json!({ "t": "activity", "text": "Goal: late" }));
            let run = cloud.reserved();
            stop(&live);
            live.wait("p", json!({ "t": "activity", "text": "Planned 2 steps" }));
            live.wait("p", json!({ "t": "question" }));
            live.wait("p", json!({ "t": "result", "cancelled": true }));
            cloud.told(&run, "ended");
            cloud.quiet();
        }

        // Switched off, which ends the goal at once.
        let cloud = Cloud::working();
        let live = live(&cloud, &signed_in(MODE_CLOUD));
        live.goal("a", "goal-0001", "late");
        live.wait("p", json!({ "t": "activity", "text": "Goal: late" }));
        let run = cloud.reserved();
        live.switch_off();
        live.engine_says(&step("Planned 2 steps"));
        cloud.told(&run, "ended");
        cloud.quiet();
    }

    #[test]
    fn who_is_signed_in_nowhere_starts_nothing_from_outside() {
        let store = Store::new("test", InMemoryBackend::default());
        let run = reserve(&store, &client(), "http://127.0.0.1:1", SHORT);
        assert_eq!(run.err(), Some(RunRefusal::Unreachable));
        store.set(KEY_DESKTOP_TOKEN, "paired-long-ago").unwrap();
        let run = reserve(&store, &client(), "http://127.0.0.1:1", SHORT);
        assert!(matches!(run, Ok(None)));
    }

    #[test]
    fn a_report_that_is_given_up_is_known() {
        for (failures, arrives) in [(0, true), (2, true), (3, false)] {
            let (mut fake, _called) = Fake::new();
            fake.failures = Mutex::new(failures);
            let done = block_on(insist(SHORT, || fake.started("x")));
            assert_eq!(done, arrives, "{failures}");
        }
    }

    #[test]
    fn a_goal_that_fails_before_its_first_step_is_not_charged() {
        let (fake, called) = Fake::new();
        let mut run = RunMeter::start(fake, SHORT).ok().unwrap();
        run.engine_said(&status("agent"));
        run.engine_said(&step("Goal: x"));
        run.engine_said(&json!({ "t": "error", "error": "device", "detail": "gone" }));
        run.engine_said(&step("Stopped: lost the connection"));
        run.engine_said(&json!({ "t": "result", "ok": false, "text": "gone" }));
        run.ended();
        assert_eq!((next(&called), next(&called)), ("reserve", "ended"));
        quiet(&called);

        if !has_node() {
            return;
        }
        let cloud = Cloud::working();
        let live = live(&cloud, &signed_in(MODE_CLOUD));
        for (id, text) in [("goal-0001", "models"), ("goal-0002", "permission")] {
            live.goal("a", id, text);
            live.wait("a", json!({ "t": "result", "goal": id, "ok": false }));
            let run = cloud.reserved();
            cloud.told(&run, "ended");
        }
        cloud.quiet();
    }

    #[test]
    fn a_run_is_counted_from_its_first_step_to_its_end() {
        if !has_node() {
            return;
        }
        let cloud = Cloud::working();
        let live = live(&cloud, &signed_in(MODE_CLOUD));
        live.goal("a", "goal-0001", "Share the note");
        approve(&live);
        let run = cloud.reserved();
        assert_eq!(run.len(), 22);
        cloud.told(&run, "started");
        cloud.told(&run, "ended");
        // One that breaks off after its first step stays charged.
        live.goal("p", "goal-0002", "crash");
        live.wait("p", json!({ "t": "result", "ok": false }));
        let second = cloud.reserved();
        assert_ne!(run, second);
        cloud.told(&second, "started");
        cloud.told(&second, "ended");
        cloud.quiet();
    }

    #[test]
    fn a_run_ends_when_the_engine_cannot_take_it_or_is_switched_off() {
        if !has_node() {
            return;
        }
        let cloud = Cloud::working();
        let live = live(&cloud, &signed_in(MODE_CLOUD));
        assert!(live.engine().begin_restart());
        live.goal("a", "goal-0001", "x");
        live.wait("a", json!({ "t": "refused", "error": "busy" }));
        let run = cloud.reserved();
        cloud.told(&run, "ended");
        live.engine().go_on();
        // As when the app ends: the report is on its way before the engine has stopped.
        live.goal("a", "goal-0002", "x");
        live.wait("a", json!({ "state": "waiting" }));
        live.switch_off();
        let run = cloud.reserved();
        cloud.told(&run, "started");
        cloud.told(&run, "ended");
        cloud.quiet();
    }

    #[test]
    fn started_is_tried_three_times_and_never_stops_the_run() {
        let begin = |failures: u32, times: Times| {
            let (mut fake, called) = Fake::new();
            fake.failures = Mutex::new(failures);
            fake.slow = Duration::from_millis(30);
            let mut run = RunMeter::start(fake, times).ok().unwrap();
            run.engine_said(&status("agent"));
            run.engine_said(&step("Planned 1 step"));
            assert_eq!(next(&called), "reserve");
            (run, called)
        };
        // The end waits for all three.
        let (run, called) = begin(3, SHORT);
        run.ended();
        for what in ["started", "started", "started", "ended"] {
            assert_eq!(next(&called), what);
        }
        quiet(&called);
        // The end is tried again in the same way.
        let (run, called) = begin(100, SHORT);
        run.ended();
        for what in ["started", "started", "started", "ended", "ended", "ended"] {
            assert_eq!(next(&called), what);
        }
        quiet(&called);
        // Once it has worked it is not sent again, and a call without an answer counts as one that failed.
        let limit = Duration::from_millis(1);
        let (run, called) = begin(0, Times { limit, ..SHORT });
        assert_eq!((next(&called), next(&called)), ("started", "started"));
        drop(run);
        let (run, called) = begin(1, SHORT);
        assert_eq!((next(&called), next(&called)), ("started", "started"));
        quiet(&called);
        run.ended();
        assert_eq!(next(&called), "ended");

        if !has_node() {
            return;
        }
        let cloud = Cloud::new(|path| if path == RUNS { 200 } else { 500 });
        let live = live(&cloud, &signed_in(MODE_CLOUD));
        live.goal("p", "goal-0001", "Share the note");
        let asked = live.wait("p", json!({ "t": "question" }));
        let yes = json!({ "t": "approve", "id": asked["question"], "decision": "once" });
        live.desktop(yes).unwrap();
        let over = live.wait("p", json!({ "t": "result" }));
        assert_eq!(over["ok"], true);
    }

    #[test]
    fn a_self_hosted_relay_reports_nothing() {
        if !has_node() {
            return;
        }
        let cloud = Cloud::working();
        let live = live(&cloud, &signed_in(MODE_SELF_HOSTED));
        live.goal("a", "goal-0001", "Share the note");
        approve(&live);
        cloud.quiet();
    }

    #[test]
    fn a_goal_typed_on_the_desktop_reports_nothing() {
        if !has_node() {
            return;
        }
        let cloud = Cloud::working();
        let live = live(&cloud, &signed_in(MODE_CLOUD));
        live.desktop(json!({ "t": "goal", "goal": "Share the note" }))
            .unwrap();
        approve(&live);
        cloud.quiet();
    }

    #[test]
    fn stop_works_while_the_reservation_is_pending() {
        if !has_node() {
            return;
        }
        let (go_on, wait) = channel::<()>();
        let wait = Mutex::new(wait);
        let cloud = Cloud::new(move |path| {
            if path != RUNS {
                return 204;
            }
            let _ = wait.lock().unwrap().recv();
            200
        });
        let live = live(&cloud, &signed_in(MODE_CLOUD));
        live.goal("a", "goal-0001", "Share the note");
        let start = live.starting();
        let (store, origin) = (signed_in(MODE_CLOUD), cloud.origin.clone());
        let starting = thread::spawn(move || start(reserve(&store, &client(), &origin, SHORT)));
        let run = cloud.reserved();
        live.send("a", with_id("stop", "goal-0001"));
        live.wait("a", json!({ "t": "result", "cancelled": true }));
        // Not before the reservation has its answer.
        cloud.quiet();
        go_on.send(()).unwrap();
        starting.join().unwrap();
        cloud.told(&run, "ended");
        assert!(!live.engine().goal_under_way());
        cloud.quiet();

        // The next goal is counted by itself.
        go_on.send(()).unwrap();
        live.goal("a", "goal-0002", "Share the note");
        live.wait("a", json!({ "state": "waiting" }));
        let next = cloud.reserved();
        assert_ne!(next, run);
        cloud.told(&next, "started");
    }

    #[test]
    fn reports_go_to_where_the_run_was_reserved() {
        if !has_node() {
            return;
        }
        let cloud = Cloud::working();
        let store = signed_in(MODE_CLOUD);
        let live = live(&cloud, &store);
        live.goal("a", "goal-0001", "Share the note");
        live.wait("a", json!({ "state": "waiting" }));
        sign_in(&store, MODE_SELF_HOSTED, "another");
        live.desktop(json!({ "t": "stop_agent" })).unwrap();
        live.wait("a", json!({ "t": "result" }));
        let tokens = [cloud.next(), cloud.next(), cloud.next()].map(|call| call.token);
        assert_eq!(tokens, ["Bearer usdt_1"; 3]);
        // The next one is the new relay's own matter.
        live.goal("a", "goal-0002", "models");
        live.wait("a", json!({ "t": "result", "goal": "goal-0002" }));
        cloud.quiet();
    }
}
