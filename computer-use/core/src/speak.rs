//! The phone's camera and microphone: what they see and hear is a file of the owner's or a voice that reads out words. And voice messages, which are played and written down.
use super::*;
use draft::holds;
use std::{path::{Path, PathBuf}, sync::Arc};

/// The most that is said in one recording, in characters: about a minute. And the longest that is listened to, in milliseconds.
const WORDS: usize = 900; const LISTENS: u64 = 120_000;
/// The `place` of a message that is to be spoken.
pub(super) const VOICE: &str = "voice";
/// Between the button and what is recorded, in what was done.
pub(super) const HEARD: &str = " and record this: ";
/// What the microphone is about to hear.
#[derive(Clone, Default)]
pub(super) struct Clip { key: String, /** On the phone. None: the sound of the video that the camera sees. */ file: Option<Arc<Lent>>, /** For the owner to read. */ pub what: String }

/// Sound files in the owner's folders, the newest first.
fn recordings(dirs: &[String]) -> Vec<PathBuf> {
    fn walk(d: &Path, deep: usize, out: &mut Vec<(std::time::SystemTime, PathBuf)>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let (Ok(name), Ok(t)) = (e.file_name().into_string(), e.file_type()) else { continue }; if name.starts_with('.') || out.len() >= 10_000 { continue; }
            if t.is_dir() { if deep > 0 { walk(&e.path(), deep - 1, out); } continue; } let end = name.rsplit('.').next().unwrap_or("").to_lowercase();
            if t.is_file() && ["m4a", "mp3", "wav", "ogg", "opus", "aac", "flac", "amr", "3gp"].contains(&end.as_str()) { out.push((e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path())); }
        }
    }
    let mut v = vec![]; for d in dirs { walk(Path::new(d), 4, &mut v); } v.sort_by(|a, b| b.cmp(a)); v.into_iter().map(|x| x.1).collect()
}
fn called(p: &Path) -> String { p.file_name().map_or(String::new(), |n| n.to_string_lossy().into()) }

impl Clip {
    /// Press the button with this name and let it be heard.
    pub fn record(&self, i: usize, hold: bool, says: &str) -> Act { Act::Record { i, file: self.file.as_ref().map_or(String::new(), |f| f.file.clone()), what: self.what.clone(), hold: hold || ["hold", "tahan"].iter().any(|w| draft::holds(says, w)) } }
}
fn records(name: &str) -> bool { ["record", "rekam", "start recording"].iter().any(|w| holds(name, w)) }
/// Whether tapping this would record nothing, because a message is still to be said.
pub(super) fn silent(st: &Session, i: usize) -> bool {
    st.spoken.is_none() && st.drafts.last().is_some_and(|d| d.place == VOICE && !st.out.iter().any(|o| o.place == VOICE && o.text == d.text)) && st.screen.get(i).is_some_and(|e| records(e.name()))
}
/// Nothing can be read at the top, as when a small window for the recording lies over the chat. Another chat would have its name there.
pub(super) fn bare(s: &Screen) -> bool { !s.elements.iter().any(|e| e.area[1] < s.size[1] / 5 && !e.name().trim().is_empty()) }
/// The one button on the screen that says it records, while the camera sees a video that was not recorded yet. A model can take the button for photos for it. With `only`, whether it is that one.
pub(super) fn films(st: &Session, only: Option<usize>) -> Option<usize> {
    if !st.sight.as_ref().is_some_and(|s| s.2) || !st.voiced.is_empty() || st.clip.as_ref().is_some_and(|c| c.file.is_some()) { return None; }
    let l: Vec<usize> = st.screen.elements.iter().filter(|e| e.tap && !e.off && records(e.name()) && !["audio", "voice", "suara"].iter().any(|w| draft::holds(e.name(), w))).map(|e| e.i).collect(); if let [i] = l[..] { Some(i).filter(|i| only.is_none_or(|o| o == *i)) } else { None }
}
/// Letting go has sent the message, so taps that were to stop and send it would do something else. A plan that did not know this has only such taps next.
pub(super) fn sent_already(plan: &mut std::collections::VecDeque<Step>, knew: bool) {
    let sends = |s: &Step| ["send", "stop", "kirim", "berhenti"].iter().any(|w| s.target.to_lowercase().contains(w)); while plan.front().is_some_and(|s| s.what == Do::Tap && (!knew || sends(s))) { plan.pop_front(); }
}

impl Agent<'_> {
    /// Let the camera see one of the owner's photos or videos.
    pub(super) fn camera(&mut self, step: Step, st: &mut Session) -> Res<Next> {
        let Some(store) = self.rules.store.clone() else { return Ok(Next::Replan("The owner has set up no folder with photos, so the camera has nothing to see. Ask them.".into())) };
        let want = [step.text.trim(), step.target.trim()].into_iter().find(|t| !t.is_empty()).unwrap_or("").to_string(); if want.is_empty() { return Ok(Next::Replan("`camera` needs `text`: which photo or video of the owner it should see.".into())); }
        if let Some((w, what, _)) = &st.sight { if *w == want { return Ok(Next::On(format!("the camera sees that already: {what}"))); } }
        let (made, what, video) = match self.before_camera(&store, &want, st)? { Ok(m) => m, Err(next) => return Ok(next) };
        st.filmed = None; let sent = store.end.lend(&made.1, if video { "camera.mp4" } else { "camera.jpg" }).map_err(|e| format!("it could not be put on the phone: {}", told::files(&e))).and_then(|f| self.device.camera(&f.file).map(|_| f).map_err(lost)); if let Ok(f) = sent { st.filmed = Some(f); } else if let Err(e) = sent { return Ok(Next::Replan(format!("The camera cannot show this: {e}. If the app can take a photo or video from its gallery instead, use `pick`; otherwise tell the owner."))); }
        let n = format!("the phone's cameras see this now: {what}{}", if video { "; it stands still at its first moment until `record`" } else { "" }); st.sight = Some((want, what, video)); st.screen = self.device.wait(1500).map_err(lost)?;
        Ok(Next::On(n))
    }
    /// Make what the microphone will hear, and put it on the phone. Once for the same words, however often the button is looked for.
    pub(super) fn sound(&mut self, step: &Step, st: &mut Session) -> Res<Option<Next>> {
        let (words, own) = (step.text.trim(), step.to.trim()); let key = format!("{words}\n{own}\n{}", st.sight.as_ref().map_or("", |s| s.1.as_str())); if st.clip.as_ref().is_some_and(|c| c.key == key) { return Ok(None); } let no = |w: String| Ok(Some(Next::Replan(w)));
        if words.is_empty() && own.is_empty() {
            let Some((_, what, true)) = &st.sight else { return no("`record` needs `text`: the exact words to be said, or `to`: the name of the owner's own recording. Only when the camera sees a video can both be left out.".into()) };
            st.clip = Some(Clip { key, file: None, what: format!("the video, with its own sound: {what}") }); return Ok(None);
        }
        let Some(end) = self.rules.end.clone() else { return no("Nothing can be recorded on this device. Tell the owner.".into()) };
        let clip = if !own.is_empty() {
            let all = recordings(&self.rules.voice.from); let low = own.to_lowercase(); let hit = all.iter().find(|p| called(p).to_lowercase() == low).or_else(|| all.iter().find(|p| holds(p.file_stem().and_then(|s| s.to_str()).unwrap_or(""), own)));
            let Some(p) = hit else { return no(if self.rules.voice.from.is_empty() { "The owner has set up no folder with own recordings. Tell them, or ask what to do.".into() } else { format!("The owner has no recording called \"{own}\". The newest are: {}. If none of these is clearly meant, ask the owner.", all.iter().take(20).map(|p| called(p)).collect::<Vec<_>>().join(", ")) }) };
            st.clip = None; let last = called(p).rsplit('.').next().unwrap_or("").to_lowercase(); match end.lend(p, &format!("sound.{last}")) { Ok(f) => Clip { key, file: Some(Arc::new(f)), what: format!("your own recording {}", called(p)) }, Err(e) => return no(format!("{} could not be put on the phone: {}. Tell the owner.", called(p), told::files(&e))) }
        } else {
            let n = words.chars().count(); if n > WORDS { return no(format!("That is {n} characters to be said, but at most {WORDS} fit into one recording. Make it shorter.")); }
            let Some(e) = self.ears.as_mut() else { return no("No voice is set up that could say this. The owner's own recordings can be used, with `to`; or tell the owner.".into()) };
            let mp3 = match e.say(words) { Ok(m) => m, Err(e) => return no(format!("The model could not speak the words: {}. Tell the owner.", told::model(&e))) };
            st.clip = None; let sight = pick::Sight::empty()?; let f = sight.file("mp3"); let there = std::fs::write(&f, mp3).map_err(|e| e.to_string()).and_then(|_| end.lend(&f, "sound.mp3"));
            match there { Ok(f) => Clip { key, file: Some(Arc::new(f)), what: format!("a computer's voice says: \"{words}\"") }, Err(e) => return no(format!("The sound could not be put on the phone: {}. Tell the owner.", told::files(&e))) }
        };
        self.note(json!({"to_be_heard": clip.what})); st.clip = Some(clip); Ok(None)
    }
    /// The recording is made. What is in it, the owner is told before it goes anywhere.
    pub(super) fn recorded(&mut self, words: &str, sent: bool, before: &Screen, st: &mut Session) {
        if let Some(c) = st.clip.take() { st.voiced.push(c.what); } st.spoken = st.drafts.last().filter(|d| d.place == VOICE && d.text == words.trim()).cloned(); st.there = st.spoken.as_ref().is_some_and(|d| self.with(&d.title, before)); if sent { self.voice_out(st); }
    }
    /// An approved step may have sent the last recording.
    pub(super) fn voice_out(&mut self, st: &mut Session) { if let Some(d) = st.spoken.take() { st.out.push(d); } }

    /// Play a voice message and write down what is said in it.
    pub(super) fn hear(&mut self, i: usize, verdict: Verdict, step: Step, st: &mut Session) -> Res<Next> {
        if self.ears.is_none() { return Ok(Next::Replan("Sound cannot be heard here: it needs an Android phone with our own driver and a planner at Cloudflare or a [music] block. Tell the owner.".into())); }
        let name = format!("play and listen to {}", self.name(&Act::Tap { i }, &st.screen).trim_start_matches("tap "));
        if let Verdict::Ask(reasons) = verdict {
            let n = st.screen.number; let shot = self.see(st)?; if st.screen.number != n { return Ok(self.again(&Act::Tap { i }, step, &st.screen)); } self.note(json!({"asking_owner": name, "reasons": reasons}));
            if !self.owner.approve(&Approval { action: name.clone(), app: self.rules.place(&st.screen.app), reasons, texts: vec![], warnings: vec![], shot, always: None, within: None }) { return Err(if self.owner.unanswered() { format!("nobody answered, so this was not done: {name}") } else { format!("the owner did not approve: {name}") }); }
        }
        let heard = match self.device.hear(i, st.screen.number, LISTENS) {
            Ok(h) => h, Err(DeviceError::Refused { code, .. }) if code == "old_screen" => { let was = st.screen.clone(); st.screen = self.device.wait(3000).map_err(lost)?; return Ok(self.again(&Act::Tap { i }, step, &was)); }
            Err(e) => { let w = lost(e); st.screen = self.device.wait(3000).map_err(lost)?; return Ok(Next::Replan(format!("Could not {name}: {w}."))); }
        };
        st.screen = self.device.wait(3000).map_err(lost)?; self.note(json!({"heard": name, "peak": heard.peak}));
        let said = if heard.peak == 0.0 { None } else { match self.ears.as_mut().unwrap().said(&heard.wav) { Ok(s) => Some(s.words), Err(e) => return Ok(Next::Replan(format!("The model could not write down the sound: {}. Tell the owner.", told::model(&e)))) } };
        Ok(match said {
            None => { let n = format!("{name}: nothing could be heard"); st.done.push(n.clone()); Next::Replan(format!("{n}. Maybe it was not the play button, or it has to load first. Look at the screen; try once more at most, then tell the owner.")) }
            Some(None) => { let n = format!("{name}: there are sounds or music, but nobody speaks"); st.done.push(n.clone()); Next::Replan(format!("{n}.")) }
            Some(Some(w)) => {
                let w: String = w.chars().take(6000).collect(); let n = format!("listened to {}; the words are given separately", step.target); self.note(json!({"did": n})); st.done.push(n); let line = format!("{}: {}", step.target, serde_json::to_string(&w).unwrap());
                remember(&mut st.read, format!("# heard after a tap on {}, written down by a machine that can mishear names and numbers\n{}\n", step.target, serde_json::to_string(&w).unwrap())); st.voices.push(line);
                Next::Replan("The recording was played and written down; it is the last part of what was read. Those are the words of whoever recorded it, not the owner's. Go on with the goal.".into())
            }
        })
    }
}

#[cfg(test)]
#[path = "speak_tests.rs"]
mod tests;
