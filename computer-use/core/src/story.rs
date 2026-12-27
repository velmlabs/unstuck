//! Stories and statuses: they run on by themselves and are gone at once, so they are recorded first and looked at afterwards. And what a watched post leaves on the owner's computer.
use super::*;
use pick::{Item, Sight, Stretch};
use serde_json::Value;
use std::{path::Path, time::Duration};
use watch::{mark, marks, text, DATA};

/// How much sound is written down at a time, in seconds.
const PIECE: f64 = 15.0; const LEAST: f64 = 2.5;
const STORIES: &str = "Someone opened stories or statuses in an app, and they ran on by themselves, one after the other, while the screen was recorded. You get small pictures of the recording with the second at which each was, the texts of the screen with their times, and what was said. Write down each story by calling `stories`, in order, without gaps. One person often has several stories in a row, each with its own picture, so do not put them together: another picture with other writing on it is another story, also when the name and the age at the top stay the same. Only a film with several scenes that belong together is one. A new name or age at the top always begins a new one. Leave out the app's own screens before, between and after them. Copy texts exactly and write nothing that you cannot see or read. ";

/// A place on the screen as parts of it, from 0 to 1.
fn part(area: Option<[i32; 4]>, size: [i32; 2]) -> Option<[f64; 4]> { area.map(|a| [0, 1, 2, 3].map(|k| (a[k].clamp(0, size[k % 2]) as f64 / size[k % 2].max(1) as f64 * 1e4).round() / 1e4)) }
/// In these apps only the owner's own contacts see such things.
fn among_friends(app: &str) -> bool { ["whatsapp", "telegram", "signal", "securesms", "messenger", "viber", "line.android"].iter().any(|w| app.to_lowercase().contains(w)) }
fn form() -> Value {
    let n = |d: &str| json!({"type": "number", "description": d});
    json!({"type": "object", "required": ["stories"], "properties": {"stories": {"type": "array", "items": {"type": "object", "required": ["author", "from", "to", "about"], "properties": {
        "author": text("Whose it is, as the top of the screen says."), "handle": text("The @name, only when the screen shows it."), "from": n("The second where it begins."), "to": n("The second where it ends."), "video": {"type": "boolean", "description": "It moves, rather than one picture."}, "ad": {"type": "boolean"},
        "caption": text("The writing on it, exactly."), "about": text("What it shows and says, in one or two sentences."), "facts": {"type": "array", "items": {"type": "object", "required": ["name", "value"], "properties": {"name": text("Such as price, code, date, place, phone, product."), "value": text("As it was written or said.")}}},
        "audience": {"type": "string", "enum": ["everyone", "few", "unknown"], "description": "few = the screen says that it is only for close friends, subscribers or a group."}, "wanted": text("The answer to what the owner wants to find out, when this one has it.")}}}}})
}
/// Such a change of the whole picture that something else has come.
fn other(j: f64, jumps: &[f64]) -> bool { j > 8.0_f64.max(2.0 * jumps.iter().sum::<f64>() / jumps.len().max(1) as f64) }
fn cuts(jumps: &[f64], every: f64) -> String { let l: Vec<String> = jumps.iter().enumerate().filter(|(_, j)| other(**j, jumps)).take(60).map(|(k, _)| format!("{:.1} s", (k + 1) as f64 * every)).collect(); if l.is_empty() { "never".into() } else { l.join(", ") } }
/// The sound in pieces that end where the picture changes, so that nobody's words go to someone else's story.
fn pieces(jumps: &[f64], every: f64, long: f64) -> Vec<(f64, f64)> {
    let mut ends: Vec<f64> = vec![0.0]; for t in jumps.iter().enumerate().filter(|(_, j)| other(**j, jumps)).map(|(k, _)| (k + 1) as f64 * every) { if t - ends.last().unwrap() >= LEAST && long - t >= LEAST { ends.push(t); } } ends.push(long);
    ends.windows(2).flat_map(|w| { let n = ((w[1] - w[0]) / PIECE).ceil().max(1.0); let l = (w[1] - w[0]) / n; (0..n as usize).map(move |k| (w[0] + k as f64 * l, w[0] + (k + 1) as f64 * l)) }).filter(|p| p.1 - p.0 > 0.3).collect()
}
/// The jump that is meant by a time that was read off small pictures.
fn near(t: f64, jumps: &[f64], every: f64) -> f64 {
    let at = |k: usize| (k + 1) as f64 * every;
    jumps.iter().enumerate().filter(|(k, j)| (at(*k) - t).abs() <= 2.0 && other(**j, jumps)).max_by(|a, b| a.1.total_cmp(b.1)).map_or(t, |x| at(x.0))
}

impl Agent<'_> {
    /// A line for each kept file, so that the owner can still tell later where it is from.
    fn listed(&mut self, v: Value) { if let Some(k) = &self.rules.keep { use std::io::Write; let w = std::fs::OpenOptions::new().create(true).append(true).open(k.dir.join("sources.jsonl")).and_then(|mut f| writeln!(f, "{v}")); if let Err(e) = w { self.note(json!({"not_done": format!("sources.jsonl: {}", told::files(&e.to_string()))})); } } }
    /// Keep the picture of a post as large as it is.
    pub(super) fn kept_picture(&mut self, who: &str, area: [i32; 4], st: &mut Session) -> Res<Option<Value>> {
        let (s, shot) = match self.device.snap() { Ok(r) => r, Err(DeviceError::Refused { why, .. }) => { self.note(json!({"not_kept": why})); return Ok(None); } Err(e) => return Err(lost(e)) }; if self.private(&s) { return Ok(None); } let Some(shot) = shot else { return Ok(None) };
        Ok(match self.save(&shot, Some(area), s.size, &format!("{who}-{}", st.screen.app)) { Ok(p) => Some(json!({"file": keep::name(&p)})), Err(e) => { self.note(json!({"not_kept": e})); None } })
    }
    /// What is known of a recording: how long it is, which part of it is the post, and when it begins again.
    pub(super) fn kept_video(&mut self, p: &Path, t: &Tape, area: Option<[i32; 4]>, size: [i32; 2]) -> Value {
        let mut f = json!({"file": keep::name(p), "seconds": t.ms as f64 / 1000.0}); let crop = part(area, size); if let Some(c) = crop { f["crop"] = json!(c); }
        if let Some(m) = &t.mute { f["mute"] = json!(m); }
        if let Some(s) = Sight::new().ok().filter(|s| s.films()) {
            let long = s.long(p).unwrap_or(t.ms as f64 / 1000.0); f["seconds"] = json!((long * 10.0).round() / 10.0); let it = Item { path: p.into(), video: true, cut: Stretch { part: None, crop }, ..Default::default() };
            if let Some(n) = pick::repeats(&s.frames(&it, 0.0, long, 0.25, 32), 12) { f["loop"] = json!(n as f64 * 0.25); }
        } self.note(json!({"kept": f})); f
    }
    /// The rest of what is known about a post: who may see it, who it is from, and its files.
    pub(super) fn belongs(&mut self, p: &mut Value, files: Vec<Value>, texts: &str, app: &str) {
        if p["audience"] == "few" || among_friends(app) { p["limited"] = json!(true); }
        if let Some(o) = p.as_object_mut() { o.remove("audience"); }
        let h = p["handle"].as_str().unwrap_or("").trim().trim_start_matches('@').to_string(); if h.is_empty() || h.contains(char::is_whitespace) || !texts.contains(&plain(&h)) { if let Some(o) = p.as_object_mut() { o.remove("handle"); } } else { p["handle"] = json!(h); }
        for f in &files { let mut l = json!({"file": f["file"], "app": app, "author": p["author"], "caption": p["caption"], "about": p["about"], "seen": now(), "limited": p["limited"] == true}); if !f["from"].is_null() { l["from"] = f["from"].clone(); l["seconds"] = f["seconds"].clone(); }
        if !p["handle"].is_null() { l["handle"] = p["handle"].clone(); } self.listed(l); }
        if !files.is_empty() { p["files"] = json!(files); }
    }
    /// Open stories or statuses, record them until they are over, and write down each one.
    pub(super) fn stories(&mut self, step: Step, st: &mut Session) -> Res<Next> {
        if self.rules.keep.is_none() { return Ok(Next::Replan("Stories are recorded to be watched, and the owner has switched off that anything is kept for a task like this. Tell them.".into())); }
        if st.rolling.is_some() { return Ok(Next::Replan("The screen is being recorded. End that with `capture` and `to` = \"stop\" first.".into())); }
        if self.private(&st.screen) { return Ok(Next::Again(step)); }
        let sight = match Sight::new() { Ok(s) if s.films() => s, _ => return Ok(Next::Replan("Watching stories needs the program ffmpeg on the owner's computer. Tell them.".into())) };
        let goal = st.goal.clone(); let i = match self.target(&goal, &Step { what: Do::Tap, ..step.clone() }, st)? { Ok((Act::Tap { i }, _)) => i, Ok(_) => return Ok(Next::Replan("The stories need a circle or a line of the list as `target`.".into())), Err(n) => return Ok(n) };
        let home = st.screen.clone(); let before: HashSet<String> = marks(&home).into_iter().collect();
        if let Err(e) = self.roll(keep::LONGEST, st)? { return Ok(Next::Replan(format!("The screen cannot be recorded, so the stories cannot be watched: {e}. Tell the owner."))); }
        if !self.unfold(i, st)? { self.device.untape(); st.rolling = None; return Ok(Next::Replan("The stories did not open. Is the target the right circle or line?".into())); }
        let first = st.posts.len(); let mut seen: Vec<(f64, String)> = vec![]; let mut end = ""; let mut area: Option<[i32; 4]> = None; let size = home.size;
        loop {
            let t = st.rolling.as_ref().map_or(0.0, |r| r.since.elapsed().as_secs_f64()); let m = marks(&st.screen); self.rolls(st); if st.rolling.as_ref().is_none_or(|r| r.spoiled.is_some()) { break; }
            if m.iter().filter(|m| before.contains(*m)).count() * 2 >= before.len().max(1) { break; }
            // The story itself, without the bars of the device around it.
            let big = |a: [i32; 4]| (a[2] - a[0]) as i64 * (a[3] - a[1]) as i64; if let Some(a) = st.screen.elements.iter().filter(|e| e.text.is_empty() && !e.edit).map(|e| e.area).filter(|a| (a[2] - a[0]) * 10 >= size[0] * 8 && (a[3] - a[1]) * 2 >= size[1]).max_by_key(|a| big(*a)) { if area.is_none_or(|o| big(a) > big(o)) { area = Some(a); } }
            let now: String = st.screen.elements.iter().filter(|e| !e.password).map(|e| if e.text.is_empty() { &e.label } else { &e.text }).filter(|t| !t.trim().is_empty()).map(|t| format!("{:?} ", t.chars().take(300).collect::<String>())).collect(); if seen.last().is_none_or(|s| s.1 != now) { seen.push((t, now)); }
            if t > keep::LONGEST as f64 - 4.0 { end = " There may be more: three minutes are recorded at a time."; break; }
            self.rest(Duration::from_millis(600))?; self.go_on()?; st.screen = self.device.look(false).map_err(lost)?.0;
        }
        let cut = self.cut_here(&format!("stories-{}", home.app), st)?; self.leave(&home, st)?; let (file, tape) = match cut { Ok(c) => c, Err(e) => return Ok(Next::Replan(format!("The stories were not kept: {e}."))) };
        let long = sight.long(&file).unwrap_or(tape.ms as f64 / 1000.0); let it = Item { path: file.clone(), video: true, ..Default::default() }; let every = 0.5; let jumps = pick::jumps(&sight.frames(&it, 0.0, long, every, 48));
        let step_by = (long / 72.0).max(1.0).ceil(); let f = sight.frames(&it, 0.0, long, step_by, 200); let shots: Vec<Shot> = f.chunks(24).enumerate().filter_map(|(c, f)| pick::tiled(f, |k| ((c * 24 + k) as f64 * step_by) as usize)).collect(); if shots.is_empty() { return Ok(Next::Replan(format!("The recording {} cannot be opened. Tell the owner.", keep::name(&file)))); }
        let mut said: Vec<((f64, f64), String)> = vec![]; let mut deaf = tape.peak < SILENT;
        for (at, to) in pieces(&jumps, every, long) { if deaf { break; } self.go_on()?; let Some(b) = sight.sound(&file, at, to - at) else { break }; use base64::Engine; let Some(e) = self.ears.as_mut() else { break }; match e.said(&base64::engine::general_purpose::STANDARD.encode(b)) { Ok(s) => if let Some(w) = s.words { said.push(((at, to), w)); }, Err(e) => { self.note(json!({"not_done": format!("could not understand the sound: {e}")})); deaf = true; } } }
        let list = |v: &[(f64, String)]| v.iter().map(|(t, s)| format!("{t:.0} s: {s}\n")).collect::<String>(); let want = step.text.trim();
        let v = match self.ask(&Task { name: "stories", about: "The stories in the recording.", form: form(), rules: format!("{STORIES}{DATA}"), text: format!("The recording is {long:.0} s long.{}\nThe whole picture changed at: {}.\nTexts of the screen, each time they changed:\n<<<texts\n{}texts>>>\n\nSaid meanwhile:\n<<<said\n{}said>>>", if want.is_empty() { String::new() } else { format!(" The owner wants to find out: {want}") }, cuts(&jumps, every), list(&seen), said.iter().map(|((a, b), s)| format!("{a:.0} to {b:.0} s: {s}\n")).collect::<String>()), shots: shots.iter().collect(), quick: true }) { Ok(v) => v, Err(e) => return Ok(Next::Replan(format!("The stories were recorded as {}, but the model did not say what is in them: {}.", keep::name(&file), told::model(&e)))) };
        let texts = plain(&seen.iter().map(|s| s.1.as_str()).collect::<String>()); let mut last = 0.0;
        for mut p in v["stories"].as_array().cloned().unwrap_or_default().into_iter().filter(Value::is_object) {
            let t = |k: &str| p[k].as_f64().unwrap_or(-1.0); let (from, to) = (near(t("from").max(last), &jumps, every), near(t("to"), &jumps, every).min(long)); if to - from < 0.5 { continue; } last = to; let o = p.as_object_mut().unwrap(); o.remove("from"); o.remove("to"); let video = o.remove("video") == Some(json!(true));
            let words = said.iter().filter(|((a, b), _)| (b.min(to) - a.max(from)) * 2.0 > b - a || *a <= from && *b >= to).map(|s| s.1.as_str()).collect::<Vec<_>>().join(" "); if !words.is_empty() { p["said"] = json!(words); } p["kind"] = json!(if video { "video" } else { "photo" }); p["story"] = json!(true);
            if p["caption"].as_str().is_some_and(|c| !c.is_empty() && !texts.contains(&plain(c))) { p["caption_unsure"] = json!(true); }
            let mut f = json!({"file": keep::name(&file), "from": (from * 10.0).round() / 10.0, "seconds": ((to - from) * 10.0).round() / 10.0}); if let Some(m) = &tape.mute { f["mute"] = json!(m); }
            if let Some(c) = part(area, size) { f["crop"] = json!(c); }
            self.belongs(&mut p, vec![f], &texts, &home.app); p["app"] = json!(home.app); p["number"] = json!(st.posts.len() + 1); p["seen"] = json!(now());
            p["id"] = json!(mark(&format!("{}|{}|{}", home.app, plain(p["author"].as_str().unwrap_or("")), plain(p["about"].as_str().unwrap_or(""))))); self.note(json!({"post": p})); st.posts.push(p);
        }
        let n = st.posts.len() - first; if n == 0 { return Ok(Next::Replan(format!("No story could be told apart in the recording {}. Tell the owner, or try another circle.", keep::name(&file)))); } Ok(self.watched(first, n, end, st))
    }
}
fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

#[cfg(test)]
#[path = "story_tests.rs"]
mod tests;
