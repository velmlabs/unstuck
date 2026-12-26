//! The safety rules. Plain code, no model: a model's opinion can add caution here but never remove it.
use crate::{config::Rules, models::Pick, device::Act, screen::{Element, Kind, Screen}};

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
/// A shortcut that only moves, selects, copies, saves or undoes.
fn harmless_keys(r: &Rules, s: &Screen, keys: &str) -> bool {
    let k = if s.kind == Kind::Macos { keys.split('+').map(|k| if k == "meta" { "ctrl" } else { k }).collect::<Vec<_>>().join("+") } else { keys.to_string() };
    let ours = |f: &String| shortcut(f).is_some_and(|f| Some(f) == shortcut(&k));
    // In a save window these only choose the folder: Desktop, home, or one to be typed. Elsewhere the first one can duplicate or delete.
    if naming_a_file(s) && matches!(shortcut(keys).as_deref(), Some("meta+d" | "shift+meta+d" | "shift+meta+h" | "shift+meta+g")) { return true; }
    r.keys.iter().any(ours) || (matches!(keys, "backspace" | "delete" | "space" | "shift+backspace") && s.elements.iter().any(|e| e.edit && e.focused))
}
/// Why only the owner can deal with this screen, if so.
pub fn owner_only(r: &Rules, s: &Screen) -> Option<String> {
    if s.locked { return Some(format!("the {} is locked; unlock it", s.kind.word())); }
    if s.elements.iter().any(|e| e.password) { return Some("this screen asks for a password".into()); }
    s.elements.iter().find_map(|e| [&e.text, &e.label, &e.hint].into_iter().find_map(|t| { let w = words(t); r.challenge.iter().find(|c| position(&w, c).is_some()) }))
        .map(|c| format!("this looks like a sign-in or security check (\"{c}\")"))
}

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
    let target = |i: usize| match s.get(i) { None => Err(format!("there is no element {i}")), Some(e) if e.off => Err("that element is disabled".into()), Some(e) if e.password => Err("the owner types passwords".into()), Some(e) => Ok(e) };
    fn at<'a>(s: &'a Screen, e: &'a Element) -> Vec<&'a Element> { let mut v = vec![e]; v.extend(s.at(e.center()).filter(|x| x.i != e.i)); v }
    let hit: Vec<&Element> = match a {
        Act::Tap { i } | Act::Long { i } | Act::Double { i } => match target(*i) { Err(e) => return Verdict::No(e), Ok(e) => at(s, e) },
        Act::Right { i } | Act::Hover { i } => match target(*i) { Err(e) => return Verdict::No(e), Ok(_) => vec![] }, // shows a menu or a hint, no more
        Act::Drag { i, to } => match (target(*i), target(*to)) { (Err(e), _) | (_, Err(e)) => return Verdict::No(e), (Ok(a), Ok(b)) => { let mut v = at(s, a); v.extend(at(s, b)); v } },
        Act::TapAt { x, y } => match s.at((*x, *y)) { Some(e) => match target(e.i) { Err(e) => return Verdict::No(e), Ok(e) => vec![e] }, None => { why.push("nothing on screen says what is at that point".into()); vec![] } },
        Act::Type { i, .. } => match target(*i) { Err(e) => return Verdict::No(e), Ok(e) if !e.edit => return Verdict::No(format!("element {i} does not take text. If it brings up a text box, tap it first and then type into that box")), Ok(_) => vec![] },
        Act::Keys { keys } => { if !harmless_keys(r, s, keys) { why.push(format!("the shortcut {keys} can change or send something")); } vec![] }
        Act::Key { .. } => { // enter: sends in many apps, searches in a search box
            if !s.elements.iter().any(|e| e.edit && e.focused && search(e)) && !(naming_a_file(s) && s.elements.iter().any(|e| e.text == "Save" && e.tap && !e.off)) { why.push("the enter key can send or submit".into()); } vec![] }
        _ => vec![],
    };
    for e in &hit {
        if e.edit { continue; } // only puts the cursor there
        if e.name().is_empty() { why.push("nothing on screen says what this does".into()); }
        if let Some(w) = [&e.text, &e.label, &e.hint, &e.id].into_iter().find_map(|t| risky_word(r, t, s.kind)) { why.push(format!("\"{}\" contains \"{w}\"", e.name())); }
    }
    if hit.iter().any(|e| !e.edit) || matches!(a, Act::TapAt { .. }) {
        if hint.is_some_and(|h| h.risky >= 0.5) { why.push("the decision model thinks others will see this or it cannot be undone".into()); }
        if planner_says_risky { why.push("the planning model marked it as risky".into()); }
    }
    if why.is_empty() { Verdict::Go } else { Verdict::Ask(why) }
}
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
}
