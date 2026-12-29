//! What was copied. The agent may use what its own step of this goal copied; everything else belongs to the person.
use super::*;
use crate::device::Clip;

pub(super) const NOT_COPIED: &str = "Nothing was copied in this task. Use the button that copies it first.";
/// The device cannot tell the agent's copy from the same text that the owner had copied before.
const SAME: &str = "That copied the very text that was copied before, so nobody can tell whose copy it is and it is not used. If the text stands on the screen, take it with `copy` and {copied} instead.";
const EMPTY: &str = "The clipboard holds no text that may be used.";
/// Also what an earlier goal copied: nobody can say more about it than this.
pub(crate) const THEIRS: &str = "you copied this yourself, or another app did; the agent did not copy it for this goal";

/// How a goal of somebody else ends when it touched what the person copied. It does not say what that was.
pub(super) const NEEDS_OWNER: &str = "This task needed something that only the owner may use, so it ended here.";

impl Agent<'_> {
    /// Fills in {copied} and {clipboard}. The inner error is for the planner and never holds what was copied.
    pub(super) fn put_in(&mut self, step: &Step, st: &mut Session) -> Res<Result<Option<String>, String>> {
        let mut clip = None;
        if step.text.contains("{clipboard}") {
            match self.mine(st)? { Ok(c) => clip = Some(c.text), Err(w) if !self.theirs_may_be_asked(st) => return Ok(Err(self.unhelpful(w, st))), Err(_) => {} }
            if clip.is_none() {
                let c = match self.device.clip(None) { Ok(c) => c, Err(DeviceError::Refused { .. }) => return Ok(Err(EMPTY.into())), Err(e) => return Err(lost(e)) };
                if st.lent.as_ref() != Some(&c.text) {
                    let (action, app) = if step.what == Do::Share { (format!("share what you copied to {}", step.app), step.app.clone()) } else { (format!("type what you copied into {}", match step.element.and_then(|i| st.screen.get(i)).map_or("", |e| if e.label.is_empty() { &e.hint } else { &e.label }) { "" if step.target.is_empty() => "the text box".into(), "" => format!("\"{}\"", short(&step.target)), n => format!("\"{}\"", short(n)) }), st.screen.app.clone()) };
                    let reasons = vec![THEIRS.to_string()]; self.note(json!({"asking_owner": action, "reasons": reasons}));
                    if !self.owner.approve(&Approval { action: action.clone(), app: self.rules.place(&app), reasons, texts: vec![c.text.clone()], warnings: vec![], shot: None, always: None }) { return Err(if self.owner.unanswered() { format!("nobody answered, so this was not done: {action}") } else { format!("the owner did not approve: {action}") }); }
                    self.halt()?; self.note(json!({"approved": action})); self.lent(&c, st)?;
                }
                clip = Some(c.text); // what they saw, even if something else was copied meanwhile
            }
        }
        if let Some(t) = &clip { st.put = short(t); let l = format!("used what was copied: \"{}\"", st.put); if !st.done.contains(&l) { st.done.push(l); } }
        Ok(draft::paste(&step.text, &st.copied, &mut || clip.clone().ok_or(NOT_COPIED.into())))
    }
    /// A goal or step of somebody else. It is not told what the person copied, nor that a text is the same.
    fn outside(&self, st: &Session) -> bool { !st.own || self.rules.from.is_some() }
    /// What the agent's own step copied, if it is still there.
    fn mine(&mut self, st: &Session) -> Res<Result<Clip, String>> {
        let Some(n) = st.ours else { return Ok(Err(if self.outside(st) { format!("{NOT_COPIED} If the text stands on the screen, take it with `copy` and {{copied}} instead.") } else { if st.same { SAME } else { NOT_COPIED }.into() })) };
        match self.device.clip(Some(n)) { Ok(c) => Ok(Ok(c)), Err(DeviceError::Refused { code, .. }) if code == "password" => Ok(Err("What was copied is marked as secret, so it is not used.".into())), Err(DeviceError::Refused { .. }) => Ok(Err(NOT_COPIED.into())), Err(e) => Err(lost(e)) }
    }
    /// Only for the person's own goal, and only when it clearly asks for it.
    fn theirs_may_be_asked(&self, st: &Session) -> bool { !self.outside(st) && rules::asks_for_copied(&st.goal) }
    /// Another text in its place would not be what the goal wants.
    fn unhelpful(&self, w: String, st: &Session) -> String { if !rules::asks_for_copied(&st.goal) { w } else if self.outside(st) { format!("{w} If the goal means something else, that is something that only the owner may use: `give_up` and say just that; do not put something else in its place.") } else { format!("{w} What the owner copied themselves is not available to this goal. If the goal means that, `give_up` and say so; do not put something else in its place.") } }
    /// For the plan of a goal that may ask for it.
    pub(super) fn theirs_hint(&self, st: &Session) -> &'static str { if self.theirs_may_be_asked(st) { " What the owner copied themselves is {clipboard}: put it in with `type` or `share`, they are asked then. Press no copy button before that, it would replace their text." } else { "" } }
    /// Before a step that would paste. Notes in `st.pasting` what it may paste. An error for the planner when it may not.
    pub(super) fn may_paste(&mut self, act: &Act, target: &str, st: &mut Session) -> Res<Result<(), String>> {
        st.pasting = None; let hidden = match rules::pastes(self.rules, &st.screen, act, target) { None => return Ok(Ok(())), Some(h) => h };
        // Nobody can say what such a way would bring up.
        if hidden { return Ok(Err(format!("{NOT_COPIED} Then use {{clipboard}} in `type`; this way of pasting is not used."))); }
        if let Some(n) = st.ours { match self.device.ours(n) { Ok(()) => { st.pasting = Some((n, None)); return Ok(Ok(())); } Err(DeviceError::Refused { .. }) => {} Err(e) => return Err(lost(e)) } }
        if !self.theirs_may_be_asked(st) { return Ok(Err(self.unhelpful(NOT_COPIED.into(), st))); }
        match self.device.clip(None) { Ok(c) => { st.pasting = Some((c.number, (st.lent.as_ref() != Some(&c.text)).then_some(c.text))); Ok(Ok(())) } Err(DeviceError::Refused { .. }) => Ok(Err(EMPTY.into())), Err(e) => Err(lost(e)) }
    }
    /// A yes is for this very text.
    pub(super) fn lent(&mut self, c: &Clip, st: &mut Session) -> Res<()> { st.lent = Some(c.text.clone()); match self.device.lend(c.number) { Err(DeviceError::Lost(w)) => Err(lost(DeviceError::Lost(w))), _ => Ok(()) } }
    /// A step put on the screen what the person had copied, without anyone knowing before that it would. The device hides it. Ends the goal, or asks them if it is their own.
    pub(super) fn brought_up(&mut self, st: &mut Session) -> Res<Next> {
        let (undone, torn) = (st.screen.undone, st.screen.lost); self.note(json!({"theirs_shown": true, "taken_back": undone, "words_missing": torn})); let what = format!("a step put in what the owner had copied themselves{}", if undone { "; it was taken back" } else if torn { "; it may still be there, and words of the owner's own may be missing" } else { "; it may still be there" });
        let c = if !self.outside(st) { match self.device.clip(None) { Ok(c) => Some(c), Err(DeviceError::Refused { .. }) => None, Err(e) => return Err(lost(e)) } } else { None };
        let Some(c) = c else { self.device.forget_clip().map_err(lost)?; st.ours = None; return Err(if self.outside(st) { NEEDS_OWNER.into() } else { format!("{what}. This task may not use it, so it ended here") }); };
        if st.lent.as_ref() != Some(&c.text) {
            let (action, reasons) = (format!("use what you copied; a step put it in, {}", if undone { "and that was taken back" } else if torn { "and it may still be there, and words of your own may be missing" } else { "and it may still be there" }), vec![THEIRS.to_string()]); self.note(json!({"asking_owner": action, "reasons": reasons}));
            if !self.owner.approve(&Approval { action: action.clone(), app: self.rules.place(&st.screen.app), reasons, texts: vec![c.text.clone()], warnings: vec![], shot: None, always: None }) { let w = if self.owner.unanswered() { "nobody answered" } else { "the owner did not approve" }; self.device.forget_clip().map_err(lost)?; return Err(format!("{w}: {action}")); }
            self.halt()?; self.note(json!({"approved": action}));
        }
        self.lent(&c, st)?; st.screen = self.device.wait(1500).map_err(lost)?; if st.screen.theirs { return Err(format!("{what}, and then something else was copied")); }
        let n = format!("{what}. The owner then allowed it"); st.done.push(n.clone()); Ok(Next::Replan(format!("{}. {}", n[..1].to_uppercase() + &n[1..], if undone { "Put it in where the goal wants it: {clipboard} in `type` or `share`." } else { "Look at the screen: if it is in the right place, go on." })))
    }
    /// After a restart the device cannot always tell which text the owner had copied, and hides others too. Their own goal asks them about it. True when they were asked. A yes is for the texts in the question only: what comes up there later is another question, a few times in a goal. Without an answer all stays hidden.
    pub(super) fn doubts(&mut self, st: &mut Session) -> Res<bool> {
        const MOST: usize = 10_000; const TIMES: usize = 3; const WHY: &str = "you once copied something that came up there, and plan6 cannot tell any more which text it was, so it hides all of these from the agent. Allow it only if what you copied is not among them, or if the agent may see it. A yes is for exactly these texts, and lasts until plan6 starts anew on this device. With a no they stay hidden, and you are not asked about that place again";
        if !st.screen.unsure || st.doubts >= TIMES || self.outside(st) || !self.rules.allows(&st.screen.app) || self.private(&st.screen) { return Ok(false); }
        let u = match self.device.unsure() { Ok(u) => u, Err(DeviceError::Refused { .. }) => Unsure::default(), Err(e) => return Err(lost(e)) };
        // Nobody can say yes to what they do not see in full. An older driver has no keys, and would free all that is there.
        if u.texts.is_empty() || u.keys.len() != u.texts.len() { st.doubts = TIMES; return Ok(false); } let all = u.texts.len(); let (texts, keys): (Vec<_>, Vec<_>) = u.texts.into_iter().zip(u.keys).filter(|t| t.0.chars().count() <= MOST).unzip(); if texts.is_empty() { return Ok(false); }
        let why = format!("{WHY}{}", match all - texts.len() { 0 => String::new(), n => format!(". Not in this list and still hidden: {n} that are too long to show here") }); let action = "stop hiding these texts"; self.note(json!({"asking_owner": action}));
        let yes = self.owner.approve(&Approval { action: action.into(), app: self.rules.place(&st.screen.app), reasons: vec![why], texts, warnings: vec![], shot: None, always: None }); self.halt()?;
        // Whoever was away is asked again by a later goal.
        if !yes && self.owner.unanswered() { st.doubts = TIMES; self.note(json!({"unanswered": action})); } else { st.doubts += 1; self.note(json!({if yes { "approved" } else { "refused" }: action})); match self.device.settle(&u.ids, yes, &if yes { keys.concat() } else { String::new() }) { Ok(()) => {} Err(DeviceError::Refused { .. }) => st.doubts = TIMES, Err(e) => return Err(lost(e)) } }
        st.screen = self.device.wait(1500).map_err(lost)?; Ok(true)
    }
    /// The verdict when they have to see first what is pasted.
    pub(super) fn shown_first(v: Verdict, terminal: bool, st: &Session) -> Verdict {
        // Not everybody knows that a right click pastes there, and a new line in the text runs it.
        const RUNS: &str = "this pastes what was copied into a terminal, where a new line in it runs a command at once";
        let v = if st.pasting.is_some() && terminal { match v { Verdict::Go => Verdict::Ask(vec![RUNS.into()]), Verdict::Ask(mut w) => { w.insert(0, RUNS.into()); Verdict::Ask(w) } v => v } } else { v };
        if !matches!(st.pasting, Some((_, Some(_)))) { return v; } match v { Verdict::Go => Verdict::Ask(vec![THEIRS.into()]), Verdict::Ask(mut w) => { w.insert(0, THEIRS.into()); Verdict::Ask(w) } v => v }
    }
    /// Remembers that this step copied something. Only in an allowed app.
    pub(super) fn note_copy(&self, a: &Acted, before: &Screen, st: &mut Session) { st.same = a.same; if let Some(n) = a.copied { st.ours = self.rules.allows(&before.app).then_some(n); } }
}
