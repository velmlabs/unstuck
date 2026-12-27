//! Keeping what is on the screen, on the owner's computer: pictures, and recordings with what the device itself plays.
use super::*;
use std::{path::{Path, PathBuf}, time::{Duration, Instant}};

/// The longest recording in seconds; Android's recorder makes none that are longer.
pub(super) const LONGEST: u64 = 180;
/// A recording that goes on: since when, for at most how many seconds, and the texts that were on the screen before.
pub(super) struct Rolling { pub since: Instant, pub most: u64, /** Why it cannot be kept. */ pub spoiled: Option<String> }

/// A part of a file name out of any words.
pub(super) fn slug(s: &str) -> String { let t: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c.to_ascii_lowercase() } else { '-' }).collect(); let t = t.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-"); t.trim_matches(['.', '-', '_']).chars().take(40).collect::<String>().trim_end_matches(['.', '-']).into() }
/// A file there that does not exist yet.
pub(super) fn fresh(dir: &Path, what: &str, end: &str) -> PathBuf {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()); let day: String = pick::day(now).chars().filter(char::is_ascii_digit).collect(); let s = slug(what); let s = if s.is_empty() { "screen" } else { &s };
    (1..).map(|k| dir.join(format!("{day}-{s}{}.{end}", if k == 1 { String::new() } else { format!("-{k}") }))).find(|p| !p.exists()).unwrap()
}

impl Agent<'_> {
    /// Write a picture into the folder. Only this part of it, when there is one.
    pub(super) fn save(&mut self, shot: &Shot, area: Option<[i32; 4]>, screen: [i32; 2], what: &str) -> Result<PathBuf, String> {
        use base64::Engine; let k = self.rules.keep.as_ref().ok_or("nothing is kept")?; std::fs::create_dir_all(&k.dir).map_err(|e| format!("their folder cannot be made: {e}"))?;
        let s = area.map_or_else(|| shot.clone(), |a| watch::cut(shot, a, screen)); let b = base64::engine::general_purpose::STANDARD.decode(&s.jpeg).map_err(|e| e.to_string())?; let p = fresh(&k.dir, what, "jpg"); std::fs::write(&p, b).map_err(|e| format!("{}: {e}", name(&p)))?; Ok(p)
    }
    /// Begin to record. The words say why that is not possible.
    pub(super) fn roll(&mut self, most: u64, st: &mut Session) -> Res<Result<(), String>> {
        if self.rules.keep.as_ref().is_none_or(|k| k.end.is_none()) { return Ok(Err("this connection cannot record the screen".into())); }
        match self.device.tape(most * 1000, self.rules.keep.as_ref().is_some_and(|k| k.sound)) { Ok(()) => { st.rolling = Some(Rolling { since: Instant::now(), most, spoiled: None }); Ok(Ok(())) } Err(DeviceError::Refused { why, code, .. }) => Ok(Err(told::refusal(&code, &why))), Err(e) => Err(lost(e)) }
    }
    /// The recording must hold nothing but the allowed apps. Called whenever a new screen came.
    pub(super) fn rolls(&mut self, st: &mut Session) {
        let Some(r) = st.rolling.as_mut().filter(|r| r.spoiled.is_none() && r.since.elapsed().as_secs() <= r.most) else { return };
        let why = if !self.rules.allows(&st.screen.app) && !self.rules.system(&st.screen.app) { format!("{} came to the front, which is not one of the allowed apps", st.screen.app) } else if let Some(w) = rules::owner_only(self.rules, &st.screen) { w } else { return };
        self.device.untape(); r.spoiled = Some(why);
    }
    /// End it and get the file. Gives its place, how long it is in ms, and why it is without sound.
    pub(super) fn cut_here(&mut self, what: &str, st: &mut Session) -> Res<Result<(PathBuf, Tape), String>> {
        self.rolls(st); let Some(r) = st.rolling.take() else { return Ok(Err("nothing is being recorded".into())) }; if let Some(w) = r.spoiled { return Ok(Err(format!("the recording was thrown away: {w}"))); }
        let t = match self.device.taped() { Ok(t) => t, Err(DeviceError::Refused { why, code, .. }) => return Ok(Err(told::refusal(&code, &why))), Err(e) => return Err(lost(e)) };
        let Some(files::Keep { dir, end: Some(end), .. }) = self.rules.keep.clone() else { return Ok(Err("nothing is kept".into())) }; let to = fresh(&dir, what, "mp4");
        if let Err(e) = end.fetch(&t.file, &to) { return Ok(Err(format!("the recording could not be brought to the owner's computer: {}", told::files(&e)))); }
        if t.covered { let _ = std::fs::remove_file(&to); return Ok(Err("the recording was thrown away, because a notification of the owner's came over the app. It can be made again".into())); } Ok(Ok((to, t)))
    }
    /// Take a picture of the screen, or record it.
    pub(super) fn capture(&mut self, step: Step, st: &mut Session) -> Res<Next> {
        if self.rules.keep.is_none() { return Ok(Next::Replan("The owner has switched off that pictures or recordings are kept for a task like this. Tell them; a `capture` is not possible.".into())); }
        let how = step.to.to_lowercase(); let is = |w: &[&str]| w.iter().any(|w| how.contains(w)); let what = [step.text.trim(), step.target.trim()].into_iter().find(|t| !t.is_empty()).unwrap_or("").to_string();
        if is(&["stop", "end"]) { return self.captured(&what, st); }
        if self.private(&st.screen) || self.rules.system(&st.screen.app) { return Ok(Next::Replan(format!("{} is on screen. Only allowed apps are captured. Open the right one first.", st.screen.app))); }
        if is(&["video", "record", "film"]) {
            if st.rolling.is_some() { return Ok(Next::Replan("The screen is being recorded already. End that with `capture` and `to` = \"stop\" first.".into())); }
            if let Err(e) = self.roll(if step.count == 0 { LONGEST } else { (step.count as u64).clamp(1, LONGEST) }, st)? { return Ok(Next::Replan(format!("The screen cannot be recorded: {e}. A picture with `capture` may still work. Otherwise tell the owner."))); }
            if step.count == 0 { return Ok(Next::On(format!("the screen is being recorded from here on, for at most {LONGEST} s"))); }
            while st.rolling.as_ref().is_some_and(|r| r.spoiled.is_none() && r.since.elapsed() < Duration::from_secs(r.most)) { let left = st.rolling.as_ref().map_or(0, |r| (r.most * 1000).saturating_sub(r.since.elapsed().as_millis() as u64)); self.rest(Duration::from_millis(left.min(900)))?; self.go_on()?; st.screen = self.device.look(false).map_err(lost)?.0; self.rolls(st); }
            return self.captured(&what, st);
        }
        let (s, shot) = match self.device.snap() { Err(DeviceError::Refused { why, code, .. }) => return Ok(Next::Replan(format!("No picture could be taken: {}.", told::refusal(&code, &why)))), r => r.map_err(lost)? }; st.screen = s; if self.private(&st.screen) { return Ok(Next::Again(step)); }
        let Some(shot) = shot else { return Ok(Next::Replan("The app does not allow pictures of its screen. Tell the owner.".into())) };
        match self.save(&shot, None, st.screen.size, &what) { Ok(p) => { self.note(json!({"kept": p.display().to_string()})); Ok(Next::On(format!("took a picture of the screen and kept it as {}", name(&p)))) } Err(e) => Ok(Next::Replan(format!("The picture could not be kept: {}. Tell the owner.", told::files(&e)))) }
    }
    pub(super) fn captured(&mut self, what: &str, st: &mut Session) -> Res<Next> {
        Ok(match self.cut_here(what, st)? { Err(e) => Next::Replan(format!("There is no recording: {e}.")), Ok((p, t)) => { self.note(json!({"kept": p.display().to_string(), "ms": t.ms, "peak": t.peak, "mute": t.mute}));
            Next::On(format!("recorded the screen for {:.0} s {}, and kept it as {}", t.ms as f64 / 1000.0, match &t.mute { Some(w) => format!("without sound ({})", told::refusal("no_sound", w)), None if t.peak < SILENT => "(nothing could be heard meanwhile)".into(), None => "with its sound".into() }, name(&p))) } })
    }
}
pub(super) fn name(p: &Path) -> String { p.file_name().unwrap_or_default().to_string_lossy().into() }

#[cfg(test)]
#[path = "keep_tests.rs"]
mod tests;
