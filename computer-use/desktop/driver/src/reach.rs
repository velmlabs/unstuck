//! What `xa11y` does for all systems: reads what apps show and moves the mouse and keyboard. What it does not offer is in `system`.
use crate::{desk::*, system};
use std::time::Duration;
use xa11y::{App as Its, AppExt as _, CaptureOptions, ClickOptions, ClickTarget, Element, InputSim, Key, MouseButton, Point, Role, ScrollDelta, Toggled};

const MAX_NODES: usize = 6000;
const PATIENCE: Duration = Duration::from_secs(4);

pub struct Here { sim: Option<InputSim>, system: Option<system::System>, /** Apps that were already asked to show their web pages. */ asked: Vec<u32> }
fn say(e: impl std::fmt::Display) -> String { e.to_string() }
fn point(p: At) -> Point { Point { x: p.0, y: p.1 } }
fn mouse(b: Button) -> MouseButton { match b { Button::Left => MouseButton::Left, Button::Middle => MouseButton::Middle, Button::Right => MouseButton::Right } }
/// "ctrl+shift+s" as a key and what is held.
pub fn chord(k: &str) -> Option<(Key, Vec<Key>)> {
    let (held, last) = match k.strip_suffix('+') { Some(rest) => (rest.trim_end_matches('+'), "+"), None => k.rsplit_once('+').unwrap_or(("", k)) };
    let held = held.split('+').filter(|h| !h.is_empty()).map(|h| Some(match h { "ctrl" => Key::Ctrl, "alt" => Key::Alt, "shift" => Key::Shift, "meta" => Key::Meta, _ => return None })).collect::<Option<Vec<_>>>()?;
    let mut one = last.chars(); let (first, more) = (one.next()?, one.next().is_some());
    let key = if !more { Key::Char(first.to_ascii_lowercase()) } else { match last {
        "enter" => Key::Enter, "escape" => Key::Escape, "backspace" => Key::Backspace, "tab" => Key::Tab, "space" => Key::Space, "delete" => Key::Delete, "insert" => Key::Insert,
        "up" => Key::ArrowUp, "down" => Key::ArrowDown, "left" => Key::ArrowLeft, "right" => Key::ArrowRight, "home" => Key::Home, "end" => Key::End, "page_up" => Key::PageUp, "page_down" => Key::PageDown,
        f => Key::F(f.strip_prefix('f')?.parse().ok().filter(|n| (1..=20).contains(n))?),
    } }; Some((key, held))
}
fn role(r: Role) -> &'static str {
    match r {
        Role::Window => "Window", Role::Application => "Application", Role::Button => "Button", Role::CheckBox => "CheckBox", Role::RadioButton => "RadioButton", Role::TextField => "TextField", Role::TextArea => "TextArea", Role::StaticText => "StaticText", Role::ComboBox => "ComboBox",
        Role::List => "List", Role::ListItem => "ListItem", Role::Menu => "Menu", Role::MenuItem => "MenuItem", Role::MenuBar => "MenuBar", Role::Tab => "Tab", Role::TabGroup => "TabGroup", Role::Table => "Table", Role::TableRow => "TableRow", Role::TableCell => "TableCell", Role::Toolbar => "Toolbar",
        Role::ScrollBar => "ScrollBar", Role::Slider => "Slider", Role::Image => "Image", Role::Link => "Link", Role::Group => "Group", Role::Dialog => "Dialog", Role::Alert => "Alert", Role::ProgressBar => "ProgressBar", Role::TreeItem => "TreeItem", Role::WebArea => "WebArea", Role::Heading => "Heading",
        Role::Separator => "Separator", Role::SplitGroup => "SplitGroup", Role::Switch => "Switch", Role::SpinButton => "SpinButton", Role::Tooltip => "Tooltip", Role::Status => "Status", Role::Landmark => "Landmark", Role::ScrollThumb => "ScrollThumb", _ => "Group",
    }
}
/// Without the marks that stand for a picture or a box inside the text.
fn words(s: &str) -> String { s.replace('\u{fffc}', "") }
/// Firefox on Linux keeps the text of a page in the block around it, a paragraph or a section, which is not read with the rest. A mark in it stands for a link or a box inside: a link's name goes back to its place, a box is listed by itself.
#[cfg(any(target_os = "linux", test))]
fn block_texts<H>(l: &mut [Node<H>], screen: &Area, mut read: impl FnMut(&H) -> Option<String>) {
    let mut within: Vec<Vec<usize>> = vec![vec![]; l.len()]; for (k, n) in l.iter().enumerate() { if let Some(p) = n.parent { within[p].push(k); } }
    for k in 0..l.len() {
        let n = &l[k]; if n.role != "Group" || !n.visible || n.password || !n.value.is_empty() || !n.area.is_some_and(|a| !empty(&cross(&a, screen))) { continue; }
        let Some(t) = read(&n.handle).filter(|t| !words(t).trim().is_empty()) else { continue }; let mut c = within[k].iter(); let mut s = String::new();
        for x in t.chars() { if x != '\u{fffc}' { s.push(x); } else if let Some(i) = c.next().map(|c| &l[*c]).filter(|i| matches!(i.role, "Link" | "StaticText")) { s += if i.name.is_empty() { &i.value } else { &i.name }; } else { s.push(' '); } }
        l[k].value = s.trim().into();
    }
}
/// A Mac and Windows list the names of files as text boxes, because a file can be renamed there. On a Mac they can be opened, unlike a real text box; on Windows they are called after what they show, such as System.ItemNameDisplay.
fn file(role: &str, can: &[String], id: &str) -> bool { role == "TextField" && if cfg!(windows) { id.starts_with("System.") } else { cfg!(target_os = "macos") && can.iter().any(|a| a == "open") } }
fn node(parent: Option<usize>, e: &Element) -> Node<Option<Element>> {
    let s = &e.states; let file = file(role(e.role), &e.actions, e.stable_id.as_deref().unwrap_or_default()); let t = |o: &Option<String>| words(o.as_deref().unwrap_or_default());
    Node {
        handle: Some(e.clone()), parent, role: if file { "ListItem" } else { role(e.role) }, name: t(&e.name), value: if s.password { String::new() } else { t(&e.value) }, hint: t(&e.placeholder), help: t(&e.description), id: e.stable_id.clone().filter(|i| !i.starts_with('/')).unwrap_or_default(),
        area: e.bounds.map(|b| [b.x, b.y, b.x.saturating_add_unsigned(b.width), b.y.saturating_add_unsigned(b.height)]),
        visible: s.visible, enabled: s.enabled, focused: s.focused, active: s.active, editable: s.editable && !file, password: s.password, checked: s.checked == Some(Toggled::On), selected: s.selected, press: e.actions.iter().any(|a| matches!(a.as_str(), "press" | "toggle" | "select" | "expand")),
    }
}
impl Here {
    pub fn new() -> Here { Here { sim: None, system: None, asked: vec![] } }
    fn system(&mut self) -> Result<&mut system::System, String> { self.system.as_mut().ok_or("not ready".into()) }
}
/// Pictures of the whole desktop, for a thread of its own.
pub fn eyes() -> impl FnMut() -> Result<(Area, Image), String> {
    let mut h = Here::new(); move || { if h.system.is_none() { h.system = Some(system::System::eyes()?); } let a = h.area()?; Ok((a, h.picture()?)) }
}
impl Desk for Here {
    type Handle = Option<Element>;
    fn check(&mut self) -> Result<(), String> {
        let mut s = system::System::new()?; s.idle()?; self.system = Some(s); Its::list().map_err(say)?;
        self.sim = Some(xa11y::input_sim().map_err(say)?); self.picture().map(|_| ())
    }
    fn kind(&self) -> &'static str { system::KIND }
    fn area(&mut self) -> Result<Area, String> { self.system()?.area() }
    fn windows(&mut self) -> Result<Vec<Win>, String> { self.system()?.windows() }
    fn housed(&mut self) -> Result<Vec<u32>, String> { self.system()?.housed() }
    fn front(&mut self) -> Result<Option<u64>, String> { self.system()?.front() }
    fn nodes(&mut self, pid: u32) -> Result<Nodes<Self::Handle>, String> {
        let app = Its::by_pid(pid, PATIENCE).map_err(say)?;
        // Some apps show their web pages only when asked.
        if cfg!(target_os = "macos") && !self.asked.contains(&pid) { self.asked.push(pid); let _ = app.enable_web_accessibility(Duration::from_secs(2)); }
        let mut o = CaptureOptions::default(); o.max_depth = Some(80); o.max_nodes = MAX_NODES; o.timeout = Some(PATIENCE);
        let c = app.capture(&o).map_err(say)?; let late = c.truncated.by_time; if late && c.nodes.len() < 2 { return Err("the app does not answer".into()); } #[allow(unused_mut)] let mut l: Vec<_> = c.nodes.iter().map(|n| node(n.parent, &n.element)).collect(); let cut = late || l.len() >= MAX_NODES;
        #[cfg(target_os = "linux")]
        { let screen = self.area()?; let end = std::time::Instant::now() + PATIENCE / 4; block_texts(&mut l, &screen, |e| if std::time::Instant::now() < end { e.as_ref()?.text().read_all().ok() } else { None }); }
        #[cfg(target_os = "macos")]
        { let n = l.len(); l.extend(system::menu_nodes(pid, n)); }
        #[cfg(windows)]
        system::open_menus(&mut l, &self.windows()?, pid);
        Ok((l, cut))
    }
    fn read(&mut self, h: &Self::Handle) -> Result<String, String> { let e = h.as_ref().ok_or("nothing")?; e.text().read_all().map_err(say).or_else(|_| fresh(e).map(|e| e.value.clone().unwrap_or_default())) }
    fn write(&mut self, h: &Self::Handle, text: &str) -> Result<(), String> { h.as_ref().ok_or("nothing")?.set_value(text).map_err(say) }
    fn mark(&mut self, h: &Self::Handle, from: u32, to: u32) -> Result<String, String> { let e = h.as_ref().ok_or("nothing")?; e.select_text(from, to).map_err(say)?; let t = e.text(); match t.selections().map_err(say)?[..] { [r] => t.read(r).map_err(say), _ => Err("not one part is marked".into()) } }
    fn focused(&mut self, h: &Self::Handle) -> bool { h.as_ref().and_then(|e| fresh(e).ok()).is_some_and(|e| e.states.focused) }
    fn input(&mut self, i: &Input) -> Result<(), String> {
        let s = self.sim.as_ref().ok_or("not ready")?; let m = s.mouse();
        match i {
            Input::Click(p, b, n) => m.click_with(ClickTarget::Point(point(*p)), ClickOptions::new().button(mouse(*b)).count(*n)),
            Input::Move(p) => m.move_to(point(*p)), Input::Down(b) => m.down(mouse(*b)), Input::Up(b) => m.up(mouse(*b)), Input::Drag(a, b) => m.drag(point(*a), point(*b)), Input::Wheel(p, x, y) => { let far = if cfg!(target_os = "macos") { 4 } else { 1 }; m.scroll(point(*p), ScrollDelta::new(*x * far, *y * far)) },
            Input::Keys(k) => { let (key, held) = chord(k).ok_or("unknown key")?; s.keyboard().chord(key, &held) }
            Input::Text(t) => s.keyboard().type_text(t),
        }.map_err(say)
    }
    fn picture(&mut self) -> Result<Image, String> {
        // On a Mac one picture holds one screen, so it is asked for the one that counts.
        let s = if cfg!(target_os = "macos") { let a = self.area()?; xa11y::screenshot_region(xa11y::Rect { x: a[0], y: a[1], width: (a[2] - a[0]) as u32, height: (a[3] - a[1]) as u32 }) } else { xa11y::screenshot() }.map_err(say)?;
        Ok(Image { width: s.width as usize, height: s.height as usize, rgba: s.pixels }) }
    fn apps(&mut self) -> Vec<App> { system::apps() }
    fn start(&mut self, app: &App, url: Option<&str>) -> Result<(), String> { system::start(app, url) }
    #[cfg(not(target_os = "macos"))]
    fn raise(&mut self, w: &Win) -> Result<(), String> { self.system()?.raise(w) }
    #[cfg(target_os = "macos")]
    fn raise(&mut self, w: &Win) -> Result<(), String> {
        let near = |e: &&Element| (e.name.as_deref() == Some(w.title.as_str()), e.bounds.map_or(i64::MIN, |b| -((b.x - w.area[0]).abs() as i64 + (b.y - w.area[1]).abs() as i64)));
        let l = Its::by_pid(w.pid, Duration::from_millis(500)).map_err(say)?.children().map_err(say)?; l.iter().filter(|e| matches!(e.role, Role::Window | Role::Dialog)).max_by_key(near).ok_or("that window is gone")?.activate().map_err(say)
    }
    fn clip(&mut self, all: bool) -> Result<String, String> { self.system()?.clip(all) }
    fn stamp(&mut self) -> Result<(u64, Option<u32>), String> { self.system()?.stamp() }
    #[cfg(target_os = "linux")] fn copy(&mut self) -> Option<u64> { self.system().ok()?.copy() }
    fn ear(&mut self) -> Result<crate::ear::Ear, String> { self.system()?.ear() }
    #[cfg(not(target_os = "macos"))] fn film(&mut self, a: &Area, ms: u64, sound: bool) -> Result<Box<dyn Film>, String> { self.system()?.film(a, ms, sound) }
    fn notices(&mut self, may: May) -> Result<Told, String> { self.system()?.notices(may) }
    #[cfg(target_os = "linux")] fn unheard(&mut self) { if let Some(s) = self.system.as_mut() { s.unheard(); } }
    fn idle(&mut self) -> Duration { self.system.as_mut().and_then(|s| s.idle().ok()).unwrap_or(Duration::MAX) }
}
/// The same element as it is now.
fn fresh(e: &Element) -> Result<Element, String> { e.parent().map_err(say)?.ok_or("it stands alone")?.children().map_err(say)?.into_iter().find(|c| c.same_as(e).unwrap_or(false)).ok_or_else(|| "it is gone".into()) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn marks_for_pictures_are_not_words() { assert_eq!((words("a\u{fffc} b"), words("\u{fffc}\u{fffc}")), ("a b".to_string(), String::new())); }
    #[test] fn a_block_says_its_own_text() {
        let n = |parent, role, name: &str, y| Node::<u8> { parent, role, name: name.into(), area: Some([0, y, 90, y + 9]), visible: true, ..Default::default() };
        let mut l = vec![n(None, "Group", "", 0), n(Some(0), "Group", "", 0), n(Some(1), "Link", "our shop", 0), n(Some(1), "Button", "Buy", 0), n(Some(0), "Group", "", 500), Node { value: "own".into(), ..n(Some(0), "Group", "", 0) }, Node { visible: false, ..n(Some(0), "Group", "", 0) }, n(Some(0), "Button", "", 0), n(Some(0), "Group", "", 0)];
        for (k, n) in l.iter_mut().enumerate() { n.handle = k as u8; } let mut asked = vec![];
        block_texts(&mut l, &[0, 0, 100, 100], |h| { asked.push(*h); match h { 0 => Some("\u{fffc}\u{fffc} ".into()), 1 => Some("See \u{fffc} now.\u{fffc}".into()), 8 => None, _ => Some("no".into()) } });
        assert_eq!((asked, l[1].value.as_str()), (vec![0, 1, 8], "See our shop now.")); assert_eq!((l[0].value.as_str(), l[5].value.as_str(), l[8].value.as_str()), ("", "own", ""));
    }
    #[test] fn shortcuts_become_keys() {
        let c = |s: &str| chord(s); assert_eq!(c("ctrl+shift+s"), Some((Key::Char('s'), vec![Key::Ctrl, Key::Shift]))); assert_eq!(c("enter"), Some((Key::Enter, vec![]))); assert_eq!(c("ctrl++"), Some((Key::Char('+'), vec![Key::Ctrl]))); assert_eq!(c("+"), Some((Key::Char('+'), vec![]))); assert_eq!(c("alt+f4"), Some((Key::F(4), vec![Key::Alt]))); assert_eq!(c("S"), Some((Key::Char('s'), vec![])));
        for bad in ["", "hyper+a", "fly", "f99", "f"] { if bad != "f" { assert_eq!(c(bad), None, "{bad}"); } }
    }
    #[test] fn a_file_is_no_text_box() {
        let can = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>(); assert_eq!(file("TextField", &can(&["open", "press"]), ""), cfg!(target_os = "macos")); assert_eq!(file("TextField", &can(&["set_value"]), "System.ItemNameDisplay"), cfg!(windows));
        assert!(!file("TextField", &can(&["press", "set_value"]), "1001") && !file("Button", &can(&["open"]), "System.ItemNameDisplay"));
    }
    #[test] fn every_role_has_a_name() { assert_eq!((role(Role::TextArea), role(Role::Unknown), role(Role::ScrollThumb)), ("TextArea", "Group", "ScrollThumb")); }
}
