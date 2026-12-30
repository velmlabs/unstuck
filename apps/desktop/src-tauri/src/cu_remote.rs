//! Controlling computer use on this computer from another device: which messages count, whose goal is under way, and
//! what each device gets to know. An agent may start goals and stop its own; only a person answers questions, on this
//! computer or on a phone.
//!
//! `RemoteControl` holds the rules and only says what has to be done. `CuRemote` in
//! `cu_link.rs` keeps it behind one lock and does it.
//! Nothing here may log a goal, a question or a message.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use rand_core::{OsRng, RngCore};
use serde_json::{json, Value};

use crate::computer_use::HERE;
use crate::cu_hidden;
use crate::cu_permits;
use crate::devices::DeviceKind;
use crate::sidecar::MAX_LINE_BYTES;

/// The only device a message can name today.
const THIS_COMPUTER: &str = "this-computer";
/// The relay drops a connection that is silent for 600 s, and has room for one connection to this computer. So only a
/// session whose own goal is under way hears its status again. With the `TICK` of `cu_link.rs` that is within 240 s.
const STATUS_EVERY: u64 = 200_000;
/// The relay says only after this time that a device is gone, because it could come back. Whatever was sent to it
/// meanwhile did not arrive. A device that left right after a message left more than this before the relay says so.
const RELAY_GRACE: u64 = 30_000;
/// Ids of finished goals kept for each device.
const FINISHED_KEPT: usize = 1000;
/// Room for what goes around a message on its way.
const MAX_MESSAGE: usize = MAX_LINE_BYTES - 1024;

/// How the engine begins the lines that come before a question and repeat it. An agent gets no such line, but later
/// ones must not repeat it either.
const QUESTION_LINES: [&str; 2] = ["Asks you: ", "Needs you: "];
/// In a result these tell of a question.
const QUESTION_WORDS: [&str; 3] = [
    "(approved by the owner",
    "the owner is needed: ",
    "something on this screen needs you",
];
/// What the engine puts after a step that a permission covers.
const BY_PERMISSION: &str = " (approved by the owner in a standing permission)";
/// Parts of words with which the result can tell that one was used.
const PERMISSION_WORDS: [&str; 6] = ["permit", "permiss", "approv", "allow", "izin", "setuju"];
/// How the engine begins the lines after an approval that was given. After a refused one there is no such line.
const APPROVED_LINES: [&str; 2] = ["You allowed: ", "The approval no longer counts: "];
/// What the engine calls each box that shows a text of the person's own, also in later goals. It ends with a bracket, or
/// where the engine has cut it.
const HIDDEN_MARK: &str = "(hidden";
/// What it calls them in a step.
const HIDDEN_NAMES: [&str; 2] = [
    "something whose text is hidden",
    "a text box whose name is hidden",
];
/// With these the engine says that the person, or something else than the agent, had copied something.
const COPIED_WORDS: [&str; 6] = [
    "what the owner copied",
    "the owner had copied",
    "what you copied",
    "you copied this yourself",
    "something else was copied",
    "the very text that was copied before",
];
/// How the engine ends a goal of an agent that touched what the person had copied. It does not say what that was.
const NEEDS_OWNER: &str =
    "This task needed something that only the owner may use, so it ended here.";
/// In these words the model can say it without being told, since it sees such a box. They do not count as the engine's.
const COPIED_SAID: [&str; 11] = [
    "owner copied",
    "owner had copied",
    "had copied",
    "you copied",
    "you had copied",
    "copied by the owner",
    "hidden: what",
    "disalin pemilik",
    "pemilik salin",
    "anda salin",
    "disalin oleh",
];
/// Parts of words with which the model can say that too, once it was told.
const COPIED_PARTS: [&str; 6] = ["copi", "copy", "paste", "salin", "tempel", "papan klip"];
/// The engine cuts its lines here, without a sign.
const LINE_CHARS: usize = 400;
/// It cuts written answers here, also without a sign.
const ANSWER_CHARS: usize = 500;
/// The engine cuts its lines, so only the beginning of a question is looked for in them.
const COMPARED_CHARS: usize = 60;
/// So much of a question at a place where the engine has cut a text is taken for its beginning.
const CUT_CHARS: usize = 4;
/// All that an agent gets to know when something was typed.
const TEXT_BOX: &str = "type a text into a text box";
/// What can stand around an action in the lines of the engine.
const BEFORE_ACTIONS: [&str; 3] = [
    "closed a pop-up: ",
    "refused notifications: ",
    "the text was gone, so again: ",
];
const AFTER_ACTIONS: [&str; 2] = [" (nothing visible changed)", " (this only selected it)"];
const RESULT_HIDDEN: &str =
    "The computer shows how it ended: that repeats a question for a person.";
/// Says nothing of a question, since there was none, and not what is kept from the agent.
const RESULT_PERMITTED: &str = "The computer shows how it ended.";
const RESULT_ANSWERED: &str =
    "The computer shows how it ended: there was a question for a person on the way.";
/// The engine says `failed` for other things as well.
const NOT_PAUSED: &str = "it could not be paused";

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
pub(crate) struct Session {
    device: String,
    kind: DeviceKind,
    /// The status it got last, and when.
    told: Value,
    told_at: u64,
    /// How its device's last goal ended, and when that was sent.
    ending: Option<(Value, u64)>,
}

struct Running {
    goal: Goal,
    /// Of the device that sent it.
    kind: DeviceKind,
    /// The engine has it. Before that it can still be called off.
    sent: bool,
    since: u64,
    /// The beginnings of all questions of this goal, which its agent must not see.
    hidden: Vec<String>,
    /// The beginnings of the texts that were typed or shared for this goal, as `plain` writes them. The app shows them
    /// again, and what has no name of its own is then called by them.
    typed: Vec<String>,
    /// A question of it was closed, maybe with an answer in words. What the engine says from then on can repeat that in other words.
    answered: bool,
    /// An approval was closed, and the engine has not said that it was given.
    undecided: bool,
    /// An approval was refused, or nobody answered it. The result can tell what it was about in other words.
    refused: bool,
    /// A permission was used for it.
    permitted: bool,
    /// The engine has said something about what was copied.
    copied: bool,
    /// The engine could not be told to stop, so it has to be told again.
    stop_again: bool,
    stop_asked: bool,
    /// The engine has said that it works on it.
    shown: bool,
}

/// Whoever may end a pause.
#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum PausedBy {
    Person,
    /// The one whose goal is under way.
    Agent,
}

/// What counts again when the engine could not be told of a pause or its end: `pause`, `resume_again` and
/// `pause_known`.
type Before = (Option<PausedBy>, bool, bool);

/// A pause or its end that a session asked for last.
struct Asked {
    session: String,
    goal: String,
    before: Before,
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
    /// The person at this computer has taken over.
    taken: bool,
    paused: bool,
    /// Whose pause it is. The engine keeps a pause over goals and over its own end, until it is told to go on.
    pub(crate) pause: Option<PausedBy>,
    /// The engine has said whether a pause from before was left. All later ones go through here.
    pause_known: bool,
    /// The pause of an agent is over, but the engine could not be told.
    resume_again: bool,
    asked: Option<Asked>,
    /// Pauses that the engine has not confirmed: their sessions and goals.
    pausing: Vec<(String, String)>,
    running: Option<Running>,
    question: Option<Question>,
    pub(crate) sessions: BTreeMap<String, Session>,
    /// Sessions that asked for the list of apps.
    want_apps: BTreeSet<String>,
    /// The window here asked for them too, so one `busy` can be the answer to the second of both.
    apps_here: bool,
    /// How the last goal ended, for a device that was not connected then.
    missed: HashMap<String, Value>,
    /// Ids that a device cannot use again, so that a goal sent twice is not done twice.
    finished: HashMap<String, VecDeque<String>>,
    /// The last result of each device, for when it sends that goal once more.
    results: HashMap<String, Value>,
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
        let missed = self.missed.remove(device);
        let new = Session {
            device: device.into(),
            kind,
            told: Value::Null,
            told_at: self.now,
            ending: missed.clone().map(|m| (m, self.now)),
        };
        self.sessions.insert(session.into(), new);
        let mut effects = self.statuses();
        effects.extend(missed.map(|m| to(session, m)));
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
        self.want_apps.remove(session);
        let Some(gone) = self.sessions.remove(session) else {
            return;
        };
        if let Some((m, at)) = gone.ending {
            if self.now - at < RELAY_GRACE {
                self.keep_if_missed(&gone.device, m);
            }
        }
    }

    /// The process that holds the connections is gone.
    pub fn all_closed(&mut self) {
        let all: Vec<String> = self.sessions.keys().cloned().collect();
        all.iter().for_each(|session| self.closed(session));
        self.ended.clear();
    }

    /// The device whose goal is refused because computer use is off, if this is one.
    pub fn off_for_goal(&self, session: &str, m: &Value) -> Option<&str> {
        let from = self.sessions.get(session)?;
        let is_refused = !self.on && m["t"] == "goal" && may_send(from.kind, "goal");
        is_refused.then_some(&from.device)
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
            Request::Pause { id } => self.pause(session, &from, id, true),
            Request::Resume { id } => self.pause(session, &from, id, false),
            Request::Apps => self.apps(session),
            Request::Approve { question, decision } => self
                .answer(question, &["approval"])
                .map(|()| json!({ "t": "approve", "id": question, "decision": decision }))
                .map(|cmd| vec![Effect::ToEngine(cmd)]),
            // The engine takes no empty answer, and the question would stay open. A long one it would cut.
            Request::AnswerText { text, .. }
                if text.trim().is_empty() || text.chars().count() > ANSWER_CHARS =>
            {
                Err("bad_message")
            }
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
        // It did not get the result, or the connection broke before it knew.
        let last = self.results.get(&from.device);
        if let Some(result) = last.filter(|m| m["goal"] == id) {
            return Ok(vec![to(session, result.clone())]);
        }
        // The engine would refuse an empty one.
        if text.trim().is_empty() || self.has_finished(&from.device, id) {
            return Err("bad_message");
        }
        self.begin(goal.clone(), from.kind, false);
        let mut effects = vec![Effect::StartGoal(goal)];
        effects.extend(self.statuses());
        Ok(effects)
    }

    fn begin(&mut self, goal: Goal, kind: DeviceKind, sent: bool) {
        if let Owner::Device(device) = &goal.owner {
            let own = self.sessions.values_mut().filter(|s| s.device == *device);
            own.for_each(|s| s.ending = None);
        }
        self.running = Some(Running {
            goal,
            kind,
            sent,
            since: self.now,
            hidden: vec![],
            typed: vec![],
            answered: false,
            permitted: false,
            undecided: false,
            refused: false,
            copied: false,
            stop_again: false,
            stop_asked: false,
            shown: false,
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
        if let Some(running) = &mut self.running {
            running.stop_asked = true;
        }
        vec![Effect::ToEngine(json!({ "t": "stop_agent" }))]
    }

    /// `on` is false to go on. An agent ends only its own pause.
    fn pause(
        &mut self,
        session: &str,
        from: &Session,
        id: &str,
        on: bool,
    ) -> Result<Vec<Effect>, &'static str> {
        self.may_control(from, id)?;
        let by = match from.kind {
            DeviceKind::Phone => PausedBy::Person,
            DeviceKind::Agent => PausedBy::Agent,
        };
        if !on && by == PausedBy::Agent && self.pause == Some(PausedBy::Person) {
            return Err("not_yours");
        }
        // It could be a person's, from before.
        if by == PausedBy::Agent && !self.pause_known {
            return Err("busy");
        }
        self.asked = Some(Asked {
            session: session.into(),
            goal: id.into(),
            before: self.set_pause(on.then_some(by)),
        });
        if on {
            self.pausing.push((session.into(), id.into()));
        }
        let t = if on { "pause" } else { "resume" };
        Ok(vec![Effect::ToEngine(json!({ "t": t }))])
    }

    /// The pause of a person stays theirs when an agent pauses as well.
    fn set_pause(&mut self, by: Option<PausedBy>) -> Before {
        let resume_again = std::mem::take(&mut self.resume_again);
        let before = (self.pause, resume_again, self.pause_known);
        // An agent gets here only when it was known before.
        self.pause_known = true;
        if by.is_none() || self.pause != Some(PausedBy::Person) {
            self.pause = by;
        }
        before
    }

    /// Ends the pause of an agent, whose goal is over.
    fn end_agents_pause(&mut self) -> Vec<Effect> {
        self.pausing.clear();
        self.asked = None;
        if self.pause != Some(PausedBy::Agent) {
            return vec![];
        }
        self.pause = None;
        vec![Effect::ToEngine(json!({ "t": "resume" }))]
    }

    /// What the engine still has to be told, because it could not be told before.
    fn again(&mut self) -> Vec<Effect> {
        let mut effects = vec![];
        if !self.on {
            return effects;
        }
        if std::mem::take(&mut self.resume_again) {
            effects.push(Effect::ToEngine(json!({ "t": "resume" })));
        }
        let running = self.running.as_mut();
        if running.is_some_and(|r| std::mem::take(&mut r.stop_again)) {
            effects.push(Effect::ToEngine(json!({ "t": "stop_agent" })));
        }
        effects
    }

    /// The engine could not write down that it is to pause.
    fn pause_failed(&mut self) -> Vec<Effect> {
        if !self.paused {
            self.pause = None;
            // Without a status there can still be one from before.
            self.pause_known = self.reachable;
        }
        let asked = std::mem::take(&mut self.pausing);
        asked
            .iter()
            .map(|(session, goal)| not_done(session, "pause", goal))
            .collect()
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
        let mut effects = self.engine_says(ev);
        effects.extend(self.again());
        effects
    }

    fn engine_says(&mut self, ev: &Value) -> Vec<Effect> {
        match ev["t"].as_str() {
            Some("status") => {
                self.reachable = ev["state"] != "offline";
                self.taken = self.reachable && ev["takeover"] == true;
                self.paused = ev["paused"] == true;
                if let Some(running) = self.running.as_mut().filter(|r| r.sent) {
                    running.shown |= ev["goal"].is_string();
                }
                if self.paused {
                    self.pausing.clear();
                }
                if !self.pause_known {
                    // Nobody knows who paused then, so an agent may not end it.
                    let left = self.paused && !self.resume_again;
                    self.pause = left.then_some(PausedBy::Person);
                    // When it is not reachable, this can be from before the engine has looked.
                    self.pause_known = left || self.reachable;
                }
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
                // With a goal, or while the engine connects. The window's own request can be the one in progress: then
                // the list comes.
                Some("busy") => {
                    if std::mem::take(&mut self.apps_here) && self.running.is_none() {
                        return vec![];
                    }
                    self.refuse_apps("busy")
                }
                Some("failed")
                    if ev["detail"]
                        .as_str()
                        .is_some_and(|d| d.starts_with(NOT_PAUSED)) =>
                {
                    self.pause_failed()
                }
                // It is about what the person does there, such as letters that were lost. No agent hears of that.
                Some("failed") if self.taken => vec![],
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
        self.remember_typed(text);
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
        // The engine may not have come to say that it was answered.
        let answered = question.answered || how != "timed_out";
        if let Some(running) = &mut self.running {
            match question.kind.as_str() {
                "question" => running.answered |= answered,
                // Without a word from the engine, the one before was refused as well.
                "approval" if how != "cancelled" => {
                    running.refused |= std::mem::replace(&mut running.undecided, true);
                }
                _ => {}
            }
        }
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

    fn remember_typed(&mut self, line: &str) {
        if let Some(running) = &mut self.running {
            for text in typed_in(line) {
                if !text.is_empty() && !running.typed.contains(&text) {
                    running.typed.push(text);
                }
            }
        }
    }

    fn activity(&mut self, ev: &Value) -> Vec<Effect> {
        let text = ev["text"].as_str().unwrap_or_default();
        let asks = QUESTION_LINES.iter().find_map(|l| text.strip_prefix(l));
        self.hide(asks.unwrap_or_default());
        self.remember_typed(text);
        if let Some(running) = &mut self.running {
            running.permitted |= cu_permits::is_use(text);
            running.copied |= has_any(&text.to_lowercase(), &COPIED_WORDS);
            if APPROVED_LINES.iter().any(|line| text.starts_with(line)) {
                running.undecided = false;
            }
        }
        let Some(running) = self.running.as_ref().filter(|r| r.sent) else {
            return vec![];
        };
        let m = json!({ "t": "activity", "device": THIS_COMPUTER, "goal": running.goal.id,
            "at": number(&ev["at"]), "text": text });
        let shown = running.for_agent(text).filter(|_| self.question.is_none());
        self.each(|s| match s.kind {
            DeviceKind::Phone => Some(m.clone()),
            DeviceKind::Agent => {
                let mut m = m.clone();
                m["text"] = shown.clone().filter(|_| running.is_of(&s.device))?.into();
                Some(m)
            }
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
        self.apps_here = false;
        let asked = std::mem::take(&mut self.want_apps);
        asked.iter().map(|session| to(session, m.clone())).collect()
    }

    fn refuse_apps(&mut self, error: &str) -> Vec<Effect> {
        let m = json!({ "t": "refused", "device": THIS_COMPUTER, "what": "apps", "error": error });
        self.apps_here = false;
        let asked = std::mem::take(&mut self.want_apps);
        asked.iter().map(|session| to(session, m.clone())).collect()
    }

    /// The goal under way is over. `result` is the message without its goal.
    fn end_goal(&mut self, result: Value) -> Vec<Effect> {
        let mut effects = self.close_question("cancelled");
        let Some(running) = self.running.take() else {
            return effects;
        };
        effects.extend(self.end_agents_pause());
        let mut m = result;
        m["t"] = "result".into();
        m["device"] = THIS_COMPUTER.into();
        m["goal"] = running.goal.id.clone().into();
        let mut for_agent = m.clone();
        let text = m["text"].as_str();
        if running.answered || running.refused || running.undecided {
            for_agent["text"] = RESULT_ANSWERED.into();
        } else if text.is_some_and(|text| {
            running.tells_of_permission(text)
                || tells_a_place(text)
                || text.contains(cu_hidden::BROKEN)
        }) {
            for_agent["text"] = RESULT_PERMITTED.into();
        } else if text.is_some_and(|text| running.tells_of_copied(text)) {
            // As the engine says it. A goal that was reached did not end there, and must not be done again.
            let has_ended = m["ok"] == false && m["cancelled"] == false;
            let says = if has_ended {
                NEEDS_OWNER
            } else {
                RESULT_PERMITTED
            };
            for_agent["text"] = says.into();
        } else if text.is_some_and(|text| running.hides(text)) {
            for_agent["text"] = RESULT_HIDDEN.into();
        }
        effects.extend(self.each(|s| match s.kind {
            DeviceKind::Phone => Some(m.clone()),
            DeviceKind::Agent => running.is_of(&s.device).then(|| for_agent.clone()),
        }));
        if let Owner::Device(device) = &running.goal.owner {
            let result = match running.kind {
                DeviceKind::Phone => m,
                DeviceKind::Agent => for_agent,
            };
            self.keep_if_missed(device, result.clone());
            if !self.removed.contains(device) {
                self.results.insert(device.clone(), result);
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

    /// For when the device connects again, also when it turns out that it was gone already.
    fn keep_if_missed(&mut self, device: &str, m: Value) {
        let mut connected = false;
        for s in self.sessions.values_mut().filter(|s| s.device == device) {
            s.ending = Some((m.clone(), self.now));
            connected = true;
        }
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
        // Whoever sits here is a person.
        self.begin(goal.clone(), DeviceKind::Phone, true);
        Ok(goal)
    }

    /// The goal that has the computer now.
    pub fn goal_under_way(&self) -> Option<&Goal> {
        self.running.as_ref().map(|r| &r.goal)
    }

    /// The goal of another device that the engine does not show yet: it is about to start.
    pub fn goal_about_to_start(&self) -> Option<&Goal> {
        let waiting = self.running.as_ref().filter(|r| !r.shown);
        waiting
            .map(|r| &r.goal)
            .filter(|goal| goal.owner != Owner::Desktop)
    }

    /// Somebody wants the goal under way to end, also when the engine could not be told yet.
    pub fn stop_asked(&self) -> bool {
        self.running.as_ref().is_some_and(|r| r.stop_asked)
    }

    /// Whether the goal under way is one that the computer has to stay awake for: it works, or a person has to do
    /// something. The pause of an agent can last for ever.
    pub fn keeps_awake(&self) -> bool {
        self.running.is_some()
            && (self.question.is_some() || !self.paused || self.pause != Some(PausedBy::Agent))
    }

    /// The devices that have a connection.
    pub fn connected(&self) -> BTreeSet<String> {
        self.sessions.values().map(|s| s.device.clone()).collect()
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
        let mut effects = self.end_agents_pause();
        if let Owner::Device(device) = &running.goal.owner {
            let m = json!({ "t": "refused", "device": THIS_COMPUTER, "what": "goal", "id": id, "error": error });
            effects.extend(self.each(|s| (s.device == *device).then(|| m.clone())));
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
        match &mut self.running {
            Some(running) if running.sent => {
                running.stop_asked = true;
                vec![]
            }
            Some(_) => self.stop(),
            None => vec![],
        }
    }

    /// The person pauses or goes on, on this computer. Returns what `not_paused_here` needs when that was not sent.
    pub fn local_pause(&mut self, on: bool) -> Before {
        self.set_pause(on.then_some(PausedBy::Person))
    }

    pub fn not_paused_here(&mut self, before: Before) {
        (self.pause, self.resume_again, self.pause_known) = before;
    }

    /// The window here got the engine to look for the apps.
    pub fn local_apps(&mut self) {
        self.apps_here = true;
    }

    pub fn answer_again(&mut self) {
        if let Some(question) = &mut self.question {
            question.answered = false;
        }
    }

    /// The engine could not be given this.
    pub fn not_sent(&mut self, cmd: &Value) -> Vec<Effect> {
        match cmd["t"].as_str() {
            Some("apps") => self.refuse_apps("off"),
            Some("stop_agent") => {
                if let Some(running) = &mut self.running {
                    running.stop_again = true;
                }
                vec![]
            }
            Some(t @ ("pause" | "resume")) => {
                let Some(asked) = self.asked.take() else {
                    self.resume_again = true;
                    return vec![];
                };
                (self.pause, self.resume_again, self.pause_known) = asked.before;
                if t == "pause" {
                    self.pausing.pop();
                }
                vec![not_done(&asked.session, t, &asked.goal)]
            }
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
        self.taken = false;
        self.paused = false;
        let mut effects = self.end_goal(cancelled("Computer use was switched off."));
        self.pause = None;
        self.pause_known = false;
        effects.extend(self.refuse_apps("off"));
        effects.extend(self.statuses());
        effects
    }

    /// The engine's folder is gone, and with it the file that holds a pause. The engine says what is left when it starts.
    pub fn runs_deleted(&mut self) {
        self.pause = None;
        self.pause_known = false;
        self.resume_again = false;
    }

    pub fn device_removed(&mut self, device: &str) -> Vec<Effect> {
        self.removed.insert(device.into());
        self.missed.remove(device);
        self.finished.remove(device);
        self.results.remove(device);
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
            let running = self.running.as_ref();
            let own = running.is_some_and(|r| r.is_of(&session.device));
            if own && self.now - session.told_at >= STATUS_EVERY {
                session.told = Value::Null;
            }
        }
        let mut effects = self.statuses();
        effects.extend(self.again());
        effects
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

    /// Whether this repeats a question of this goal, or could go on with it where the engine has cut it.
    fn hides(&self, text: &str) -> bool {
        let mut cuts: Vec<&str> = text.match_indices('…').map(|(at, _)| &text[..at]).collect();
        if text.chars().count() >= LINE_CHARS {
            cuts.push(text);
        }
        QUESTION_WORDS.iter().any(|words| text.contains(words))
            || self.hidden.iter().any(|hidden| {
                text.contains(hidden) || cuts.iter().any(|cut| ends_with_start_of(cut, hidden))
            })
    }

    /// Whether a name in what is left of the line `text` has a text in it that was typed for this goal, or its beginning
    /// where the engine or the app has cut it, or is itself a part of such a text.
    fn repeats_typed(&self, shown: &str, text: &str) -> bool {
        let is_cut = text.chars().count() >= LINE_CHARS;
        names_in(shown).iter().any(|name| {
            let mut cuts: Vec<&str> = name.match_indices('…').map(|(at, _)| &name[..at]).collect();
            if is_cut {
                cuts.push(name);
            }
            let part = name.trim_end_matches('…').trim_end();
            self.typed.iter().any(|typed| {
                let start: String = typed.chars().take(COMPARED_CHARS).collect();
                let start = start.trim_end();
                holds(name, start)
                    || (part.chars().count() >= CUT_CHARS && typed.contains(part))
                    || cuts
                        .iter()
                        .any(|cut| ends_with_start_of(cut.trim_end(), start))
            })
        })
    }

    /// An agent does not get to know what the person allowed for good.
    fn tells_of_permission(&self, result: &str) -> bool {
        let result = result.to_lowercase();
        self.permitted && PERMISSION_WORDS.iter().any(|part| result.contains(part))
    }

    /// Nor that the person had copied something.
    fn tells_of_copied(&self, result: &str) -> bool {
        tells_whose_copy(result) || self.copied && has_any(&result.to_lowercase(), &COPIED_PARTS)
    }

    /// What the agent of this goal gets to know of a line. `None` for all lines that are not known to be harmless. A step
    /// that a permission covers looks like any other.
    fn for_agent(&self, text: &str) -> Option<String> {
        let text = &text.replacen(BY_PERMISSION, "", 1);
        let shown = match text.strip_prefix("Goal: ") {
            // It is cut when it is long.
            Some(goal) => {
                (!goal.is_empty() && self.goal.text.starts_with(goal)).then(|| text.to_string())?
            }
            None => harmless(text)
                .filter(|shown| !self.repeats_typed(shown, text) && !tells_a_place(shown))
                .filter(|shown| !tells_whose_copy(shown))?,
        };
        if !self.answered {
            return (!self.hides(text)).then_some(shown);
        }
        let neutral = match shown.split(' ').next()? {
            "Planned" => "Planned the next steps.",
            "Planning" => &shown,
            "Did:" => "Did a step.",
            _ => return None,
        };
        Some(neutral.into())
    }
}

/// Whether it says that the person had copied something.
fn tells_whose_copy(text: &str) -> bool {
    let text = plain(text);
    let is_cut = |(at, _)| ends_with_start_of(&text[..at], HIDDEN_MARK);
    text.contains(HIDDEN_MARK)
        || text.match_indices('…').any(is_cut)
        || has_any(&text, &HIDDEN_NAMES)
        || has_any(&text, &COPIED_WORDS)
        || has_any(&text, &COPIED_SAID)
}

fn has_any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

/// Folders with which a full path begins.
const ROOTS: [&str; 17] = [
    "home", "users", "volumes", "root", "tmp", "var", "etc", "opt", "usr", "mnt", "media",
    "private", "run", "proc", "sdcard", "storage", "data",
];

/// Whether there is the path of a file in it, or the serial of a phone as `adb` names it.
fn tells_a_place(text: &str) -> bool {
    let text = &without_web_addresses(&text.to_lowercase());
    let is_part = |c: &char| c.is_alphanumeric();
    let slash = |(at, _)| {
        let before = text[..at].chars().next_back();
        // As in "C++/Java/Go" or "50.000,-/orang/malam".
        let is_joined = before.is_some_and(|c| "+#-".contains(c))
            && text[..at]
                .trim_end_matches(|c| "+#-,.".contains(c))
                .ends_with(|c: char| c.is_alphanumeric());
        let rest: &str = &text[at + 1..];
        let Some((folder, _)) = rest.split_once('/') else {
            return before == Some('~');
        };
        let is_name = folder.starts_with(|c: char| c.is_alphanumeric() || "._~".contains(c))
            && !folder.contains(|c: char| c.is_whitespace() || "<>|*\"".contains(c));
        match before {
            Some('~') => true,
            // As in "and/or", "50%/60%", or later in a path.
            Some(c) if c.is_ascii_alphanumeric() || "/%".contains(c) => false,
            // Not every language has a space before it.
            Some(c) if c.is_alphanumeric() || is_joined => ROOTS.contains(&folder),
            _ => is_name,
        }
    };
    let drive = |(at, _)| {
        let mut before = text[..at].chars().rev();
        let is_letter = before.next().is_some_and(|c| c.is_ascii_alphabetic());
        is_letter && !before.next().is_some_and(|c| is_part(&c)) && {
            let after = &text[at + 1..];
            after.starts_with('\\') || after.starts_with('/') && !after.starts_with("//")
        }
    };
    let marks = [
        "file://",
        "content://",
        "\\\\",
        "emulator-",
        "~\\",
        "$home",
        "%userprofile%",
    ];
    has_any(text, &marks)
        || text.split(|c: char| !is_part(&c)).any(|word| word == "adb")
        || text.match_indices('/').any(slash)
        || text.match_indices(':').any(drive)
}

/// They have slashes as well.
fn without_web_addresses(text: &str) -> String {
    let (mut left, mut rest) = (String::new(), text);
    while let Some(at) = ["https://", "http://"]
        .iter()
        .filter_map(|w| rest.find(w))
        .min()
    {
        left += &rest[..at];
        let is_end = |c: char| c.is_whitespace() || "\"'`<>|*{}“”‘’«»".contains(c);
        rest = &rest[at..];
        rest = &rest[rest.find(is_end).unwrap_or(rest.len())..];
    }
    left + rest
}

/// Whether `text` ends with the beginning of `hidden`.
fn ends_with_start_of(text: &str, hidden: &str) -> bool {
    let starts = hidden.char_indices().map(|(at, _)| at).skip(CUT_CHARS);
    starts
        .chain([hidden.len()])
        .any(|at| text.ends_with(&hidden[..at]))
}

/// In one form, since an app can write a text in another way than it was typed.
fn plain(text: &str) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// A short text counts only as a word of its own: a single letter is in nearly every line.
fn holds(shown: &str, typed: &str) -> bool {
    let is_part = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    shown.match_indices(typed).any(|(at, found)| {
        typed.chars().count() >= CUT_CHARS
            || !(is_part(shown[..at].chars().next_back())
                || is_part(shown[at + found.len()..].chars().next()))
    })
}

/// What a harmless line names, without our own words: what stands in quotes, an app or an address.
fn names_in(shown: &str) -> Vec<String> {
    let did = shown.strip_prefix("Did: ").unwrap_or_default();
    let did = BEFORE_ACTIONS
        .iter()
        .find_map(|before| did.strip_prefix(before))
        .unwrap_or(did);
    let app = ["open ", "share a text to "]
        .iter()
        .find_map(|before| did.strip_prefix(before));
    let mut names = vec![];
    if let Some(app) = app {
        names.push(app);
    } else if let (Some(first), Some(last)) = (did.find('"'), did.rfind('"')) {
        let inside = did.get(first + 1..last).unwrap_or_default();
        let between = "\" to \"";
        if did.starts_with("drag ") && inside.contains(between) {
            // A name can have quotes in it as well, so any of these places can be the right one.
            for (at, _) in inside.match_indices(between) {
                names.extend([&inside[..at], &inside[at + between.len()..]]);
            }
        } else {
            names.push(inside);
        }
    }
    names.into_iter().map(plain).collect()
}

/// What this line of the engine, or its question, says was typed, shared or written.
fn typed_in(line: &str) -> Vec<String> {
    let mut texts = vec![];
    for (before, after) in [("type \"", "\" into "), ("share \"", "\" to ")] {
        if let Some((_, rest)) = line.split_once(before) {
            // The text can have the words in it that come after it.
            texts.push(
                rest.split_once(after)
                    .map_or(rest, |(text, _)| text)
                    .to_string(),
            );
            texts.push(
                rest.rsplit_once(after)
                    .map_or(rest, |(text, _)| text)
                    .to_string(),
            );
        }
    }
    // As Rust writes a text for programmers.
    if let Some((_, rest)) = line
        .strip_prefix("Did: wrote the message to ")
        .and_then(|rest| rest.split_once(": \""))
    {
        let rest = rest.rsplit_once('"').map_or(rest, |(text, _)| text);
        texts.push(
            rest.replace("\\n", " ")
                .replace("\\t", " ")
                .replace('\\', ""),
        );
    }
    let whole = |text: &String| -> String {
        let text = plain(text.trim_end_matches('…'));
        let whole: String = text.chars().take(LINE_CHARS).collect();
        whole.trim_end().into()
    };
    texts.iter().map(whole).collect()
}

/// The part of the engine's line that tells what the agent did, in the forms that `words` in `host.rs` and `name` in
/// `run.rs` of the engine give it. `None` for every other line: a new engine can have lines that nobody has looked at.
/// A text that was typed is left out, since it can come from the clipboard, a chat or another app.
fn harmless(text: &str) -> Option<String> {
    if text.starts_with("Planning again: ") {
        return Some("Planning again.".into());
    }
    if let Some(steps) = text.strip_prefix("Planned ") {
        let count = steps
            .strip_suffix(" steps")
            .or(steps.strip_suffix(" step"))?;
        return is_number(count).then(|| text.into());
    }
    let did = text.strip_prefix("Did: ")?;
    // The words of the app.
    let did = did.split(" (then the app said \"").next().unwrap_or(did);
    // What it looks for is in the words of the model.
    let did = match did.split_once(", looking for \"") {
        Some((scroll, _)) if scroll.starts_with("scroll ") => scroll,
        _ => did,
    };
    let (did, after) = AFTER_ACTIONS
        .iter()
        .find_map(|after| Some((did.strip_suffix(after)?, *after)))
        .unwrap_or((did, ""));
    let (before, did) = BEFORE_ACTIONS
        .iter()
        .find_map(|before| Some((*before, did.strip_prefix(before)?)))
        .unwrap_or(("", did));
    let shown = without_text(did).or_else(|| is_action(did).then(|| did.into()))?;
    Some(format!("Did: {before}{shown}{after}"))
}

/// What was done with a text, without the text. A box is not named: without a label, it is called by what is in it. The
/// last place that fits counts, so that no part of the text is taken for the box.
fn without_text(did: &str) -> Option<String> {
    let (verb, between, fits): (_, _, fn(&str) -> bool) = match did.split_once(' ')?.0 {
        "type" => ("type", " into ", |to| {
            to == "a text box" || to == HIDDEN_NAMES[1] || is_quoted(to)
        }),
        "share" => ("share", " to ", is_app),
        _ => return None,
    };
    let (text, to) = did[verb.len() + 1..].rsplit_once(between)?;
    let shown = match verb {
        "type" => TEXT_BOX.into(),
        _ => format!("{verb} a text{between}{to}"),
    };
    (is_quoted(text) && fits(to)).then_some(shown)
}

fn is_action(did: &str) -> bool {
    let on_one = [
        "tap ",
        "press and hold ",
        "double-click ",
        "right-click ",
        "point at ",
    ];
    if on_one
        .iter()
        .any(|before| did.strip_prefix(before).is_some_and(is_element))
    {
        return true;
    }
    if let Some(point) = did.strip_prefix("tap the point ") {
        return point
            .split_once(',')
            .is_some_and(|(x, y)| is_number(x) && is_number(y));
    }
    let Some((verb, rest)) = did.split_once(' ') else {
        return false;
    };
    match verb {
        "drag" => rest
            .match_indices(" to ")
            .any(|(at, to)| is_element(&rest[..at]) && is_element(&rest[at + to.len()..])),
        "press" => !rest.contains(char::is_whitespace),
        "scroll" => matches!(rest, "up" | "down" | "left" | "right"),
        "hide" => rest == "the keyboard",
        "open" => is_app(rest) || (rest.contains("://") && !rest.contains(char::is_whitespace)),
        _ => false,
    }
}

fn is_quoted(text: &str) -> bool {
    text.len() > 1 && text.starts_with('"') && text.ends_with('"')
}

fn is_element(text: &str) -> bool {
    // Then it tells what the microphone heard.
    if text.contains("\" and record this: ") {
        return false;
    }
    let area = |rest: &str| {
        let (kind, area) = rest.split_once(" at [")?;
        let numbers = area.strip_suffix(']')?;
        Some(!kind.contains(char::is_whitespace) && numbers.split(", ").all(is_number))
    };
    is_quoted(text)
        || text
            .strip_prefix("the unnamed ")
            .and_then(area)
            .unwrap_or(false)
}

/// The name of an app is short and has no marks that a sentence has.
fn is_app(text: &str) -> bool {
    !text.is_empty()
        && text.split(' ').count() <= 4
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || " ._-+&".contains(c))
}

fn is_number(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit())
}

/// The engine could not be given what this session asked for.
fn not_done(session: &str, what: &str, goal: &str) -> Effect {
    let m = json!({ "t": "refused", "device": THIS_COMPUTER, "what": what, "id": goal, "error": "busy" });
    to(session, m)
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const AGENT: &str = "agent-aa";
    const OTHER: &str = "agent-bb";
    pub const PHONE: &str = "phone-cc";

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

    pub fn message(t: &str, more: Value) -> Value {
        let mut m = more;
        m["t"] = t.into();
        m["device"] = THIS_COMPUTER.into();
        m
    }

    pub fn goal(id: &str) -> Value {
        message("goal", json!({ "id": id, "goal": "Share the note" }))
    }

    pub fn with_id(t: &str, id: &str) -> Value {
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
                assert!(is_known(m), "{m}");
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

    #[test]
    fn a_goal_is_about_to_start_until_the_engine_shows_it() {
        let mut c = rig();
        let waits = |c: &RemoteControl| c.goal_about_to_start().map(|g| g.id.clone());
        assert_eq!(waits(&c), None);
        let effects = c.incoming("a", &goal("goal-0001"));
        assert_eq!(waits(&c).as_deref(), Some("goal-0001"));
        assert!(c.take_to_engine(starting(&effects)));
        // The engine can still say how it was before.
        c.engine_event(&ready());
        assert_eq!(waits(&c).as_deref(), Some("goal-0001"));
        c.engine_event(&engine_status("agent", "Share the note".into()));
        assert_eq!(waits(&c), None);
        c.engine_event(&result(true, "Shared"));

        c.incoming("a", &goal("goal-0002"));
        c.goal_refused("goal-0002", "no_credits");
        assert_eq!(waits(&c), None);
        // One typed here is not from another device.
        c.local_goal("x").unwrap();
        assert_eq!(waits(&c), None);
    }

    #[test]
    fn knows_which_devices_are_connected() {
        let mut c = rig();
        c.opened("a2", AGENT, DeviceKind::Agent);
        c.closed("a");
        c.closed("b");
        assert_eq!(
            Vec::from_iter(c.connected()),
            [AGENT.to_string(), PHONE.into()]
        );
        c.all_closed();
        assert!(c.connected().is_empty());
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

    pub fn approval(id: &str) -> Value {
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

    /// Whether this version of the other side has a sentence for what it says.
    fn is_known(m: &Value) -> bool {
        const STATES: &str = "off offline ready working waiting busy";
        const ERRORS: &str =
            "busy off not_yours unknown_device no_credits cloud_unreachable too_late bad_message";
        let is_in = |list: &str, word: &Value| list.split(' ').any(|known| *word == known);
        (m["t"] != "status" || is_in(STATES, &m["state"]))
            && (m["t"] != "refused" || is_in(ERRORS, &m["error"]))
    }

    /// `DesktopSchema` of `protocol/src/computer-use.ts`.
    fn is_desktop_message(m: &Value) -> bool {
        let text = |v: &Value, name: &str| v[name].is_string();
        let maybe_text = |v: &Value, name: &str| v.get(name).is_none_or(Value::is_string);
        let one_of =
            |name: &str, known: &[&str]| m[name].as_str().is_some_and(|v| known.contains(&v));
        // A newer desktop can have more states and errors.
        let short = |v: &Value, name: &str| {
            (1..=128).contains(&v[name].as_str().unwrap_or_default().chars().count())
        };
        short(m, "device")
            && match m["t"].as_str() {
                Some("status") => {
                    let goal = m.get("goal").is_some_and(|goal| {
                        goal.is_null()
                            || (text(goal, "id")
                                && goal["mine"].is_boolean()
                                && maybe_text(goal, "text"))
                    });
                    short(m, "state") && m["paused"].is_boolean() && goal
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
                    one_of("what", &what) && maybe_text(m, "id") && short(m, "error")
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
        // The last one is told again, also when the connection broke before the first time arrived.
        let again = said(&c.incoming("a", &goal("goal-0001")), "a");
        assert_eq!(again.len(), 1);
        assert_eq!(
            (&again[0]["t"], &again[0]["text"]),
            (&json!("result"), &json!("Done"))
        );
        start(&mut c, "a", "goal-0002");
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
            "Done: tap \"Send\" (approved by the owner)",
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

    /// The question about texts that are hidden by a guess comes only in goals of the person. A phone that may answer
    /// gets it as every other question.
    #[test]
    fn an_agent_hears_nothing_of_hidden_texts() {
        let mut c = rig();
        c.local_goal("typed here").unwrap();
        let mut ask = approval("q1");
        ask["text"] = "Allow plan6 to stop hiding these texts?".into();
        let mut heard = vec![];
        heard.extend(c.engine_event(&line(
            "Asks you: may the agent see texts that are hidden now?",
        )));
        let asked = c.engine_event(&ask);
        assert_eq!(said(&asked, "p")[0]["details"], "secret details");
        heard.extend(asked);
        heard.extend(c.engine_event(&closed("q1", "timed_out")));
        heard.extend(c.engine_event(&result(true, "Done")));
        for m in said(&heard, "a") {
            assert_eq!(m["t"], "status", "{m}");
            assert_eq!(m["goal"], Value::Null, "{m}");
        }
    }

    /// What the engine or the app says of it, in a goal of the agent itself. Its engine can end before it asks.
    #[test]
    fn an_agent_is_not_told_that_the_person_is_needed_for_a_hidden_text() {
        let engine = "something on this screen needs you, and its text is hidden here; look at the screen itself";
        for need in [engine, crate::computer_use::HIDDEN_NEED] {
            for asked in [true, false] {
                for before in [
                    "the owner is needed: ",
                    "the owner did not take over: ",
                    "lost: ",
                ] {
                    let mut c = rig();
                    start(&mut c, "a", "goal-0001");
                    let mut heard = vec![];
                    if asked {
                        heard.extend(c.engine_event(&line(&format!("Needs you: {need}"))));
                        let ask = json!({ "t": "needs_you", "id": "q1", "kind": "takeover",
                            "text": need, "seconds": 600 });
                        heard.extend(c.engine_event(&ask));
                        heard.extend(c.engine_event(&closed("q1", "answered")));
                    }
                    heard.extend(c.engine_event(&result(false, &format!("{before}{need}"))));
                    let told = said(&heard, "a");
                    assert!(told.iter().any(|m| m["t"] == "result"));
                    for m in told {
                        let m = m.to_string();
                        assert!(!m.contains("hidden") && !m.contains("needs you,"), "{m}");
                    }
                }
            }
        }
    }

    /// The result can tell in other words what was asked.
    #[test]
    fn after_a_refused_approval_an_agent_gets_no_result() {
        let text = "Rina was not told about the 40 euros.";
        let allowed = Some("You allowed: tap \"Send\"");
        let void = Some("The approval no longer counts: the screen changed");
        // How each approval was closed, and what the engine said next.
        for (approvals, shown) in [
            (vec![("answered", None)], RESULT_ANSWERED),
            (vec![("resolved", None)], RESULT_ANSWERED),
            (vec![("timed_out", None)], RESULT_ANSWERED),
            (
                vec![("answered", None), ("answered", allowed)],
                RESULT_ANSWERED,
            ),
            (
                vec![("answered", allowed), ("answered", None)],
                RESULT_ANSWERED,
            ),
            (vec![("answered", allowed), ("answered", allowed)], text),
            (vec![("answered", void)], text),
            // The goal was stopped, so nobody refused it.
            (vec![("cancelled", None)], text),
        ] {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            for (how, next) in &approvals {
                c.engine_event(&approval("q1"));
                c.engine_event(&closed("q1", how));
                if let Some(next) = next {
                    c.engine_event(&line(next));
                }
            }
            let over = c.engine_event(&result(false, text));
            assert_eq!(said(&over, "a")[0]["text"], shown, "{approvals:?}");
            assert_eq!(said(&over, "p")[0]["text"], text);
            // Only for that goal.
            start(&mut c, "a", "goal-0002");
            let over = c.engine_event(&result(true, text));
            assert_eq!(said(&over, "a")[0]["text"], text);
        }
    }

    #[test]
    fn an_agent_does_not_learn_that_the_person_had_copied_something() {
        let end = |before: Option<&str>, text: &str| {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            if let Some(text) = before {
                let effects = c.engine_event(&line(text));
                assert!(said(&effects, "a").is_empty(), "{text}");
            }
            let over = c.engine_event(&result(false, text));
            assert_eq!(said(&over, "p")[0]["text"], text);
            said(&over, "a")[0]["text"].as_str().unwrap().to_string()
        };
        // As `clip.rs` of the engine says it.
        for text in [
            "a step put in what the owner had copied themselves; it was taken back. This task may not use it, so it ended here",
            "a step put in what the owner had copied themselves; it may still be there. This task may not use it, so it ended here",
            "a step put in what the owner had copied themselves; it may still be there, and words of the owner's own may be missing",
            "the owner did not approve: use what you copied; a step put it in, and it may still be there, and words of your own may be missing",
            "a step put in what the owner had copied themselves; it was taken back, and then something else was copied",
            "Nothing was copied in this task. Use the button that copies it first. What the owner copied themselves is not available to this goal.",
            "That copied the very text that was copied before, so nobody can tell whose copy it is and it is not used.",
            "I tapped \"(hidden)\", then nothing happened.",
            "the owner did not approve: tap something whose text is hidden",
            "I typed it into a text box whose name is hidden.",
        ] {
            assert_eq!(end(None, text), NEEDS_OWNER, "{text}");
        }
        // What the agent copied itself is no secret.
        let own = "Copied the link into Notes.";
        for before in [
            None,
            Some("Not done: Nothing was copied in this task. Use the button that copies it first."),
            Some("Not done: the clipboard is empty"),
            Some("Stopped: used what was copied: \"code 4471\""),
            // This does not tell the model what is there.
            Some("Did: tap \"(hidden)\""),
        ] {
            assert_eq!(end(before, own), own, "{before:?}");
        }
        // The model can say it in its own words after it was told.
        let told = "Not done: What the owner copied themselves is not available to this goal.";
        for text in [
            "I could not paste the text that is there.",
            "Teks yang disalin tidak tersedia.",
        ] {
            assert_eq!(end(Some(told), text), NEEDS_OWNER, "{text}");
            assert_eq!(end(None, text), text);
        }
        let other = "The note is open.";
        assert_eq!(end(Some(told), other), other);
    }

    /// The text stays on the screen, and the engine calls it so in later goals too.
    #[test]
    fn an_agent_does_not_hear_of_a_box_with_what_the_person_copied() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        let over = c.engine_event(&result(false, NEEDS_OWNER));
        assert_eq!(said(&over, "a")[0]["text"], NEEDS_OWNER);
        start(&mut c, "a", "goal-0002");
        for did in [
            "tap \"(hidden)\"",
            "tap \"Message / (hidd…\"",
            "closed a pop-up: tap \"(hidden)\"",
            "drag \"a\" to \"(hidden)\"",
            "press and hold \"(hidden)\" (nothing visible changed)",
            "tap something whose text is hidden",
            "closed a pop-up: tap something whose text is hidden",
            "drag \"a\" to something whose text is hidden",
            "press and hold something whose text is hidden (nothing visible changed)",
        ] {
            let effects = c.engine_event(&line(&format!("Did: {did}")));
            assert_eq!(said(&effects, "a"), [] as [Value; 0], "{did}");
            assert_eq!(said(&effects, "p").len(), 1);
        }
        for to in ["\"(hidden)\"", "a text box whose name is hidden"] {
            let effects = c.engine_event(&line(&format!("Did: type \"x\" into {to}")));
            assert_eq!(
                said(&effects, "a")[0]["text"],
                "Did: type a text into a text box"
            );
        }
        // The engine says it in these words.
        const ENGINE: &str = include_str!("../../../../computer-use/core/src/run.rs");
        for words in HIDDEN_NAMES {
            assert!(ENGINE.contains(&format!("\"{words}\"")), "{words}");
        }
    }

    /// The engine says one sentence, and what is kept back here looks the same.
    #[test]
    fn an_agent_cannot_tell_who_kept_the_reason_back() {
        const ENGINE: &str = include_str!("../../../../computer-use/core/src/clip.rs");
        assert!(ENGINE.contains(&format!("\"{NEEDS_OWNER}\"")));
        let full = "a step put in what the owner had copied themselves; it was taken back. This task may not use it, so it ended here";
        let end = |ok: bool, text: &str, refused: bool| {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            if refused {
                c.engine_event(&approval("q1"));
                c.engine_event(&closed("q1", "answered"));
            }
            let over = c.engine_event(&result(ok, text));
            assert_eq!(said(&over, "p")[0]["text"], text);
            said(&over, "a").remove(0)
        };
        assert_eq!(end(false, NEEDS_OWNER, false)["text"], NEEDS_OWNER);
        assert_eq!(end(false, full, false), end(false, NEEDS_OWNER, false));
        // After a refusal it hears of that alone.
        for text in [NEEDS_OWNER, full] {
            assert_eq!(end(false, text, true)["text"], RESULT_ANSWERED);
        }
        // It was reached, so it did not end there. The agent must not do it again.
        let reached = end(true, "Done. The box holds text the owner copied.", false);
        assert_eq!(
            (&reached["ok"], &reached["text"]),
            (&json!(true), &json!(RESULT_PERMITTED))
        );
    }

    /// The model sees how the engine calls such a box, also in a goal in which nothing was put in.
    #[test]
    fn an_agent_does_not_hear_in_other_words_that_the_person_had_copied_something() {
        let told = |text: &str| {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            let did = said(&c.engine_event(&line(&format!("Did: tap \"{text}\""))), "a");
            let over = c.engine_event(&result(true, text));
            (
                did.len(),
                said(&over, "a")[0]["text"].as_str().unwrap().to_string(),
            )
        };
        for text in [
            "The box holds text the owner copied",
            "The Owner had copied a text",
            "It shows what the person had copied",
            "The box holds the text you copied",
            "It is what you had copied before",
            "A text copied by the owner is in the box",
            "The box says hidden: what",
            "Kotak itu berisi teks yang disalin pemilik",
            "Isinya teks yang pemilik salin",
            "Isinya teks yang Anda salin",
            "Teks itu disalin oleh pemilik",
        ] {
            assert_eq!(told(text), (0, RESULT_PERMITTED.into()), "{text}");
        }
        for text in [
            "Copied the link into Notes",
            "The link was copied",
            "Tautan disalin ke Notes",
        ] {
            assert_eq!(told(text), (1, text.into()), "{text}");
        }
    }

    #[test]
    fn an_agent_is_not_told_of_what_is_kept_hidden() {
        for (from, says) in [("a", RESULT_PERMITTED), ("p", "")] {
            let mut c = rig();
            start(&mut c, from, "goal-0001");
            let text = format!(
                "lost the connection: {}, so x: the file key is damaged",
                cu_hidden::BROKEN
            );
            let mut over = result(false, &text);
            over["hidden"] = json!({ "folder": "/secret/state" });
            let over = c.engine_event(&over);
            assert!(said(&over, from)[0]["hidden"].is_null());
            let says = if says.is_empty() { &text } else { says };
            assert_eq!(said(&over, from)[0]["text"], says);
        }
    }

    #[test]
    fn an_agent_gets_no_path_and_no_serial() {
        let told = |text: &str| {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            let did = said(&c.engine_event(&line(&format!("Did: tap \"{text}\""))), "a");
            let over = c.engine_event(&result(true, text));
            (
                did.len(),
                said(&over, "a")[0]["text"].as_str().unwrap().to_string(),
            )
        };
        for text in [
            "Saved as /home/rina/Notes/a.txt",
            "Saved in (/Users/Rina Example/Notes).",
            "It is in ~/Notes",
            "file=/tmp/x",
            "Saved as C:\\Users\\Rina\\a.txt",
            "Saved as D:/Notes/a.txt",
            "\\\\server\\share",
            "open file:///home/rina/a.txt",
            "content://media/1",
            "adb: device 'R58N123' not found",
            "emulator-5554 is offline",
            "**/home/rina/a.txt**",
            "|/home/rina/a.txt|",
            "{/home/rina}",
            "[/home/rina/a.txt]",
            "</home/rina/a.txt>",
            "“/home/rina/a.txt”",
            "'/home/rina/a.txt'",
            "`/home/rina/a.txt`",
            "«/home/rina/a.txt»",
            "→/home/rina/a.txt",
            "_/home/rina/a.txt_",
            "#/home/rina/a.txt",
            "-/Notes/a.txt",
            "C++/home/rina/a.txt",
            "…/Notes/a.txt",
            "../Notes/a.txt",
            "a,/home/rina/a.txt",
            "a;/home/rina/a.txt",
            "Datei：/home/rina/a.txt",
            "保存先/home/rina/a.txt",
            "*~/Notes/a.txt*",
            "$HOME/Notes",
            "%USERPROFILE%\\Notes",
            "*C:\\Users\\Rina*",
            "{D:/Notes}",
            "(adb) R58N123",
            "https://example.com/a and /home/rina/a.txt",
            "https://example.com/a|/home/rina/a.txt",
        ] {
            assert_eq!(told(text), (0, RESULT_PERMITTED.into()), "{text}");
        }
        for text in [
            "The page https://example.com/a/b is open",
            "It costs 3/4 of that, and/or less, from 10/12/2026",
            "At 10:20: done / closed",
            "Read the badbooks",
            "It is open 24/7",
            "*and/or*, he/she/they, n/a, km/h",
            "2026/12/27 and 27/12/2026",
            "50%/60%/70%",
            "[the page](https://example.com/a/b?c=/d/e) is open",
            "<http://example.com/~rina/a>",
            "example.com/a/b, www.example.com/a/b/",
            "+/- 3 / 4",
            "//",
            "Café/Bar/Restaurant",
            "C++/Java/Go",
            "C#/Java/Kotlin",
            "50.000,-/orang/malam",
        ] {
            assert_eq!(told(text), (1, text.into()), "{text}");
        }
    }

    #[test]
    fn an_agent_does_not_learn_that_a_permission_was_used() {
        let end = |used: bool, text: &str| {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            if used {
                let effects = c.engine_event(&line("By your standing permission: tap \"Save\""));
                assert!(said(&effects, "a").is_empty());
            }
            let over = c.engine_event(&result(true, text));
            assert_eq!(said(&over, "p")[0]["text"], text);
            said(&over, "a")[0]["text"].as_str().unwrap().to_string()
        };
        for text in [
            "The note was saved with your standing permission.",
            "Saved; the owner had Permitted it.",
            "The note was saved, which was already approved.",
            "Saved without an approval.",
            "Saved, as the owner always allowed.",
            "Tersimpan dengan izin pemilik.",
            "Tersimpan, sudah disetujui.",
        ] {
            assert_eq!(
                end(true, text),
                "The computer shows how it ended.",
                "{text}"
            );
            assert_eq!(end(false, text), text);
        }
        assert_eq!(end(true, "The note was saved."), "The note was saved.");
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
        // The answer, and what tells of the question or of what came of it in other words.
        let mut secrets: Vec<String> = [
            "budget",
            "about the move",
            "owner",
            "It seems",
            "another window",
            "standing permission",
            "whatever text is there",
            "Buy milk\" into",
        ]
        .map(String::from)
        .to_vec();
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
        assert_eq!(goals, 5);
        // One goal does by permission what was a question in the one before. There it is a step like any other.
        let by_permission = |m: &&Value| m["text"] == "Did: tap \"Save\"";
        let steps: Vec<_> = agent.iter().filter(by_permission).collect();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0]["goal"], "goal-0004");
        let mut shown = vec![];
        let others = agent.iter().filter(|m| !by_permission(m));
        others.for_each(|m| texts(m, &mut shown));
        for secret in &secrets {
            assert!(!shown.iter().any(|s| s.contains(secret)), "{secret}");
        }
        let count = |list: &[Value], t: &str| list.iter().filter(|m| m["t"] == t).count();
        assert_eq!(
            (count(&agent, "question"), count(&phone, "question")),
            (0, 4)
        );
        assert_eq!((count(&agent, "result"), count(&phone, "result")), (5, 5));
        // And it still learns what happens.
        assert!(shown.iter().any(|s| s == "Did: open notes"));
        assert!(shown.iter().any(|s| s == "Planning again."));
        assert!(shown
            .iter()
            .any(|s| s.starts_with("The note Meeting is open")));
        assert!(shown
            .iter()
            .any(|s| s == "Did: type a text into a text box"));
        assert_eq!(agent.iter().filter(|m| m["ok"] == true).count(), 4);
        assert_eq!(agent.iter().filter(|m| m["state"] == "waiting").count(), 4);
    }

    #[test]
    fn an_offer_to_allow_for_good_changes_nothing_for_now() {
        let asked = |ask: &Value| {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            (c.engine_event(ask), c)
        };
        let plain = approval("q1");
        let mut offer = plain.clone();
        offer["always"] = json!({ "text": "tap \"Send\" in notes, whatever text is there" });
        let (effects, mut c) = asked(&offer);
        assert_eq!(effects, asked(&plain).0);
        let always = message("approve", json!({ "question": "q1", "decision": "always" }));
        assert!(to_engine(&c.incoming("p", &always)).is_empty());
        let once = message("approve", json!({ "question": "q1", "decision": "once" }));
        assert_eq!(
            to_engine(&c.incoming("p", &once)),
            [&json!({ "t": "approve", "id": "q1", "decision": "once" })]
        );
    }

    #[test]
    fn a_reconnecting_agent_gets_its_goal_back() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        c.closed("a");
        assert_eq!(
            said(&c.engine_event(&line("Did: open x")), "a"),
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

    /// Only the windows of this computer get to know why it cannot be used.
    #[test]
    fn an_agent_does_not_hear_what_is_wrong_with_the_computer() {
        let told = json!({ "t": "error", "error": "device", "detail": "secret 1", "why": ["secret 2"], "log": "/secret/runs", "hidden": { "folder": "/secret/state" },
            "real_error": "secret 3" });
        let real = json!({ "t": "real_error", "real_error": "secret 4" });
        let secret = |m: &Value| m.to_string().contains("secret");
        for (ev, ends) in [
            (&told, true),
            (&real, false),
            (&line("real_error: secret 5"), false),
        ] {
            // While it has no goal, during one that goes on, and when the engine lets go of one.
            let mut c = rig();
            assert!(!said(&c.engine_event(ev), "a").iter().any(secret), "{ev}");
            start(&mut c, "a", "goal-0001");
            assert!(!said(&c.engine_event(ev), "a").iter().any(secret), "{ev}");
            assert!(c.running.is_some(), "{ev}");
            let over = said(&c.engine_let_go(ev), "a");
            assert!(!over.iter().any(secret), "{ev}");
            assert_eq!(over.iter().any(|m| m["t"] == "result"), ends, "{ev}");
        }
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
    fn what_was_sent_to_an_agent_that_was_already_gone_is_told_again() {
        // The relay says that an agent is gone only after `RELAY_GRACE`.
        for (gone_after, again) in [(6_000, true), (29_999, true), (30_005, false)] {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            c.tick(1_000);
            let over = said(&c.engine_event(&result(true, "Done.")), "a")[0].clone();
            c.tick(1_000 + gone_after);
            c.closed("a");
            let back = said(&c.opened("a2", AGENT, DeviceKind::Agent), "a2");
            assert_eq!(back.contains(&over), again, "{gone_after}");
            // Once is enough: it was there when it got this one.
            c.tick(100_000);
            c.closed("a2");
            assert_eq!(
                said(&c.opened("a3", AGENT, DeviceKind::Agent), "a3").len(),
                1
            );
        }
        // With a new goal the last one is old news.
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        c.engine_event(&result(true, "Done."));
        start(&mut c, "a", "goal-0002");
        c.closed("a");
        assert_eq!(
            said(&c.opened("a2", AGENT, DeviceKind::Agent), "a2").len(),
            1
        );

        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        c.goal_refused("goal-0001", "off");
        c.all_closed();
        let back = said(&c.opened("a2", AGENT, DeviceKind::Agent), "a2");
        assert_eq!(back[1], refused("goal", "goal-0001", "off"));
        // Another connection of it was there.
        c.opened("a3", AGENT, DeviceKind::Agent);
        start(&mut c, "a2", "goal-0002");
        c.engine_event(&result(true, "Done."));
        c.closed("a2");
        assert_eq!(
            said(&c.opened("a4", AGENT, DeviceKind::Agent), "a4").len(),
            1
        );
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
    fn an_agent_hears_nothing_of_letters_that_were_lost_in_a_takeover() {
        let lost =
            json!({ "t": "error", "error": "failed", "detail": "up to 5 letters were not typed" });
        let ask = message("apps", json!({}));
        let apps = json!({ "t": "apps", "apps": [] });
        let mut taken = engine_status("needs_you", Value::Null);
        taken["takeover"] = json!(true);
        let mut c = rig();
        c.incoming("a", &ask);
        c.engine_event(&taken);
        assert_eq!(c.engine_event(&lost), vec![]);
        assert_eq!(said(&c.engine_event(&apps), "a")[0]["t"], "apps");

        // Once it is over, such an error is the answer again. A program that ended has no takeover either.
        for over in [ready(), engine_status("offline", Value::Null)] {
            c.engine_event(&taken);
            c.engine_event(&over);
            c.incoming("a", &ask);
            let told = said(&c.engine_event(&lost), "a");
            assert_eq!(told[0]["error"], "off");
            assert!(!told[0].to_string().contains("letters"));
        }

        c.engine_event(&ready());
        start(&mut c, "a", "goal-0001");
        let mut held = engine_status("agent", json!("x"));
        held["takeover"] = json!(true);
        c.engine_event(&held);
        assert_eq!(c.engine_event(&lost), vec![]);
        assert!(c.running.is_some());
    }

    #[test]
    fn knows_that_a_stop_was_asked_for() {
        let stop = json!({ "t": "stop_agent" });
        let stops: [fn(&mut RemoteControl); 4] = [
            |c| drop(c.incoming("a", &with_id("stop", "goal-0001"))),
            |c| drop(c.incoming("p", &with_id("stop", "goal-0001"))),
            |c| drop(c.local_stop()),
            |c| drop(c.device_removed(AGENT)),
        ];
        for ask in stops {
            let mut c = rig();
            assert!(!c.stop_asked());
            start(&mut c, "a", "goal-0001");
            // Not that of a goal which is not its own.
            c.incoming("b", &with_id("stop", "goal-0001"));
            c.device_removed(OTHER);
            assert!(!c.stop_asked());
            ask(&mut c);
            assert!(c.stop_asked());
            // Also when it could not be sent yet.
            c.not_sent(&stop);
            assert!(c.stop_asked());
            c.engine_event(&result(false, "stopped"));
            assert!(!c.stop_asked());
            start(&mut c, "p", "goal-0002");
            assert!(!c.stop_asked());
        }
    }

    #[test]
    fn only_a_session_with_a_goal_of_its_own_is_kept_from_the_relays_limit() {
        let mut c = rig();
        // Without a goal the relay ends the connection, so that others get in.
        assert_eq!(c.tick(STATUS_EVERY), vec![]);
        assert_eq!(c.tick(10 * STATUS_EVERY), vec![]);

        let began = 10 * STATUS_EVERY;
        start(&mut c, "a", "goal-0001");
        assert_eq!(c.tick(began + STATUS_EVERY - 1), vec![]);
        let own = json!({ "id": "goal-0001", "mine": true, "text": "Share the note" });
        let effects = c.tick(began + STATUS_EVERY);
        assert_eq!(said(&effects, "a"), [status("working", own.clone())]);
        assert_eq!(effects.len(), 1, "not to the others");
        assert_eq!(c.tick(began + STATUS_EVERY + 1), vec![]);

        // While it waits for a person, and while it is paused.
        c.engine_event(&approval("q1"));
        let effects = c.tick(began + 3 * STATUS_EVERY);
        assert_eq!(said(&effects, "a"), [status("waiting", own.clone())]);
        c.engine_event(&closed("q1", "answered"));
        let mut paused = engine_status("agent", "Share the note".into());
        paused["paused"] = true.into();
        c.engine_event(&paused);
        let effects = c.tick(began + 5 * STATUS_EVERY);
        assert_eq!(said(&effects, "a")[0]["paused"], true);
        assert_eq!(effects.len(), 1);

        c.engine_event(&result(true, "Done."));
        assert_eq!(c.tick(began + 9 * STATUS_EVERY), vec![]);
        assert!(STATUS_EVERY + crate::cu_link::TICK.as_millis() as u64 <= 240_000);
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

    fn cmd(t: &str) -> Effect {
        Effect::ToEngine(json!({ "t": t }))
    }

    fn count(effects: &[Effect], wanted: &Effect) -> usize {
        effects.iter().filter(|e| *e == wanted).count()
    }

    #[test]
    fn an_agents_pause_ends_with_its_goal() {
        // In every way in which a goal can end.
        for end in ["result", "died", "off", "refused"] {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            assert_eq!(
                c.incoming("a", &with_id("pause", "goal-0001")),
                vec![cmd("pause")]
            );
            assert_eq!(
                count(
                    &c.incoming("a", &with_id("stop", "goal-0001")),
                    &cmd("resume")
                ),
                0
            );
            let effects = match end {
                "result" => c.engine_event(&result(false, "cancelled")),
                "died" => c.engine_let_go(&engine_status("offline", Value::Null)),
                "off" => c.switched(false),
                _ => c.goal_refused("goal-0001", "off"),
            };
            assert_eq!(count(&effects, &cmd("resume")), 1, "{end}");
        }
        // Before the engine has the goal.
        for removed in [false, true] {
            let mut c = rig();
            c.incoming("a", &goal("goal-0001"));
            c.incoming("a", &with_id("pause", "goal-0001"));
            let effects = match removed {
                true => c.device_removed(AGENT),
                false => c.incoming("a", &with_id("stop", "goal-0001")),
            };
            assert_eq!(count(&effects, &cmd("resume")), 1);
        }
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        c.incoming("a", &with_id("pause", "goal-0001"));
        assert_eq!(count(&c.device_removed(AGENT), &cmd("stop_agent")), 1);
        let effects = c.engine_event(&result(false, "cancelled"));
        assert_eq!(count(&effects, &cmd("resume")), 1);
        // Once.
        start(&mut c, "b", "goal-0002");
        let effects = c.engine_event(&result(true, "Done"));
        assert_eq!(count(&effects, &cmd("resume")), 0);
    }

    #[test]
    fn a_persons_pause_is_not_an_agents_to_end() {
        let not_yours = vec![to("a", refused("resume", "goal-0001", "not_yours"))];
        let mut paused = ready();
        paused["paused"] = json!(true);
        for when in ["before the goal", "from a phone", "on top"] {
            let mut c = rig();
            if when == "before the goal" {
                // It can be from before this app was started.
                c.switched(false);
                c.switched(true);
                c.engine_event(&paused);
            }
            start(&mut c, "a", "goal-0001");
            if when == "on top" {
                c.incoming("a", &with_id("pause", "goal-0001"));
            }
            if when != "before the goal" {
                assert_eq!(
                    c.incoming("p", &with_id("pause", "goal-0001")),
                    vec![cmd("pause")]
                );
            }
            // To pause as well does not make it the agent's.
            c.incoming("a", &with_id("pause", "goal-0001"));
            assert_eq!(
                c.incoming("a", &with_id("resume", "goal-0001")),
                not_yours,
                "{when}"
            );
            let effects = c.engine_event(&result(true, "Done"));
            assert_eq!(count(&effects, &cmd("resume")), 0, "{when}");
            start(&mut c, "a", "goal-0002");
            assert_eq!(
                c.incoming("p", &with_id("resume", "goal-0002")),
                vec![cmd("resume")]
            );
            // From now on it can pause and go on by itself, however quickly.
            for _ in 0..2 {
                for t in ["pause", "resume"] {
                    assert_eq!(c.incoming("a", &with_id(t, "goal-0002")), vec![cmd(t)]);
                    c.engine_event(&paused);
                }
            }
        }
    }

    #[test]
    fn a_stop_that_could_not_be_sent_is_sent_later() {
        for removed in [false, true] {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            let effects = match removed {
                true => c.device_removed(AGENT),
                false => c.incoming("a", &with_id("stop", "goal-0001")),
            };
            assert_eq!(count(&effects, &cmd("stop_agent")), 1);
            c.not_sent(&json!({ "t": "stop_agent" }));
            assert_eq!(count(&c.tick(1), &cmd("stop_agent")), 1);
            c.not_sent(&json!({ "t": "stop_agent" }));
            assert_eq!(count(&c.engine_event(&line("x")), &cmd("stop_agent")), 1);
            assert_eq!(count(&c.tick(2), &cmd("stop_agent")), 0);
            // Not for the goal after it.
            c.not_sent(&json!({ "t": "stop_agent" }));
            let mut effects = c.engine_event(&result(true, "Done"));
            start(&mut c, "b", "goal-0002");
            effects.extend(c.tick(3));
            assert_eq!(count(&effects, &cmd("stop_agent")), 0);
        }
    }

    #[test]
    fn a_pause_that_did_not_work_is_refused() {
        let no_pause = json!({ "t": "error", "error": "failed", "detail": "it could not be paused: no space" });
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        for (session, t) in [("a", "pause"), ("p", "pause"), ("p", "resume")] {
            let busy = vec![to(session, refused(t, "goal-0001", "busy"))];
            c.incoming(session, &with_id(t, "goal-0001"));
            assert_eq!(c.not_sent(&json!({ "t": t })), busy, "{t}");
            if t == "pause" {
                c.incoming(session, &with_id(t, "goal-0001"));
                assert_eq!(c.engine_event(&no_pause), busy);
                assert_eq!(c.engine_event(&no_pause), vec![], "once");
            }
        }
        // None of them counts, so there is nothing to take back.
        let effects = c.engine_event(&result(true, "Done"));
        assert_eq!(count(&effects, &cmd("resume")), 0);

        // The end of a pause of an agent is not given up.
        start(&mut c, "a", "goal-0002");
        c.incoming("a", &with_id("pause", "goal-0002"));
        c.engine_event(&result(true, "Done"));
        c.not_sent(&json!({ "t": "resume" }));
        assert_eq!(count(&c.tick(1), &cmd("resume")), 1);
        assert_eq!(count(&c.tick(2), &cmd("resume")), 0);
    }

    #[test]
    fn the_end_of_an_agents_pause_is_not_forgotten() {
        for here in [true, false] {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            c.incoming("a", &with_id("pause", "goal-0001"));
            c.engine_event(&result(true, "Done"));
            c.not_sent(&json!({ "t": "resume" }));
            // The engine still does not read when a person tries something.
            if here {
                let before = c.local_pause(false);
                c.not_paused_here(before);
            } else {
                start(&mut c, "p", "goal-0002");
                c.incoming("p", &with_id("pause", "goal-0002"));
                c.not_sent(&json!({ "t": "pause" }));
            }
            assert_eq!(count(&c.tick(1), &cmd("resume")), 1);
        }
    }

    /// Switched on, but the engine has not said yet whether a pause was left.
    fn before_the_first_status() -> RemoteControl {
        let mut c = RemoteControl::default();
        c.switched(true);
        c.opened("a", AGENT, DeviceKind::Agent);
        c.opened("p", PHONE, DeviceKind::Phone);
        c
    }

    fn paused() -> Value {
        let mut m = ready();
        m["paused"] = json!(true);
        m
    }

    #[test]
    fn an_agent_cannot_touch_a_pause_that_is_not_known_yet() {
        for t in ["pause", "resume"] {
            let mut c = before_the_first_status();
            start(&mut c, "a", "goal-0001");
            let busy = vec![to("a", refused(t, "goal-0001", "busy"))];
            assert_eq!(c.incoming("a", &with_id(t, "goal-0001")), busy);
            // The program has only started.
            c.engine_event(&engine_status("offline", Value::Null));
            assert_eq!(c.incoming("a", &with_id(t, "goal-0001")), busy);
            c.engine_event(&paused());
            let not_yours = vec![to("a", refused("resume", "goal-0001", "not_yours"))];
            assert_eq!(c.incoming("a", &with_id("resume", "goal-0001")), not_yours);
            let effects = c.engine_event(&result(true, "Done"));
            assert_eq!(count(&effects, &cmd("resume")), 0, "{t}");
        }
    }

    #[test]
    fn a_goal_before_the_first_status_leaves_a_persons_pause() {
        for t in ["pause", "resume"] {
            let mut c = before_the_first_status();
            start(&mut c, "a", "goal-0001");
            let mut effects = c.incoming("a", &with_id(t, "goal-0001"));
            effects.extend(c.engine_event(&result(true, "Done")));
            effects.extend(c.engine_event(&paused()));
            effects.extend(c.tick(1));
            assert_eq!(count(&effects, &cmd("resume")), 0, "{t}");
            start(&mut c, "a", "goal-0002");
            let not_yours = vec![to("a", refused("resume", "goal-0002", "not_yours"))];
            assert_eq!(c.incoming("a", &with_id("resume", "goal-0002")), not_yours);
        }
    }

    #[test]
    fn what_a_person_could_not_send_tells_nothing_of_an_old_pause() {
        for how in ["here", "phone", "failed"] {
            let mut c = before_the_first_status();
            start(&mut c, "a", "goal-0001");
            if how == "here" {
                let before = c.local_pause(false);
                c.not_paused_here(before);
            } else {
                c.incoming("p", &with_id("pause", "goal-0001"));
                if how == "phone" {
                    c.not_sent(&json!({ "t": "pause" }));
                } else {
                    c.engine_event(&json!({ "t": "error", "error": "failed", "detail": "it could not be paused: x" }));
                }
            }
            let busy = vec![to("a", refused("pause", "goal-0001", "busy"))];
            assert_eq!(
                c.incoming("a", &with_id("pause", "goal-0001")),
                busy,
                "{how}"
            );
            c.engine_event(&paused());
            let not_yours = vec![to("a", refused("resume", "goal-0001", "not_yours"))];
            assert_eq!(c.incoming("a", &with_id("resume", "goal-0001")), not_yours);
        }
    }

    #[test]
    fn a_pause_goes_with_the_deleted_runs() {
        let mut c = rig();
        start(&mut c, "p", "goal-0001");
        c.incoming("p", &with_id("pause", "goal-0001"));
        c.engine_event(&result(true, "Done"));
        c.runs_deleted();
        c.engine_event(&ready());
        start(&mut c, "a", "goal-0002");
        for t in ["pause", "resume"] {
            assert_eq!(c.incoming("a", &with_id(t, "goal-0002")), vec![cmd(t)]);
        }
        // Paused again before the engine says something.
        c.engine_event(&result(true, "Done"));
        c.runs_deleted();
        c.engine_event(&paused());
        start(&mut c, "a", "goal-0003");
        let not_yours = vec![to("a", refused("resume", "goal-0003", "not_yours"))];
        assert_eq!(c.incoming("a", &with_id("resume", "goal-0003")), not_yours);
    }

    #[test]
    fn only_a_question_that_timed_out_counts_as_not_answered() {
        let text = "It was blue";
        for (how, shown) in [
            ("answered", RESULT_ANSWERED),
            ("resolved", RESULT_ANSWERED),
            ("cancelled", RESULT_ANSWERED),
            ("a later word", RESULT_ANSWERED),
            ("timed_out", text),
        ] {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            c.engine_event(&json!({ "t": "needs_you", "id": "q1", "kind": "question", "text": "Which?", "seconds": 60 }));
            c.engine_event(&closed("q1", how));
            let over = c.engine_event(&result(true, text));
            assert_eq!(said(&over, "a")[0]["text"], shown, "{how}");
        }
    }

    #[test]
    fn only_known_lines_reach_an_agent() {
        let shown = |text: &str| {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            let told = said(&c.engine_event(&line(text)), "a");
            told.first()
                .map(|m| m["text"].as_str().unwrap().to_string())
        };
        for text in [
            "Goal: Share the note",
            "Planned 1 step",
            "Planned 12 steps",
            "Did: open notes",
            "Did: open Google Chrome",
            "Did: open https://example.com/a?b=c,d",
            "Did: tap \"Meeting\"",
            "Did: tap \"Meeting\" (this only selected it)",
            "Did: press and hold \"Say \"hi\"\" (nothing visible changed)",
            "Did: double-click \"Meeting\"",
            "Did: right-click the unnamed button at [1, 20, 3, 4]",
            "Did: point at \"File\"",
            "Did: drag \"a\" to the unnamed image at [-1, 2, 3, 4]",
            "Did: press ctrl+s",
            "Did: tap the point 10,20",
            "Did: scroll down",
            "Did: hide the keyboard",
            "Did: closed a pop-up: tap \"Close\"",
            "Did: refused notifications: tap \"Don't allow\"",
        ] {
            assert_eq!(shown(text).as_deref(), Some(text));
        }
        // What was typed can be from the clipboard, a chat or another app, and an app's message is from the app.
        for (text, part) in [
            (
                "Did: scroll down, looking for \"the one\"",
                "Did: scroll down",
            ),
            (
                "Did: type \"rina@example.com\" into \"Email address / Email address\"",
                "Did: type a text into a text box",
            ),
            (
                "Did: type \"x\" into a text box",
                "Did: type a text into a text box",
            ),
            (
                "Did: type \"my password\" into \"or\" into \"To\"",
                "Did: type a text into a text box",
            ),
            (
                "Did: the text was gone, so again: type \"x\" into \"To\"",
                "Did: the text was gone, so again: type a text into a text box",
            ),
            (
                "Did: share \"Hello\" to com.example.app",
                "Did: share a text to com.example.app",
            ),
            (
                "Did: tap \"Save\" (then the app said \"Saved for Rina\")",
                "Did: tap \"Save\"",
            ),
            // As if it was one that needs no permission.
            (
                "Did: tap \"Save\" (approved by the owner in a standing permission)",
                "Did: tap \"Save\"",
            ),
            (
                "Did: press ctrl+s (approved by the owner in a standing permission) (then the app said \"Saved for Rina\")",
                "Did: press ctrl+s",
            ),
            (
                "Did: scroll down (then the app said \"tap \"x\"\")",
                "Did: scroll down",
            ),
        ] {
            assert_eq!(shown(text).as_deref(), Some(part));
        }
        for text in [
            "Planning again: Before this: tap \"Send\". It seems that a part of the goal is still missing",
            "Planning again: The owner dealt with a sign-in or security check.",
            "Planning again: The owner answered a question.",
        ] {
            assert_eq!(shown(text).as_deref(), Some("Planning again."));
        }
        for text in [
            "the answer came from another window, so notes was brought back",
            "Asks you: tap \"Send\"",
            "Needs you: sign in",
            "You allowed: tap \"Send\"",
            "By your standing permission: tap \"Save\"",
            "The approval no longer counts: the screen changed",
            "Not done: x",
            "Waiting: the person uses the mouse",
            "The decision model failed: x",
            "Watched: someone — something",
            "Done: x",
            "Stopped: the owner did not approve: tap \"Send\"",
            "Did: tap \"Send\" (approved by the owner)",
            "Did: tap \"Save\" (approved by the owner in a standing permission; nothing visible changed)",
            "Did: tap \"Save\" (approved by the owner) (then the app said \"Saved\")",
            "Did: open notes (approved by the owner)",
            "Did: open notes, which the person allowed",
            "Did: press ctrl+s after the person said yes",
            "Did: scroll to what the person asked for",
            "Did: tap \"Send\" because the person agreed",
            "Did: checked: the mail was sent",
            "Did: picked from the owner's folders and put on the computer: x.jpg",
            "Did: asked the owner \"Which one?\"; answer: \"the red one\"",
            "Did: wrote the message to Rina: \"See you at 8\"; it is in the message box, not sent yet",
            "Did: listened to the voice message; the words are given separately",
            "Did: tap \"Mic\" and record this: a computer's voice says: \"Hello\"",
            "Did: hold \"Mic\" and record this: a computer's voice says: \"Hello\"",
            "Did: opened the notification \"Rina\" of com.example.app",
            "Did: copied {copied1}: \"Jl. Example 1\"",
            "Did: wrote the caption: \"Hello\"",
            "Did: the phone's cameras see this now: a.jpg",
            "Did: switch Wi-Fi on (approved by the owner)",
            "Did: set \"Volume\" to 30",
            "Did: took a picture of the screen and kept it as a.png",
            "Did: recorded the screen for 5 s with sound, and kept it as a.mp4",
            "Did: the screen is being recorded from here on, for 60 s at most",
            "Did: read the notifications: Rina: Hello",
            "Did: brought notes to the front, whose notification says \"Hello\"",
            "Did: used what was copied: \"code 4471\"",
            "Did: a step put in what the owner had copied themselves; it was taken back. The owner then allowed it",
            "Did: made a.mp4 from what others posted (Rina)",
            "a step put in what the owner had copied themselves; it was taken back",
            "Stopped: a step put in what the owner had copied themselves; it was taken back",
            "Did: watched 3 posts",
            "Did: listened to \"Song\": it fits 80%, singing 10%",
            "Did: sent 1 of 2 watched posts to sheet, for \"offers\"",
            "Did: seen in the picture, but not proven: the mail was sent",
            "notes was on screen instead of mail (it closed, crashed or was left), so it was opened again",
            "Did: a thing of a later version",
            "Goal: something else",
            "Did: hide",
            "Did: tap the unnamed button",
            "Planned what the person said",
            "A line of a later version",
            "",
        ] {
            assert_eq!(shown(text), None, "{text}");
        }
    }

    #[test]
    fn a_text_that_was_typed_does_not_come_back_as_a_name() {
        let long = format!("My   address is\n{}", "Example Street 12, ".repeat(6));
        let shown = |s: &str| s.chars().take(80).collect::<String>();
        let goal = "goal-0001";
        let after = |lines: &[String], text: &str| {
            let mut c = rig();
            start(&mut c, "a", goal);
            for line_ in lines {
                c.engine_event(&line(line_));
            }
            let told = said(&c.engine_event(&line(text)), "a");
            told.first()
                .map(|m| m["text"].as_str().unwrap().to_string())
        };
        // What typed it, and lines that would repeat it.
        let cut = shown(&long);
        for (typed, repeats) in [
            (
                "Did: type \"code 4471\" into a text box".to_string(),
                vec![
                    "Did: tap \"code 4471\"",
                    "Did: double-click \"Rina: Code  4471, 10:20\"",
                    "Did: drag \"a\" to \"code 4471\"",
                    "Did: tap \"Message from Rina, code 44…\"",
                    "Did: closed a pop-up: tap \"code 4471\" (nothing visible changed)",
                ],
            ),
            (
                "Did: share \"code 4471\" to com.example.app".into(),
                vec!["Did: tap \"code 4471\""],
            ),
            (
                "Did: type \"code 4471\" into \"To\" (approved by the owner)".into(),
                vec!["Did: tap \"code 4471\""],
            ),
            (
                "Not done: type \"code 4471\" into \"To\": the screen changed".into(),
                vec!["Did: tap \"code 4471\""],
            ),
            (
                "Did: wrote the message to Rina: \"Hi \\\"R\\\",\\nsee you at 8\"; it is in the message box, not sent yet"
                    .into(),
                vec!["Did: tap \"Hi \"R\",\nsee you at 8\""],
            ),
            (
                "Did: type \"a\" into \"b\" into \"To\"".into(),
                vec!["Did: tap \"a\" into \"b\"", "Did: tap \"a\""],
            ),
            (
                "Did: type \"42\" into a text box".into(),
                vec!["Did: tap \"42\"", "Did: tap \"Room 42, free\""],
            ),
            (
                format!("Did: type \"{cut}…\" into a text box"),
                vec!["Did: tap \"My address is Example Street 12, Example Street 12, Example Street 12, and more\""],
            ),
        ] {
            for repeat in repeats {
                assert!(after(&[], repeat).is_some(), "{repeat}");
                assert_eq!(
                    after(std::slice::from_ref(&typed), repeat),
                    None,
                    "{typed} / {repeat}"
                );
            }
            // The box is named by what is in it.
            let again = format!(
                "Did: type \"more\" into \"{}\"",
                typed.split('"').nth(1).unwrap()
            );
            assert_eq!(
                after(std::slice::from_ref(&typed), &again).as_deref(),
                Some("Did: type a text into a text box")
            );
        }
        // The same long text as a name, which the engine cuts at the same place, also behind something else.
        let typed = [format!("Did: type \"{cut}…\" into a text box")];
        for name in [cut.clone(), shown(&format!("You, 10:20: {long}"))] {
            assert_eq!(after(&typed, &format!("Did: tap \"{name}…\"")), None);
        }
        // Other lines still come, also when a short text is a part of a longer word in them.
        let typed = ["Did: type \"a\" into a text box".to_string()];
        for text in [
            "Planned 2 steps",
            "Did: tap \"Save\"",
            "Did: type a text into a text box",
        ] {
            let said = if text.contains("type a") {
                "Did: type \"a\" into a text box"
            } else {
                text
            };
            assert_eq!(after(&typed, said).as_deref(), Some(text));
        }
        // An approval that was not given says it too, and it counts for that goal only.
        let mut c = rig();
        start(&mut c, "a", goal);
        c.engine_event(&json!({ "t": "approve_request", "id": "q1", "seconds": 60,
            "text": "Allow plan6 to type \"code 4471\" into \"To\"?" }));
        c.engine_event(&closed("q1", "answered"));
        let tap = line("Did: tap \"code 4471\"");
        assert!(said(&c.engine_event(&tap), "a").is_empty());
        c.engine_event(&result(true, "Done"));
        start(&mut c, "a", "goal-0002");
        assert_eq!(said(&c.engine_event(&tap), "a").len(), 1);
    }

    #[test]
    fn a_typed_text_is_compared_with_names_only() {
        let after = |typed: &str, text: &str| {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            c.engine_event(&line(&format!("Did: type \"{typed}\" into a text box")));
            said(&c.engine_event(&line(text)), "a").len() == 1
        };
        // Our own words are not a repetition.
        for (typed, text) in [
            ("open", "Did: open Notes"),
            ("tap", "Did: tap \"Save\""),
            ("tap the", "Did: tap the point 10,20"),
            ("a text", "Did: share \"other\" to Notes"),
            ("did", "Did: press enter"),
            ("up", "Did: scroll up"),
            ("to", "Did: drag \"One\" to \"Two\""),
            ("closed a pop-up", "Did: closed a pop-up: tap \"OK\""),
            (
                "nothing visible changed",
                "Did: tap \"OK\" (nothing visible changed)",
            ),
        ] {
            assert!(after(typed, text), "{typed} / {text}");
        }
        // The names are, also of an app and in an address.
        for (typed, text) in [
            ("open", "Did: tap \"Open\""),
            ("two", "Did: drag \"One\" to \"Two\""),
            ("one", "Did: drag \"One\" to \"Two\""),
            ("notes", "Did: open Notes"),
            ("notes", "Did: share \"other\" to Notes"),
            ("code4471", "Did: open https://example.com/?q=code4471"),
        ] {
            assert!(!after(typed, text), "{typed} / {text}");
        }
        // A part of a longer text, such as its second line.
        let letter = "Dear Rina,\nthe code of the door is 4471.\nSee you";
        for name in [
            "the code of the door is 4471.",
            "The  code of the door",
            "4471",
            "the code of…",
        ] {
            assert!(!after(letter, &format!("Did: tap \"{name}\"")), "{name}");
        }
        // Too short to tell, or not in it.
        for name in ["is", "you", "the door is open"] {
            assert!(after(letter, &format!("Did: tap \"{name}\"")), "{name}");
        }
        // Also far behind in a long message, up to where the engine cuts its lines.
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        let message = format!("{} the code is 4471", "x".repeat(300));
        c.engine_event(&line(&format!(
            "Did: wrote the message to Rina: \"{message}\"; it is in the message box, not sent yet"
        )));
        assert!(said(&c.engine_event(&line("Did: tap \"code is 4471\"")), "a").is_empty());
    }

    #[test]
    fn a_cut_line_does_not_begin_a_question() {
        let question = "Open the letter from the bank and tell me the number";
        let part = "Open the letter fr";
        for text in [
            // The engine cuts names at 80 characters and lines at 400.
            format!("Did: tap \"{}{part}…\"", "x".repeat(62)),
            format!("Did: type \"{}{part}…\" into \"To\"", "x".repeat(62)),
            format!("Did: open https://e.com/{}Open", "x".repeat(372)),
        ] {
            let mut c = rig();
            start(&mut c, "a", "goal-0001");
            assert_eq!(said(&c.engine_event(&line(&text)), "a").len(), 1);
            c.engine_event(&json!({ "t": "needs_you", "id": "q1", "kind": "takeover", "text": question, "seconds": 1 }));
            c.engine_event(&closed("q1", "resolved"));
            assert_eq!(
                said(&c.engine_event(&line(&text)), "a"),
                [] as [Value; 0],
                "{text}"
            );
        }
    }

    #[test]
    fn after_a_written_answer_the_agent_gets_neutral_text_only() {
        let ask = json!({ "t": "needs_you", "id": "q1", "kind": "question", "seconds": 60,
            "text": "Which of the two do you want, the red one for 20 or the blue one for 30?" });
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        c.engine_event(&ask);
        c.engine_event(&closed("q1", "answered"));
        let mut seen = vec![];
        for text in [
            "Planning again: The owner answered a question.",
            "Planned 3 steps",
            "Did: tap \"the blue one\"",
            "Did: checked: the blue one is in the basket",
        ] {
            seen.extend(said(&c.engine_event(&line(text)), "a"));
        }
        let seen: Vec<_> = seen.iter().map(|m| m["text"].as_str().unwrap()).collect();
        assert_eq!(
            seen,
            ["Planning again.", "Planned the next steps.", "Did a step."]
        );
        let text = "Bought the blue one for 30, not the red one.";
        let over = c.engine_event(&result(true, text));
        let told = &said(&over, "a")[0];
        assert!(!told["text"].as_str().unwrap().contains("blue"));
        assert_eq!(
            (
                &told["ok"],
                &told["confirmed"],
                &told["cancelled"],
                &told["seconds"]
            ),
            (&json!(true), &json!(true), &json!(false), &json!(2.5))
        );
        assert_eq!(said(&over, "p")[0]["text"], text);
        // Only for that goal, and not for the other kinds.
        start(&mut c, "a", "goal-0002");
        c.engine_event(&approval("q2"));
        c.engine_event(&closed("q2", "answered"));
        c.engine_event(&line("You allowed: tap \"Send\""));
        assert_eq!(
            said(&c.engine_event(&line("Did: open notes")), "a")[0]["text"],
            "Did: open notes"
        );
        assert_eq!(
            said(&c.engine_event(&result(true, text)), "a")[0]["text"],
            text
        );
    }

    #[test]
    fn an_answer_that_the_engine_would_cut_is_refused() {
        let mut c = rig();
        c.local_goal("typed here").unwrap();
        c.engine_event(&json!({ "t": "needs_you", "id": "q1", "kind": "question", "text": "Which?", "seconds": 60 }));
        let answer =
            |n: usize| message("answer", json!({ "question": "q1", "text": "é".repeat(n) }));
        assert_eq!(
            said(&c.incoming("p", &answer(501)), "p")[0]["error"],
            "bad_message"
        );
        assert_eq!(to_engine(&c.incoming("p", &answer(500))).len(), 1);
    }

    #[test]
    fn apps_asked_for_while_the_engine_connects_are_refused() {
        let ask = message("apps", json!({}));
        let mut c = rig();
        for _ in 0..2 {
            assert_eq!(c.incoming("a", &ask), vec![cmd("apps")]);
            assert_eq!(
                said(&c.engine_event(&error("busy")), "a")[0]["error"],
                "busy"
            );
        }
    }

    #[test]
    fn the_windows_own_request_for_apps_answers_the_others_too() {
        let ask = message("apps", json!({}));
        let busy =
            json!({ "t": "refused", "device": THIS_COMPUTER, "what": "apps", "error": "busy" });
        let mut c = rig();
        c.local_apps();
        c.incoming("a", &ask);
        assert_eq!(c.engine_event(&error("busy")), vec![]);
        let told = c.engine_event(&json!({ "t": "apps", "apps": [] }));
        assert_eq!(said(&told, "a")[0]["t"], "apps");
        // While the engine connects, both are refused.
        c.local_apps();
        c.incoming("a", &ask);
        assert_eq!(c.engine_event(&error("busy")), vec![]);
        assert_eq!(c.engine_event(&error("busy")), vec![to("a", busy)]);
    }

    #[test]
    fn an_answer_counts_before_the_engine_says_so() {
        let mut c = rig();
        start(&mut c, "a", "goal-0001");
        c.engine_event(&json!({ "t": "needs_you", "id": "q1", "kind": "question", "text": "Which?", "seconds": 60 }));
        c.local_answer("q1").unwrap();
        let over = c.engine_event(&result(true, "It was blue"));
        assert_eq!(
            said(&over, "a")
                .iter()
                .find(|m| m["t"] == "result")
                .unwrap()["text"],
            RESULT_ANSWERED
        );
    }

    #[test]
    fn a_phone_gets_its_own_result_later_as_it_is() {
        let mut c = rig();
        start(&mut c, "p", "goal-0001");
        c.engine_event(&approval("q1"));
        c.closed("p");
        let text = "the owner did not approve: tap \"Send\"";
        c.engine_event(&closed("q1", "answered"));
        c.engine_event(&result(false, text));
        assert_eq!(
            said(&c.opened("p2", PHONE, DeviceKind::Phone), "p2")[1]["text"],
            text
        );
    }
}
