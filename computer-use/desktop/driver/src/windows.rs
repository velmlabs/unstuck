//! Windows: windows, installed apps, and whether anyone is at the mouse.
use crate::desk::*;
use std::{ffi::OsStr, os::windows::ffi::OsStrExt, path::{Path, PathBuf}, time::Duration};
use windows::{core::{Interface, BOOL, PCWSTR, PWSTR}, Win32::{
    Foundation::{CloseHandle, HGLOBAL, HWND, LPARAM, RECT}, Storage::Packaging::Appx::GetApplicationUserModelId, Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWINDOWATTRIBUTE},
    System::{DataExchange::{CloseClipboard, GetClipboardData, GetClipboardOwner, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW}, Memory::{GlobalLock, GlobalSize, GlobalUnlock}, Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, STGM_READ}, SystemInformation::{GetTickCount, GetTickCount64}, Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION}},
    UI::{Input::KeyboardAndMouse::{GetLastInputInfo, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, LASTINPUTINFO, VIRTUAL_KEY}, Shell::{BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellLinkW, SHGetKnownFolderItem, ShellExecuteW, ShellLink, KF_FLAG_DEFAULT, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING}, WindowsAndMessaging::*}}};

pub const KIND: &str = "windows";
pub struct System;

impl System {
    pub fn new() -> Result<System, String> { Ok(System) }
    pub fn eyes() -> Result<System, String> { Ok(System) }
    pub fn area(&mut self) -> Result<Area, String> { let m = |i| unsafe { GetSystemMetrics(i) }; let (x, y) = (m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN)); Ok([x, y, x + m(SM_CXVIRTUALSCREEN), y + m(SM_CYVIRTUALSCREEN)]) }
    pub fn housed(&mut self) -> Result<Vec<u32>, String> {
        // Nearly every program has hidden windows without a frame, which no person ever sees.
        let app = |w: &HWND| unsafe { let s = GetWindowLongPtrW(*w, GWL_STYLE) as u32; s & WS_CAPTION.0 == WS_CAPTION.0 && s & WS_CHILD.0 == 0 && GetWindowTextLengthW(*w) > 0 }; let all = all()?;
        Ok(all.iter().filter(|w| app(w)).map(|w| owner(*w)).chain(all.iter().filter_map(|w| window(*w)).filter(|w| !w.title.is_empty()).map(|w| w.pid)).collect())
    }
    pub fn windows(&mut self) -> Result<Vec<Win>, String> {
        Ok(all()?.into_iter().filter_map(window).collect())
    }
    pub fn front(&mut self) -> Result<Option<u64>, String> { let w = unsafe { GetForegroundWindow() }; Ok((!w.is_invalid()).then_some(w.0 as u64)) }
    pub fn raise(&mut self, w: &Win) -> Result<(), String> {
        let h = HWND(w.id as *mut _);
        for k in 0..6 {
            if k > 3 { unsafe { let _ = ShowWindow(h, SW_MINIMIZE); let _ = ShowWindow(h, SW_RESTORE); } } // a window that is restored comes to the front
            // Windows lets a program change the front window only after input from it. This key means nothing to any app.
            let key = |up| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() } } };
            unsafe { SendInput(&[key(false), key(true)], size_of::<INPUT>() as i32); let _ = SetForegroundWindow(h); }
            // A slow computer needs a moment; minimizing the window too early would only hide it.
            for _ in 0..if k < 4 { 25 } else { 10 } { if unsafe { GetForegroundWindow() } == h { return Ok(()); } std::thread::sleep(Duration::from_millis(20)); }
        }
        Err(format!("Windows did not let \"{}\" come to the front", w.title))
    }
    pub fn ear(&mut self) -> Result<crate::ear::Ear, String> { crate::wintape::ear() }
    pub fn film(&mut self, a: &Area, ms: u64, sound: bool) -> Result<Box<dyn Film>, String> { crate::wintape::film(a, ms, sound) }
    pub fn notices(&mut self, _: crate::desk::May) -> Result<crate::desk::Told, String> { Err("Windows does not let other programs read them".into()) }
    /// The number also changes when a program that promised a text only now delivers it. Then the owner stays the same.
    pub fn stamp(&mut self) -> Result<(u64, Option<u32>), String> {
        let n = unsafe { GetClipboardSequenceNumber() }; if n == 0 { return Err("Windows does not say what was copied when".into()); }
        let mut pid = 0; if let Ok(w) = unsafe { GetClipboardOwner() } { unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) }; } Ok((n as u64, Some(pid)))
    }
    /// Counts from the start of Windows on, so that belongs to it, to the minute.
    pub fn copy(&mut self) -> Option<u64> { let n = self.stamp().ok()?.0; let up = unsafe { GetTickCount64() } / 1000; let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs(); Some(((now.checked_sub(up)? + 30) / 60) << 32 ^ n) }
    pub fn clip(&mut self, all: bool) -> Result<String, String> {
        const TEXT: u32 = 13; let say = |e: windows::core::Error| e.to_string();
        unsafe {
            // Another program may hold it for a moment.
            let mut open = OpenClipboard(None); for _ in 0..20 { if open.is_ok() { break; } std::thread::sleep(Duration::from_millis(25)); open = OpenClipboard(None); } open.map_err(say)?;
            let marked = !all && IsClipboardFormatAvailable(RegisterClipboardFormatW(windows::core::w!("ExcludeClipboardContentFromMonitorProcessing"))).is_ok();
            let r = if marked { Err("secret".into()) } else if IsClipboardFormatAvailable(TEXT).is_err() { Ok(String::new()) } else { GetClipboardData(TEXT).map_err(say).map(|h| { let g = HGLOBAL(h.0); let p = GlobalLock(g) as *const u16; if p.is_null() { return String::new(); } let most = GlobalSize(g) / 2; let n = (0..most).take_while(|k| *p.add(*k) != 0).count(); let t = String::from_utf16_lossy(std::slice::from_raw_parts(p, n)); let _ = GlobalUnlock(g); t.replace("\r\n", "\n") }) };
            let _ = CloseClipboard(); r
        }
    }
    pub fn idle(&mut self) -> Result<Duration, String> {
        let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 }; if !unsafe { GetLastInputInfo(&mut i) }.as_bool() { return Err("Windows does not say when the mouse was last used".into()); }
        Ok(Duration::from_millis(unsafe { GetTickCount() }.wrapping_sub(i.dwTime) as u64)) // the clock starts again after 49 days
    }
}
fn asked<T: Default>(w: HWND, what: DWMWINDOWATTRIBUTE) -> Option<T> { let mut v = T::default(); unsafe { DwmGetWindowAttribute(w, what, (&mut v as *mut T).cast(), size_of::<T>() as u32) }.ok().map(|_| v) }
fn all() -> Result<Vec<HWND>, String> {
    unsafe extern "system" fn each(w: HWND, l: LPARAM) -> BOOL { unsafe { (*(l.0 as *mut Vec<HWND>)).push(w); } true.into() }
    let mut all: Vec<HWND> = vec![]; unsafe { EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize)) }.map_err(|e| e.to_string())?; Ok(all)
}
fn owner(w: HWND) -> u32 { let mut p = 0; unsafe { GetWindowThreadProcessId(w, Some(&mut p)); } p }
/// Some apps say that all but the first thing in an open menu is off the screen. A menu is a window without a title: what lies in one can be seen.
pub fn open_menus<H>(l: &mut [Node<H>], wins: &[Win], pid: u32) {
    let open: Vec<Area> = wins.iter().filter(|w| w.pid == pid && w.title.is_empty()).map(|w| w.area).collect();
    for n in l.iter_mut().filter(|n| n.role == "MenuItem" && !n.visible) { n.visible = n.area.is_some_and(|a| !empty(&a) && open.iter().any(|o| cross(o, &a) == a)); }
}
/// None for what nobody can see.
fn window(w: HWND) -> Option<Win> {
    unsafe {
        if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() || asked::<u32>(w, DWMWA_CLOAKED).unwrap_or(0) != 0 { return None; }
        let style = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32; if style & WS_EX_TRANSPARENT.0 != 0 && style & WS_EX_LAYERED.0 != 0 { return None; } // clicks go through it
        let r: RECT = asked(w, DWMWA_EXTENDED_FRAME_BOUNDS).or_else(|| { let mut r = RECT::default(); GetWindowRect(w, &mut r).ok().map(|_| r) })?; if r.right - r.left < 2 || r.bottom - r.top < 2 { return None; }
        let mut t = [0u16; 512]; let n = GetWindowTextW(w, &mut t).max(0) as usize; let mut pid = owner(w); let mut class = program(pid);
        // Store apps live in a frame that belongs to the system.
        if class.eq_ignore_ascii_case("ApplicationFrameHost") { if let Ok(c) = FindWindowExW(Some(w), None, windows::core::w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()) { pid = owner(c); class = program(pid); } }
        Some(Win { id: w.0 as u64, pid, area: [r.left, r.top, r.right, r.bottom], title: String::from_utf16_lossy(&t[..n]), class })
    }
}
/// The file name of a program without ".exe". An app from the Store goes by the name in the Start menu, because its file can have any name.
fn program(pid: u32) -> String {
    let Ok(p) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else { return String::new() }; let mut b = [0u16; 1024]; let mut n = b.len() as u32; let mut i = [0u16; 256]; let mut m = i.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n) }.is_ok(); let store = unsafe { GetApplicationUserModelId(p, &mut m, Some(PWSTR(i.as_mut_ptr()))) }.is_ok(); let _ = unsafe { CloseHandle(p) };
    if store { let id = String::from_utf16_lossy(&i[..(m as usize).saturating_sub(1)]); if let Some(a) = STORE.get_or_init(store_apps).iter().find(|a| a.start[0] == format!("{FOLDER}{id}")) { return a.names[0].clone(); } }
    if ok { stem(&String::from_utf16_lossy(&b[..n as usize])) } else { String::new() }
}
/// The apps from the Store, as they were when they were first needed.
static STORE: std::sync::OnceLock<Vec<App>> = std::sync::OnceLock::new();
const FOLDER: &str = r"shell:AppsFolder\";
/// Apps from the Store that keep the name of their file: they come with Windows, and the settings name them so.
const OURS: [(&str, &str); 5] = [("Microsoft.WindowsNotepad_", "Notepad"), ("Microsoft.Paint_", "mspaint"), ("Microsoft.WindowsCalculator_", "CalculatorApp"), ("Microsoft.WindowsTerminal", "WindowsTerminal"), ("Microsoft.PowerShell", "pwsh")];
fn store_app(id: &str, title: &str) -> Option<App> {
    if !id.contains('!') || title.is_empty() { return None; } // the others have a link or a file
    let mut names = vec![title.to_string()]; if let Some((_, n)) = OURS.iter().find(|(i, _)| id.starts_with(i)) { names.insert(0, n.to_string()); } Some(App { names, start: vec![format!("{FOLDER}{id}"), String::new()] })
}
fn store_apps() -> Vec<App> {
    let mut l = vec![];
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED); let text = |i: &IShellItem, k| i.GetDisplayName(k).ok().map(|p| { let t = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as *const _)); t }).unwrap_or_default();
        let Ok(all) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None).and_then(|f| f.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems)) else { return l };
        for _ in 0..5000 { let mut one = [None]; if all.Next(&mut one, None).is_err() { break; } let Some(i) = &one[0] else { break }; l.extend(store_app(&text(i, SIGDN_PARENTRELATIVEPARSING), &text(i, SIGDN_NORMALDISPLAY))); }
    }
    l
}
fn stem(path: &str) -> String { let f = path.rsplit(['\\', '/']).next().unwrap_or_default(); match f.rsplit_once('.') { Some((s, e)) if e.eq_ignore_ascii_case("exe") => s.into(), _ => f.into() } }
fn wide(s: impl AsRef<OsStr>) -> Vec<u16> { s.as_ref().encode_wide().chain([0]).collect() }

/// The apps from the Store first: where an old Notepad is there too, the new one is meant. Then what the Start menu links to, and a few that come with Windows without a link.
pub fn apps() -> Vec<App> {
    let mut l = store_apps(); for v in ["APPDATA", "ProgramData"] { if let Ok(d) = std::env::var(v) { links(&PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs"), 4, &mut l); } }
    for (n, title, start) in [("explorer", "File Explorer", "explorer.exe"), ("Notepad", "Notepad", "notepad.exe"), ("mspaint", "Paint", "mspaint.exe"), ("CalculatorApp", "Calculator", "calc.exe")] { if !l.iter().any(|a: &App| a.names[0].eq_ignore_ascii_case(n)) { l.push(App { names: vec![n.into(), title.into()], start: vec![start.into(), String::new()] }); } }
    l
}
fn links(folder: &Path, depth: u8, l: &mut Vec<App>) {
    let mut e: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect(); e.sort();
    for p in e { if p.is_dir() { if depth > 0 { links(&p, depth - 1, l); } } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) { if let Some((exe, args)) = target(&p) { l.extend(app(&p.file_stem().unwrap_or_default().to_string_lossy(), &exe, &args)); } } }
}
/// A link with arguments is something else than the program itself, so it goes by its own name.
fn app(title: &str, exe: &str, args: &str) -> Option<App> {
    let t = title.to_lowercase(); if !exe.to_lowercase().ends_with(".exe") || t.contains("uninstall") { return None; }
    Some(App { names: if args.is_empty() { vec![stem(exe), title.into()] } else { vec![title.into()] }, start: vec![exe.into(), args.into()] })
}
fn target(link: &Path) -> Option<(String, String)> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED); let s: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?; let f = wide(link); s.cast::<IPersistFile>().ok()?.Load(PCWSTR(f.as_ptr()), STGM_READ).ok()?;
        let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]); let (mut p, mut a) = ([0u16; 1024], [0u16; 1024]); s.GetPath(&mut p, std::ptr::null_mut(), 0).ok()?; s.GetArguments(&mut a).ok()?; Some((text(&p), text(&a)))
    }
}
pub fn start(app: &App, url: Option<&str>) -> Result<(), String> {
    // A minimized window is brought back rather than opening another one.
    if url.is_none() { if let Some(w) = all()?.into_iter().find(|w| unsafe { IsWindowVisible(*w).as_bool() && IsIconic(*w).as_bool() && GetWindowTextLengthW(*w) > 0 } && app.names[0].eq_ignore_ascii_case(&program(owner(*w)))) { unsafe { let _ = ShowWindow(w, SW_RESTORE); } return Ok(()); } }
    let exe = app.start.first().ok_or("nothing to start")?; let mut args = app.start.get(1).cloned().unwrap_or_default(); if let Some(u) = url { if !args.is_empty() { args.push(' '); } args += &format!("\"{u}\""); } // addresses with a quote or space were refused before
    let (e, a) = (wide(exe), wide(&args)); let r = unsafe { ShellExecuteW(None, windows::core::w!("open"), PCWSTR(e.as_ptr()), PCWSTR(a.as_ptr()), PCWSTR::null(), SW_SHOWNORMAL) }; if r.0 as usize > 32 { Ok(()) } else { Err(format!("{}: Windows could not start it (code {})", app.names[0], r.0 as usize)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_program_is_known_by_its_file() { assert_eq!((stem(r"C:\a b\Chrome.EXE").as_str(), stem("x/y.z").as_str(), stem("").as_str()), ("Chrome", "y.z", "")); assert!(program(std::process::id()).starts_with("plan6_desktop")); assert_eq!(program(0), ""); }
    #[test] fn links_become_apps() { assert_eq!(app("Word", r"C:\o\WINWORD.EXE", "").unwrap().names, ["WINWORD", "Word"]); let p = app("Mail", r"C:\e\msedge_proxy.exe", "--app=x").unwrap(); assert_eq!((p.names, p.start), (vec!["Mail".to_string()], vec![r"C:\e\msedge_proxy.exe".to_string(), "--app=x".into()])); assert!(app("Uninstall X", "x.exe", "").is_none() && app("Read me", "a.txt", "").is_none()); }
    #[test] fn things_in_an_open_menu_can_be_seen() {
        let n = |role, area| Node::<()> { role, area: Some(area), ..Default::default() }; let mut l = [n("MenuItem", [5, 20, 50, 40]), n("MenuItem", [5, 200, 50, 220]), n("Button", [5, 20, 50, 40]), n("MenuItem", [0; 4])]; let w = |pid, title: &str| Win { pid, title: title.into(), area: [0, 0, 100, 100], ..Default::default() };
        open_menus(&mut l, &[w(1, ""), w(7, "Main")], 7); assert!(l.iter().all(|n| !n.visible)); open_menus(&mut l, &[w(7, "")], 7); assert_eq!(l.iter().map(|n| n.visible).collect::<Vec<_>>(), [true, false, false, false]);
    }
    #[test] fn apps_from_the_store_have_names_and_can_be_started() {
        assert!(store_app(r"C:\x\y.exe", "Y").is_none() && store_app("a!App", "").is_none()); let a = store_app("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", "WhatsApp").unwrap(); assert_eq!((a.names, a.start[0].as_str()), (vec!["WhatsApp".to_string()], r"shell:AppsFolder\5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"));
        assert_eq!(store_app("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Notepad").unwrap().names[0], "Notepad"); assert_eq!(store_app("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", "Kalkulator").unwrap().names, ["CalculatorApp", "Kalkulator"]);
        let l = store_apps(); eprintln!("{} apps from the Store: {:?}", l.len(), l.iter().map(|a| &a.names[0]).collect::<Vec<_>>());
    }
    #[test] fn there_are_always_apps() { let l = apps(); for n in ["explorer", "Notepad"] { assert!(l.iter().any(|a| a.names[0].eq_ignore_ascii_case(n)), "{n}"); } }
    #[test] fn a_hidden_window_of_an_app_counts_and_a_helper_window_does_not() {
        let me = std::process::id(); let has = || System::new().unwrap().housed().unwrap().contains(&me); let make = |style| unsafe { CreateWindowExW(Default::default(), windows::core::w!("STATIC"), windows::core::w!("Mine"), style, 0, 0, 300, 200, None, None, None, None).unwrap() };
        let h = make(WS_POPUP); assert!(!has()); let w = make(WS_OVERLAPPEDWINDOW); assert!(has(), "hidden"); unsafe { let _ = ShowWindow(w, SW_MINIMIZE); } assert!(has(), "minimized"); unsafe { DestroyWindow(w).unwrap(); DestroyWindow(h).unwrap(); } assert!(!has());
    }
    #[test] fn starting_something_that_is_not_there_says_so() { assert!(start(&App { names: vec!["x".into()], start: vec![r"C:\nowhere\x.exe".into()] }, None).unwrap_err().starts_with("x: ")); assert!(start(&App::default(), None).is_err()); }
    #[test] fn the_last_use_and_the_size_are_known() { let mut s = System::new().unwrap(); assert!(s.idle().is_ok()); let a = s.area().unwrap(); assert!(a[2] > a[0] && a[3] > a[1]); s.windows().unwrap(); s.front().unwrap(); }
}
