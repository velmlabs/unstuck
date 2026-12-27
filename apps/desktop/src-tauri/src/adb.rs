//! Finds `adb` on this computer and asks it which phones and emulators there are. It is never run through a shell.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

const PROGRAM: &str = if cfg!(windows) { "adb.exe" } else { "adb" };
/// The first call also starts adb's own server, which takes a second or two.
const PATIENCE: Duration = Duration::from_secs(5);
/// Its server can keep the output open after `adb` itself has ended.
const DRAIN: Duration = Duration::from_millis(500);
const MAX_OUTPUT: u64 = 64 * 1024;
const MAX_SERIAL: usize = 128;
const MAX_MODEL: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PhoneState {
    Ready,
    /// The person has not tapped "Allow" on the phone.
    Unauthorized,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Phone {
    pub serial: String,
    pub model: String,
    pub state: PhoneState,
}

/// Whether adb can be given this as a serial: it must not pass for an option, or for more than one word.
pub fn is_serial(serial: &str) -> bool {
    (1..=MAX_SERIAL).contains(&serial.len())
        && !serial.starts_with('-')
        && serial.bytes().all(|b| b.is_ascii_graphic())
}

/// The first `adb` in: the app's own folder, the SDK that the environment names, the path, the usual folder of the
/// SDK, and on a Mac those of Homebrew.
pub fn find() -> Option<PathBuf> {
    let own = std::env::current_exe().ok();
    find_in(Places {
        own: own.and_then(|exe| Some(exe.parent()?.into())),
        sdks: ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
            .map(std::env::var_os)
            .into(),
        path: std::env::var_os("PATH"),
        usual: usual_sdk(),
        more: if cfg!(target_os = "macos") {
            vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into()]
        } else {
            vec![]
        },
    })
}

/// Where Android Studio puts the SDK.
fn usual_sdk() -> Option<PathBuf> {
    let (base, folder) = if cfg!(windows) {
        ("LOCALAPPDATA", "Android/Sdk")
    } else if cfg!(target_os = "macos") {
        ("HOME", "Library/Android/sdk")
    } else {
        ("HOME", "Android/Sdk")
    };
    Some(PathBuf::from(std::env::var_os(base)?).join(folder))
}

struct Places {
    own: Option<PathBuf>,
    sdks: Vec<Option<OsString>>,
    path: Option<OsString>,
    usual: Option<PathBuf>,
    /// Folders of programs that a Mac does not have in the path of an app opened from the Finder.
    more: Vec<PathBuf>,
}

fn find_in(places: Places) -> Option<PathBuf> {
    let tools = |sdk: PathBuf| sdk.join("platform-tools");
    let sdks = places.sdks.into_iter().flatten().map(PathBuf::from);
    let path = places.path.unwrap_or_default();
    places
        .own
        .into_iter()
        .chain(sdks.map(tools))
        .chain(std::env::split_paths(&path))
        .chain(places.usual.map(tools))
        .chain(places.more)
        // A relative folder would depend on where the app was started.
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(PROGRAM))
        .find(|adb| adb.is_file())
}

/// Empty when adb does not answer in time. Blocks.
pub fn list(adb: &Path) -> Vec<Phone> {
    list_within(adb, PATIENCE)
}

fn list_within(adb: &Path, patience: Duration) -> Vec<Phone> {
    let said = ask(adb, &["devices", "-l"], patience, &|| true);
    parse(&said.unwrap_or_default().out)
}

/// What `adb` said, and whether it ended well.
#[derive(Debug, Default)]
pub(crate) struct Said {
    pub ok: bool,
    pub out: String,
}

/// `None` when it does not end in time, or `wanted` is false by then. Blocks.
pub(crate) fn ask(
    adb: &Path,
    args: &[&str],
    patience: Duration,
    wanted: &dyn Fn() -> bool,
) -> Option<Said> {
    let mut command = Command::new(adb);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    without_console(&mut command);
    let mut child = command.spawn().ok()?;
    let (tx, chunks) = channel();
    read(child.stdout.take()?, tx);
    let deadline = Instant::now() + patience;
    let ok = loop {
        if let Ok(Some(exit)) = child.try_wait() {
            break exit.success();
        }
        if Instant::now() >= deadline || !wanted() {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        thread::sleep(Duration::from_millis(10));
    };
    let deadline = Instant::now() + DRAIN;
    let mut out = vec![];
    while let Ok(chunk) = chunks.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        out.extend(chunk);
    }
    Some(Said {
        ok,
        out: String::from_utf8_lossy(&out).into_owned(),
    })
}

/// Whether that phone is connected and lets this computer in. `None` as with `ask`. Blocks.
pub(crate) fn is_there(adb: &Path, serial: &str, wanted: &dyn Fn() -> bool) -> Option<bool> {
    let said = ask(adb, &["-s", serial, "get-state"], PATIENCE, wanted)?;
    Some(said.ok && said.out.trim() == "device")
}

fn read(from: impl Read + Send + 'static, tx: Sender<Vec<u8>>) {
    let mut from = from.take(MAX_OUTPUT);
    thread::spawn(move || {
        let mut chunk = [0; 4096];
        while let Ok(n @ 1..) = from.read(&mut chunk) {
            if tx.send(chunk[..n].to_vec()).is_err() {
                break;
            }
        }
    });
}

/// Keeps Windows from opening a console window for the program.
pub(crate) fn without_console(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

fn parse(output: &str) -> Vec<Phone> {
    output
        .lines()
        .skip_while(|line| !line.starts_with("List of devices"))
        .skip(1)
        .filter_map(parse_line)
        .collect()
}

/// `serial state name:value …`. What is no known state is no phone, but something that adb had to say.
fn parse_line(line: &str) -> Option<Phone> {
    let mut words = line.split_whitespace();
    let serial = words.next().filter(|s| is_serial(s))?;
    let state = match words.next()? {
        "device" => PhoneState::Ready,
        "unauthorized" => PhoneState::Unauthorized,
        "offline" | "authorizing" | "connecting" | "recovery" | "sideload" | "rescue"
        | "bootloader" => PhoneState::Offline,
        "no" if words.next()?.starts_with("permissions") => PhoneState::Offline,
        _ => return None,
    };
    let model: String = words
        .find_map(|word| word.strip_prefix("model:"))
        .unwrap_or_default()
        .replace('_', " ")
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_MODEL)
        .collect();
    Some(Phone {
        serial: serial.into(),
        model: if model.is_empty() {
            "Phone".into()
        } else {
            model
        },
        state,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone(serial: &str, model: &str, state: PhoneState) -> Phone {
        Phone {
            serial: serial.into(),
            model: model.into(),
            state,
        }
    }

    #[test]
    fn phones_are_read_from_a_noisy_list() {
        let output = "* daemon not running; starting now at tcp:5037\r\n\
            * daemon started successfully\r\n\
            adb server version (41) doesn't match this client (39); killing...\r\n\
            List of devices attached\r\n\
            * daemon still busy\r\n\
            R58M123ABC             device usb:1-1 product:beyond1 model:SM_G973F device:beyond1 transport_id:1\r\n\
            192.168.1.5:5555       device product:panther model:Pixel_7 device:panther transport_id:2\r\n\
            emulator-5554          device product:sdk model:sdk_gphone64 device:emu transport_id:3\r\n\
            0A1B2C                 unauthorized usb:1-2 transport_id:4\r\n\
            FFFF                   offline transport_id:5\r\n\
            EEEE                   authorizing transport_id:6\r\n\
            DDDD                   no permissions (missing udev rules? user is in the plugdev group); see [http://x] usb:1-3\r\n\
            CCCC                   recovery usb:1-4 model:Pixel_8\r\n\
            \r\n";
        use PhoneState::*;
        assert_eq!(
            parse(output),
            [
                phone("R58M123ABC", "SM G973F", Ready),
                phone("192.168.1.5:5555", "Pixel 7", Ready),
                phone("emulator-5554", "sdk gphone64", Ready),
                phone("0A1B2C", "Phone", Unauthorized),
                phone("FFFF", "Phone", Offline),
                phone("EEEE", "Phone", Offline),
                phone("DDDD", "Phone", Offline),
                phone("CCCC", "Pixel 8", Offline),
            ]
        );
    }

    #[test]
    fn nothing_is_made_up_from_other_output() {
        for output in [
            "",
            "List of devices attached\n\n",
            "R58M123ABC device model:Before_The_List\n",
            "error: cannot connect to daemon\n",
            "List of devices attached\nadb: something else happened\n",
            "List of devices attached\n-s device model:Option\n",
            "List of devices attached\nadb-1234 (2)._adb-tls-connect._tcp device model:Pixel_7\n",
            "List of devices attached\nlonely\n",
        ] {
            assert_eq!(parse(output), [], "{output}");
        }
    }

    #[test]
    fn a_model_is_plain_and_short() {
        let long = "x".repeat(500);
        let output = format!(
            "List of devices attached\nA device model:A\u{7}\u{1b}[31mB\nB device model:{long}\nC device model:\u{7}\n"
        );
        let models: Vec<_> = parse(&output).into_iter().map(|p| p.model).collect();
        assert_eq!(models, ["A[31mB", &long[..64], "Phone"]);
    }

    #[test]
    fn a_serial_is_one_word_and_no_option() {
        for good in [
            "R58M123ABC",
            "emulator-5554",
            "192.168.1.5:5555",
            "[fe80::1%wlan0]:5555",
            "adb-1234-abc._adb-tls-connect._tcp",
        ] {
            assert!(is_serial(good), "{good}");
        }
        let long = "x".repeat(129);
        for bad in [
            "",
            "-s",
            "--help",
            "a b",
            " a",
            "a\n",
            "a\0b",
            "a\u{7f}",
            "é",
            "a\u{202e}b",
            &long,
        ] {
            assert!(!is_serial(bad), "{bad:?}");
        }
    }

    /// A folder of its own that goes away with the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("adb {name} é {}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn adb(&self, folder: &str) -> PathBuf {
            let file = self.0.join(folder).join(PROGRAM);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "").unwrap();
            file
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn adb_is_looked_for_in_one_place_after_the_other() {
        let folder = Folder::new("find");
        let at = |name: &str| folder.0.join(name);
        let look = || {
            find_in(Places {
                own: Some(at("own")),
                sdks: vec![Some(at("home").into()), None, Some("".into())],
                // A relative folder would depend on where the app was started.
                path: Some(std::env::join_paths(["".into(), "bin".into(), at("bin")]).unwrap()),
                usual: Some(at("usual")),
                more: vec![at("brew")],
            })
        };
        assert_eq!(look(), None);
        // From the last place to the first: each one goes before those that were there already.
        for place in [
            "brew",
            "usual/platform-tools",
            "bin",
            "home/platform-tools",
            "own",
        ] {
            let adb = folder.adb(place);
            assert_eq!(look(), Some(adb), "{place}");
        }
        // A folder with that name is no program.
        std::fs::remove_file(at("own").join(PROGRAM)).unwrap();
        std::fs::create_dir(at("own").join(PROGRAM)).unwrap();
        assert_eq!(
            look(),
            Some(at("home").join("platform-tools").join(PROGRAM))
        );
    }

    #[cfg(unix)]
    fn script(folder: &Folder, text: &str) -> PathBuf {
        let file = folder.adb("bin");
        crate::test_app::script(&file, text);
        file
    }

    #[cfg(unix)]
    #[test]
    fn the_list_comes_from_adb_itself() {
        let folder = Folder::new("list");
        // The server that it leaves behind keeps the output open.
        let adb = script(
            &folder,
            "sleep 20 &\necho 'List of devices attached'\necho \"$1$2 device model:$#\"",
        );
        let begun = Instant::now();
        assert_eq!(list(&adb), [phone("devices-l", "2", PhoneState::Ready)]);
        assert!(begun.elapsed() < Duration::from_secs(5));
        assert_eq!(list(&folder.0.join("nowhere")), []);
    }

    #[cfg(unix)]
    #[test]
    fn it_gives_up_when_adb_hangs() {
        let folder = Folder::new("hangs");
        let adb = script(
            &folder,
            "echo 'List of devices attached'\necho 'A device'\nexec sleep 20",
        );
        let begun = Instant::now();
        assert_eq!(list_within(&adb, Duration::from_millis(300)), []);
        assert!(begun.elapsed() < Duration::from_secs(5));
    }
}
