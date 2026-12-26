//! Controlling computer use on this computer from another device: which messages count, whose goal is under way, and
//! what each device gets to know. An agent may start goals and stop its own; only a person answers questions, on this
//! computer or on a phone.
//!
//! `RemoteControl` holds the rules and only says what has to be done. `CuRemote` keeps it behind one lock and does it.
//! Nothing here may log a goal, a question or a message.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rand_core::{OsRng, RngCore};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::computer_use::{ComputerUseManager, CuEngines, HERE};
use crate::cu_settings::GOAL_UNDER_WAY;
use crate::devices::DeviceKind;
use crate::sidecar::{SidecarManager, MAX_LINE_BYTES};

/// The only device a message can name today.
const THIS_COMPUTER: &str = "this-computer";
/// The relay drops a connection that is silent for 600 s. With `TICK` this stays under 240 s.
const STATUS_EVERY: u64 = 200_000;
const TICK: Duration = Duration::from_secs(30);
/// Ids of finished goals kept for each device.
const FINISHED_KEPT: usize = 1000;
/// Room for what goes around a message on its way.
const MAX_MESSAGE: usize = MAX_LINE_BYTES - 1024;

/// How the engine begins a line about a question. The first two come before the question itself.
const QUESTION_LINES: [&str; 5] = [
    "Asks you: ",
    "Needs you: ",
    "You allowed: ",
    "Your answer: ",
    "The approval no longer counts: ",
];
/// The same, anywhere in a line or a result.
const QUESTION_WORDS: [&str; 2] = ["(approved by the owner", "the owner is needed: "];
/// The engine cuts its lines, so only the beginning of a question is looked for in them.
const COMPARED_CHARS: usize = 60;
const RESULT_HIDDEN: &str =
    "The computer shows how it ended: that repeats a question for a person.";
const NOT_OPEN: &str = "that question is no longer open";

/// The engine's device for the one that a message names.
fn engine_device(named: &str) -> Option<&'static str> {
    (named == THIS_COMPUTER).then_some(HERE)
}

/// What each kind of device may send. Everything else is dropped.
pub fn may_send(kind: DeviceKind, t: &str) -> bool {
    match t {
        "goal" | "apps" | "stop" | "pause" | "resume" => true,
        "approve" | "answer" => kind == DeviceKind::Phone,
        _ => false,
    }
}

#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum Owner {
    Desktop,
    Device(String),
}

/// `id` was made by the device that sent the goal, or here for one typed on this computer. The engine does not know it.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub struct Goal {
    pub id: String,
    pub text: String,
    pub owner: Owner,
}

#[cfg_attr(test, derive(Debug, PartialEq))]
pub enum Effect {
    ToEngine(Value),
    ToSession {
        session: String,
        m: Value,
    },
    /// The goal has the computer from now on, but the engine does not have the goal yet: see `take_to_engine`.
    StartGoal(Goal),
    EndSession {
        session: String,
    },
}

/// A message in the form of `protocol/src/computer-use.ts`.
enum Request<'a> {
    Goal {
        id: &'a str,
        text: &'a str,
    },
    Stop {
        id: &'a str,
    },
    Pause {
        id: &'a str,
    },
    Resume {
        id: &'a str,
    },
    Apps,
    Approve {
        question: &'a str,
        decision: &'a str,
    },
    AnswerText {
        question: &'a str,
        text: &'a str,
    },
    AnswerOutcome {
        question: &'a str,
        outcome: &'a str,
    },
}

fn is_goal_id(id: &str) -> bool {
    (8..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

/// The device a message names and what it asks for. `None` when its form is wrong in any way.
fn parse(m: &Value) -> Option<(&str, Request<'_>)> {
    let fields = m.as_object()?;
    let text = |name: &str, max: usize| {
        let text = fields.get(name)?.as_str()?;
        (1..=max).contains(&text.chars().count()).then_some(text)
    };
    let one_of = |name: &str, known: [&str; 2]| {
        let value = fields.get(name)?.as_str()?;
        known.contains(&value).then_some(value)
    };
    let id = || fields.get("id")?.as_str().filter(|id| is_goal_id(id));
    let question = || text("question", 128);
    let (request, count) = match fields.get("t")?.as_str()? {
        "goal" => {
            let (id, text) = (id()?, text("goal", 4000)?);
            (Request::Goal { id, text }, 4)
        }
        "stop" => (Request::Stop { id: id()? }, 3),
        "pause" => (Request::Pause { id: id()? }, 3),
        "resume" => (Request::Resume { id: id()? }, 3),
        "apps" => (Request::Apps, 2),
        "approve" => {
            let (question, decision) = (question()?, one_of("decision", ["once", "deny"])?);
            (Request::Approve { question, decision }, 4)
        }
        "answer" if fields.contains_key("text") => {
            let (question, text) = (question()?, text("text", 4000)?);
            (Request::AnswerText { question, text }, 4)
        }
        "answer" => {
            let (question, outcome) = (question()?, one_of("outcome", ["done", "cant_solve"])?);
            (Request::AnswerOutcome { question, outcome }, 4)
        }
        _ => return None,
    };
    // All fields were looked at, so one more is an unknown one.
    (fields.len() == count).then_some((text("device", 128)?, request))
}

#[derive(Clone)]
struct Session {
    device: String,
    kind: DeviceKind,
    /// The status it got last, and when.
    told: Value,
    told_at: u64,
}

struct Running {
    goal: Goal,
    /// The engine has it. Before that it can still be called off.
    sent: bool,
    since: u64,
    /// The beginnings of all questions of this goal, which its agent must not see.
    hidden: Vec<String>,
}

struct Question {
    id: String,
    /// As in the messages: `approval`, `question` or `takeover`.
    kind: String,
    /// The message for a phone.
    m: Value,
    asked_at: u64,
    /// The engine was sent an answer, from here or from a phone.
    answered: bool,
}

/// The rules. Sessions are the connections of devices; a device can have more than one.
#[derive(Default)]
pub struct RemoteControl {
    /// Computer use is switched on here.
    on: bool,
    /// The engine runs and reaches the desktop.
    reachable: bool,
    paused: bool,
    running: Option<Running>,
    question: Option<Question>,
    sessions: BTreeMap<String, Session>,
    /// Sessions that asked for the list of apps.
    want_apps: BTreeSet<String>,
    /// How the last goal ended, for a device that was not connected then.
    missed: HashMap<String, Value>,
    /// Ids that a device cannot use again, so that a goal sent twice is not done twice.
    finished: HashMap<String, VecDeque<String>>,
    /// Ids of sessions that came twice.
    ended: HashSet<String>,
    /// Ids of devices are never used again.
    removed: HashSet<String>,
    dropped: u64,
    /// Milliseconds, as `tick` said last.
    now: u64,
}

impl RemoteControl {
    /// A device is connected. It gets the status, and what it missed.
    pub fn opened(&mut self, session: &str, device: &str, kind: DeviceKind) -> Vec<Effect> {
        // Whose session it is never changes: with an id that comes twice, nobody knows who sends the messages.
        if self.sessions.contains_key(session) {
            self.closed(session);
            self.ended.insert(session.into());
        }
        // A device can also have been removed while it connected.
        if self.ended.contains(session) || self.removed.contains(device) {
            return vec![Effect::EndSession {
                session: session.into(),
            }];
        }
        let new = Session {
            device: device.into(),
            kind,
            told: Value::Null,
            told_at: self.now,
        };
        self.sessions.insert(session.into(), new);
        let mut effects = self.statuses();
        effects.extend(self.missed.remove(device).map(|m| to(session, m)));
        if let (DeviceKind::Phone, Some(question)) = (kind, &self.question) {
            let mut m = question.m.clone();
            let gone = (self.now - question.asked_at) as f64 / 1000.0;
            m["seconds"] = json!((number(&m["seconds"]).as_f64().unwrap_or(0.0) - gone).max(0.0));
            effects.push(to(session, m));
        }
        effects
    }

    /// Its goal goes on.
    pub fn closed(&mut self, session: &str) {
        self.sessions.remove(session);
        self.want_apps.remove(session);
    }

    /// The process that holds the connections is gone.
    pub fn all_closed(&mut self) {
        self.sessions.clear();
        self.ended.clear();
        self.want_apps.clear();
    }

    pub fn incoming(&mut self, session: &str, m: &Value) -> Vec<Effect> {
        let t = m["t"].as_str().unwrap_or_default();
        let from = self.sessions.get(session);
        let Some(from) = from.filter(|s| may_send(s.kind, t)).cloned() else {
            self.dropped += 1;
            return vec![];
        };
        let refuse = |device: &str, error: &str| {
            let mut refused =
                json!({ "t": "refused", "device": device, "what": t, "error": error });
            if let Some(id) = m["id"].as_str().filter(|id| is_goal_id(id)) {
                refused["id"] = id.into();
            }
            vec![to(session, refused)]
        };
        let Some((device, request)) = parse(m) else {
            return refuse(THIS_COMPUTER, "bad_message");
        };
        if engine_device(device).is_none() {
            return refuse(device, "unknown_device");
        }
        if !self.on {
            return refuse(device, "off");
        }
        let done = match request {
            Request::Goal { id, text } => self.goal(session, &from, id, text),
            Request::Stop { id } => self.may_control(&from, id).map(|()| self.stop()),
            Request::Pause { id } => self
                .may_control(&from, id)
                .map(|()| vec![Effect::ToEngine(json!({ "t": "pause" }))]),
            Request::Resume { id } => self
                .may_control(&from, id)
                .map(|()| vec![Effect::ToEngine(json!({ "t": "resume" }))]),
            Request::Apps => self.apps(session),
            Request::Approve { question, decision } => self
                .answer(question, &["approval"])
                .map(|()| json!({ "t": "approve", "id": question, "decision": decision }))
                .map(|cmd| vec![Effect::ToEngine(cmd)]),
            // The engine takes no empty answer, and the question would stay open.
            Request::AnswerText { text, .. } if text.trim().is_empty() => Err("bad_message"),
            Request::AnswerText { question, text } => self
                .answer(question, &["question"])
                .map(|()| json!({ "t": "needs_you_answer", "id": question, "text": text }))
                .map(|cmd| vec![Effect::ToEngine(cmd)]),
            Request::AnswerOutcome { question, outcome } => {
                let kinds: &[&str] = match outcome {
                    "done" => &["takeover"],
                    _ => &["takeover", "question"],
                };
                self.answer(question, kinds)
                    .map(
                        |()| json!({ "t": "needs_you_answer", "id": question, "outcome": outcome }),
                    )
                    .map(|cmd| vec![Effect::ToEngine(cmd)])
            }
        };
        done.unwrap_or_else(|error| refuse(device, error))
    }

    fn goal(
        &mut self,
        session: &str,
        from: &Session,
        id: &str,
        text: &str,
    ) -> Result<Vec<Effect>, &'static str> {
        let goal = Goal {
            id: id.into(),
            text: text.into(),
            owner: Owner::Device(from.device.clone()),
        };
        if let Some(running) = &self.running {
            // Sent again, for example because the connection broke before it knew that the first one had arrived.
            if running.goal == goal {
                return Ok(vec![to(session, self.status_for(from))]);
            }
            return Err("busy");
        }
        // The engine would refuse an empty one.
        if text.trim().is_empty() || self.has_finished(&from.device, id) {
            return Err("bad_message");
        }
        self.begin(goal.clone(), false);
        let mut effects = vec![Effect::StartGoal(goal)];
        effects.extend(self.statuses());
        Ok(effects)
    }

    fn begin(&mut self, goal: Goal, sent: bool) {
        self.running = Some(Running {
            goal,
            sent,
            since: self.now,
            hidden: vec![],
        });
    }

    /// Whether this device may stop, pause or resume the goal with this id. An agent does not learn whether it guessed
    /// the id of a goal that is not its own.
    fn may_control(&self, from: &Session, id: &str) -> Result<(), &'static str> {
        let Some(Running { goal, .. }) = &self.running else {
            return Err("too_late");
        };
        let mine = goal.owner == Owner::Device(from.device.clone());
        if goal.id == id && (mine || from.kind == DeviceKind::Phone) {
            return Ok(());
        }
        let foreign = !mine && from.kind == DeviceKind::Agent;
        if foreign && !self.has_finished(&from.device, id) {
            Err("not_yours")
        } else {
            Err("too_late")
        }
    }

    /// The engine says when the goal is over. One that it does not have yet is over at once.
    fn stop(&mut self) -> Vec<Effect> {
        if self.running.as_ref().is_some_and(|r| !r.sent) {
            return self.end_goal(cancelled("It was stopped before it started."));
        }
        vec![Effect::ToEngine(json!({ "t": "stop_agent" }))]
    }

    fn apps(&mut self, session: &str) -> Result<Vec<Effect>, &'static str> {
        if self.running.is_some() {
            return Err("busy");
        }
        let asked = !self.want_apps.is_empty();
        self.want_apps.insert(session.into());
        Ok(if asked {
            vec![]
        } else {
            vec![Effect::ToEngine(json!({ "t": "apps" }))]
        })
    }

    /// Takes the open question for one answer: the first one counts.
    fn answer(&mut self, id: &str, kinds: &[&str]) -> Result<(), &'static str> {
        let open = self.question.as_mut().filter(|q| q.id == id && !q.answered);
        let question = open.ok_or("too_late")?;
        if !kinds.contains(&question.kind.as_str()) {
            return Err("bad_message");
        }
        question.answered = true;
        Ok(())
    }

    /// For everything the engine says, after `engine_let_go`.
    pub fn engine_event(&mut self, ev: &Value) -> Vec<Effect> {
        if !self.on {
            return vec![];
        }
        match ev["t"].as_str() {
            Some("status") => {
                self.reachable = ev["state"] != "offline";
                self.paused = ev["paused"] == true;
                let mut effects = self.statuses();
                if !self.reachable && self.running.is_none() {
                    effects.extend(self.refuse_apps("off"));
                }
                effects
            }
            Some("approve_request") => self.asked(ev, "approval"),
            Some("needs_you") => self.asked(ev, ev["kind"].as_str().unwrap_or_default()),
            Some("closed") if self.question.as_ref().is_some_and(|q| ev["id"] == *q.id) => {
                let how = ev["how"].as_str().filter(|how| {
                    matches!(*how, "answered" | "resolved" | "cancelled" | "timed_out")
                });
                let mut effects = self.close_question(how.unwrap_or("resolved"));
                effects.extend(self.statuses());
                effects
            }
            Some("activity") => self.activity(ev),
            Some("result") if self.running.as_ref().is_some_and(|r| r.sent) => {
                let flag = |name: &str| ev[name] == true;
                self.end_goal(json!({
                    "ok": flag("ok"),
                    "confirmed": flag("confirmed"),
                    "cancelled": flag("cancelled"),
                    "text": ev["text"].as_str().unwrap_or_default(),
                    "seconds": number(&ev["seconds"]),
                }))
            }
            Some("apps") => self.app_list(ev),
            Some("error") => match ev["error"].as_str() {
                // The engine did not understand an answer, so the question can be answered again.
                Some("bad_message") => {
                    self.answer_again();
                    vec![]
                }
                Some("busy") if self.running.is_some() => self.refuse_apps("busy"),
                // With a goal under way its result says it.
                Some("device" | "failed") if self.running.is_none() => self.refuse_apps("off"),
                _ => vec![],
            },
            _ => vec![],
        }
    }

    /// For what the engine says while it has no goal, before `engine_event`: a goal that was sent to it is then over
    /// without a result. Either the engine did not take it, or the engine has ended.
    pub fn engine_let_go(&mut self, ev: &Value) -> Vec<Effect> {
        let Some(running) = self.running.as_ref().filter(|r| r.sent) else {
            return vec![];
        };
        let id = running.goal.id.clone();
        let seconds = (self.now - running.since) / 1000;
        match (ev["t"].as_str(), ev["error"].as_str()) {
            (Some("error"), Some(error @ ("busy" | "bad_message"))) => {
                self.goal_refused(&id, error)
            }
            (Some("error"), _) | (Some("status"), _) => {
                self.reachable = false;
                self.end_goal(json!({ "ok": false, "confirmed": false, "cancelled": false,
                    "text": "Computer use ended before the goal was reached.", "seconds": seconds }))
            }
            _ => vec![],
        }
    }

    fn asked(&mut self, ev: &Value, kind: &str) -> Vec<Effect> {
        let Some(id) = ev["id"].as_str() else {
            return vec![];
        };
        let text = ev["text"].as_str().unwrap_or_default();
        let action = text
            .strip_prefix("Allow plan6 to ")
            .map(|action| action.strip_suffix('?').unwrap_or(action));
        self.hide(text);
        self.hide(action.unwrap_or_default());
        let mut m = json!({ "t": "question", "device": THIS_COMPUTER, "question": id, "kind": kind,
            "text": text, "seconds": number(&ev["seconds"]) });
        for name in ["details", "picture"] {
            if ev[name].is_string() {
                m[name] = ev[name].clone();
            }
        }
        if m.to_string().len() > MAX_MESSAGE {
            m.as_object_mut().map(|m| m.remove("picture"));
        }
        self.question = Some(Question {
            id: id.into(),
            kind: kind.into(),
            m: m.clone(),
            asked_at: self.now,
            answered: false,
        });
        let mut effects = self.to_phones(&m);
        effects.extend(self.statuses());
        effects
    }

    fn close_question(&mut self, how: &str) -> Vec<Effect> {
        let Some(question) = self.question.take() else {
            return vec![];
        };
        self.to_phones(
            &json!({ "t": "question_closed", "device": THIS_COMPUTER, "question": question.id, "how": how }),
        )
    }

    /// Keeps this from the agent whose goal is under way.
    fn hide(&mut self, text: &str) {
        let start: String = text.chars().take(COMPARED_CHARS).collect();
        let start = start.trim();
        if let Some(running) = self.running.as_mut().filter(|_| !start.is_empty()) {
            if !running.hidden.iter().any(|h| h == start) {
                running.hidden.push(start.into());
            }
        }
    }

    fn activity(&mut self, ev: &Value) -> Vec<Effect> {
        let text = ev["text"].as_str().unwrap_or_default();
        let about = QUESTION_LINES.iter().find_map(|l| text.strip_prefix(l));
        self.hide(about.unwrap_or_default());
        let Some(running) = self.running.as_ref().filter(|r| r.sent) else {
            return vec![];
        };
        let m = json!({ "t": "activity", "device": THIS_COMPUTER, "goal": running.goal.id,
            "at": number(&ev["at"]), "text": text });
        let hidden = self.question.is_some() || about.is_some() || running.hides(text);
        self.each(|s| match s.kind {
            DeviceKind::Phone => Some(m.clone()),
            DeviceKind::Agent => (running.is_of(&s.device) && !hidden).then(|| m.clone()),
        })
    }

    fn app_list(&mut self, ev: &Value) -> Vec<Effect> {
        let known = |app: &Value| {
            let name = app["name"].as_str()?;
            Some(
                json!({ "name": name, "allowed": app["allowed"] == true, "commands": app["commands"] == true }),
            )
        };
        let apps: Vec<Value> = ev["apps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(known)
            .collect();
        let m = json!({ "t": "apps", "device": THIS_COMPUTER, "apps": apps });
        let asked = std::mem::take(&mut self.want_apps);
        asked.iter().map(|session| to(session, m.clone())).collect()
    }

    fn refuse_apps(&mut self, error: &str) -> Vec<Effect> {
        let m = json!({ "t": "refused", "device": THIS_COMPUTER, "what": "apps", "error": error });
        let asked = std::mem::take(&mut self.want_apps);
        asked.iter().map(|session| to(session, m.clone())).collect()
    }

    /// The goal under way is over. `result` is the message without its goal.
    fn end_goal(&mut self, result: Value) -> Vec<Effect> {
        let mut effects = self.close_question("cancelled");
        let Some(running) = self.running.take() else {
            return effects;
        };
        let mut m = result;
        m["t"] = "result".into();
        m["device"] = THIS_COMPUTER.into();
        m["goal"] = running.goal.id.clone().into();
        let mut for_agent = m.clone();
        if m["text"].as_str().is_some_and(|text| running.hides(text)) {
            for_agent["text"] = RESULT_HIDDEN.into();
        }
        effects.extend(self.each(|s| match s.kind {
            DeviceKind::Phone => Some(m.clone()),
            DeviceKind::Agent => running.is_of(&s.device).then(|| for_agent.clone()),
        }));
        if let Owner::Device(device) = &running.goal.owner {
            self.keep_if_missed(device, for_agent);
            if !self.removed.contains(device) {
                let ids = self.finished.entry(device.clone()).or_default();
                ids.push_back(running.goal.id);
                if ids.len() > FINISHED_KEPT {
                    ids.pop_front();
                }
            }
        }
        effects.extend(self.statuses());
        effects
    }

    /// For when the device connects again.
    fn keep_if_missed(&mut self, device: &str, m: Value) {
        let connected = self.sessions.values().any(|s| s.device == device);
        if !connected && !self.removed.contains(device) {
            self.missed.insert(device.into(), m);
        }
    }

    fn has_finished(&self, device: &str, id: &str) -> bool {
        self.finished
            .get(device)
            .is_some_and(|ids| ids.iter().any(|f| f == id))
    }

    /// A goal typed on this computer. The caller sends it to the engine, then calls `statuses`, or `goal_refused` when
    /// that failed.
    pub fn local_goal(&mut self, text: &str) -> Result<Goal, &'static str> {
        if self.running.is_some() {
            return Err("busy");
        }
        let mut random = [0u8; 8];
        OsRng.fill_bytes(&mut random);
        let goal = Goal {
            id: format!("desktop-{:016x}", u64::from_be_bytes(random)),
            text: text.into(),
            owner: Owner::Desktop,
        };
        self.begin(goal.clone(), true);
        Ok(goal)
    }

    /// Whether the goal of a `StartGoal` is still wanted. If so the caller sends it to the engine now.
    pub fn take_to_engine(&mut self, goal: &Goal) -> bool {
        match &mut self.running {
            Some(running) if running.goal == *goal && !running.sent => {
                running.sent = true;
                true
            }
            _ => false,
        }
    }

    /// The goal did not start. Its device may send it again under the same id.
    pub fn goal_refused(&mut self, id: &str, error: &str) -> Vec<Effect> {
        let Some(running) = self.running.take_if(|r| r.goal.id == id) else {
            return vec![];
        };
        let mut effects = vec![];
        if let Owner::Device(device) = &running.goal.owner {
            let m = json!({ "t": "refused", "device": THIS_COMPUTER, "what": "goal", "id": id, "error": error });
            effects = self.each(|s| (s.device == *device).then(|| m.clone()));
            self.keep_if_missed(device, m);
        }
        effects.extend(self.statuses());
        effects
    }

    /// The person answers on this computer.
    pub fn local_answer(&mut self, id: &str) -> Result<(), &'static str> {
        let open = self.question.as_mut().filter(|q| q.id == id && !q.answered);
        open.map(|q| q.answered = true).ok_or("too_late")
    }

    /// The person stops whatever is under way. The engine is told as well, by the caller.
    pub fn local_stop(&mut self) -> Vec<Effect> {
        if self.running.as_ref().is_some_and(|r| !r.sent) {
            return self.stop();
        }
        vec![]
    }

    fn answer_again(&mut self) {
        if let Some(question) = &mut self.question {
            question.answered = false;
        }
    }

    /// The engine could not be given this.
    fn not_sent(&mut self, cmd: &Value) -> Vec<Effect> {
        match cmd["t"].as_str() {
            Some("apps") => self.refuse_apps("off"),
            Some("approve" | "needs_you_answer") => {
                self.answer_again();
                vec![]
            }
            _ => vec![],
        }
    }

    /// Computer use was switched on or off here. Off ends everything at once; the engine may take some seconds more.
    pub fn switched(&mut self, on: bool) -> Vec<Effect> {
        if self.on == on {
            return vec![];
        }
        self.on = on;
        self.reachable = false;
        self.paused = false;
        let mut effects = self.end_goal(cancelled("Computer use was switched off."));
        effects.extend(self.refuse_apps("off"));
        effects.extend(self.statuses());
        effects
    }

    pub fn device_removed(&mut self, device: &str) -> Vec<Effect> {
        self.removed.insert(device.into());
        self.missed.remove(device);
        self.finished.remove(device);
        let gone: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.device == device)
            .map(|(session, _)| session.clone())
            .collect();
        gone.iter().for_each(|session| self.closed(session));
        let mut effects = match &self.running {
            Some(running) if running.is_of(device) => self.stop(),
            _ => vec![],
        };
        effects.extend(
            gone.into_iter()
                .map(|session| Effect::EndSession { session }),
        );
        effects
    }

    /// `now` is in milliseconds since any moment.
    pub fn tick(&mut self, now: u64) -> Vec<Effect> {
        self.now = self.now.max(now);
        for session in self.sessions.values_mut() {
            if self.now - session.told_at >= STATUS_EVERY {
                session.told = Value::Null;
            }
        }
        self.statuses()
    }

    /// Messages that a device was not allowed to send.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    fn status_for(&self, s: &Session) -> Value {
        let status = |state: &str, paused: bool, goal: Value| json!({ "t": "status", "device": THIS_COMPUTER, "state": state, "paused": paused, "goal": goal });
        let agent = s.kind == DeviceKind::Agent;
        let at_work = match self.question {
            Some(_) => "waiting",
            None => "working",
        };
        match &self.running {
            _ if !self.on => status("off", false, Value::Null),
            Some(r) if agent && !r.is_of(&s.device) => status("busy", false, Value::Null),
            Some(r) => {
                let mine = r.is_of(&s.device);
                let goal = json!({ "id": r.goal.id, "mine": mine, "text": r.goal.text });
                status(at_work, self.paused, goal)
            }
            None if self.reachable => status("ready", self.paused, Value::Null),
            None => status("offline", self.paused, Value::Null),
        }
    }

    /// For each session whose status has changed.
    pub fn statuses(&mut self) -> Vec<Effect> {
        let mut effects = vec![];
        let ids: Vec<String> = self.sessions.keys().cloned().collect();
        for id in ids {
            let status = self.status_for(&self.sessions[&id]);
            if let Some(session) = self.sessions.get_mut(&id).filter(|s| s.told != status) {
                session.told = status.clone();
                session.told_at = self.now;
                effects.push(to(&id, status));
            }
        }
        effects
    }

    fn each(&self, m: impl Fn(&Session) -> Option<Value>) -> Vec<Effect> {
        let sessions = self.sessions.iter();
        sessions.filter_map(|(id, s)| Some(to(id, m(s)?))).collect()
    }

    fn to_phones(&self, m: &Value) -> Vec<Effect> {
        self.each(|s| (s.kind == DeviceKind::Phone).then(|| m.clone()))
    }
}

impl Running {
    fn is_of(&self, device: &str) -> bool {
        matches!(&self.goal.owner, Owner::Device(owner) if owner == device)
    }

    /// Whether this repeats a question of this goal.
    fn hides(&self, text: &str) -> bool {
        QUESTION_WORDS.iter().any(|words| text.contains(words))
            || self.hidden.iter().any(|hidden| text.contains(hidden))
    }
}

fn to(session: &str, m: Value) -> Effect {
    Effect::ToSession {
        session: session.into(),
        m,
    }
}

fn cancelled(text: &str) -> Value {
    json!({ "ok": false, "confirmed": false, "cancelled": true, "text": text, "seconds": 0 })
}

fn number(v: &Value) -> Value {
    if v.is_number() {
        v.clone()
    } else {
        json!(0)
    }
}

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
    later: Sender<Later>,
    waiting: Mutex<Option<Receiver<Later>>>,
    since: Instant,
}

impl Default for CuRemote {
    fn default() -> Self {
        let (later, waiting) = channel();
        Self {
            control: Mutex::default(),
            later,
            waiting: Mutex::new(Some(waiting)),
            since: Instant::now(),
        }
    }
}

impl CuRemote {
    fn lock(&self) -> MutexGuard<'_, RemoteControl> {
        let mut control = self.control.lock().unwrap_or_else(PoisonError::into_inner);
        let statuses = control.tick(self.since.elapsed().as_millis() as u64);
        self.say(statuses);
        control
    }

    /// Everything but `ToEngine`. In order, since the caller holds the lock.
    fn say(&self, effects: impl IntoIterator<Item = Effect>) {
        for effect in effects {
            let later = match effect {
                Effect::ToSession { session, m } => {
                    Later::Line(json!({ "t": "cu_out", "sessionId": session, "m": m }))
                }
                Effect::EndSession { session } => Later::Line(
                    json!({ "t": "cu_end", "sessionId": session, "error": "desktop_stopped" }),
                ),
                Effect::StartGoal(goal) => Later::Start(goal),
                Effect::ToEngine(_) => continue,
            };
            let _ = self.later.send(later);
        }
    }

    fn act(
        &self,
        engine: &ComputerUseManager,
        change: impl FnOnce(&mut RemoteControl) -> Vec<Effect>,
    ) {
        let mut control = self.lock();
        for effect in change(&mut control) {
            if let Effect::ToEngine(cmd) = effect {
                if engine.send(cmd.clone()).is_err() {
                    self.say(control.not_sent(&cmd));
                }
            } else {
                self.say([effect]);
            }
        }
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

    pub fn sessions_lost(&self) {
        self.lock().all_closed();
    }

    /// What the engine of this computer said, after its manager has recorded it.
    pub fn engine_said(&self, engine: &ComputerUseManager, ev: &Value) {
        self.act(engine, |control| {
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
        let mut control = self.lock();
        match cmd["t"].as_str() {
            Some("goal") => {
                let text = cmd["goal"].as_str().unwrap_or_default();
                let goal = control.local_goal(text).map_err(|_| GOAL_UNDER_WAY)?;
                let sent = engine.send(cmd);
                self.say(match sent {
                    Ok(()) => control.statuses(),
                    Err(_) => control.goal_refused(&goal.id, "off"),
                });
                sent
            }
            Some("approve" | "needs_you_answer") => {
                let id = cmd["id"].as_str().unwrap_or_default();
                control.local_answer(id).map_err(|_| NOT_OPEN)?;
                engine.send(cmd).inspect_err(|_| control.answer_again())
            }
            Some("stop_agent") => {
                self.say(control.local_stop());
                engine.send(cmd)
            }
            _ => engine.send(cmd),
        }
    }

    /// Gives the engine a goal from another device, unless it was stopped meanwhile.
    fn send_goal(&self, engine: &ComputerUseManager, goal: &Goal) {
        let mut control = self.lock();
        if !control.take_to_engine(goal) {
            return;
        }
        if engine
            .send(json!({ "t": "goal", "goal": goal.text }))
            .is_err()
        {
            // One that runs is about to be started again, or does not read.
            let error = if engine.is_running() { "busy" } else { "off" };
            self.say(control.goal_refused(&goal.id, error));
        }
    }

    pub fn switched(&self, on: bool) {
        self.say(self.lock().switched(on));
    }

    pub fn device_removed(&self, engine: &ComputerUseManager, device: &str) {
        self.act(engine, |control| control.device_removed(device));
    }
}

/// Before the engine gets a goal from another device.
fn start_goal(app: &AppHandle, goal: &Goal) {
    app.state::<CuRemote>().send_goal(&here(app), goal);
}

fn here(app: &AppHandle) -> std::sync::Arc<ComputerUseManager> {
    app.state::<CuEngines>().engine(HERE)
}

pub fn sidecar_said(app: &AppHandle, ev: &Value) {
    app.state::<CuRemote>().sidecar_said(&here(app), ev);
}

pub fn device_removed(app: &AppHandle, device: &str) {
    app.state::<CuRemote>().device_removed(&here(app), device);
}

/// Does what was left for later, until the app ends.
pub fn run(app: AppHandle) {
    let waiting = &app.state::<CuRemote>().waiting;
    let taken = waiting
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(waiting) = taken else {
        return;
    };
    thread::spawn(move || loop {
        match waiting.recv_timeout(TICK) {
            Ok(Later::Line(line)) => {
                // Without that process there is no connection either.
                let _ = app.state::<SidecarManager>().send(line);
            }
            Ok(Later::Start(goal)) => start_goal(&app, &goal),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // Sends the statuses that are due.
        drop(app.state::<CuRemote>().lock());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computer_use::CuSpawn;
    use std::sync::Arc;

    const AGENT: &str = "agent-aa";
    const OTHER: &str = "agent-bb";
    const PHONE: &str = "phone-cc";
    const PATIENCE: Duration = Duration::from_secs(20);

    fn ready() -> Value {
        engine_status("ready", Value::Null)
    }

    fn engine_status(state: &str, goal: Value) -> Value {
        json!({ "t": "status", "protocol": 1, "state": state, "device": "linux", "goal": goal,
            "paused": false, "watching": false, "takeover": false })
    }

    /// Switched on and ready, with one session `a` of an agent, `b` of another one and `p` of a phone.
    fn rig() -> RemoteControl {
        let mut c = RemoteControl::default();
        c.switched(true);
        c.engine_event(&ready());
        c.opened("a", AGENT, DeviceKind::Agent);
        c.opened("b", OTHER, DeviceKind::Agent);
        c.opened("p", PHONE, DeviceKind::Phone);
        c
    }

    fn message(t: &str, more: Value) -> Value {
        let mut m = more;
        m["t"] = t.into();
        m["device"] = THIS_COMPUTER.into();
        m
    }

    fn goal(id: &str) -> Value {
        message("goal", json!({ "id": id, "goal": "Share the note" }))
    }

    fn with_id(t: &str, id: &str) -> Value {
        message(t, json!({ "id": id }))
    }

    /// Starts a goal and gives it to the engine.
    fn start(c: &mut RemoteControl, session: &str, id: &str) {
        let effects = c.incoming(session, &goal(id));
        assert!(c.take_to_engine(starting(&effects)));
    }

    fn starting(effects: &[Effect]) -> &Goal {
        match effects.first() {
            Some(Effect::StartGoal(goal)) => goal,
            _ => panic!("the goal did not start"),
        }
    }

    /// The messages for one session, each of which has to be one that the protocol knows.
    fn said(effects: &[Effect], to: &str) -> Vec<Value> {
        let messages = effects.iter().filter_map(|e| match e {
            Effect::ToSession { session, m } => {
                assert!(is_desktop_message(m), "{m}");
                (session == to).then(|| m.clone())
            }
            _ => None,
        });
        messages.collect()
    }

    fn to_engine(effects: &[Effect]) -> Vec<&Value> {
        let commands = effects.iter().filter_map(|e| match e {
            Effect::ToEngine(cmd) => Some(cmd),
            _ => None,
        });
        commands.collect()
    }

    fn end(session: &str) -> Effect {
        Effect::EndSession {
            session: session.into(),
        }
    }

    fn refused(what: &str, id: &str, error: &str) -> Value {
        json!({ "t": "refused", "device": THIS_COMPUTER, "what": what, "id": id, "error": error })
    }

    fn status(state: &str, goal: Value) -> Value {
        json!({ "t": "status", "device": THIS_COMPUTER, "state": state, "paused": false, "goal": goal })
    }

    fn mine(id: &str) -> Value {
        json!({ "id": id, "mine": true, "text": "Share the note" })
    }

    fn approval(id: &str) -> Value {
        json!({ "t": "approve_request", "id": id, "text": "Allow plan6 to tap \"Send\"?",
            "details": "secret details", "seconds": 600, "picture": "cGlj" })
    }

    fn closed(id: &str, how: &str) -> Value {
        json!({ "t": "closed", "id": id, "how": how })
    }

    fn line(text: &str) -> Value {
        json!({ "t": "activity", "at": 1.5, "text": text })
    }

    fn result(ok: bool, text: &str) -> Value {
        json!({ "t": "result", "ok": ok, "confirmed": ok, "cancelled": false, "text": text, "seconds": 2.5, "dollars": 1 })
    }

    fn error(error: &str) -> Value {
        json!({ "t": "error", "error": error, "detail": "x" })
    }

    /// `DesktopSchema` of `protocol/src/computer-use.ts`.
    fn is_desktop_message(m: &Value) -> bool {
        let text = |v: &Value, name: &str| v[name].is_string();
        let maybe_text = |v: &Value, name: &str| v.get(name).is_none_or(Value::is_string);
        let one_of =
            |name: &str, known: &[&str]| m[name].as_str().is_some_and(|v| known.contains(&v));
        let device = m["device"].as_str().unwrap_or_default().chars().count();
        (1..=128).contains(&device)
            && match m["t"].as_str() {
                Some("status") => {
                    let goal = m.get("goal").is_some_and(|goal| {
                        goal.is_null()
                            || (text(goal, "id")
                                && goal["mine"].is_boolean()
                                && maybe_text(goal, "text"))
                    });
                    let states = ["off", "offline", "ready", "working", "waiting", "busy"];
                    one_of("state", &states) && m["paused"].is_boolean() && goal
                }
                Some("activity") => text(m, "goal") && m["at"].is_number() && text(m, "text"),
                Some("result") => {
                    let flags = ["ok", "confirmed", "cancelled"];
                    text(m, "goal")
                        && flags.iter().all(|f| m[f].is_boolean())
                        && text(m, "text")
                        && m["seconds"].is_number()
                }
                Some("apps") => m["apps"].as_array().is_some_and(|apps| {
                    let known = |app: &Value| {
                        text(app, "name")
                            && app["allowed"].is_boolean()
                            && app["commands"].is_boolean()
                    };
                    apps.iter().all(known)
                }),
                Some("question") => {
                    text(m, "question")
                        && one_of("kind", &["approval", "question", "takeover"])
                        && text(m, "text")
                        && m["seconds"].is_number()
                        && maybe_text(m, "details")
                        && maybe_text(m, "picture")
                }
                Some("question_closed") => {
                    text(m, "question")
                        && one_of("how", &["answered", "resolved", "cancelled", "timed_out"])
                }
                Some("refused") => {
                    let what = [
                        "goal", "stop", "pause", "resume", "apps", "approve", "answer",
                    ];
                    let errors = [
                        "busy",
                        "off",
                        "not_yours",
                        "unknown_device",
                        "no_credits",
                        "cloud_unreachable",
                        "too_late",
                        "bad_message",
                    ];
                    one_of("what", &what) && maybe_text(m, "id") && one_of("error", &errors)
                }
                _ => false,
            }
    }

    #[test]
    fn the_table() {
        use DeviceKind::{Agent, Phone};
        for t in ["goal", "apps", "stop", "pause", "resume"] {
            assert!(may_send(Agent, t) && may_send(Phone, t), "{t}");
        }
        for t in ["approve", "answer"] {
            assert!(!may_send(Agent, t) && may_send(Phone, t), "{t}");
        }
        for t in "quit settings devices watch takeover mouse wheel key text drawn stop_agent needs_you_answer Goal"
            .split(' ')
            .chain([""])
        {
            assert!(!may_send(Agent, t) && !may_send(Phone, t), "{t}");
        }
    }

    #[test]
    fn shared_fixture_parses_like_the_protocol() {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../protocol/test/fixtures/computer-use-messages.json"
        ))
        .unwrap();
        for (list, good) in [("valid", true), ("invalid", false)] {
            let cases = fixture[list].as_array().unwrap();
            assert!(cases.len() > 50);
            for case in cases {
                let m = &case["m"];
                let ok = match case["from"].as_str().unwrap() {
                    "controller" => parse(m).is_some(),
                    _ => is_desktop_message(m),
                };
                let shown: String = case.to_string().chars().take(200).collect();
                assert_eq!(ok, good, "{shown}");
            }
        }
    }

    #[test]
    fn an_agents_approve_is_dropped_and_counted() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        c.engine_event(&approval("q1"));
        let yes = message("approve", json!({ "question": "q1", "decision": "once" }));
        assert_eq!(c.incoming("a", &yes), vec![]);
        assert_eq!(c.dropped(), 1);
        let done = message("answer", json!({ "question": "q1", "outcome": "done" }));
        assert_eq!(c.incoming("a", &done), vec![]);
        assert_eq!(c.incoming("p", &message("quit", json!({}))), vec![]);
        for untyped in [json!(null), json!([]), json!({ "t": 1 })] {
            assert_eq!(c.incoming("a", &untyped), vec![]);
        }
        // A session that nobody opened.
        assert_eq!(c.incoming("x", &goal("goal-0002")), vec![]);
        c.closed("x");
        assert_eq!(c.dropped(), 7);
        // The question is still open for a person.
        assert_eq!(to_engine(&c.incoming("p", &yes)).len(), 1);
    }

    #[test]
    fn a_session_opened_twice_ends_and_keeps_no_identity() {
        use DeviceKind::{Agent, Phone};
        let yes = message("approve", json!({ "question": "q1", "decision": "once" }));
        for (device, kind) in [(PHONE, Phone), (AGENT, Agent)] {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            c.engine_event(&approval("q1"));
            assert_eq!(c.opened("a", device, kind), vec![end("a")]);
            // Neither as the first device nor as the second, and not after a third time either.
            for _ in 0..2 {
                assert_eq!(c.incoming("a", &yes), vec![]);
                assert_eq!(c.incoming("a", &with_id("stop", "goal-0001")), vec![]);
                assert_eq!(c.opened("a", device, kind), vec![end("a")]);
            }
            c.closed("a");
            assert_eq!(c.incoming("a", &yes), vec![]);
            assert_eq!(
                said(&c.engine_event(&closed("q1", "answered")), "a"),
                [] as [Value; 0]
            );
            // The goal goes on, and its device finds it on a connection of its own.
            let back = c.opened("a2", AGENT, Agent);
            assert_eq!(said(&back, "a2"), [status("working", mine("goal-0001"))]);
        }
    }

    #[test]
    fn a_message_in_a_wrong_form_is_refused() {
        let mut c = rig();
        let bad = [refused("goal", "goal-0001", "bad_message")];
        let mut m = goal("goal-0001");
        m["extra"] = json!(1);
        assert_eq!(said(&c.incoming("a", &m), "a"), bad);
        // Nothing of an id in a wrong form is repeated.
        let error = json!({ "t": "refused", "device": THIS_COMPUTER, "what": "stop", "error": "bad_message" });
        assert_eq!(
            said(&c.incoming("a", &with_id("stop", "x y")), "a"),
            [error]
        );
        let mut empty = goal("goal-0001");
        empty["goal"] = json!(" \n");
        assert_eq!(said(&c.incoming("a", &empty), "a"), bad);
        assert_eq!(c.dropped(), 0);
    }

    #[test]
    fn another_target_device_is_refused() {
        let mut c = rig();
        // Not even under the name that this computer has inside the app.
        for device in ["phone-1", HERE] {
            let mut m = goal("goal-0001");
            m["device"] = device.into();
            let mut expected = refused("goal", "goal-0001", "unknown_device");
            expected["device"] = device.into();
            assert_eq!(c.incoming("a", &m), vec![to("a", expected)]);
        }
    }

    #[test]
    fn switched_off_is_said() {
        let mut c = RemoteControl::default();
        let off = [status("off", Value::Null)];
        assert_eq!(said(&c.opened("a", AGENT, DeviceKind::Agent), "a"), off);
        let answer = c.incoming("a", &goal("goal-0001"));
        assert_eq!(answer, vec![to("a", refused("goal", "goal-0001", "off"))]);
        // What an engine says that is about to end.
        assert_eq!(c.engine_event(&ready()), vec![]);

        assert_eq!(
            said(&c.switched(true), "a"),
            [status("offline", Value::Null)]
        );
        assert_eq!(
            said(&c.engine_event(&ready()), "a"),
            [status("ready", Value::Null)]
        );
        assert_eq!(c.switched(true), vec![]);
        start(&mut c, "a", "goal-0001");
        let ended = said(&c.switched(false), "a");
        assert_eq!(ended[0]["cancelled"], true);
        assert_eq!(ended[1..], off);
        for late in [
            approval("q1"),
            result(true, "x"),
            engine_status("offline", Value::Null),
        ] {
            assert_eq!(c.engine_let_go(&late), vec![]);
            assert_eq!(c.engine_event(&late), vec![]);
        }
        c.switched(true);
        c.engine_event(&ready());
        start(&mut c, "a", "goal-0002");
    }

    #[test]
    fn two_goals_at_once_only_one_owner() {
        let mut c = rig();
        // Not sent to the engine yet, and it has the computer all the same.
        c.incoming("a", &goal("goal-0001"));
        assert!(c.local_goal("typed here").is_err());
        let effects = c.incoming("b", &goal("goal-0002"));
        assert_eq!(effects, vec![to("b", refused("goal", "goal-0002", "busy"))]);
        let running = c.opened("a2", AGENT, DeviceKind::Agent);
        assert_eq!(said(&running, "a2"), [status("working", mine("goal-0001"))]);

        let mut c = rig();
        let typed = c.local_goal("typed here").unwrap();
        assert!(typed.owner == Owner::Desktop && is_goal_id(&typed.id));
        assert_eq!(said(&c.statuses(), "a"), [status("busy", Value::Null)]);
        let effects = c.incoming("a", &goal("goal-0001"));
        assert_eq!(effects, vec![to("a", refused("goal", "goal-0001", "busy"))]);
        let over = c.engine_event(&result(true, "Done"));
        assert_eq!(said(&over, "a"), [status("ready", Value::Null)]);
        // One that was refused can be tried again.
        start(&mut c, "a", "goal-0001");
    }

    #[test]
    fn a_goal_that_is_sent_twice_is_done_once() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        let again = c.incoming("a", &goal("goal-0001"));
        assert_eq!(again, vec![to("a", status("working", mine("goal-0001")))]);
        let mut other = goal("goal-0001");
        other["goal"] = json!("Something else");
        let effects = c.incoming("a", &other);
        assert_eq!(effects, vec![to("a", refused("goal", "goal-0001", "busy"))]);

        c.engine_event(&result(true, "Done"));
        let again = c.incoming("a", &goal("goal-0001"));
        assert_eq!(
            again,
            vec![to("a", refused("goal", "goal-0001", "bad_message"))]
        );
        // The ids of one device say nothing about those of another.
        start(&mut c, "b", "goal-0001");
    }

    #[test]
    fn only_the_newest_finished_ids_are_kept() {
        let mut c = rig();
        for n in 0..=FINISHED_KEPT {
            start(&mut c, "a", &format!("goal-{n:04}"));
            c.engine_event(&result(true, "Done"));
        }
        assert_eq!(c.finished[AGENT].len(), FINISHED_KEPT);
        assert!(c.has_finished(AGENT, "goal-1000") && !c.has_finished(AGENT, "goal-0000"));
    }

    #[test]
    fn an_agent_sees_a_foreign_goal_only_as_busy() {
        for local in [true, false] {
            let mut c = rig();
            let mut effects = if local {
                c.local_goal("typed here").unwrap();
                c.statuses()
            } else {
                let effects = c.incoming("b", &goal("goal-0001"));
                assert!(c.take_to_engine(starting(&effects)));
                effects
            };
            let mut paused = engine_status("agent", json!("x"));
            paused["paused"] = json!(true);
            for ev in [
                paused,
                line("Did: x"),
                approval("q1"),
                closed("q1", "answered"),
                line("Did: y"),
            ] {
                effects.extend(c.engine_event(&ev));
            }
            assert_eq!(said(&effects, "a"), [status("busy", Value::Null)]);
            let mut free = status("ready", Value::Null);
            free["paused"] = json!(true);
            assert_eq!(said(&c.engine_event(&result(true, "Done")), "a"), [free]);
        }
    }

    #[test]
    fn an_agent_cannot_stop_a_foreign_goal() {
        let mut c = rig();
        let typed = c.local_goal("typed here").unwrap();
        for t in ["stop", "pause", "resume"] {
            // The answer does not tell whether the id was right.
            for id in [typed.id.as_str(), "goal-0001"] {
                let effects = c.incoming("a", &with_id(t, id));
                assert_eq!(effects, vec![to("a", refused(t, id, "not_yours"))]);
            }
        }
        // A phone can.
        for (t, cmd) in [
            ("stop", "stop_agent"),
            ("pause", "pause"),
            ("resume", "resume"),
        ] {
            let effects = c.incoming("p", &with_id(t, &typed.id));
            assert_eq!(effects, vec![Effect::ToEngine(json!({ "t": cmd }))]);
        }
    }

    #[test]
    fn stop_with_an_old_goal_id_does_not_stop_the_new_goal() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        c.engine_event(&result(true, "Done"));
        let late = |session: &str, id: &str| vec![to(session, refused("stop", id, "too_late"))];
        let old = with_id("stop", "goal-0001");
        assert_eq!(c.incoming("a", &old), late("a", "goal-0001"));
        start(&mut c, "a", "goal-0002");
        assert_eq!(c.incoming("a", &old), late("a", "goal-0001"));
        assert_eq!(c.incoming("p", &old), late("p", "goal-0001"));
        let stop = with_id("stop", "goal-0002");
        let effects = c.incoming("a", &stop);
        assert_eq!(
            effects,
            vec![Effect::ToEngine(json!({ "t": "stop_agent" }))]
        );
        c.engine_event(&result(false, "cancelled"));
        c.local_goal("typed here").unwrap();
        assert_eq!(c.incoming("a", &stop), late("a", "goal-0002"));
    }

    #[test]
    fn a_goal_that_is_still_starting_can_be_stopped() {
        for by in ["agent", "desktop"] {
            let mut c = rig();
            let started = c.incoming("a", &goal("goal-0001"));
            let effects = match by {
                "agent" => c.incoming("a", &with_id("stop", "goal-0001")),
                _ => c.local_stop(),
            };
            assert!(to_engine(&effects).is_empty());
            let told = said(&effects, "a");
            assert_eq!(told[0]["cancelled"], true, "{by}");
            assert_eq!(told[1], status("ready", Value::Null));
            assert!(!c.take_to_engine(starting(&started)), "it must not start");
            // Not in place of the goal of another device that has the same id.
            c.incoming("b", &goal("goal-0001"));
            assert!(!c.take_to_engine(starting(&started)));
        }
    }

    #[test]
    fn an_agent_sees_waiting_but_not_the_question() {
        let nothing = [] as [Value; 0];
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        let before = c.engine_event(&line("Asks you: tap \"Send\""));
        assert_eq!(said(&before, "a"), nothing);
        let asked = c.engine_event(&approval("q1"));
        assert_eq!(said(&asked, "a"), [status("waiting", mine("goal-0001"))]);
        assert_eq!(said(&asked, "p")[0]["details"], "secret details");
        // Held back, and not sent later.
        assert_eq!(said(&c.engine_event(&line("Did: look")), "a"), nothing);
        let over = c.engine_event(&closed("q1", "answered"));
        assert_eq!(said(&over, "a"), [status("working", mine("goal-0001"))]);
        for repeats in [
            "You allowed: something",
            "Did: tap \"Send\"",
            "Did: a thing (approved by the owner)",
        ] {
            let effects = c.engine_event(&line(repeats));
            assert_eq!(said(&effects, "a"), nothing, "{repeats}");
            assert_eq!(said(&effects, "p").len(), 1);
        }
        let seen = said(&c.engine_event(&line("Planned 2 steps")), "a");
        assert_eq!(seen[0]["text"], "Planned 2 steps");
        assert_eq!(seen[0]["goal"], "goal-0001");
        let why = "the owner did not approve: tap \"Send\"";
        let over = c.engine_event(&result(false, why));
        assert_eq!(said(&over, "a")[0]["text"], RESULT_HIDDEN);
        assert_eq!(said(&over, "p")[0]["text"], why);
    }

    #[test]
    fn a_long_question_is_known_when_the_engine_cuts_it() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        let long = "Please sign in with the account of the shop ".repeat(20);
        let asked = json!({ "t": "needs_you", "id": "q1", "kind": "takeover", "text": &long[..300], "seconds": 1 });
        c.engine_event(&asked);
        c.engine_event(&closed("q1", "resolved"));
        let cut = c.engine_event(&line(&format!("Not done: {}…", &long[..80])));
        assert_eq!(said(&cut, "a"), [] as [Value; 0]);
    }

    /// Every text in these messages.
    fn texts(v: &Value, into: &mut Vec<String>) {
        match v {
            Value::String(s) => into.push(s.clone()),
            Value::Object(o) => o.values().for_each(|v| texts(v, into)),
            Value::Array(a) => a.iter().for_each(|v| texts(v, into)),
            _ => {}
        }
    }

    #[test]
    fn a_recorded_run_never_shows_an_agent_the_question() {
        let recorded = include_str!("../tests/fixtures/cu-recorded-run.jsonl").lines();
        let mut c = rig();
        let (mut agent, mut phone, mut goals) = (vec![], vec![], 0);
        let mut secrets = vec!["The one about the budget".to_string()];
        for entry in recorded {
            let entry: Value = serde_json::from_str(entry).unwrap();
            let m = &entry["m"];
            let effects = match (entry["from"].as_str(), m["t"].as_str()) {
                (Some("app"), Some("goal")) => {
                    goals += 1;
                    let mut sent = goal(&format!("goal-000{goals}"));
                    sent["goal"] = m["goal"].clone();
                    let effects = c.incoming("a", &sent);
                    assert!(c.take_to_engine(starting(&effects)));
                    effects
                }
                (Some("app"), _) => continue,
                _ => c.engine_event(m),
            };
            if matches!(m["t"].as_str(), Some("approve_request" | "needs_you")) {
                let text = m["text"].as_str().unwrap();
                secrets.push(text.chars().take(60).collect());
                secrets.push(m["id"].as_str().unwrap().into());
                if let Some(details) = m["details"].as_str() {
                    secrets.push(details.lines().next().unwrap().into());
                    secrets.push(m["picture"].as_str().unwrap().into());
                    let action = text.strip_prefix("Allow plan6 to ").unwrap();
                    secrets.push(action.strip_suffix('?').unwrap().into());
                }
            }
            agent.extend(said(&effects, "a"));
            phone.extend(said(&effects, "p"));
        }
        assert_eq!(goals, 2);
        let mut shown = vec![];
        agent.iter().for_each(|m| texts(m, &mut shown));
        for secret in &secrets {
            assert!(!shown.iter().any(|s| s.contains(secret)), "{secret}");
        }
        let count = |list: &[Value], t: &str| list.iter().filter(|m| m["t"] == t).count();
        assert_eq!(
            (count(&agent, "question"), count(&phone, "question")),
            (0, 4)
        );
        assert_eq!((count(&agent, "result"), count(&phone, "result")), (2, 2));
        // And it still learns what happens.
        assert!(shown.iter().any(|s| s == "Did: open notes"));
        assert!(shown
            .iter()
            .any(|s| s.starts_with("Done: The note Meeting is shared")));
        assert_eq!(agent.iter().filter(|m| m["state"] == "waiting").count(), 4);
    }

    #[test]
    fn a_reconnecting_agent_gets_its_goal_back() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        c.closed("a");
        assert_eq!(
            said(&c.engine_event(&line("Did: x")), "a"),
            [] as [Value; 0]
        );
        let back = c.opened("a2", AGENT, DeviceKind::Agent);
        assert_eq!(said(&back, "a2"), [status("working", mine("goal-0001"))]);
        let stop = c.incoming("a2", &with_id("stop", "goal-0001"));
        assert_eq!(to_engine(&stop).len(), 1);
        c.all_closed();

        c.engine_event(&result(true, "Done"));
        let back = said(&c.opened("a3", AGENT, DeviceKind::Agent), "a3");
        assert_eq!(back.len(), 2);
        assert_eq!(back[0], status("ready", Value::Null));
        assert_eq!(back[1]["t"], "result");
        assert_eq!(back[1]["goal"], "goal-0001");
        // Once.
        assert_eq!(
            said(&c.opened("a4", AGENT, DeviceKind::Agent), "a4").len(),
            1
        );
        assert_eq!(
            said(&c.opened("b2", OTHER, DeviceKind::Agent), "b2").len(),
            1
        );
    }

    #[test]
    fn removing_the_device_stops_its_goal() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        let stop = Effect::ToEngine(json!({ "t": "stop_agent" }));
        assert_eq!(c.device_removed(AGENT), vec![stop, end("a")]);
        // A connection that was on its way.
        assert_eq!(c.opened("a2", AGENT, DeviceKind::Agent), vec![end("a2")]);
        assert_eq!(c.incoming("a2", &goal("goal-0002")), vec![]);
        // It is under way until the engine has stopped.
        let busy = c.incoming("b", &goal("goal-0002"));
        assert_eq!(said(&busy, "b")[0]["error"], "busy");
        c.engine_event(&result(false, "cancelled"));
        assert!(c.missed.is_empty() && c.finished.is_empty());
        start(&mut c, "b", "goal-0002");
        // The goal of another device goes on.
        assert_eq!(c.device_removed(PHONE), vec![end("p")]);

        let mut c = rig();
        let started = c.incoming("a", &goal("goal-0001"));
        assert!(to_engine(&c.device_removed(AGENT)).is_empty());
        assert!(!c.take_to_engine(starting(&started)));
    }

    #[test]
    fn an_engine_that_dies_ends_the_goal_for_its_owner() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        c.engine_event(&approval("q1"));
        let mut effects = vec![];
        for ev in [
            closed("q1", "cancelled"),
            engine_status("offline", Value::Null),
            error("failed"),
        ] {
            effects.extend(c.engine_let_go(&ev));
            effects.extend(c.engine_event(&ev));
        }
        let told = said(&effects, "a");
        assert_eq!(told.len(), 3, "{told:?}");
        assert_eq!(told[0]["state"], "working");
        assert_eq!(told[1]["t"], "result");
        assert_eq!(told[1]["ok"], false);
        assert_eq!(told[2], status("offline", Value::Null));
        assert_eq!(said(&effects, "p")[0]["t"], "question_closed");
        c.engine_event(&ready());
        start(&mut c, "a", "goal-0002");
        // It can end before it has said anything.
        assert_eq!(
            said(&c.engine_let_go(&error("failed")), "a")[0]["ok"],
            false
        );
    }

    #[test]
    fn a_status_from_before_does_not_end_a_goal() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        for old in [ready(), engine_status("offline", Value::Null)] {
            assert_eq!(said(&c.engine_event(&old), "a"), [] as [Value; 0]);
        }
        assert!(c.running.is_some());
    }

    #[test]
    fn a_goal_that_cannot_start_reports_once() {
        for reason in ["models", "device", "failed"] {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            assert_eq!(c.engine_event(&error(reason)), vec![], "{reason}");
            let told = said(&c.engine_event(&result(false, "no key")), "a");
            assert_eq!(told.len(), 2);
            assert_eq!(told[0]["text"], "no key");
            assert_eq!(told[0]["seconds"], 2.5);
        }
        // The engine did not take it, so no result follows.
        for reason in ["busy", "bad_message"] {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            let mut effects = c.engine_let_go(&error(reason));
            effects.extend(c.engine_event(&error(reason)));
            let ready = status("ready", Value::Null);
            let refused = refused("goal", "goal-0001", reason);
            assert_eq!(said(&effects, "a"), [refused, ready]);
        }
    }

    #[test]
    fn a_refusal_that_the_agent_missed_is_told_later() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        c.closed("a");
        c.goal_refused("goal-0001", "off");
        let back = said(&c.opened("a2", AGENT, DeviceKind::Agent), "a2");
        assert_eq!(back[1], refused("goal", "goal-0001", "off"));
        assert_eq!(c.goal_refused("goal-0001", "off"), vec![]);
    }

    #[test]
    fn a_phone_answers_the_open_question_and_the_first_answer_counts() {
        let approve = |id: &str| message("approve", json!({ "question": id, "decision": "deny" }));
        let answer = |id: &str, name: &str, value: &str| {
            let mut m = message("answer", json!({ "question": id }));
            m[name] = value.into();
            m
        };
        let why = |effects: Vec<Effect>| said(&effects, "p")[0]["error"].clone();
        let mut c = rig();
        c.opened("p2", "phone-dd", DeviceKind::Phone);
        start(&mut c, "a", "goal-0001");
        assert_eq!(why(c.incoming("p", &approve("q1"))), "too_late");
        c.engine_event(&approval("q1"));
        assert_eq!(why(c.incoming("p", &approve("q0"))), "too_late");
        assert_eq!(
            why(c.incoming("p", &answer("q1", "text", "yes"))),
            "bad_message"
        );
        let sent = c.incoming("p", &approve("q1"));
        let deny = json!({ "t": "approve", "id": "q1", "decision": "deny" });
        assert_eq!(sent, vec![Effect::ToEngine(deny)]);
        assert!(to_engine(&c.incoming("p2", &approve("q1"))).is_empty());
        assert!(c.local_answer("q1").is_err());
        let over = c.engine_event(&closed("q1", "answered"));
        let closed_q1 = json!({ "t": "question_closed", "device": THIS_COMPUTER, "question": "q1", "how": "answered" });
        for session in ["p", "p2"] {
            assert_eq!(said(&over, session)[0], closed_q1);
        }
        assert_eq!(why(c.incoming("p", &approve("q1"))), "too_late");

        // The person here is first.
        c.engine_event(&approval("q2"));
        assert_eq!(c.local_answer("q2"), Ok(()));
        assert_eq!(why(c.incoming("p", &approve("q2"))), "too_late");
        let over = c.engine_event(&closed("q2", "answered"));
        assert_eq!(said(&over, "p")[0]["t"], "question_closed");

        let ask = |id: &str, kind: &str| json!({ "t": "needs_you", "id": id, "kind": kind, "text": "Which?", "seconds": 60 });
        c.engine_event(&ask("q3", "question"));
        for wrong in [
            approve("q3"),
            answer("q3", "outcome", "done"),
            answer("q3", "text", " "),
        ] {
            assert_eq!(why(c.incoming("p", &wrong)), "bad_message");
        }
        let sent = c.incoming("p", &answer("q3", "text", "blue"));
        let blue = json!({ "t": "needs_you_answer", "id": "q3", "text": "blue" });
        assert_eq!(sent, vec![Effect::ToEngine(blue)]);
        // The engine did not understand it.
        c.engine_event(&error("bad_message"));
        let sent = c.incoming("p", &answer("q3", "outcome", "cant_solve"));
        assert_eq!(to_engine(&sent).len(), 1);
        c.engine_event(&closed("q3", "cancelled"));

        c.engine_event(&ask("q4", "takeover"));
        let sent = c.incoming("p", &answer("q4", "outcome", "done"));
        let done = json!({ "t": "needs_you_answer", "id": "q4", "outcome": "done" });
        assert_eq!(sent, vec![Effect::ToEngine(done)]);
    }

    #[test]
    fn a_phone_that_connects_late_gets_the_open_question() {
        let mut c = rig();
        c.tick(1_000);
        c.local_goal("typed here").unwrap();
        let mut big = approval("q1");
        big["picture"] = json!("x".repeat(MAX_LINE_BYTES));
        let asked = said(&c.engine_event(&big), "p");
        assert!(asked[0].get("picture").is_none(), "it would not fit");
        c.tick(11_000);
        let told = said(&c.opened("p2", PHONE, DeviceKind::Phone), "p2");
        assert_eq!(told[0]["state"], "waiting");
        assert_eq!(told[0]["goal"]["text"], "typed here");
        assert_eq!(told[0]["goal"]["mine"], false);
        assert_eq!(told[1]["question"], "q1");
        assert_eq!(told[1]["seconds"], 590.0);
        let agent = c.opened("a2", AGENT, DeviceKind::Agent);
        assert_eq!(said(&agent, "a2"), [status("busy", Value::Null)]);
    }

    #[test]
    fn the_list_of_apps_goes_to_those_who_asked() {
        let apps = json!({ "t": "apps", "apps": [{ "name": "Notes", "allowed": true, "commands": false, "path": "/x" }, {}] });
        let ask = message("apps", json!({}));
        let mut c = rig();
        let asked = c.incoming("a", &ask);
        assert_eq!(asked, vec![Effect::ToEngine(json!({ "t": "apps" }))]);
        assert_eq!(
            c.incoming("p", &ask),
            vec![],
            "one answer is enough for both"
        );
        let list = json!({ "t": "apps", "device": THIS_COMPUTER, "apps": [{ "name": "Notes", "allowed": true, "commands": false }] });
        let told = c.engine_event(&apps);
        assert_eq!(told, vec![to("a", list.clone()), to("p", list)]);
        // Asked for by the window here.
        assert_eq!(c.engine_event(&apps), vec![]);

        let refused = |error: &str| {
            let m =
                json!({ "t": "refused", "device": THIS_COMPUTER, "what": "apps", "error": error });
            vec![to("a", m)]
        };
        for reason in ["device", "failed"] {
            c.incoming("a", &ask);
            assert_eq!(c.engine_event(&error(reason)), refused("off"));
        }
        c.incoming("a", &ask);
        assert_eq!(c.not_sent(&json!({ "t": "apps" })), refused("off"));
        c.incoming("a", &ask);
        let offline = c.engine_event(&engine_status("offline", Value::Null));
        assert_eq!(said(&offline, "a").len(), 2);
        c.incoming("a", &ask);
        c.closed("a");
        assert_eq!(c.engine_event(&apps), vec![]);

        c.opened("a", AGENT, DeviceKind::Agent);
        c.incoming("a", &ask);
        c.local_goal("typed here").unwrap();
        assert_eq!(c.engine_event(&error("busy")), refused("busy"));
        assert_eq!(c.incoming("a", &ask), refused("busy"));
    }

    #[test]
    fn every_session_hears_something_before_the_relay_gives_up() {
        let mut c = rig();
        assert_eq!(c.tick(STATUS_EVERY - 1), vec![]);
        let effects = c.tick(STATUS_EVERY);
        for session in ["a", "b", "p"] {
            assert_eq!(said(&effects, session), [status("ready", Value::Null)]);
        }
        assert_eq!(c.tick(STATUS_EVERY + 1), vec![]);
        assert!(STATUS_EVERY + TICK.as_millis() as u64 <= 240_000);
    }

    #[test]
    fn what_the_engine_should_not_say_is_harmless() {
        let mut c = rig();
        for ev in [
            json!(null),
            json!({ "t": "approve_request" }),
            json!({ "t": "later" }),
            closed("q9", "answered"),
            line("Did: x"),
            result(true, "x"),
            error("later"),
            error("bad_message"),
        ] {
            assert_eq!(c.engine_let_go(&ev), vec![]);
            assert_eq!(c.engine_event(&ev), vec![], "{ev}");
        }
        start(&mut c, "a", "goal-0001");
        c.engine_event(&approval("q1"));
        let over = c.engine_event(&closed("q1", "in a later way"));
        assert_eq!(said(&over, "p")[0]["how"], "resolved");
        let over = c.engine_event(&json!({ "t": "result" }));
        assert_eq!(said(&over, "a")[0]["seconds"], 0);
    }

    /// With an engine: the stand-in for plan6.
    struct Live {
        engines: CuEngines,
        remote: Arc<CuRemote>,
        waiting: Receiver<Later>,
    }

    impl Live {
        fn new() -> Self {
            let remote = Arc::new(CuRemote::default());
            let waiting = remote.waiting.lock().unwrap().take().unwrap();
            Self {
                engines: CuEngines::default(),
                remote,
                waiting,
            }
        }

        fn engine(&self) -> Arc<ComputerUseManager> {
            self.engines.engine(HERE)
        }

        fn switch_on(&self) {
            self.remote.switched(true);
            let (remote, engine) = (Arc::clone(&self.remote), self.engine());
            let fake = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake-plan6.mjs");
            let spawn = CuSpawn {
                program: "node".into(),
                args: vec![fake.into(), "host".into()],
                env: vec![("PLAN6_FAKE_MS".into(), "10".into())],
                path: None,
                serial: None,
            };
            let say = move |ev: &Value| remote.engine_said(&engine, ev);
            self.engines
                .start_with(HERE, spawn, |_| Duration::ZERO, say);
        }

        fn switch_off(&self) {
            self.remote.switched(false);
            self.engine().stop(PATIENCE);
        }

        fn desktop(&self, cmd: Value) -> Result<(), String> {
            self.remote.from_desktop(&self.engine(), cmd)
        }

        fn hear(&self, line: Value) {
            self.remote.sidecar_said(&self.engine(), &line);
        }

        fn open(&self, session: &str, device: &str, kind: &str) {
            self.hear(json!({ "t": "cu_open", "sessionId": session, "deviceId": device, "kind": kind, "name": "x" }));
        }

        fn send(&self, session: &str, m: Value) {
            self.hear(json!({ "t": "cu_in", "sessionId": session, "m": m }));
        }

        fn goal(&self, session: &str, id: &str, text: &str) {
            let mut m = goal(id);
            m["goal"] = text.into();
            self.send(session, m);
        }

        /// The next message for this session with these fields. Starts goals on the way, as the app does.
        fn wait(&self, session: &str, fields: Value) -> Value {
            let deadline = Instant::now() + PATIENCE;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                match self.waiting.recv_timeout(left) {
                    Ok(Later::Start(goal)) => self.remote.send_goal(&self.engine(), &goal),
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

    fn has_node() -> bool {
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
    fn without_an_engine_nothing_waits_for_one() {
        let live = Live::new();
        live.remote.switched(true);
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
        assert_eq!(live.remote.lock().sessions.len(), 1);
        live.remote.sessions_lost();
        assert!(live.remote.lock().sessions.is_empty());
    }
}
