//! macOS: windows, the menu bar, installed apps, and whether anyone is at the mouse.
use crate::desk::*;
use xa11y::AppExt as _; // App::foreground
use core_foundation::{array::{CFArray, CFArrayRef}, base::{CFType, CFTypeRef, TCFType}, dictionary::{CFDictionary, CFDictionaryRef}, boolean::CFBoolean, number::CFNumber, string::{CFString, CFStringRef}};
use std::{ffi::c_void, path::{Path, PathBuf}, process::{Command, Stdio}, time::{Duration, Instant}};

pub const KIND: &str = "macos";
#[repr(C)] #[derive(Clone, Copy, Default)]
struct Rect { x: f64, y: f64, w: f64, h: f64 }
#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn CGWindowListCopyWindowInfo(options: u32, relative: u32) -> CFArrayRef;
    fn CGRectMakeWithDictionaryRepresentation(d: CFDictionaryRef, r: *mut Rect) -> bool;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(display: u32) -> Rect;
    fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64;
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
    fn AXUIElementCopyAttributeValue(e: CFTypeRef, name: CFStringRef, value: *mut CFTypeRef) -> i32;
    fn AXUIElementSetMessagingTimeout(e: CFTypeRef, seconds: f32) -> i32;
    fn AXValueGetValue(v: CFTypeRef, kind: u32, to: *mut c_void) -> bool;
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
}
unsafe extern "C" { fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32; }

pub struct System { /** How far the menus of an app reach, and when that was looked up. */ bar: Option<(u32, Area, Instant)> }
/// A window as the system lists it.
struct Raw { id: u64, pid: u32, layer: i64, alpha: f64, area: Area, title: String, owner: String }

/// The window of this app that is used now. In full screen, its title or tabs are a window of their own above it.
fn main(raw: &[Raw], pid: u32) -> Option<u64> {
    let mut l = raw.iter().filter(|w| w.pid == pid && w.alpha > 0.0 && w.area[3] - w.area[1] > 40 && (0..100).contains(&w.layer)); let first = l.next()?; let a = first.area;
    if a[3] - a[1] > 120 { return Some(first.id); } l.find(|w| (w.area[0], w.area[2]) == (a[0], a[2]) && w.area[1] <= a[3] && w.area[3] > a[3] + 120).or(Some(first)).map(|w| w.id)
}
/// Asks the clipboard, which only speaks Objective-C: how often it was changed, and with `read` what it holds.
fn clipboard(read: bool, all: bool) -> Result<(u64, Result<String, String>), String> {
    #[link(name = "AppKit", kind = "framework")] unsafe extern "C" {}
    #[link(name = "objc")] unsafe extern "C" { fn objc_getClass(name: *const i8) -> *const c_void; fn sel_registerName(name: *const i8) -> *const c_void; fn objc_msgSend(); fn objc_autoreleasePoolPush() -> *mut c_void; fn objc_autoreleasePoolPop(p: *mut c_void); }
    type Ask = unsafe extern "C" fn(*const c_void, *const c_void) -> *const c_void; type With = unsafe extern "C" fn(*const c_void, *const c_void, *const c_void) -> *const c_void;
    unsafe {
        let (ask, with): (Ask, With) = (std::mem::transmute::<unsafe extern "C" fn(), Ask>(objc_msgSend), std::mem::transmute::<unsafe extern "C" fn(), With>(objc_msgSend)); let pool = objc_autoreleasePoolPush(); let sel = |s: &std::ffi::CStr| sel_registerName(s.as_ptr().cast());
        let board = ask(objc_getClass(c"NSPasteboard".as_ptr().cast()), sel(c"generalPasteboard")); if board.is_null() { objc_autoreleasePoolPop(pool); return Err("macOS gave no clipboard".into()); }
        let count = std::mem::transmute::<unsafe extern "C" fn(), unsafe extern "C" fn(*const c_void, *const c_void) -> isize>(objc_msgSend)(board, sel(c"changeCount")) as u64; if !read { objc_autoreleasePoolPop(pool); return Ok((count, Ok(String::new()))); }
        let kinds = ask(board, sel(c"types"));
        let kinds: Vec<String> = if kinds.is_null() { vec![] } else { CFArray::<CFString>::wrap_under_get_rule(kinds as CFArrayRef).iter().map(|k| k.to_string()).collect() };
        let r = if !all && kinds.iter().any(|k| k == "org.nspasteboard.ConcealedType") { Err("secret".into()) } else if !kinds.iter().any(|k| k == "public.utf8-plain-text") { Ok(String::new()) } else {
            let kind = CFString::from_static_string("public.utf8-plain-text"); let t = with(board, sel(c"stringForType:"), kind.as_concrete_TypeRef().cast()); Ok(if t.is_null() { String::new() } else { CFString::wrap_under_get_rule(t as CFStringRef).to_string() }) };
        objc_autoreleasePoolPop(pool); Ok((count, r))
    }
}
impl System {
    pub fn ear(&mut self) -> Result<crate::ear::Ear, String> { Err("the sound of a Mac cannot be heard yet".into()) }
    pub fn notices(&mut self, _: crate::desk::May) -> Result<crate::desk::Told, String> { Err("a Mac does not let other programs read them".into()) }
    pub fn clip(&mut self, all: bool) -> Result<String, String> { clipboard(true, all)?.1 }
    pub fn stamp(&mut self) -> Result<(u64, Option<u32>), String> { Ok((clipboard(false, false)?.0, None)) }
    /// Counts from the start of the Mac on, so that belongs to it.
    pub fn copy(&mut self) -> Option<u64> {
        unsafe extern "C" { fn sysctlbyname(name: *const std::ffi::c_char, old: *mut c_void, len: *mut usize, new: *mut c_void, more: usize) -> i32; } let mut t = [0i64; 2]; let mut n = 16usize;
        let ok = unsafe { sysctlbyname(c"kern.boottime".as_ptr(), t.as_mut_ptr().cast(), &mut n, std::ptr::null_mut(), 0) } == 0; (ok && t[0] > 0).then_some(((t[0] as u64) << 32) ^ self.stamp().ok()?.0)
    }
    pub fn eyes() -> Result<System, String> { Ok(System { bar: None }) }
    pub fn new() -> Result<System, String> {
        let (control, screen) = unsafe { (AXIsProcessTrusted(), CGPreflightScreenCaptureAccess()) }; if control && screen { return Ok(System { bar: None }); }
        // Asking puts the app that started us in the lists of the settings, switched off.
        if !control { let k = CFString::from_static_string("AXTrustedCheckOptionPrompt"); let d = CFDictionary::from_CFType_pairs(&[(k.as_CFType(), CFBoolean::true_value().as_CFType())]); unsafe { AXIsProcessTrustedWithOptions(d.as_concrete_TypeRef()); } }
        if !screen { unsafe { CGRequestScreenCaptureAccess(); } }
        Err(format!("macOS does not allow it yet. In System Settings, Privacy & Security, switch on the app you started plan6 from (such as Terminal) under {}. Then quit that app and start it again", match (control, screen) { (false, false) => "\"Accessibility\" and under \"Screen & System Audio Recording\"", (false, _) => "\"Accessibility\"", _ => "\"Screen & System Audio Recording\"" }))
    }
    /// The screen that the window in front is on, else the main one.
    pub fn area(&mut self) -> Result<Area, String> {
        let at = self.front()?.and_then(|f| raw().into_iter().find(|w| w.id == f)).map(|w| center(&w.area)); let all = displays();
        Ok(at.and_then(|p| all.iter().find(|d| inside(d, p)).copied()).unwrap_or_else(|| whole(unsafe { CGDisplayBounds(CGMainDisplayID()) })))
    }
    pub fn housed(&mut self) -> Result<Vec<u32>, String> { Ok(drawn(16).into_iter().filter(|w| w.layer == 0 && w.area[2] - w.area[0] > 1 && w.area[3] - w.area[1] > 1).map(|w| w.pid).collect()) }
    pub fn windows(&mut self) -> Result<Vec<Win>, String> {
        let raw = raw(); let front = foreground(); let all = displays(); let mut out = vec![];
        // The menu bar is drawn by the system. Its left part belongs to the app in front.
        if let (Some(pid), Some(b)) = (front, raw.iter().find(|w| w.owner == "Window Server" && w.title == "Menubar")) { let name = name(pid); if let Some(r) = self.menus(pid) { out.push(Win { id: b.id, pid, area: [r[0].max(b.area[0]), b.area[1], r[2].min(b.area[2]), b.area[3]], title: String::new(), class: name }); } }
        out.extend(raw.iter().filter(|w| Some(w.pid) == front || seen(w, &all)).filter(|w| w.owner != "Window Server" && w.alpha > 0.0 && w.layer >= 0 && w.area[2] - w.area[0] > 1 && w.area[3] - w.area[1] > 1).map(|w| Win { id: w.id, pid: w.pid, area: w.area, title: w.title.clone(), class: name(w.pid) }));
        Ok(out)
    }
    pub fn front(&mut self) -> Result<Option<u64>, String> { let Some(pid) = foreground() else { return Ok(None) }; Ok(main(&raw(), pid)) }
    pub fn idle(&mut self) -> Result<Duration, String> { let s = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) }; if s.is_finite() && s >= 0.0 { Ok(Duration::from_secs_f64(s.min(1e9))) } else { Err("macOS does not say when the mouse was last used".into()) } }
    fn menus(&mut self, pid: u32) -> Option<Area> {
        if let Some((p, a, t)) = self.bar { if p == pid && t.elapsed() < Duration::from_secs(5) { return Some(a); } }
        let a = own_menus(pid).iter().filter_map(place).filter(|a| !empty(a)).reduce(|a, b| join(&a, &b))?;
        self.bar = Some((pid, a, Instant::now())); Some(a)
    }
}
/// What the system says about something on the screen. None when it does not answer.
fn ask(e: &CFType, name: &'static str) -> Option<CFType> { let mut v: CFTypeRef = std::ptr::null(); let r = unsafe { AXUIElementCopyAttributeValue(e.as_CFTypeRef(), CFString::from_static_string(name).as_concrete_TypeRef(), &mut v) }; if r != 0 || v.is_null() { None } else { Some(unsafe { CFType::wrap_under_create_rule(v) }) } }
fn list(e: &CFType) -> Vec<CFType> { ask(e, "AXChildren").filter(|c| c.instance_of::<CFArray>()).map(|c| unsafe { CFArray::<CFType>::wrap_under_get_rule(c.as_CFTypeRef() as CFArrayRef) }.iter().map(|c| c.clone()).collect()).unwrap_or_default() }
fn told(e: &CFType, name: &'static str) -> String { ask(e, name).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default() }
fn is(e: &CFType, name: &'static str) -> bool { ask(e, name).and_then(|v| v.downcast::<CFBoolean>()).is_some_and(bool::from) }
fn place(e: &CFType) -> Option<Area> { let (mut p, mut s) = ([0f64; 2], [0f64; 2]); let (a, b) = (ask(e, "AXPosition")?, ask(e, "AXSize")?); unsafe { AXValueGetValue(a.as_CFTypeRef(), 1, p.as_mut_ptr().cast()) && AXValueGetValue(b.as_CFTypeRef(), 2, s.as_mut_ptr().cast()) }.then(|| whole(Rect { x: p[0], y: p[1], w: s[0], h: s[1] })) }
/// The menus in the bar that are the app's own. The first one, with the apple, belongs to the system: it can switch the computer off.
fn own_menus(pid: u32) -> Vec<CFType> {
    let app = unsafe { AXUIElementCreateApplication(pid as i32) }; if app.is_null() { return vec![]; } let app = unsafe { CFType::wrap_under_create_rule(app) }; unsafe { AXUIElementSetMessagingTimeout(app.as_CFTypeRef(), 0.5) };
    ask(&app, "AXMenuBar").map(|b| list(&b)).unwrap_or_default().into_iter().skip(1).collect()
}
/// The menu bar and what is open of it, as `driver.rs` lists things. `after` things are listed already, the app itself first.
pub fn menu_nodes<H: Default>(pid: u32, after: usize) -> Vec<Node<H>> {
    fn thing<H: Default>(parent: usize, role: &'static str, e: &CFType) -> Node<H> { Node { parent: Some(parent), role, name: told(e, "AXTitle"), area: place(e), visible: true, enabled: true, ..Default::default() } }
    fn open<H: Default>(e: &CFType, at: usize, after: usize, depth: u8, l: &mut Vec<Node<H>>) {
        if depth == 0 || !is(e, "AXSelected") { return; } let Some(menu) = list(e).into_iter().next() else { return }; l.push(thing(at, "Menu", &menu)); let m = after + l.len() - 1;
        for i in list(&menu) { let n = Node { enabled: is(&i, "AXEnabled"), checked: !told(&i, "AXMenuItemMarkChar").is_empty(), ..thing(m, "MenuItem", &i) }; if n.name.is_empty() { continue; } l.push(n); let k = after + l.len() - 1; open(&i, k, after, depth - 1, l); }
    }
    let menus = own_menus(pid); let mut l: Vec<Node<H>> = vec![]; let Some(a) = menus.iter().filter_map(place).filter(|a| !empty(a)).reduce(|a, b| join(&a, &b)) else { return l };
    l.push(Node { parent: Some(0), role: "MenuBar", area: Some(a), visible: true, enabled: true, ..Default::default() }); for m in menus { l.push(thing(after, "MenuItem", &m)); let k = after + l.len() - 1; open(&m, k, after, 4, &mut l); } l
}
/// Whether a window of another app can be in the way: not the Dock's or others' see-through ones over a whole screen.
fn seen(w: &Raw, displays: &[Area]) -> bool { w.owner != "Dock" && !(w.layer > 0 && displays.iter().any(|d| cross(d, &w.area) == *d)) }
fn whole(r: Rect) -> Area { [r.x.round() as i32, r.y.round() as i32, (r.x + r.w).round() as i32, (r.y + r.h).round() as i32] }
fn displays() -> Vec<Area> { let (mut l, mut n) = ([0u32; 16], 0); unsafe { if CGGetActiveDisplayList(16, l.as_mut_ptr(), &mut n) != 0 { return vec![]; } l[..n as usize].iter().map(|d| whole(CGDisplayBounds(*d))).collect() } }
/// A busy app may not answer. The topmost normal window is of the app in front.
fn foreground() -> Option<u32> { xa11y::App::foreground(Duration::from_millis(300)).ok().and_then(|a| a.pid).or_else(|| topmost(&raw())) }
fn topmost(raw: &[Raw]) -> Option<u32> { raw.iter().find(|w| w.layer == 0 && w.alpha > 0.0 && w.owner != "Window Server").map(|w| w.pid) }
/// All windows on screen, from the top one to the bottom one, without the desktop's icons.
fn raw() -> Vec<Raw> { drawn(1 | 16) }
/// The same with those that are minimized or hidden, when `what` is without the 1.
fn drawn(what: u32) -> Vec<Raw> {
    let l = unsafe { CGWindowListCopyWindowInfo(what, 0) }; if l.is_null() { return vec![]; } let l: CFArray<CFDictionary<CFString, CFType>> = unsafe { CFArray::wrap_under_create_rule(l) };
    l.iter().filter_map(|w| {
        let get = |k: &'static str| w.find(CFString::from_static_string(k)); let number = |k| get(k).and_then(|v| v.downcast::<CFNumber>()); let words = |k| get(k).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default();
        let mut r = Rect::default(); let b = get("kCGWindowBounds")?; if !b.instance_of::<CFDictionary>() || !unsafe { CGRectMakeWithDictionaryRepresentation(b.as_CFTypeRef() as CFDictionaryRef, &mut r) } { return None; }
        Some(Raw { id: number("kCGWindowNumber")?.to_i64()? as u64, pid: number("kCGWindowOwnerPID")?.to_i64()? as u32, layer: number("kCGWindowLayer")?.to_i64()?, alpha: number("kCGWindowAlpha").and_then(|n| n.to_f64()).unwrap_or(1.0), area: whole(r), title: words("kCGWindowName"), owner: words("kCGWindowOwnerName") })
    }).collect()
}
fn name(pid: u32) -> String { let mut b = vec![0u8; 4096]; let n = unsafe { proc_pidpath(pid as i32, b.as_mut_ptr().cast(), 4096) }; if n <= 0 { return String::new(); } bundle(&String::from_utf8_lossy(&b[..n as usize])) }
/// "/Applications/Google Chrome.app/Contents/…" is "Google Chrome", also for its helpers.
fn bundle(path: &str) -> String { let parts = || path.split('/').filter(|p| !p.is_empty()); parts().find_map(|p| p.strip_suffix(".app")).or(parts().next_back()).unwrap_or_default().to_string() }

pub fn apps() -> Vec<App> { let home = std::env::var("HOME").unwrap_or_default(); listed(&["/Applications".into(), format!("{home}/Applications").into(), "/System/Applications".into(), "/System/Library/CoreServices/Finder.app".into()]) }
fn listed(folders: &[PathBuf]) -> Vec<App> {
    fn find(p: &Path, depth: u8, l: &mut Vec<App>) {
        if let Some(n) = p.file_name().and_then(|n| n.to_str()?.strip_suffix(".app")) { if p.join("Contents").is_dir() && !l.iter().any(|a: &App| a.names[0].eq_ignore_ascii_case(n)) { l.push(App { names: vec![n.into()], start: vec!["/usr/bin/open".into(), "-a".into(), p.to_string_lossy().into_owned()] }); } return; }
        if depth > 0 { let mut e: Vec<_> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect(); e.sort(); for e in e { find(&e, depth - 1, l); } }
    }
    let mut l = vec![]; for f in folders { find(f, 2, &mut l); } l
}
pub fn start(app: &App, url: Option<&str>) -> Result<(), String> {
    let o = Command::new(app.start.first().ok_or("nothing to start")?).args(&app.start[1..]).args(url).stdin(Stdio::null()).output().map_err(|e| format!("{}: {e}", app.names[0]))?;
    if o.status.success() { Ok(()) } else { Err(format!("{}: {}", app.names[0], String::from_utf8_lossy(&o.stderr).trim())) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_program_is_known_by_its_app() { assert_eq!(bundle("/Applications/Google Chrome.app/Contents/Frameworks/X.framework/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper"), "Google Chrome"); assert_eq!(bundle("/usr/libexec/SecurityAgent"), "SecurityAgent"); assert_eq!(bundle(""), ""); assert!(name(std::process::id()).starts_with("plan6_desktop")); assert_eq!(name(0), ""); }
    #[test] fn apps_are_found_in_folders() {
        let d = std::env::temp_dir().join(format!("plan6-apps-{}", std::process::id())); for a in ["One.app/Contents", "Tools/Two.app/Contents", "Empty.app", "A/B/Deep.app/Contents", "Z/one.app/Contents"] { std::fs::create_dir_all(d.join(a)).unwrap(); }
        let l = listed(&[d.clone(), d.join("none")]); assert_eq!(l.iter().map(|a| a.names[0].as_str()).collect::<Vec<_>>(), ["One", "Two"]); assert!(l[0].start[2].ends_with("One.app")); let _ = std::fs::remove_dir_all(d); assert!(apps().iter().any(|a| a.names[0] == "Finder"));
    }
    #[test] fn see_through_windows_are_not_in_the_way() { let w = |owner: &str, layer, area| Raw { id: 1, pid: 1, layer, alpha: 1.0, area, title: String::new(), owner: owner.into() }; let d = [[0, 0, 100, 100]]; assert!(seen(&w("a", 0, [0, 0, 100, 100]), &d) && seen(&w("a", 25, [0, 0, 50, 50]), &d)); assert!(!seen(&w("a", 25, [0, 0, 100, 100]), &d) && !seen(&w("Dock", 20, [0, 90, 100, 100]), &d)); }
    #[test] fn the_tabs_of_a_full_screen_window_are_not_the_window() {
        let w = |id, area| Raw { id, pid: 1, layer: 0, alpha: 1.0, area, title: String::new(), owner: "a".into() }; let (bar, all, small) = ([0, 0, 1440, 44], [0, 0, 1440, 900], [200, 200, 600, 280]);
        assert_eq!(main(&[w(1, bar), w(2, all)], 1), Some(2)); assert_eq!(main(&[w(3, small), w(1, bar), w(2, all)], 1), Some(3), "a small dialog in front stays in front"); assert_eq!(main(&[w(2, all), w(1, bar)], 1), Some(2)); assert_eq!(main(&[w(1, bar)], 1), Some(1)); assert_eq!(main(&[w(1, bar)], 2), None);
    }
    #[test] fn the_app_in_front_is_known_when_it_is_busy() { let w = |pid, layer, alpha| Raw { id: 1, pid, layer, alpha, area: [0, 0, 9, 9], title: String::new(), owner: "a".into() }; assert_eq!(topmost(&[w(1, 25, 1.0), w(2, 0, 0.0), w(3, 0, 1.0), w(4, 0, 1.0)]), Some(3)); assert_eq!(topmost(&[]), None); }
    #[test] fn sizes_are_whole() { assert_eq!(whole(Rect { x: -0.4, y: 1.5, w: 10.0, h: 2.0 }), [0, 2, 10, 4]); assert!(!displays().is_empty()); }
    #[test] fn starting_something_that_is_not_there_says_so() { assert!(start(&App { names: vec!["x".into()], start: vec!["/usr/bin/open".into(), "-a".into(), "/nowhere/X.app".into()] }, None).unwrap_err().starts_with("x: ")); assert!(start(&App::default(), None).is_err()); }
    #[test] fn an_app_without_menus_has_none() { assert!(own_menus(std::process::id()).is_empty() && menu_nodes::<()>(std::process::id(), 1).is_empty()); assert_eq!(System { bar: None }.menus(std::process::id()), None); }
    #[test] fn the_last_use_is_known() { assert!(System { bar: None }.idle().is_ok()); }
}
