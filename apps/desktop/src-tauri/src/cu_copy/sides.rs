//! What the app sees of both sides of a copy by itself. The engine says nothing while it copies.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::trouble::Trouble;
use crate::adb::{self, Said};
use crate::cu_storage::in_time;

/// Only what is asked for while one waits: a phone that answers does so at once.
const PATIENCE: Duration = Duration::from_secs(5);
/// With less than this on one side nothing is copied. Android itself says that its storage is full a little later.
const LEAST: u64 = 100_000_000;
/// The engine writes each file into one with this name first, on both sides.
const PART: &str = ".plan6-part";

/// All of it can block for some seconds.
pub trait Sides: Send + Sync {
    /// Why nothing can be copied now. A phone that does not answer is left to the engine, which connects it.
    fn before(&self, wanted: &dyn Fn() -> bool) -> Result<(), Trouble>;
    /// While files are copied.
    fn look(&self) -> Look;
    /// Whether the phone is connected. `None` when adb did not say so in time, or `wanted` is false by then.
    fn is_there(&self, wanted: &dyn Fn() -> bool) -> Option<bool>;
}

#[derive(Debug, Default, PartialEq)]
pub struct Look {
    /// What changes while files are copied, here and on the phone. `None` when it could not be seen just now.
    pub signs: [Option<String>; 2],
    /// Bytes of the largest file that was being copied then.
    pub part: u64,
    /// What says how long the phone has worked on checksums. Empty when it makes none.
    pub check: String,
    /// The phone is there but did not say.
    pub is_unsure: bool,
    /// Why the copy has to end.
    pub trouble: Option<Trouble>,
}

/// This computer and a phone.
pub struct Both {
    /// Full paths.
    pub adb: PathBuf,
    pub here: PathBuf,
    pub serial: String,
    /// Below the storage of the phone.
    pub on_phone: String,
    /// Bytes. Larger files are not copied.
    pub most: u64,
}

/// Bytes that can be written into the disk of `folder`, which may not be there yet.
fn free_here(folder: &Path) -> Option<u64> {
    let there = folder.ancestors().find(|folder| folder.exists())?;
    #[cfg(unix)]
    {
        let disk = rustix::fs::statvfs(there).ok()?;
        Some(disk.f_bavail.saturating_mul(disk.f_frsize))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let name: Vec<u16> = there.as_os_str().encode_wide().chain([0]).collect();
        let (mut free, none) = (0, std::ptr::null_mut());
        // SAFETY: `name` ends with a zero, and `free` is there while it is filled.
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                name.as_ptr(),
                &mut free,
                none,
                none,
            )
        };
        (ok != 0).then_some(free)
    }
}

/// `None` when nobody knows.
fn enough(here: Option<u64>, there: Option<u64>) -> Result<(), Trouble> {
    let is_little = |free: Option<u64>| free.is_some_and(|free| free < LEAST);
    if is_little(there) {
        return Err(Trouble::PhoneFull);
    }
    if is_little(here) {
        return Err(Trouble::ComputerFull);
    }
    Ok(())
}

/// What `df -k` says is free: the number before the one in percent. The names of its columns are not always the same.
fn free_in(df: &str) -> Option<u64> {
    let words: Vec<&str> = df.split_whitespace().collect();
    let free = words.windows(2).find_map(|pair| {
        let is_percent = pair[1].strip_suffix('%')?.parse::<u8>().is_ok();
        pair[0].parse::<u64>().ok().filter(|_| is_percent)
    });
    free.map(|kib| kib.saturating_mul(1024))
}

/// When the file or folder was last changed, and its size.
fn mark(path: &Path) -> Option<(SystemTime, u64)> {
    let found = path.symlink_metadata().ok()?;
    Some((found.modified().ok()?, found.len()))
}

impl Both {
    fn ask(&self, args: &[&str], wanted: &dyn Fn() -> bool) -> Option<Said> {
        let mut all = vec!["-s", &self.serial];
        all.extend(args);
        adb::ask(&self.adb, &all, PATIENCE, wanted)
    }

    /// The shared folder there, for its shell.
    fn there(&self) -> String {
        format!("'/sdcard/{}'", self.on_phone.replace('\'', "'\\''"))
    }

    /// Before the first copy the folder is not there yet.
    fn df(&self) -> String {
        let there = self.there();
        format!("df -k {there} 2>/dev/null || df -k '/sdcard'")
    }

    /// `None` when the phone does not answer, or not in words that are known here.
    fn free_there(&self, wanted: &dyn Fn() -> bool) -> Option<u64> {
        let said = self.ask(&["shell", "-T", &self.df()], wanted)?;
        free_in(&said.out).filter(|_| said.ok)
    }
}

impl Sides for Both {
    fn before(&self, wanted: &dyn Fn() -> bool) -> Result<(), Trouble> {
        let there = self.free_there(wanted);
        let here = self.here.clone();
        let here = in_time(&self.here, "space", PATIENCE, move || free_here(&here));
        enough(here.flatten(), there)
    }

    fn look(&self) -> Look {
        let part = mark(&self.here.join(PART));
        // A larger one is never copied, however long it grows.
        let part = part.map(|(at, size)| (size < self.most).then_some((at, size)));
        let size_here = part.flatten().map_or(0, |(_, size)| size);
        // Only the part files: nobody but the engine writes them. A small one is there for a moment, so it is looked for
        // more than once. The last loop finds what makes a checksum there, with the time that it has worked.
        let cmd = format!(
            "{}; echo; for i in 1 2 3; do find {} -name {PART} -size -{}c -exec stat -c '%i %s %Y %n' {{}} + 2>/dev/null; \
             sleep 0.3; done; \
             for s in /proc/[0-9]*/stat; do {{ read -r l < $s; }} 2>/dev/null || continue; \
             case $l in *'(sha256sum)'*) echo \"check $l\";; esac; done",
            self.df(),
            self.there(),
            self.most,
        );
        let said = self
            .ask(&["shell", "-T", &cmd], &|| true)
            .filter(|said| said.ok);
        let out = said.map(|said| said.out).unwrap_or_default();
        let (df, sign) = match out.split_once("\n\n") {
            Some((df, rest)) => (df, Some(rest)),
            None => (&*out, None),
        };
        let checks = sign.iter().flat_map(|rest| rest.lines());
        let checks: Vec<_> = checks.filter_map(|l| l.strip_prefix("check ")).collect();
        let sign = sign.map(|rest| {
            let parts = rest.lines().filter(|line| !line.starts_with("check "));
            parts.collect::<Vec<_>>().join("\n")
        });
        let sizes = sign.iter().flat_map(|sign| sign.lines());
        let sizes = sizes.filter_map(|line| line.split(' ').nth(1)?.parse().ok());
        let size_there = sizes.filter(|size| *size < self.most).max();
        Look {
            part: size_here.max(size_there.unwrap_or(0)),
            check: checks.join("\n"),
            is_unsure: sign.is_none() && self.is_there(&|| true) == Some(true),
            signs: [Some(format!("{part:?}")), sign],
            trouble: enough(free_here(&self.here), free_in(df)).err(),
        }
    }

    fn is_there(&self, wanted: &dyn Fn() -> bool) -> Option<bool> {
        adb::is_there(&self.adb, &self.serial, wanted)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::test_app::script;
    use std::fs::{self, File};
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::thread;
    use std::time::Instant;

    const PLENTY: &str = "echo Filesystem 1K-blocks Used Available Use% Mounted on
        echo /dev/fuse 1000000 1 900000 1% /storage/emulated";
    const LITTLE: &str = "echo Filesystem 1K-blocks Used Available Use% Mounted on
        echo /dev/fuse 1000000 1 97000 99% /storage/emulated";
    const CONNECTED: &str = "echo device";

    /// A phone whose `adb` says what the test wants, and a shared folder here.
    struct Rig(PathBuf);

    impl Rig {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("sides {name} é {}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("here/DCIM/Camera")).unwrap();
            Self(dir)
        }

        /// What it answers to `get-state`, and to `df` and `find` in its shell.
        fn phone(&self, state: &str, df: &str, find: &str) -> Both {
            let dir = self.0.display();
            let text = format!(
                "echo \"$*\" >> '{dir}/asked'
                [ \"$1 $2\" = '-s SERIAL1' ] || exit 9
                case \"$*\" in
                    *get-state) {state};;
                    *df*) {df};;
                    *find*) {find};;
                esac"
            );
            script(&self.0.join("adb"), &text);
            Both {
                adb: self.0.join("adb"),
                here: self.0.join("here/DCIM/Camera"),
                serial: "SERIAL1".into(),
                on_phone: "DCIM/Camera".into(),
                most: 1000,
            }
        }

        fn asked(&self) -> String {
            fs::read_to_string(self.0.join("asked")).unwrap_or_default()
        }

        fn part(&self) -> PathBuf {
            self.0.join("here/DCIM/Camera/.plan6-part")
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn always() -> bool {
        true
    }

    #[test]
    fn a_full_phone_gets_no_copy_and_one_that_is_gone_is_left_to_the_engine() {
        let rig = Rig::new("before");
        for (df, trouble) in [
            (PLENTY, Ok(())),
            (LITTLE, Err(Trouble::PhoneFull)),
            ("exit 1", Ok(())),
            ("echo odd; echo words", Ok(())),
        ] {
            assert_eq!(
                rig.phone(CONNECTED, df, "").before(&always),
                trouble,
                "{df}"
            );
        }
        let asked = rig.asked();
        assert!(asked.contains("'/sdcard/DCIM/Camera'"), "{asked}");
    }

    #[test]
    fn the_space_of_this_computer_counts_too() {
        let rig = Rig::new("space");
        let here = rig.0.join("here");
        let free = free_here(&here).unwrap();
        // The same disk, also before the folder is made.
        let later = free_here(&here.join("not/there")).unwrap();
        assert!(free > 0 && free.abs_diff(later) < 1_000_000_000);
        assert_eq!(enough(Some(LEAST), Some(LEAST)), Ok(()));
        assert_eq!(enough(None, None), Ok(()));
        assert_eq!(enough(Some(LEAST - 1), None), Err(Trouble::ComputerFull));
        assert_eq!(enough(None, Some(LEAST - 1)), Err(Trouble::PhoneFull));
    }

    #[test]
    fn a_phone_that_does_not_answer_holds_up_nobody() {
        let rig = Rig::new("hangs");
        let phone = rig.phone("sleep 30", "sleep 30", "sleep 30");
        let since = Instant::now();
        let wanted = AtomicBool::new(true);
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(100));
                wanted.store(false, SeqCst);
            });
            // The person clicked Stop.
            let is_wanted = || wanted.load(SeqCst);
            assert_eq!(phone.before(&is_wanted), Ok(()));
        });
        assert!(since.elapsed() < Duration::from_secs(2));
        // Nobody did.
        assert_eq!(phone.before(&always), Ok(()));
        assert!(since.elapsed() < PATIENCE * 2);
    }

    #[test]
    fn a_look_shows_what_moves_on_both_sides() {
        let rig = Rig::new("looks");
        let phone = rig.phone(
            CONNECTED,
            &format!(
                "{PLENTY}
echo
cat '{}/there'",
                rig.0.display()
            ),
            "",
        );
        let there = |text: &str| fs::write(rig.0.join("there"), text).unwrap();
        there("1");
        let first = phone.look();
        assert_eq!(first.trouble, None);
        assert!(first.signs.iter().all(Option::is_some), "{first:?}");
        assert_eq!(phone.look(), first, "nothing moves");

        let mut part = File::create(rig.part()).unwrap();
        let begun = phone.look();
        assert_ne!(begun.signs[0], first.signs[0]);
        assert_eq!(begun.signs[1], first.signs[1]);
        part.write_all(b"more").unwrap();
        let more = phone.look();
        assert_ne!(more.signs[0], begun.signs[0]);
        assert_eq!((first.part, more.part), (0, 4));
        // A file that never ends does not hold up a goal for good: more than this is never copied.
        part.write_all(&[0; 1000]).unwrap();
        let large = phone.look();
        part.write_all(&[0; 1000]).unwrap();
        assert_eq!(phone.look().signs[0], large.signs[0]);
        assert!(large.signs[0].is_some());
        assert_eq!(large.part, 0);

        // Another program puts files into the folder.
        fs::write(rig.part().with_file_name("photo.jpg"), "x").unwrap();
        assert_eq!(phone.look().signs[0], large.signs[0]);

        there("70 500 1000 /sdcard/DCIM/Camera/.plan6-part\n71 9 1000 /sdcard/DCIM/Camera/a b/.plan6-part\ncheck 5 (sha256sum) R 1\ncheck 6 (sha256sum) S 1");
        let look = phone.look();
        assert_eq!(look.part, 500);
        assert_eq!(look.check, "5 (sha256sum) R 1\n6 (sha256sum) S 1");
        assert_ne!(look.signs[1], large.signs[1]);
        assert!(rig.asked().contains(".plan6-part"));
        // It does not answer just now, which is no sign.
        let gone = rig.phone(CONNECTED, "exit 1", "").look();
        assert_eq!((&gone.signs[1], gone.trouble), (&None, None));
        // It is there, so perhaps it is only slow.
        assert!(gone.is_unsure && !look.is_unsure);
        assert!(!rig.phone("exit 1", "exit 1", "").look().is_unsure);
        for (state, answer) in [
            (CONNECTED, Some(true)),
            ("echo offline", Some(false)),
            ("exit 1", Some(false)),
        ] {
            assert_eq!(rig.phone(state, "", "").is_there(&always), answer);
        }
        // Stopped before adb could say anything.
        assert_eq!(rig.phone("sleep 30", "", "").is_there(&|| false), None);
        let full = rig.phone(CONNECTED, LITTLE, "").look();
        assert_eq!(full.trouble, Some(Trouble::PhoneFull));
    }

    /// With the shell of this computer in place of that of the phone.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_shell_of_the_phone_understands_what_it_is_asked() {
        let rig = Rig::new("shell");
        let there = rig.0.join("phone/DCIM/Camera/a b");
        fs::create_dir_all(&there).unwrap();
        let mut phone = rig.phone("", "", "");
        let text = format!(
            "cmd=$(printf %s \"$5\" | sed \"s#/sdcard#{}#g\"); exec sh -c \"$cmd\"",
            rig.0.join("phone").display()
        );
        script(&phone.adb, &text);
        let first = phone.look().signs[1].clone();
        assert!(first.is_some());
        let mut part = File::create(there.join(".plan6-part")).unwrap();
        let begun = phone.look().signs[1].clone();
        part.write_all(b"more").unwrap();
        let more = phone.look().signs[1].clone();
        assert!(more.is_some() && first != begun && begun != more);
        assert_eq!(phone.look().part, 4);
        // Another program puts files there.
        fs::write(there.join("photo.jpg"), "x").unwrap();
        assert_eq!(phone.look().signs[1], more);
        // The checksum of a file: only what works on it changes something.
        let mut sum = std::process::Command::new("sha256sum")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut feed = sum.stdin.take().unwrap();
        let mut seen = vec![];
        for _ in 0..2 {
            for _ in 0..100 {
                feed.write_all(&[7; 1_000_000]).unwrap();
            }
            let look = phone.look();
            assert_eq!((look.part, &look.signs[1]), (4, &more));
            seen.push(look.check);
        }
        drop(feed);
        sum.wait().unwrap();
        assert!(seen[0].contains("(sha256sum)") && seen[0] != seen[1]);
        // The next file, of the same size and time.
        let time = part.metadata().unwrap().modified().unwrap();
        let next = there.join("next");
        fs::write(&next, "more").unwrap();
        let file = File::options().write(true).open(&next).unwrap();
        file.set_modified(time).unwrap();
        fs::rename(&next, there.join(".plan6-part")).unwrap();
        assert_ne!(phone.look().signs[1], more);
        // Not there yet.
        phone.on_phone = "Unstuck".into();
        assert!(phone.look().signs[1].is_some());
        assert_eq!(phone.before(&always), Ok(()));
        let space = phone.free_there(&always).unwrap();
        let real = free_here(&rig.0).unwrap();
        assert!(space.abs_diff(real) < 1_000_000_000, "{space} {real}");
    }
}
