//! What the person at this computer has allowed for good. The engine keeps it, compares it and counts it; the app says
//! whose goal it is, shows the list, and has what is left of removed agents forgotten.
//!
//! Only the approval window can give a permission. Nothing about one goes to another device: `cu_remote.rs` passes on
//! no message that is made here.

use std::collections::BTreeSet;

use serde_json::{json, Value};

/// How often a day a permission can be used at most.
const MOST: u64 = 200;
/// What the engine keeps about permissions in its folder: the permissions, and each use. They belong together: the
/// first one counts the lines of the second.
pub const FILES: [&str; 2] = ["permits.json", "permitted.jsonl"];
/// How the engine begins the lines after which the list can be another one.
const LINES: [&str; 2] = ["You allowed: ", "By your standing permission: "];
/// All that an engine without permissions says when it is asked for them.
const UNKNOWN: &str = "unknown or incomplete message";
/// The step was done, but the permission could not be stored.
const NOT_KEPT: &str = "allowed this once, but not for good: ";
/// The engine names its file in what goes wrong with the list, except when the list is too long.
const ABOUT_LIST: [&str; 2] = ["permits.json", "too many permissions"];

/// What the engine said with an error, or with a list.
#[derive(Debug, PartialEq)]
pub enum Said {
    List,
    /// Nothing about permissions.
    Other,
    /// It knows none.
    Unknown,
    /// For the windows, instead of the error.
    Failed(Value),
}

/// For the windows only, so it is no `error`: that would be about a goal.
pub fn error(about: &str, detail: &str) -> Value {
    json!({ "t": "permits_error", "about": about, "detail": detail })
}

/// `asked`: there is no answer yet to a message about permissions.
pub fn said(ev: &Value, asked: bool) -> Said {
    let detail = ev["detail"].as_str().unwrap_or_default();
    match (ev["t"].as_str(), ev["error"].as_str()) {
        (Some("permits"), _) => Said::List,
        (Some("error"), Some("bad_message")) if asked && detail == UNKNOWN => Said::Unknown,
        (Some("error"), Some("failed")) => match detail.strip_prefix(NOT_KEPT) {
            Some(why) => Said::Failed(error("keep", why)),
            None if asked && ABOUT_LIST.iter().any(|words| detail.contains(words)) => {
                Said::Failed(error("list", detail))
            }
            None => Said::Other,
        },
        _ => Said::Other,
    }
}

pub fn may_have_changed(ev: &Value) -> bool {
    let text = ev["text"].as_str().unwrap_or_default();
    ev["t"] == "activity" && LINES.iter().any(|line| text.starts_with(line))
}

/// The agents that permissions in this list are for.
pub fn agents(ev: &Value) -> BTreeSet<&str> {
    let list = ev["permits"].as_array().into_iter().flatten();
    list.filter_map(|permit| permit["from"].as_str()).collect()
}

/// Whether an answer has a form that a window may send. An "always" has to say how often a day.
pub fn is_decision(cmd: &Value) -> bool {
    match cmd["decision"].as_str() {
        Some("once" | "deny") => true,
        Some("always") => cmd["most"]
            .as_u64()
            .is_some_and(|n| (1..=MOST).contains(&n)),
        _ => false,
    }
}

/// Whether the question said what an "always" would allow, so that the person could read it.
pub fn is_offered(question: &Value) -> bool {
    question["always"]["text"].is_string()
}
