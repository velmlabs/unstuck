//! Which programs started this one: a terminal, or an app such as Unstuck.
/// So many steps are followed at most.
const STEPS: usize = 30;
fn follow(mut p: u32, up: impl Fn(u32) -> Option<u32>) -> Vec<u32> { let mut l = vec![]; while p > 1 && l.len() < STEPS && !l.contains(&p) { l.push(p); match up(p) { Some(n) => p = n, None => break } } l }
#[cfg(unix)]
pub fn parents() -> Vec<u32> { follow(std::os::unix::process::parent_id(), up) }
#[cfg(target_os = "linux")]
fn up(p: u32) -> Option<u32> { std::fs::read_to_string(format!("/proc/{p}/stat")).ok()?.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok() } // the name in brackets can hold anything
#[cfg(target_os = "macos")]
fn up(p: u32) -> Option<u32> { String::from_utf8_lossy(&std::process::Command::new("/bin/ps").args(["-o", "ppid=", "-p", &p.to_string()]).output().ok()?.stdout).trim().parse().ok() }
#[cfg(windows)]
pub fn parents() -> Vec<u32> {
    use windows::Win32::{Foundation::{CloseHandle, FILETIME}, System::{Console::{GetConsoleProcessList, GetConsoleWindow}, Diagnostics::ToolHelp::*, Threading::*}, UI::WindowsAndMessaging::{GetAncestor, GetWindowThreadProcessId, GA_ROOTOWNER}}; let mut all = std::collections::HashMap::new();
    unsafe { if let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) { let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() }; let mut more = Process32FirstW(s, &mut e).is_ok(); while more { all.insert(e.th32ProcessID, e.th32ParentProcessID); more = Process32NextW(s, &mut e).is_ok(); } let _ = CloseHandle(s); } }
    let born = |p: u32| unsafe { let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p).ok()?; let mut t = [FILETIME::default(); 4]; let [a, b, c, d] = &mut t; let r = GetProcessTimes(h, a, b, c, d); let _ = CloseHandle(h); r.ok()?; Some((t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64) };
    // The number of a program that has ended is given to another one, which then is younger than its "child".
    let up = |p: u32| all.get(&p).copied().filter(|q| match (born(*q), born(p)) { (Some(a), Some(b)) => a <= b, _ => true }); let me = std::process::id(); let mut l = up(me).map_or(vec![], |p| follow(p, up));
    // Windows Terminal is often not above the programs in it, but it owns the window of their console.
    let w = unsafe { GetAncestor(GetConsoleWindow(), GA_ROOTOWNER) }; let mut p = 0; if !w.is_invalid() { unsafe { GetWindowThreadProcessId(w, Some(&mut p)); } if p != 0 && p != me && !l.contains(&p) {
        // It comes after the programs in it, and before what started it.
        let mut n = vec![0u32; 256]; let k = unsafe { GetConsoleProcessList(&mut n) } as usize; n.truncate(k); l.insert(among(&l, &n), p);
    } } l
}

/// How many of the first ones are in `n`.
#[cfg(any(windows, test))]
fn among(l: &[u32], n: &[u32]) -> usize { l.iter().take_while(|p| n.contains(p)).count() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn those_above_us_are_found() { let l = parents(); assert!(!l.is_empty() && !l.contains(&std::process::id()), "{l:?}"); }
    #[test] fn a_terminal_comes_after_the_programs_in_it() { assert_eq!((among(&[5, 6, 7], &[6, 5, 1]), among(&[5, 6], &[6]), among(&[5], &[5]), among(&[], &[5])), (2, 0, 1, 0)); }
    #[test] fn a_circle_or_an_end_stops_it() { assert_eq!(follow(5, |p| Some(if p == 5 { 9 } else { 5 })), [5, 9]); assert_eq!(follow(5, |p| (p == 5).then_some(1)), [5]); assert_eq!(follow(5, |p| Some(p + 1)).len(), STEPS); }
}
