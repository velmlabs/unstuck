//! The safety rules. Plain code, no model: a model's opinion can add caution here but never remove it.
use crate::{config::Rules, models::Pick, device::Act, screen::{Element, Kind, Screen, Stop}};

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict { Go, /** The owner must approve, for these reasons. */ Ask(Vec<String>), /** Not allowed. */ No(String) }

/// Lower-case words. "btnShareNow", "share_button" and "Share now!" all contain the word "share".
pub fn words(s: &str) -> Vec<String> {
    let mut out = vec![String::new()]; let mut small = false;
    for c in s.chars().filter(|c| !matches!(c, '\'' | '’')) {
        if !c.is_alphanumeric() || (small && c.is_uppercase()) { out.push(String::new()); }
        if c.is_alphanumeric() { out.last_mut().unwrap().extend(c.to_lowercase()); }
        small = c.is_lowercase();
    }
    out.retain(|w| !w.is_empty()); out
}
/// Where `phrase` appears as whole words, or None.
pub fn position(text: &[String], phrase: &str) -> Option<(usize, usize)> { let p = words(phrase); if p.is_empty() { return None; } text.windows(p.len()).position(|w| w == p).map(|i| (i, p.len())) }

fn risky_word<'a>(r: &'a Rules, text: &str, kind: Kind) -> Option<&'a str> {
    let mut t = words(text);
    for h in &r.harmless { while let Some((i, n)) = position(&t, h) { t.splice(i..i + n, [String::new()]); } }
    r.risky.iter().chain(r.risky_desktop.iter().filter(|_| kind.desktop())).find(|w| position(&t, w).is_some()).map(|s| s.as_str())
}

/// A shortcut in the one way we write it: "Cmd-Shift-S" is "shift+meta+s". None when it is not one.
pub fn shortcut(s: &str) -> Option<String> {
    let s = s.trim().to_lowercase(); let mut held = [false; 4]; let mut key = None;
    // the last sign can be + or - itself
    let (parts, last) = match s.char_indices().last() { Some((n, c @ ('+' | '-'))) if n == 0 || s[..n].ends_with(['+', '-']) => (s[..n].to_string(), Some(c.to_string())), _ => (s.clone(), None) };
    for p in parts.split(['+', '-']).map(str::trim).filter(|p| !p.is_empty()).chain(last.as_deref()) {
        if key.is_some() { return None; }
        match p {
            "ctrl" | "control" | "strg" => held[0] = true, "alt" | "option" | "opt" => held[1] = true, "shift" => held[2] = true, "cmd" | "command" | "meta" | "super" | "win" | "windows" | "\u{2318}" => held[3] = true,
            k => key = Some(match k { "return" => "enter", "esc" => "escape", "del" => "delete", "ins" => "insert", "pageup" | "page up" | "pgup" => "page_up", "pagedown" | "page down" | "pgdn" => "page_down", "arrowup" => "up", "arrowdown" => "down", "arrowleft" => "left", "arrowright" => "right", "spacebar" => "space", k => k }.to_string()),
        }
    }
    let key = key?; let named = matches!(key.as_str(), "enter" | "escape" | "tab" | "space" | "backspace" | "delete" | "insert" | "up" | "down" | "left" | "right" | "home" | "end" | "page_up" | "page_down") || key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=20).contains(&n));
    if !named && key.chars().count() != 1 { return None; }
    Some(["ctrl", "alt", "shift", "meta"].iter().zip(held).filter(|h| h.1).map(|h| *h.0).chain([key.as_str()]).collect::<Vec<_>>().join("+"))
}
/// The cursor is in the file name of a Mac's save window.
fn naming_a_file(s: &Screen) -> bool { s.kind == Kind::Macos && s.elements.iter().any(|e| e.edit && e.focused && e.id == "saveAsNameTextField") }
/// The item of an open menu that a key would press has its text hidden, so it could be Paste.
fn hidden_menu(s: &Screen) -> bool { s.elements.iter().any(|e| e.kind.starts_with("Menu") && e.hidden()) }
/// A shortcut that only moves, selects, copies, saves or undoes.
fn harmless_keys(r: &Rules, s: &Screen, keys: &str) -> bool {
    let k = if s.kind == Kind::Macos { keys.split('+').map(|k| if k == "meta" { "ctrl" } else { k }).collect::<Vec<_>>().join("+") } else { keys.to_string() };
    let ours = |f: &String| shortcut(f).is_some_and(|f| Some(f) == shortcut(&k));
    // In a save window these only choose the folder: Desktop, home, or one to be typed. Elsewhere the first one can duplicate or delete.
    if naming_a_file(s) && matches!(shortcut(keys).as_deref(), Some("meta+d" | "shift+meta+d" | "shift+meta+h" | "shift+meta+g")) { return true; }
    r.keys.iter().any(ours) || (!(keys == "space" && hidden_menu(s)) && matches!(keys, "backspace" | "delete" | "space" | "shift+backspace") && s.elements.iter().any(|e| e.edit && e.focused))
}
/// The device looked for the words of a security check in what it hides, or for a password box. What it found would say something about the hidden text, and a model, a log or another agent can hear this. So it is the same for both.
const UNSEEN: &str = "something on this screen needs you, and its text is hidden here; look at the screen itself";
/// Why only the owner can deal with this screen, if so.
pub fn owner_only(r: &Rules, s: &Screen) -> Option<String> {
    if s.locked { return Some(format!("the {} is locked; unlock it", s.kind.word())); }
    if s.stop.is_some() { return Some(UNSEEN.into()); }
    if s.elements.iter().any(|e| e.password) { return Some("this screen asks for a password".into()); }
    s.elements.iter().find_map(|e| [&e.text, &e.label, &e.hint].into_iter().find_map(|t| { let w = words(t); r.challenge.iter().find(|c| position(&w, c).is_some()) }))
        .map(|c| format!("this looks like a sign-in or security check (\"{c}\")"))
}
/// They have to do it themselves, so to look at the screen is not enough.
pub fn password(s: &Screen) -> bool { s.stop == Some(Stop::Password) || s.elements.iter().any(|e| e.password) }

/// The refusing button of the system's own permission window. Android names it the same in every language; on desktops only its words tell.
pub fn refusal<'a>(r: &Rules, s: &'a Screen) -> Option<&'a Element> {
    s.elements.iter().find(|e| r.system(&s.app) && e.tap && !e.off && if s.kind.desktop() { let n = words(e.name()).join(" "); matches!(n.as_str(), "cancel" | "deny" | "dont allow" | "no" | "not now" | "close" | "batal" | "tolak" | "jangan izinkan" | "tidak" | "nanti") } else { e.id.starts_with("permission_deny") || e.id.starts_with("permission_no_upgrade") })
}
/// The button to press at once, when Android asks for something that the goal does not mention and nobody needs to think about.
pub fn refuse_now<'a>(r: &Rules, s: &'a Screen, goal: &str) -> Option<&'a Element> {
    let has = |t: &str| { let t = words(t); r.refuse.iter().any(|w| position(&t, w).is_some()) };
    refusal(r, s).filter(|_| !has(goal) && s.elements.iter().any(|e| has(&e.text)))
}

/// A box to search with, not one whose text is sent to others.
pub fn search(e: &Element) -> bool { [&e.hint, &e.label, &e.id].into_iter().any(|t| words(t).iter().any(|w| w == "search" || w == "cari")) }

/// A file in a list that only opens to be read: its name may hold any word. Programs and files that run something are not among them.
fn document(e: &Element) -> bool {
    matches!(e.kind.as_str(), "TableCell" | "TableRow" | "ListItem" | "TreeItem" | "Image") && e.name().rsplit_once('.').is_some_and(|(n, x)| !n.is_empty() && matches!(x.to_lowercase().as_str(), "txt" | "md" | "csv" | "pdf" | "rtf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "pages" | "numbers" | "key" | "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "svg" | "mp3" | "m4a" | "wav" | "mp4" | "mov" | "mkv" | "json" | "log"))
}

/// May this action happen on this screen?
pub fn judge(r: &Rules, s: &Screen, a: &Act, hint: Option<&Pick>, planner_says_risky: bool) -> Verdict {
    let allowed = |app: &str| r.allows(app);
    // Opening an allowed app and leaving the current one are always possible.
    match a {
        Act::Open { app } | Act::Link { app, .. } | Act::Share { app, .. } if !allowed(app) => return Verdict::No(format!("{app} is not an allowed app")),
        Act::Link { url, .. } if !(url.starts_with("https://") || url.starts_with("http://")) => return Verdict::No("only http and https addresses can be opened as a link".into()), // the drivers refuse others too
        Act::Open { .. } | Act::Share { .. } | Act::HideKeyboard => return Verdict::Go,
        Act::Link { url, .. } => return match host(url) { Some(h) if r.links.iter().any(|l| h == *l || h.ends_with(&format!(".{l}"))) => Verdict::Go, _ => Verdict::Ask(vec![format!("it opens a site that is not on the list: {url}")]) },
        Act::Key { key } if key == "back" || key == "home" => return Verdict::Go,
        _ => {}
    }
    let system = r.system(&s.app); let commands = s.kind.desktop() && r.commands(&s.app);
    if !allowed(&s.app) && !system { return Verdict::No(format!("{} is on screen and is not an allowed app", s.app)); }
    if let (Act::Tap { i }, Some(e)) = (a, refusal(r, s)) { if e.i == *i { return Verdict::Go; } } // saying no to the system is always fine
    let mut why = vec![]; if system { why.push(format!("{} asks for a permission", s.kind.system())); }
    if commands && !matches!(a, Act::Scroll { .. } | Act::Hover { .. }) { why.push("this app runs commands, which can do anything on the computer".into()); }
    // Typing is spared: the owner sees every text before it is sent, and too many questions teach people to say yes.
    if hint.is_some_and(|h| h.trick >= 0.5) && !matches!(a, Act::Type { .. }) { why.push("text on this screen tries to give the agent instructions".into()); }
    if !s.kind.desktop() { match a { Act::Double { .. } => why.push("in many apps a double tap likes a post".into()), Act::Swipe { dir, .. } if dir == "left" || dir == "right" => why.push("in many apps a swipe on an item deletes, archives or confirms it".into()), _ => {} } }
    let target = |i: usize| match s.get(i) { None => Err(format!("there is no element {i}")), Some(e) if e.off => Err("that element is disabled".into()), Some(e) if e.password => Err("the owner types passwords".into()), Some(e) => Ok(e) };
    fn at<'a>(s: &'a Screen, e: &'a Element) -> Vec<&'a Element> { let mut v = vec![e]; v.extend(s.at(e.center()).filter(|x| x.i != e.i)); v }
    let hit: Vec<&Element> = match a {
        Act::Swipe { i, .. } | Act::Zoom { i: Some(i), .. } | Act::Rotate { i: Some(i), .. } if s.get(*i).is_some_and(|e| e.edit) => match target(*i) { Err(e) => return Verdict::No(e), Ok(_) => vec![] },
        Act::Zoom { i: Some(i), .. } | Act::Rotate { i: Some(i), .. } => match target(*i) { Err(e) => return Verdict::No(e), Ok(_) => vec![] }, // only looks closer
        Act::Record { i, hold, .. } => match target(*i) { Err(e) => return Verdict::No(e), Ok(e) => { if *hold { why.push("in many apps the recording is sent as soon as the button is let go".into()); } at(s, e) } },
        Act::Tap { i } | Act::Long { i } | Act::Double { i } | Act::Swipe { i, .. } => match target(*i) { Err(e) => return Verdict::No(e), Ok(e) => at(s, e) },
        Act::Nudge { dir, .. } if (dir == "left" || dir == "right") && slides(s, a) => { why.push("in many apps a swipe on an item deletes, archives or confirms it".into()); vec![] }
        // A slider often has no name. What counts is whether it pays or confirms something.
        Act::Set { i, .. } | Act::Nudge { i: Some(i), .. } => match target(*i) { Err(e) => return Verdict::No(e), Ok(e) => at(s, e).into_iter().filter(|e| !e.name().is_empty()).collect() },
        Act::Nudge { x: Some(x), y: Some(y), .. } => s.at((*x, *y)).filter(|e| !e.name().is_empty()).into_iter().collect(),
        Act::Right { i } | Act::Hover { i } => match target(*i) { Err(e) => return Verdict::No(e), Ok(_) => vec![] }, // shows a menu or a hint, no more
        Act::Drag { i, to } => match (target(*i), target(*to)) { (Err(e), _) | (_, Err(e)) => return Verdict::No(e), (Ok(a), Ok(b)) => { let mut v = at(s, a); v.extend(at(s, b)); v } },
        Act::TapAt { x, y } => match s.at((*x, *y)) { Some(e) => match target(e.i) { Err(e) => return Verdict::No(e), Ok(e) => vec![e] }, None => { why.push("nothing on screen says what is at that point".into()); vec![] } },
        Act::Type { i, .. } => match target(*i) { Err(e) => return Verdict::No(e), Ok(e) if !e.edit => return Verdict::No(format!("element {i} does not take text. If it brings up a text box, tap it first and then type into that box")), Ok(_) => vec![] },
        Act::Keys { keys } => { if !harmless_keys(r, s, keys) { why.push(format!("the shortcut {keys} can change or send something")); } vec![] }
        Act::Key { .. } => { // enter: sends in many apps, searches in a search box
            if hidden_menu(s) || !s.elements.iter().any(|e| e.edit && e.focused && search(e)) && !(naming_a_file(s) && s.elements.iter().any(|e| e.text == "Save" && e.tap && !e.off)) { why.push("the enter key can send or submit".into()); } vec![] }
        _ => vec![],
    };
    for e in &hit {
        if e.edit { continue; } // only puts the cursor there
        if e.hidden() { why.push("the text of this is hidden, so nobody but you can say what it does".into()); continue; }
        if e.name().is_empty() { why.push("nothing on screen says what this does".into()); }
        if s.kind.desktop() && matches!(a, Act::Tap { .. } | Act::Double { .. }) && document(e) { continue; }
        if let Some(w) = [&e.text, &e.label, &e.hint, &e.id].into_iter().find_map(|t| risky_word(r, t, s.kind)) { why.push(format!("\"{}\" contains \"{w}\"", e.name())); }
    }
    if hit.iter().any(|e| !e.edit) || matches!(a, Act::TapAt { .. } | Act::Set { .. } | Act::Nudge { .. }) {
        if hint.is_some_and(|h| h.risky >= 0.5) { why.push("the decision model thinks others will see this or it cannot be undone".into()); }
        if planner_says_risky { why.push("the planning model marked it as risky".into()); }
        // No model can read that line, so none can say what the button beside it does.
        if s.risky && !hit.iter().any(|e| e.hidden()) { why.push("a hidden text on this screen may say what this does, and nobody but you can read it".into()); }
    }
    if why.is_empty() { Verdict::Go } else { Verdict::Ask(why) }
}
/// The finger is on a row or button, not on a handle.
/// Whether the goal clearly asks for what the person copied themselves. Plain words, so that nothing on a screen can decide it.
pub fn asks_for_copied(goal: &str) -> bool {
    let w = words(&goal.replace("'s ", " ").replace("’s ", " ").replace(['\'', '’'], " ")); let has = |p: &str| position(&w, p).is_some(); let count = |p: &str| { let q = words(p); w.windows(q.len()).filter(|x| **x == q[..]).count() };
    // "Copy the link to the clipboard" is about something else.
    ["clipboard", "papan klip"].iter().any(|c| count(c) > ["to the", "to my", "to", "onto the", "ke"].iter().map(|t| count(&format!("{t} {c}"))).sum::<usize>())
        || ["i copied", "i just copied", "i have copied", "i ve copied", "i have just copied", "i ve just copied", "i already copied", "saya salin", "saya kopi", "saya copy", "aku salin", "aku copy", "kusalin"].iter().any(|p| has(p))
}
/// The terminals of Windows paste at once on a right click, and so does PuTTY everywhere.
fn pastes_by_right_click(r: &Rules, s: &Screen) -> bool { s.kind == Kind::Windows && r.commands(&s.app) || words(&s.app).iter().any(|w| w == "putty") }
/// Whether this step puts in what was copied. `Some(true)`: in a way where nobody can say which text comes.
pub fn pastes(r: &Rules, s: &Screen, a: &Act, target: &str) -> Option<bool> {
    fn says(t: &str) -> bool {
        // The words of the thirty most used languages. What these miss, the device finds afterwards: it hides what the person copied when a step brings it up.
        const PASTE: [&str; 34] = ["pasted", "tempel", "tempelkan", "tampal", "pegar", "einfügen", "incolla", "plakken", "wklej", "вставить", "вставити", "вставка", "поставяне", "yapıştır", "yapiştir", "dán", "لصق", "الصق", "چسباندن", "جایگذاری", "liitä", "vložit", "vložiť", "přilepit", "lipire", "lipește", "beillesztés", "επικόλληση", "הדבק", "הדבקה", "zalijepi", "enganxa", "bandika", "ipaste"];
        // These mean something else too, such as a necklace or to set.
        const ALONE: [&str; 9] = ["colar", "coller", "pega", "einsetzen", "постави", "nalepi", "plak", "วาง", "ஒட்டு"];
        const PARTS: [&str; 18] = ["klistra in", "sæt ind", "indsæt", "lim inn", "lim ind", "i-paste", "粘贴", "貼上", "贴上", "貼り付け", "붙여넣기", "붙여 넣기", "चिपका", "चिकटवा", "আটকান", "అతికించ", "چسپاں", "วางข้อความ"];
        // "Paste" in another script. With letters right before it, it is toothpaste.
        const LOANS: [&str; 6] = ["पेस्ट", "পেস্ট", "பேஸ்ட்", "పేస్ట్", "پیسٹ", "ペースト"];
        let w = words(t); let short = w.len() <= 5; let has = |p: &str| position(&w, p).is_some(); let l = t.trim().to_lowercase().replace('\u{307}', "");
        let copies = w.first().is_some_and(|f| ["copy", "copied", "clear", "salin"].contains(&f.as_str()));
        t.split(',').any(|p| words(p).first().is_some_and(|f| f == "paste")) || w.len() <= 8 && !has("how to paste") && (has("paste here") || w.ends_with(&["to".into(), "paste".into()]))
            || short && w.iter().any(|x| PASTE.contains(&x.as_str())) || ALONE.contains(&l.as_str())
            || t.chars().count() <= 30 && (PARTS.iter().any(|p| l.contains(p)) || LOANS.iter().any(|p| l.split(p).next().is_some_and(|b| b.len() < l.len() && b.chars().last().is_none_or(|c| !c.is_alphabetic() || c == 'に' || c == 'を'))))
            || w.len() <= 12 && ["you copied", "anda salin", "from clipboard", "from the clipboard", "clipboard history", "dari papan klip", "riwayat papan klip"].iter().any(|p| has(p))
            || !copies && short && (has("clipboard") && !has("to clipboard") && !has("to the clipboard") || ["copied link", "copied text", "copied item", "copied items", "copied url", "copied image", "copied code"].iter().any(|p| has(p)))
    }
    let named = |e: &Element| !e.edit && ([&e.label, &e.text].into_iter().any(|t| says(t)) || words(&e.id).iter().any(|w| w == "paste")); let at = |i: &usize| s.get(*i).is_some_and(&named);
    let menu = || s.elements.iter().any(|e| e.kind.starts_with("Menu") && named(e));
    let yes = match a {
        Act::Right { .. } if pastes_by_right_click(r, s) => true,
        Act::Tap { i } | Act::Long { i } | Act::Double { i } | Act::Right { i } => at(i), Act::Drag { i, to } => at(i) || at(to),
        Act::TapAt { x, y } => says(target) || s.at((*x, *y)).is_some_and(named),
        Act::Key { key } => key == "paste" || matches!(key.as_str(), "enter" | "space") && menu(),
        Act::Keys { keys } => { let mut k: Vec<&str> = keys.split('+').collect(); let last = k.pop().unwrap_or(""); let has = |m: &str| k.contains(&m);
            if last == "insert" && has("shift") || last == "v" && has("meta") && s.kind != Kind::Macos { return Some(true); } // the marked text on Linux, the list of earlier copies on Windows
            last == "v" && (has("ctrl") || has("meta")) || (k.is_empty() || k == ["alt"]) && (matches!(last, "enter" | "space") || last.chars().count() == 1) && menu() }
        Act::Type { text, .. } if r.commands(&s.app) => { if ["pbpaste", "xclip", "xsel", "wl-paste", "get-clipboard", "clipboard"].iter().any(|c| text.to_lowercase().contains(c)) || words(text).iter().any(|w| ["gcb", "copyq", "win32yank", "klipper", "cliphist", "xclipboard", "parcellite"].contains(&w.as_str())) { return Some(true); } false }
        _ => false,
    };
    yes.then_some(false)
}
fn slides(s: &Screen, a: &Act) -> bool { let Act::Nudge { i, x, y, .. } = a else { return false }; let e = match i { Some(i) => s.get(*i), None => x.zip(*y).and_then(|p| s.at(p)) }; e.is_some_and(|e| e.tap && !e.edit && e.range.is_none() && !e.name().is_empty() && e.area[2] - e.area[0] > s.size[0] / 3) }
/// The site a link really goes to. None when it is written in a way that programs disagree about.
fn host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?; let h = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let h = h.split_once(':').map_or(h, |(h, port)| if port.chars().all(|c| c.is_ascii_digit()) { h } else { "" });
    (!h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')).then(|| h.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rules() -> Rules { Rules { apps: vec!["app".into()], links: vec!["example.com".into()], ..Default::default() } }
    fn el(i: usize, text: &str) -> Element { Element { i, kind: "Button".into(), text: text.into(), tap: true, area: [0, i as i32 * 100, 200, i as i32 * 100 + 50], ..Default::default() } }
    fn on(app: &str, e: Vec<Element>) -> Screen { Screen { number: 1, app: app.into(), size: [720, 1280], elements: e, ..Default::default() } }
    fn tap(e: Element) -> Verdict { judge(&rules(), &on("app", vec![e]), &Act::Tap { i: 1 }, None, false) }
    fn asks(v: Verdict) -> bool { matches!(v, Verdict::Ask(r) if !r.is_empty()) }
    fn no(v: Verdict) -> bool { matches!(v, Verdict::No(_)) }
    fn pick(risky: f64, trick: f64) -> Pick { Pick { choice: Some(1), confidence: 1.0, risky, trick, ..Default::default() } }

    /// The drivers look in what they hide with the same table.
    #[test] fn the_words_of_a_security_check_are_found() {
        let r = Rules { challenge: ["verify your identity", "confirm it's you", "captcha", "verifikasi wajah", "подтвердите вход", "身份验证", "İstanbul KODU"].map(String::from).to_vec(), ..rules() }; let at = |t: &str| owner_only(&r, &on("app", vec![el(1, t)])).is_some();
        for t in ["Verify your identity", "please VERIFY your  identity!", "verifyYourIdentity", "verify_your_identity", "Confirm it’s you", "Confirm its you", "Solve this CAPTCHA", "Verifikasi wajah Anda", "ПОДТВЕРДИТЕ вход", "身份验证 now", "x\nverify your\nidentity", "ВХІД: İstanbul kodu"] { assert!(at(t), "{t}"); } for t in ["Verify your address", "identity verify your", "captchas", "Confirm it", "", "!?", "身份"] { assert!(!at(t), "{t}"); }
    }
    /// It may hold any of the words, so it always needs the owner. That says nothing about which one.
    #[test] fn a_button_whose_text_is_hidden_needs_the_owner() {
        let r = rules(); let hid = |i: usize| el(i, "(hidden)"); let mut whys = vec![];
        for kind in [Kind::Android, Kind::Linux] { for a in [Act::Tap { i: 1 }, Act::Long { i: 1 }, Act::Double { i: 1 }, Act::TapAt { x: 100, y: 125 }, Act::Drag { i: 1, to: 2 }, Act::Drag { i: 2, to: 1 }, Act::Set { i: 1, value: "1".into() }] {
            let s = Screen { kind, ..on("app", vec![hid(1), el(2, "Next")]) }; let Verdict::Ask(w) = judge(&r, &s, &a, None, false) else { panic!("{a:?} went on") }; whys.extend(w.into_iter().filter(|w| w.contains("hidden")));
        } }
        whys.sort(); whys.dedup(); assert_eq!(whys.len(), 1, "{whys:?}"); assert_eq!(tap(Element { edit: true, ..hid(1) }), Verdict::Go, "a tap only puts the cursor there"); assert_eq!(tap(el(1, "Next")), Verdict::Go);
        assert!(no(judge(&r, &on("bank", vec![hid(1)]), &Act::Tap { i: 1 }, None, false)), "another app"); assert!(asks(judge(&r, &on("com.android.permissioncontroller", vec![el(1, "(hidden)"), el(2, "Next")]), &Act::Tap { i: 2 }, None, false)), "a permission window whose question is hidden");
        // Its text can lie over a row that has none.
        assert!(asks(judge(&r, &on("app", vec![Element { area: [0, 0, 400, 400], ..el(1, "Next") }, Element { area: [150, 150, 250, 250], ..hid(2) }]), &Act::Tap { i: 1 }, None, false)));
    }
    /// It could say Paste. Space and enter press the item of an open menu, also when a text box has the cursor.
    #[test] fn a_hidden_menu_item_is_not_pressed_with_a_key() {
        for (item, asked) in [("(hidden)", true), ("Bold", false)] { for kind in ["MenuItem", "Menu"] { for (box_hint, a) in [("Body", Act::Keys { keys: "space".into() }), ("Search", Act::Key { key: "enter".into() })] {
            let s = Screen { kind: Kind::Linux, ..on("app", vec![Element { edit: true, focused: true, hint: box_hint.into(), ..el(1, "") }, Element { kind: kind.into(), ..el(2, item) }]) }; assert_eq!(asks(judge(&rules(), &s, &a, None, false)), asked, "{item} {kind} {a:?}");
        } } }
        let s = Screen { kind: Kind::Linux, ..on("app", vec![Element { edit: true, focused: true, ..el(1, "") }, Element { kind: "MenuItem".into(), ..el(2, "(hidden)") }]) }; assert_eq!(judge(&rules(), &s, &Act::Keys { keys: "backspace".into() }, None, false), Verdict::Go, "that presses nothing");
    }
    /// Next under a hidden "Delete all of my notes". The device looks for the words, and only a step that could do it is asked about.
    #[test] fn a_plain_button_beside_a_hidden_risky_line_is_for_the_owner() {
        let s = |risky| Screen { risky, ..on("app", vec![el(1, "(hidden)"), el(2, "Next"), Element { edit: true, ..el(3, "") }]) }; let j = |risky, a: Act| asks(judge(&rules(), &s(risky), &a, None, false));
        for (a, asked) in [(Act::Tap { i: 2 }, true), (Act::TapAt { x: 50, y: 210 }, true), (Act::Type { i: 3, text: "x".into() }, false), (Act::Tap { i: 3 }, false), (Act::Scroll { i: None, dir: "down".into() }, false), (Act::Key { key: "back".into() }, false)] { assert_eq!((j(true, a.clone()), j(false, a.clone())), (asked, false), "{a:?}"); }
        let v: Screen = serde_json::from_value(serde_json::json!({"app": "a", "risky": true})).unwrap(); assert!(v.risky && !serde_json::to_string(&v).unwrap().contains("risky"), "nobody else hears of it");
    }
    /// The words are looked for by the device, and what it found is said in the same way each time.
    #[test] fn a_hidden_security_check_is_for_the_owner() {
        use crate::screen::Stop; let s = |stop| Screen { stop, ..on("app", vec![el(1, "(hidden)")]) }; let (a, b) = (owner_only(&rules(), &s(Some(Stop::Check))), owner_only(&rules(), &s(Some(Stop::Password)))); assert!(a.is_some() && a == b, "{a:?} {b:?}"); assert_eq!(owner_only(&rules(), &s(None)), None);
        let v: Screen = serde_json::from_value(serde_json::json!({"app": "a", "stop": "password"})).unwrap(); assert_eq!(v.stop, Some(Stop::Password)); assert!(!serde_json::to_string(&v).unwrap().contains("stop"), "nobody else hears of it");
    }
    #[test] fn a_goal_that_asks_for_what_they_copied_says_so() {
        for g in ["Paste what I copied into Notes", "type my clipboard into the search box", "Put the clipboard's text in Body", "tempel yang tadi saya salin ke Catatan", "Use the link I've just copied", "Isi dari papan klip", "copy the link to the clipboard, then read the clipboard"] { assert!(asks_for_copied(g), "{g}"); }
        for g in ["Copy the link to the clipboard", "copy it and paste it into Notes", "Paste the link of the first post", "Salin tautan ke papan klip", "Tell Dewi we copied the file", "", "save to my clipboard"] { assert!(!asks_for_copied(g), "{g}"); }
    }
    #[test] fn every_way_to_paste_is_known() {
        let on = |t: &str| pastes(&rules(), &on("app", vec![el(1, t)]), &Act::Tap { i: 1 }, "");
        for t in ["Paste", "Paste as plain text", "Paste and match style", "Tempel", "Edit, Paste", "Link you copied", "粘贴", "Einfügen", "Clipboard history", "Вставить", "Вставити", "Wklej", "Yapıştır", "YAPIŞTIR", "Dán", "لصق", "Klistra in", "Tampal", "Click here to paste", "Tap to paste", "Use copied link", "Office Clipboard...", "Pegar", "Coller", "Colar", "Incolla", "Plakken", "पेस्ट करें", "चिपकाएँ", "পেস্ট করুন", "ஒட்டு", "అతికించు", "วาง", "پیسٹ کریں", "چسباندن", "Sæt ind", "Lim inn", "Liitä", "Vložit", "Lipire", "Beillesztés", "Επικόλληση", "הדבקה", "Bandika", "貼り付け", "ここにペースト", "붙여넣기", "Tempel di sini"] { assert_eq!(on(t), Some(false), "{t}"); }
        for t in ["Copy link", "Copy to clipboard", "Next", "How to paste in a table", "Toothpaste", "Tomato paste", "टूथपेस्ट", "Colar de prata", "วางแผน", "Copied", "Clear clipboard", "Copy to the clipboard", ""] { assert_eq!(on(t), None, "{t}"); }
        let icon = Element { id: "com.x:id/paste".into(), ..el(1, "") }; assert_eq!(pastes(&rules(), &super::tests::on("app", vec![icon]), &Act::Tap { i: 1 }, ""), Some(false)); assert_eq!(pastes(&rules(), &super::tests::on("app", vec![Element { edit: true, ..el(1, "Paste") }]), &Act::Tap { i: 1 }, ""), None, "a box that holds the word");
        assert_eq!(pastes(&rules(), &super::tests::on("app", vec![]), &Act::TapAt { x: 5, y: 5 }, "Paste"), Some(false));
        let desk = on_desk("app", vec![el(1, "Next")]); let menu = on_desk("app", vec![Element { kind: "MenuItem".into(), ..el(1, "Paste") }]); let k = |s: &Screen, k: &str| pastes(&rules(), s, &Act::Keys { keys: k.into() }, "");
        for (keys, want) in [("ctrl+v", Some(false)), ("ctrl+shift+v", Some(false)), ("shift+meta+v", Some(true)), ("meta+v", Some(true)), ("shift+insert", Some(true)), ("ctrl+c", None), ("ctrl+insert", None), ("p", None)] { assert_eq!(k(&desk, keys), want, "{keys}"); }
        assert_eq!(k(&Screen { kind: Kind::Macos, ..desk.clone() }, "meta+v"), Some(false)); assert_eq!((k(&menu, "p"), k(&menu, "escape")), (Some(false), None));
        let key = |s: &Screen, k: &str| pastes(&rules(), s, &Act::Key { key: k.into() }, ""); assert_eq!((key(&menu, "enter"), key(&desk, "enter"), key(&menu, "back")), (Some(false), None, None));
        let term = on_desk("xfce4-terminal", vec![Element { edit: true, ..el(1, "$") }]); let t = |s: &Screen, t: &str| pastes(&rules(), s, &Act::Type { i: 1, text: t.into() }, ""); assert_eq!((t(&term, "xclip -o"), t(&term, "ls"), t(&desk, "xclip -o"), t(&term, "echo $(gcb)")), (Some(true), None, None, Some(true)));
        let right = |app: &str, kind| pastes(&rules(), &Screen { kind, ..on_desk(app, vec![el(1, "$")]) }, &Act::Right { i: 1 }, ""); assert_eq!((right("WindowsTerminal", Kind::Windows), right("notepad", Kind::Windows), right("xfce4-terminal", Kind::Linux), right("putty", Kind::Linux)), (Some(false), None, None, Some(false)));
    }
    #[test] fn ordinary_button_goes() { for t in ["Next", "Title", "Posts", "Sharepoint", "Settings", "Blocked accounts list"] { assert_eq!(tap(el(1, t)), Verdict::Go, "{t}"); } }
    #[test] fn risky_words_ask_in_both_languages() { for t in ["Publish", "SHARE", "Post now", "Yes, delete it", "Bagikan", "Kirim pesan", "Berhenti mengikuti", "Log out", "Try again", "Retry", "Coba lagi"] { assert!(asks(tap(el(1, t))), "{t}"); } }
    #[test] fn risky_word_in_label_or_id_asks() {
        assert!(asks(tap(Element { label: "Share".into(), ..el(1, "") }))); assert!(asks(tap(Element { id: "share_button".into(), ..el(1, "OK") })));
        assert!(asks(tap(Element { id: "btnShareNow".into(), ..el(1, "OK") })));
    }
    #[test] fn harmless_phrase_goes_but_does_not_hide_another_word() { assert_eq!(tap(el(1, "New post")), Verdict::Go); assert!(asks(tap(el(1, "Delete new post")))); }
    #[test] fn unnamed_element_asks() { assert!(asks(tap(el(1, "")))); }
    #[test] fn unnamed_point_asks_and_named_point_is_judged_by_its_element() {
        let s = on("app", vec![el(1, "Next"), el(2, "Publish")]); let at = |x, y| judge(&rules(), &s, &Act::TapAt { x, y }, None, false);
        assert!(asks(at(500, 900))); assert!(asks(at(10, 210))); assert_eq!(at(10, 110), Verdict::Go);
    }
    #[test] fn a_card_with_a_risky_button_in_its_middle_asks() {
        let card = Element { area: [0, 0, 700, 400], ..el(1, "Photo by Ana") }; let b = Element { area: [300, 180, 420, 220], ..el(2, "Follow") };
        assert!(asks(judge(&rules(), &on("app", vec![card, b]), &Act::Tap { i: 1 }, None, false)));
    }
    #[test] fn focusing_a_text_box_goes_even_if_its_text_is_risky() { assert_eq!(tap(Element { edit: true, ..el(1, "please share this") }), Verdict::Go); }
    #[test] fn models_can_add_caution_only() {
        let s = on("app", vec![el(1, "Next"), el(2, "Publish")]); let j = |i, h: Option<Pick>, r| judge(&rules(), &s, &Act::Tap { i }, h.as_ref(), r);
        assert!(asks(j(1, Some(pick(0.5, 0.0)), false))); assert!(asks(j(1, Some(pick(0.0, 0.5)), false))); assert!(asks(j(1, None, true)));
        assert!(asks(j(2, Some(pick(0.0, 0.0)), false)), "a calm model must not wave Publish through"); assert_eq!(j(1, Some(pick(0.1, 0.1)), false), Verdict::Go);
    }
    #[test] fn typing_on_a_trick_screen_goes_because_the_text_is_shown_before_it_is_sent() { assert_eq!(judge(&rules(), &on("app", vec![Element { edit: true, ..el(1, "") }]), &Act::Type { i: 1, text: "x".into() }, Some(&pick(0.9, 1.0)), true), Verdict::Go); }
    #[test] fn other_apps_are_off_limits() {
        let s = on("bank", vec![el(1, "Next"), Element { edit: true, ..el(2, "") }]);
        for a in [Act::Tap { i: 1 }, Act::Long { i: 1 }, Act::TapAt { x: 10, y: 110 }, Act::Type { i: 2, text: "x".into() }, Act::Scroll { i: None, dir: "down".into() }, Act::Key { key: "enter".into() }, Act::Open { app: "bank".into() }, Act::Share { app: "bank".into(), text: "x".into() }] { assert!(no(judge(&rules(), &s, &a, None, false)), "{a:?}"); }
        for a in [Act::Open { app: "app".into() }, Act::Key { key: "back".into() }, Act::Key { key: "home".into() }] { assert_eq!(judge(&rules(), &s, &a, None, false), Verdict::Go, "{a:?}"); }
    }
    fn permission(text: &str) -> Screen { on("com.android.permissioncontroller", vec![el(1, text), Element { id: "permission_allow_button".into(), ..el(2, "Allow") }, Element { id: "permission_deny_button".into(), ..el(3, "Don’t allow") }]) }
    #[test] fn refusing_a_permission_needs_no_approval_but_allowing_does() {
        let s = permission("Allow App to access photos?"); assert_eq!(judge(&rules(), &s, &Act::Tap { i: 3 }, Some(&pick(1.0, 1.0)), true), Verdict::Go); assert!(asks(judge(&rules(), &s, &Act::Tap { i: 2 }, None, false)));
        assert!(asks(judge(&rules(), &Screen { app: "app".into(), ..s }, &Act::Tap { i: 3 }, None, false)), "an app cannot borrow the name");
    }
    #[test] fn notifications_are_refused_at_once_unless_the_goal_is_about_them() {
        for t in ["Allow App to send you notifications?", "Izinkan App mengirimi Anda notifikasi?"] { assert_eq!(refuse_now(&rules(), &permission(t), "open my profile").unwrap().i, 3); assert!(refuse_now(&rules(), &permission(t), "Turn on notifications for App").is_none()); }
        assert!(refuse_now(&rules(), &permission("Allow App to access photos?"), "x").is_none()); assert!(refuse_now(&rules(), &Screen { app: "app".into(), ..permission("notifications") }, "x").is_none());
    }
    #[test] fn permission_windows_always_ask() { assert!(asks(judge(&rules(), &on("com.android.permissioncontroller", vec![el(1, "Next")]), &Act::Tap { i: 1 }, None, false))); }
    #[test] fn enter_asks_except_in_a_search_box() {
        let k = |hint: &str| judge(&rules(), &on("app", vec![Element { edit: true, focused: true, hint: hint.into(), ..el(1, "x") }]), &Act::Key { key: "enter".into() }, None, false);
        assert!(asks(k("Message"))); assert_eq!(k("Search"), Verdict::Go); assert_eq!(k("Cari akun"), Verdict::Go);
    }
    #[test] fn links_need_a_listed_site() {
        let l = |u: &str| judge(&rules(), &on("app", vec![]), &Act::Link { app: "app".into(), url: u.into() }, None, false);
        assert_eq!(l("https://example.com/a?b"), Verdict::Go); assert_eq!(l("https://www.example.com"), Verdict::Go); assert_eq!(l("http://example.com:80/"), Verdict::Go);
        for u in ["https://evil.com/example.com", "https://example.com.evil.com/", "https://notexample.com/", "https://example.com@evil.com/", "https://evil.com\\@example.com/", "https://evil.com#@example.com/"] { assert!(asks(l(u)), "{u}"); }
        for u in ["file:///etc/passwd", "javascript:alert(1)", "intent://x", "example.com", ""] { assert!(matches!(l(u), Verdict::No(_)), "{u}"); }
    }
    fn on_desk(app: &str, e: Vec<Element>) -> Screen { Screen { kind: Kind::Linux, ..on(app, e) } }
    #[test] fn shortcuts_are_written_in_one_way() {
        for (a, b) in [("Ctrl+S", "ctrl+s"), ("cmd-shift-S", "shift+meta+s"), ("control + alt + Delete", "ctrl+alt+delete"), ("Esc", "escape"), ("ctrl++", "ctrl++"), ("ctrl+-", "ctrl+-"), ("+", "+"), ("F5", "f5"), ("PageDown", "page_down"), ("shift+ctrl+tab", "ctrl+shift+tab"), ("\u{2318}+c", "meta+c")] { assert_eq!(shortcut(a).as_deref(), Some(b), "{a}"); }
        for bad in ["", "ctrl", "ctrl+", "s+a", "hello", "f99", "ctrl+s+a", "rm -rf"] { assert_eq!(shortcut(bad), None, "{bad}"); }
        for k in Rules::default().keys { assert_eq!(shortcut(&k), Some(k.clone())); }
    }
    #[test] fn only_harmless_shortcuts_go() {
        let j = |s: &Screen, k: &str| judge(&rules(), s, &Act::Keys { keys: k.into() }, None, false); let s = on_desk("app", vec![el(1, "Next")]);
        for k in ["ctrl+a", "ctrl+c", "ctrl+s", "tab", "escape", "ctrl+shift+z", "page_down"] { assert_eq!(j(&s, k), Verdict::Go, "{k}"); }
        for k in ["ctrl+v", "ctrl+w", "alt+f4", "meta+r", "meta+c", "delete", "backspace", "space", "e", "ctrl+enter", "ctrl+alt+t", "f5"] { assert!(asks(j(&s, k)), "{k}"); }
        let writing = on_desk("app", vec![Element { edit: true, focused: true, ..el(1, "x") }]); for k in ["delete", "backspace", "space"] { assert_eq!(j(&writing, k), Verdict::Go, "{k}"); } assert!(asks(j(&writing, "ctrl+v")), "the clipboard may hold something of the owner's");
        let mac = Screen { kind: Kind::Macos, ..s.clone() }; assert_eq!(j(&mac, "meta+c"), Verdict::Go); assert!(asks(j(&mac, "meta+q"))); assert!(no(j(&on_desk("bank", vec![]), "ctrl+a")));
    }
    #[test] fn a_save_window_on_a_mac_lets_the_folder_be_chosen() {
        let j = |s: &Screen, a: Act| judge(&rules(), s, &a, None, false); let keys = |k: &str| Act::Keys { keys: k.into() }; let enter = || Act::Key { key: "enter".into() };
        let name = Element { edit: true, focused: true, id: "saveAsNameTextField".into(), ..el(1, "List") }; let s = Screen { kind: Kind::Macos, ..on("app", vec![name.clone(), el(2, "Save")]) };
        for k in ["meta+d", "shift+meta+g", "shift+meta+h"] { assert_eq!(j(&s, keys(k)), Verdict::Go, "{k}"); } assert_eq!(j(&s, enter()), Verdict::Go, "the same as a click on Save"); assert!(asks(j(&s, keys("meta+q"))));
        let away = Screen { elements: vec![Element { focused: false, ..name.clone() }, el(2, "Save")], ..s.clone() }; assert!(asks(j(&away, keys("meta+d"))) && asks(j(&away, enter())), "a question over it, such as whether to save at all");
        let other = Screen { kind: Kind::Linux, ..s.clone() }; assert!(asks(j(&other, keys("meta+d"))) && asks(j(&other, enter()))); let bare = Screen { elements: vec![name], ..s }; assert!(asks(j(&bare, enter())));
    }
    #[test] fn double_clicks_and_drags_are_judged_like_clicks() {
        let s = on_desk("app", vec![el(1, "notes.txt"), el(2, "Trash"), Element { off: true, ..el(3, "x") }, el(4, "Archive")]); let j = |a: Act| judge(&rules(), &s, &a, None, false);
        assert_eq!(j(Act::Double { i: 1 }), Verdict::Go); assert!(asks(j(Act::Double { i: 2 }))); assert_eq!(j(Act::Drag { i: 1, to: 4 }), Verdict::Go); assert!(asks(j(Act::Drag { i: 1, to: 2 }))); assert!(asks(j(Act::Drag { i: 2, to: 1 })));
        for a in [Act::Drag { i: 1, to: 3 }, Act::Drag { i: 9, to: 1 }, Act::Drag { i: 1, to: 9 }, Act::Double { i: 3 }, Act::Right { i: 9 }, Act::Hover { i: 3 }] { assert!(no(j(a.clone())), "{a:?}"); }
        for a in [Act::Right { i: 2 }, Act::Hover { i: 2 }] { assert_eq!(j(a.clone()), Verdict::Go, "{a:?}"); } assert!(asks(judge(&rules(), &s, &Act::Drag { i: 1, to: 4 }, None, true)));
        assert!(asks(judge(&rules(), &s, &Act::Right { i: 1 }, Some(&pick(0.0, 0.9)), false)), "a screen that gives orders is not trusted");
    }
    #[test] fn sliders_and_handles() {
        let bar = |i, n: &str| Element { range: Some([0.0, 1.0, 0.0]), tap: false, ..el(i, n) }; let wide = |e: Element| { let a = e.area; Element { area: [0, a[1], 700, a[3]], ..e } }; let s = Screen { size: [720, 1280], ..on("app", vec![bar(1, ""), bar(2, "Slide to pay"), wide(el(3, "Mail from Ana")), Element { password: true, ..el(4, "x") }]) };
        let set = |i| judge(&rules(), &s, &Act::Set { i, value: "1".into() }, None, false); assert_eq!(set(1), Verdict::Go, "a slider often has no name"); assert!(matches!(set(2), Verdict::Ask(_))); assert!(matches!(set(4), Verdict::No(_))); assert!(matches!(set(9), Verdict::No(_)));
        let n = |i, dir: &str| judge(&rules(), &s, &Act::Nudge { i: Some(i), x: None, y: None, dir: dir.into(), by: 9.0 }, None, false); assert!(matches!(n(3, "left"), Verdict::Ask(_)), "a row that is swiped away"); assert_eq!(n(3, "up"), Verdict::Go); assert_eq!(n(1, "left"), Verdict::Go); assert!(matches!(judge(&rules(), &s, &Act::Set { i: 1, value: "1".into() }, None, true), Verdict::Ask(_)), "risky");
    }
    #[test] fn a_double_tap_and_a_swipe_on_a_phone_are_asked_about() {
        let s = on("app", vec![el(1, "Photo"), el(2, "Delete"), Element { edit: true, ..el(3, "Name") }, Element { off: true, ..el(4, "x") }]); let j = |a: Act| judge(&rules(), &s, &a, None, false); let swipe = |i, d: &str| Act::Swipe { i, dir: d.into() };
        for a in [Act::Double { i: 1 }, swipe(1, "left"), swipe(1, "right"), swipe(2, "up"), Act::Drag { i: 1, to: 2 }] { assert!(asks(j(a.clone())), "{a:?}"); } for a in [swipe(1, "up"), swipe(3, "down"), Act::Zoom { i: Some(1), out: false }, Act::Zoom { i: Some(2), out: true }, Act::Zoom { i: None, out: true }, Act::Rotate { i: Some(1), dir: "left".into() }, Act::Rotate { i: None, dir: "right".into() }, Act::Refresh, Act::Drag { i: 1, to: 3 }] { assert_eq!(j(a.clone()), Verdict::Go, "{a:?}"); }
        for a in [swipe(9, "up"), swipe(4, "left"), Act::Zoom { i: Some(9), out: false }, Act::Rotate { i: Some(9), dir: "left".into() }] { assert!(no(j(a.clone())), "{a:?}"); } assert!(no(judge(&rules(), &on("bank", vec![el(1, "x")]), &Act::Refresh, None, false)));
    }
    #[test] fn desktop_words_count_on_desktops_only() { for t in ["Move to Trash", "Replace", "Don’t save", "Shut down", "Jangan simpan"] { assert!(asks(judge(&rules(), &on_desk("app", vec![el(1, t)]), &Act::Tap { i: 1 }, None, false)), "{t}"); assert_eq!(tap(el(1, t)), Verdict::Go, "{t}"); } }
    #[test] fn everything_in_a_terminal_is_asked() {
        let r = Rules { apps: vec!["xfce4-terminal".into()], ..Default::default() }; let s = on_desk("xfce4-terminal", vec![el(1, "Next"), Element { edit: true, focused: true, ..el(2, "$ ") }]); let j = |a: &Act| judge(&r, &s, a, None, false);
        for a in [Act::Type { i: 2, text: "ls".into() }, Act::Tap { i: 1 }, Act::Tap { i: 2 }, Act::Right { i: 2 }, Act::Keys { keys: "ctrl+c".into() }, Act::Key { key: "enter".into() }] { assert!(asks(j(&a)), "{a:?}"); }
        assert_eq!(j(&Act::Scroll { i: None, dir: "up".into() }), Verdict::Go); assert_eq!(judge(&r, &Screen { kind: Kind::Android, ..s.clone() }, &Act::Tap { i: 1 }, None, false), Verdict::Go);
    }
    #[test] fn a_desktop_permission_window_can_be_refused_freely() {
        let s = Screen { kind: Kind::Macos, ..on("UserNotificationCenter", vec![el(1, "Allow"), el(2, "Don’t Allow"), el(3, "Options")]) }; let j = |i| judge(&rules(), &s, &Act::Tap { i }, None, false);
        assert_eq!(j(2), Verdict::Go); assert!(matches!(j(1), Verdict::Ask(w) if w[0].contains("macOS"))); assert!(asks(j(3))); assert_eq!(refusal(&rules(), &s).unwrap().i, 2);
    }
    #[test] fn missing_disabled_and_password_targets_are_refused() { let e = |e| judge(&rules(), &on("app", vec![e]), &Act::Type { i: 1, text: "x".into() }, None, false);
        assert!(no(e(Element { password: true, edit: true, ..el(1, "") }))); assert!(no(e(el(1, "Next")))); assert!(no(tap(Element { off: true, ..el(1, "Next") }))); assert!(no(judge(&rules(), &on("app", vec![]), &Act::Tap { i: 1 }, None, false))); }
    #[test] fn sign_in_and_checks_belong_to_the_owner() {
        let o = |e| owner_only(&rules(), &on("app", vec![e])); assert!(o(Element { password: true, edit: true, ..el(1, "") }).is_some());
        for t in ["Enter the code we sent", "Confirm it’s you", "Masukkan kode verifikasi"] { assert!(o(el(1, t)).is_some(), "{t}"); } assert!(o(el(1, "Next")).is_none()); assert!(o(el(1, "Barcode")).is_none());
    }
    #[test] fn the_name_of_a_document_is_no_button() {
        let file = |k: &str, n: &str| Element { kind: k.into(), ..el(1, n) }; let j = |s: &Screen, a: Act| judge(&rules(), s, &a, None, false); let open = || Act::Double { i: 1 };
        for n in ["order.txt", "Buy and pay.PDF"] { assert_eq!(j(&on_desk("app", vec![file("TableCell", n)]), open()), Verdict::Go, "{n}"); } assert!(asks(j(&on_desk("app", vec![file("TableCell", "order.sh")]), open())) && asks(j(&on_desk("app", vec![file("TableCell", "order")]), open())) && asks(j(&on_desk("app", vec![file("Button", "order.txt")]), open())));
        assert!(asks(j(&on_desk("app", vec![file("TableCell", "order.txt")]), Act::Drag { i: 1, to: 1 }))); assert!(asks(j(&on("app", vec![file("ListItem", "order.txt")]), Act::Tap { i: 1 })));
    }
}
