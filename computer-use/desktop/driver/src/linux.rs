//! Linux with X11: windows, installed apps, and whether anyone is at the mouse.
use crate::desk::*;
use std::{collections::HashMap, path::{Path, PathBuf}, process::{Command, Stdio}, time::Duration};
use x11rb::{connection::Connection, protocol::{Event, screensaver::ConnectionExt as _, xproto::{Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, MapState, Window, WindowClass}}, rust_connection::RustConnection};

pub const KIND: &str = "linux";
pub struct System { x: RustConnection, root: Window, names: HashMap<&'static str, Atom> }
fn say(e: impl std::fmt::Display) -> String { e.to_string() }

impl System {
    pub fn new() -> Result<System, String> {
        if std::env::var("DISPLAY").is_err() { return Err("there is no X11 desktop here (DISPLAY is not set). With Wayland, choose an Xorg session at the sign-in screen, or use a separate desktop".into()); }
        if std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t == "wayland") { return Err("this desktop runs on Wayland, which does not say where windows are. Choose an Xorg session at the sign-in screen, or use a separate desktop".into()); }
        let (x, n) = x11rb::connect(None).map_err(|e| format!("cannot reach the desktop: {e}"))?; let root = x.setup().roots[n].root; let mut names = HashMap::new();
        for a in ["_NET_ACTIVE_WINDOW", "_NET_WM_PID", "_NET_WM_NAME", "UTF8_STRING", "_NET_WM_WINDOW_TYPE", "_NET_WM_WINDOW_TYPE_DESKTOP", "WM_STATE", "CLIPBOARD", "TARGETS", "PLAN6_CLIP", "INCR", "x-kde-passwordManagerHint"] { names.insert(a, x.intern_atom(false, a.as_bytes()).map_err(say)?.reply().map_err(say)?.atom); }
        Ok(System { x, root, names })
    }
    fn number(&self, w: Window, name: &str) -> Option<u32> { self.x.get_property(false, w, self.names[name], AtomEnum::ANY, 0, 1).ok()?.reply().ok()?.value32()?.next() }
    fn words(&self, w: Window, name: Atom) -> Vec<u8> { self.x.get_property(false, w, name, AtomEnum::ANY, 0, 1024).ok().and_then(|c| c.reply().ok()).map(|r| r.value).unwrap_or_default() }
    /// The app's own window inside the frame that the window manager put around it.
    fn client(&self, w: Window, depth: u8) -> Option<Window> {
        if self.number(w, "WM_STATE").is_some() || self.number(w, "_NET_WM_PID").is_some() { return Some(w); } if depth == 0 { return None; }
        self.x.query_tree(w).ok()?.reply().ok()?.children.into_iter().rev().find_map(|c| self.client(c, depth - 1))
    }
    pub fn area(&mut self) -> Result<Area, String> { let g = self.x.get_geometry(self.root).map_err(say)?.reply().map_err(say)?; Ok([0, 0, g.width as i32, g.height as i32]) }
    pub fn windows(&mut self) -> Result<Vec<Win>, String> {
        let all = self.x.query_tree(self.root).map_err(say)?.reply().map_err(say)?.children; let mut out = vec![];
        let asked: Vec<_> = all.iter().rev().filter_map(|w| Some((*w, self.x.get_window_attributes(*w).ok()?, self.x.get_geometry(*w).ok()?))).collect();
        for (w, a, g) in asked {
            // A window can close at any moment, so a missing answer means it is gone.
            let (Ok(a), Ok(g)) = (a.reply(), g.reply()) else { continue }; if a.map_state != MapState::VIEWABLE || a.class == WindowClass::INPUT_ONLY { continue; }
            let area = [g.x as i32, g.y as i32, g.x as i32 + g.width as i32 + 2 * g.border_width as i32, g.y as i32 + g.height as i32 + 2 * g.border_width as i32]; if area[2] <= 0 || area[3] <= 0 || g.width < 2 || g.height < 2 { continue; }
            let c = self.client(w, 2).unwrap_or(w); let title = self.words(c, self.names["_NET_WM_NAME"]); let title = if title.is_empty() { self.words(c, AtomEnum::WM_NAME.into()) } else { title };
            let class = self.words(c, AtomEnum::WM_CLASS.into()); let class = class.split(|b| *b == 0).nth(1).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default(); let pid = self.number(c, "_NET_WM_PID").unwrap_or(0);
            out.push(Win { id: c as u64, pid, area, title: String::from_utf8_lossy(&title).into_owned(), class: if class.is_empty() { program(pid) } else { class }.to_lowercase() });
        }
        Ok(out)
    }
    pub fn front(&mut self) -> Result<Option<u64>, String> { Ok(self.number(self.root, "_NET_ACTIVE_WINDOW").filter(|w| *w != 0).map(|w| w as u64)) }
    pub fn raise(&mut self, w: &Win) -> Result<(), String> {
        let m = ClientMessageEvent::new(32, w.id as Window, self.names["_NET_ACTIVE_WINDOW"], [2, 0, 0, 0, 0]);
        self.x.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, m).map_err(say)?.check().map_err(say)
    }
    /// X11 keeps no copy: the app that has it is asked for it.
    pub fn clip(&mut self) -> Result<String, String> {
        let w = self.x.generate_id().map_err(say)?; self.x.create_window(0, w, self.root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &Default::default()).map_err(say)?;
        let r = self.ask_clip(w, "TARGETS").and_then(|t| { let t = t.chunks_exact(4).map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]])).collect::<Vec<_>>(); if t.contains(&self.names["x-kde-passwordManagerHint"]) { return Err("secret".into()); } if t.is_empty() { return Ok(vec![]); } self.ask_clip(w, "UTF8_STRING") });
        let _ = self.x.destroy_window(w); let _ = self.x.flush(); r.map(|b| String::from_utf8_lossy(&b).into_owned())
    }
    fn ask_clip(&self, w: Window, what: &str) -> Result<Vec<u8>, String> {
        let to = self.names["PLAN6_CLIP"]; self.x.convert_selection(w, self.names["CLIPBOARD"], self.names[what], to, x11rb::CURRENT_TIME).map_err(say)?; self.x.flush().map_err(say)?; let end = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < end {
            let Some(Event::SelectionNotify(e)) = self.x.poll_for_event().map_err(say)? else { std::thread::sleep(Duration::from_millis(5)); continue }; if e.requestor != w || e.target != self.names[what] { continue; } if e.property == x11rb::NONE { return Ok(vec![]); }
            let p = self.x.get_property(true, w, to, AtomEnum::ANY, 0, 1 << 20).map_err(say)?.reply().map_err(say)?; if p.type_ == self.names["INCR"] || p.bytes_after > 0 { return Err("what was copied is too long".into()); } return Ok(p.value);
        }
        Err("the app that has the copied text did not answer".into())
    }
    /// Counts what a viewer such as VNC sends too, so whoever watches the desktop also comes first.
    pub fn idle(&mut self) -> Result<Duration, String> { Ok(Duration::from_millis(self.x.screensaver_query_info(self.root).map_err(say)?.reply().map_err(say)?.ms_since_user_input as u64)) }
}
fn program(pid: u32) -> String { std::fs::read_link(format!("/proc/{pid}/exe")).ok().and_then(|p| Some(p.file_name()?.to_string_lossy().trim_end_matches(" (deleted)").to_string())).unwrap_or_default() }

fn folders() -> Vec<PathBuf> {
    let home = std::env::var("HOME").unwrap_or_default(); let own = std::env::var("XDG_DATA_HOME").unwrap_or(format!("{home}/.local/share")); let all = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or("/usr/local/share:/usr/share".into());
    std::iter::once(own.clone()).chain(all.split(':').map(String::from)).chain([format!("{own}/flatpak/exports/share"), "/var/lib/flatpak/exports/share".into(), "/var/lib/snapd/desktop".into()]).map(|d| Path::new(&d).join("applications")).collect()
}
pub fn apps() -> Vec<App> { listed(&folders()) }
fn listed(folders: &[PathBuf]) -> Vec<App> {
    let mut l: Vec<App> = vec![]; let mut seen: Vec<String> = vec![];
    for f in folders { let mut files: Vec<_> = std::fs::read_dir(f).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "desktop")).collect(); files.sort();
        for p in files { let id = p.file_stem().unwrap().to_string_lossy().into_owned(); if seen.contains(&id) { continue; } if let Ok(t) = std::fs::read_to_string(&p) { seen.push(id.clone()); l.extend(entry(&id, &t)); } } }
    l
}
/// One .desktop file. The first name is what its windows call themselves, in small letters.
fn entry(id: &str, text: &str) -> Option<App> {
    let main = text.split("\n[").next()?; let get = |k: &str| main.lines().find_map(|l| l.strip_prefix(k)?.trim_start().strip_prefix('=')).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    if get("Type").as_deref() != Some("Application") || ["NoDisplay", "Hidden"].iter().any(|k| get(k).as_deref() == Some("true")) { return None; }
    let start = split(&get("Exec")?); let start = if get("Terminal").as_deref() == Some("true") { return None } else { start }; // it would run inside a terminal
    let mut at = start.iter().peekable(); if at.peek().is_some_and(|p| p.ends_with("env")) { at.next(); while at.peek().is_some_and(|p| p.contains('=')) { at.next(); } } let program = Path::new(at.next()?).file_name()?.to_string_lossy().into_owned();
    let last = id.rsplit('.').next().unwrap_or(id).to_string(); let shared = matches!(program.as_str(), "flatpak" | "snap" | "sh" | "bash" | "python3" | "python" | "gjs" | "java" | "electron" | "xdg-open" | "exo-open" | "gtk-launch");
    let mut names = vec![]; for n in [get("StartupWMClass"), Some(last), (!shared).then_some(program), Some(id.into()), get("Name")].into_iter().flatten() { if !names.iter().any(|m: &String| m.eq_ignore_ascii_case(&n)) { names.push(n); } }
    names[0] = names[0].to_lowercase(); Some(App { names, start })
}
/// The words of an Exec line, without a shell.
fn split(s: &str) -> Vec<String> {
    let (mut out, mut now, mut any, mut quoted) = (vec![], String::new(), false, false); let mut c = s.chars();
    while let Some(x) = c.next() { match x { '"' => { quoted = !quoted; any = true; } '\\' if quoted => { if let Some(n) = c.next() { now.push(n); } } ' ' | '\t' if !quoted => { if any || !now.is_empty() { out.push(std::mem::take(&mut now)); any = false; } } x => now.push(x) } }
    if any || !now.is_empty() { out.push(now); } out
}
/// The command with the places for files and addresses filled in.
fn command(app: &App, url: Option<&str>) -> Vec<String> {
    let mut out = vec![]; let mut used = false;
    for w in &app.start { match w.as_str() { "%u" | "%U" | "%f" | "%F" => if let Some(u) = url { out.push(u.to_string()); used = true; }, "%i" | "%c" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {} w => out.push(w.replace("%%", "%")) } }
    if let (Some(u), false) = (url, used) { out.push(u.into()); } out
}
pub fn start(app: &App, url: Option<&str>) -> Result<(), String> {
    let c = command(app, url); let mut c = Command::new(c.first().ok_or("nothing to start")?).args(&c[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn().map_err(|e| format!("{}: {e}", app.names[0]))?;
    std::thread::spawn(move || c.wait()); Ok(())
}
use std::os::unix::process::CommandExt;

#[cfg(test)]
mod tests {
    use super::*;
    const PAD: &str = "[Desktop Entry]\nName=Mouse Pad\nName[id]=Editor\nExec=mousepad %U\nType=Application\nStartupWMClass=Mousepad\n[Desktop Action new]\nExec=mousepad --new\n";
    #[test] fn a_desktop_file_gives_a_name_and_a_command() {
        let a = entry("org.xfce.mousepad", PAD).unwrap(); assert_eq!(a.names, ["mousepad", "org.xfce.mousepad", "Mouse Pad"]); assert_eq!(command(&a, None), ["mousepad"]); assert_eq!(command(&a, Some("https://x")), ["mousepad", "https://x"]);
        let f = entry("firefox", "[Desktop Entry]\nType=Application\nName=Firefox\nExec=env A=1 /usr/lib/firefox/firefox --name \"a b\" %u").unwrap(); assert_eq!(f.names[0], "firefox"); assert_eq!(command(&f, Some("https://x")), ["env", "A=1", "/usr/lib/firefox/firefox", "--name", "a b", "https://x"]);
        let p = entry("org.x.Paint", "[Desktop Entry]\nType=Application\nName=P\nExec=flatpak run org.x.Paint").unwrap(); assert_eq!(p.names[0], "paint"); assert_eq!(command(&p, Some("u")).last().unwrap(), "u");
        for bad in ["NoDisplay=true", "Hidden=true", "Terminal=true"] { assert!(entry("a", &format!("[Desktop Entry]\nType=Application\nExec=a\n{bad}")).is_none(), "{bad}"); } assert!(entry("a", "[Desktop Entry]\nType=Link").is_none()); assert!(entry("a", "").is_none());
    }
    #[test] fn command_lines_are_split_without_a_shell() { assert_eq!(split(r#"a "b \"c\" $x"  d%%  "" "#), ["a", "b \"c\" $x", "d%%", ""]); assert_eq!(command(&App { names: vec![], start: vec!["d%%".into(), "%i".into()] }, None), ["d%"]); }
    #[test] fn own_entries_come_before_the_system_s() {
        let d = std::env::temp_dir().join(format!("plan6-desk-apps-{}", std::process::id())); let (a, b) = (d.join("a"), d.join("b")); for f in [&a, &b] { std::fs::create_dir_all(f).unwrap(); }
        std::fs::write(a.join("pad.desktop"), PAD.replace("Mouse Pad", "Mine")).unwrap(); std::fs::write(b.join("pad.desktop"), PAD).unwrap(); std::fs::write(b.join("other.desktop"), PAD.replace("ousepad", "other")).unwrap(); std::fs::write(b.join("x.txt"), PAD).unwrap();
        let l = listed(&[a, d.join("none"), b]); assert_eq!(l.len(), 2); assert!(l[0].names.contains(&"Mine".to_string())); let _ = std::fs::remove_dir_all(d); assert!(folders().len() > 3);
    }
    #[test] fn a_program_is_known_by_its_file() { assert!(program(std::process::id()).starts_with("plan6_desktop")); assert_eq!(program(0), ""); }
    #[test] fn starting_something_that_is_not_there_says_so() { assert!(start(&App { names: vec!["x".into()], start: vec!["/nowhere/x".into()] }, None).unwrap_err().contains("x:")); assert!(start(&App::default(), None).is_err()); }
}
