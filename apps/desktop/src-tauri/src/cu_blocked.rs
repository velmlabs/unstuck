//! Why this computer cannot be used, as far as the app can tell. The engine says only that there was an error: the real
//! one stays in its log, since an agent could get to read what it says.

/// In short words for the page, which has the sentences. Empty when nothing is known to be wrong.
pub fn here() -> Vec<&'static str> {
    #[cfg(target_os = "linux")]
    return no_x11(|name| std::env::var(name).ok(), answers);
    #[cfg(target_os = "macos")]
    return permissions();
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    return vec![];
}

/// The engine, which gets the same environment, needs X11 on Linux.
#[cfg(any(test, target_os = "linux"))]
fn no_x11(
    read: impl Fn(&str) -> Option<String>,
    answers: impl Fn(&str) -> bool,
) -> Vec<&'static str> {
    let read = |name| read(name).filter(|value| !value.is_empty());
    let display = read("DISPLAY");
    let is_wayland = read("XDG_SESSION_TYPE").is_some_and(|session| session == "wayland")
        || display.is_none() && read("WAYLAND_DISPLAY").is_some();
    if is_wayland {
        vec!["wayland"]
    } else if display.is_some_and(|display| answers(&display)) {
        vec![]
    } else {
        vec!["no_x11"]
    }
}

/// Whether something answers there. True as well for what is not on this computer.
#[cfg(target_os = "linux")]
fn answers(display: &str) -> bool {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixStream};
    let local = display.strip_prefix("unix").unwrap_or(display);
    let Some(number) = local.strip_prefix(':').and_then(|n| n.split('.').next()) else {
        return true;
    };
    let socket = format!("/tmp/.X11-unix/X{number}");
    let hidden = SocketAddr::from_abstract_name(&socket);
    UnixStream::connect(&socket).is_ok()
        || hidden.is_ok_and(|at| UnixStream::connect_addr(&at).is_ok())
}

/// macOS counts what the engine does as done by the app that started it, so the app can ask for both.
#[cfg(target_os = "macos")]
fn permissions() -> Vec<&'static str> {
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> u8;
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
    }
    // Both only look, and ask the person for nothing.
    let (control, screen) = unsafe { (AXIsProcessTrusted(), CGPreflightScreenCaptureAccess()) };
    missing(control != 0, screen)
}

#[cfg(any(test, target_os = "macos"))]
fn missing(control: bool, screen: bool) -> Vec<&'static str> {
    let both = [("accessibility", control), ("screen_recording", screen)];
    let missing = both.into_iter().filter(|(_, is_allowed)| !is_allowed);
    missing.map(|(name, _)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_without_x11_is_noticed() {
        let why =
            |display: Option<&str>, session: Option<&str>, wayland: Option<&str>, answers: bool| {
                let read = |name: &str| match name {
                    "DISPLAY" => display,
                    "XDG_SESSION_TYPE" => session,
                    "WAYLAND_DISPLAY" => wayland,
                    _ => panic!("{name}"),
                };
                no_x11(|name| read(name).map(String::from), |_| answers)
            };
        let none: [&str; 0] = [];
        assert_eq!(why(Some(":0"), Some("x11"), None, true), none);
        assert_eq!(why(Some(":0"), None, None, true), none);
        // It has X11 for old programs, but that does not show the other windows.
        assert_eq!(
            why(Some(":0"), Some("wayland"), Some("wayland-0"), true),
            ["wayland"]
        );
        assert_eq!(why(None, None, Some("wayland-0"), false), ["wayland"]);
        for missing in [None, Some("")] {
            assert_eq!(why(missing, Some("tty"), None, true), ["no_x11"]);
        }
        assert_eq!(why(Some(":7"), Some("x11"), None, false), ["no_x11"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_screen_of_this_computer_answers_or_not() {
        use std::os::linux::net::SocketAddrExt;
        use std::os::unix::net::{SocketAddr, UnixListener};
        let number = 40_000 + std::process::id() % 20_000;
        let display = format!(":{number}");
        assert!(!answers(&display));
        let name = format!("/tmp/.X11-unix/X{number}");
        let _x = UnixListener::bind_addr(&SocketAddr::from_abstract_name(name).unwrap()).unwrap();
        assert!(answers(&display) && answers(&format!("{display}.0")));
        assert!(answers(&format!("unix:{number}")));
        // Another computer, or a form that is not known: the engine has to find out.
        assert!(answers("localhost:10.0") && answers("what"));
    }

    #[test]
    fn only_the_missing_permission_is_named() {
        assert_eq!(missing(true, true), [""; 0]);
        assert_eq!(missing(false, true), ["accessibility"]);
        assert_eq!(missing(true, false), ["screen_recording"]);
        assert_eq!(missing(false, false), ["accessibility", "screen_recording"]);
    }

    /// What this process gets to know depends on where it runs, so another one is asked, with a desktop that is known.
    #[cfg(target_os = "linux")]
    #[test]
    fn it_looks_at_the_desktop_that_the_app_runs_on() {
        let said = |session: &str| {
            let mut other = std::process::Command::new(std::env::current_exe().unwrap());
            other.args([
                "--exact",
                "cu_blocked::tests::says_it",
                "--ignored",
                "--nocapture",
            ]);
            other.env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
            let out = other.env("XDG_SESSION_TYPE", session).output().unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        assert!(said("wayland").contains(r#"here: ["wayland"]"#));
        assert!(said("tty").contains(r#"here: ["no_x11"]"#));
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "the test before starts it"]
    fn says_it() {
        println!("here: {:?}", here());
    }

    #[cfg(windows)]
    #[test]
    fn nothing_is_known_on_windows() {
        assert_eq!(here(), [""; 0]);
    }

    /// Whether they are on depends on the computer. This is only about how the system is asked.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_answers() {
        assert_eq!(here(), permissions());
        let known = ["accessibility", "screen_recording"];
        assert!(here().iter().all(|why| known.contains(why)));
    }
}
