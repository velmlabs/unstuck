//! What the app sees of both sides of a copy by itself. The engine takes a copy for a good one when the phone went away
//! while a file came from it, or when a disk was full, and says nothing while it copies.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::trouble::{trouble, Trouble};
use crate::adb::{self, Said};
use crate::cu_storage::in_time;

/// Only what is asked for while one waits: a phone that answers does so at once.
const PATIENCE: Duration = Duration::from_secs(5);
/// With less than this on one side nothing is copied. Android itself says that its storage is full a little later.
const LEAST: u64 = 100_000_000;
/// Bytes. Where files lie in blocks, some may be counted in another way.
const SMALL: u64 = 64 * 1024;
/// The engine writes each file into one with this name first, on both sides.
const PART: &str = ".plan6-part";

/// All of it can block for some seconds.
pub trait Sides: Send + Sync {
    /// Why nothing can be copied now. A phone that does not answer is left to the engine, which connects it.
    fn before(&self, wanted: &dyn Fn() -> bool) -> Result<(), Trouble>;
    /// While files are copied.
    fn look(&self) -> Look;
    /// Why what was copied may not be whole, or the files that the phone may not have all of, as named below the shared
    /// folder. `sent` says whether something went to the phone.
    fn after(&self, sent: bool, wanted: &dyn Fn() -> bool) -> Result<Vec<String>, Trouble>;
}

#[derive(Debug, Default, PartialEq)]
pub struct Look {
    /// What changes while files are copied, here and on the phone. `None` when it could not be seen just now.
    pub signs: [Option<String>; 2],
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

    /// An error when the phone does not answer. With `sync` it first writes what it still has in its memory: only then
    /// is the space taken.
    fn free_there(&self, sync: bool, wanted: &dyn Fn() -> bool) -> Result<Option<u64>, Trouble> {
        let ask = |first: &str| {
            let said = self.ask(&["shell", "-T", &format!("{first}{}", self.df())], wanted);
            said.filter(|said| said.ok)
        };
        let synced = if sync { ask("timeout 3 sync; ") } else { None };
        let said = synced.or_else(|| ask("")).ok_or(Trouble::NotConnected)?;
        Ok(free_in(&said.out))
    }

    fn is_there(&self, wanted: &dyn Fn() -> bool) -> Result<(), Trouble> {
        let said = self.ask(&["get-state"], wanted).unwrap_or_default();
        match said.out.trim() {
            "device" if said.ok => Ok(()),
            "unauthorized" => Err(Trouble::NotAllowed),
            _ => Err(trouble(said.err.trim())
                .filter(|why| *why == Trouble::NotAllowed)
                .unwrap_or(Trouble::NotConnected)),
        }
    }

    /// When a phone is full, it takes in files whose end its disk does not have. They look whole until it starts again;
    /// then they are shorter, and would count as newer than the ones here. A healthy file with holes looks the same.
    fn doubtful(&self, wanted: &dyn Fn() -> bool) -> Vec<String> {
        // Small numbers: its shell counts with 32 bits. `%b` is in blocks of 512 bytes.
        let cmd = format!(
            "cd {} && find . -type f -size +{SMALL}c -size -{}c -exec stat -c '%b %s %n' {{}} + 2>/dev/null | \
             while read -r b s n; do if [ $((b / 2 + {})) -lt $((s / 1024)) ]; then printf '%s\\n' \"$n\"; fi; done",
            self.there(),
            self.most,
            SMALL / 1024,
        );
        let said = self.ask(&["shell", "-T", &cmd], wanted).unwrap_or_default();
        let names = said.out.lines().filter_map(|line| line.strip_prefix("./"));
        names.map(String::from).collect()
    }

    fn free_here_soon(&self) -> Option<u64> {
        let here = self.here.clone();
        in_time(&self.here, "space", PATIENCE, move || free_here(&here)).flatten()
    }
}

impl Sides for Both {
    fn before(&self, wanted: &dyn Fn() -> bool) -> Result<(), Trouble> {
        let there = self.free_there(false, wanted).unwrap_or(None);
        enough(self.free_here_soon(), there)
    }

    fn look(&self) -> Look {
        let part = mark(&self.here.join(PART)).map(|(at, size)| match size {
            size if size < self.most => format!("{at:?} {size}"),
            // It is never copied, however long it grows.
            _ => "large".into(),
        });
        // Only the part files: nobody but the engine writes them. A small one is there for a moment, so it is looked for
        // more than once.
        let cmd = format!(
            "{}; echo; for i in 1 2 3; do find {} -name {PART} -size -{}c -exec stat -c '%i %s %Y %n' {{}} + 2>/dev/null; \
             sleep 0.3; done | cksum",
            self.df(),
            self.there(),
            self.most,
        );
        let said = self
            .ask(&["shell", "-T", &cmd], &|| true)
            .filter(|said| said.ok);
        let out = said.map(|said| said.out).unwrap_or_default();
        let (df, sign) = match out.split_once("\n\n") {
            Some((df, sign)) => (df, Some(sign.trim().into())),
            None => (&*out, None),
        };
        Look {
            is_unsure: sign.is_none() && self.is_there(&|| true).is_ok(),
            signs: [Some(format!("{part:?}")), sign],
            trouble: enough(free_here(&self.here), free_in(df)).err(),
        }
    }

    fn after(&self, sent: bool, wanted: &dyn Fn() -> bool) -> Result<Vec<String>, Trouble> {
        self.is_there(wanted)?;
        let there = self.free_there(sent, wanted)?;
        enough(self.free_here_soon(), there)?;
        Ok(self.doubtful(wanted))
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
    fn a_phone_that_is_gone_or_full_after_a_copy_is_noticed() {
        let rig = Rig::new("after");
        let refused = |what: &str| format!("echo 'error: {what}' >&2; exit 1");
        let asks = "echo 'error: device unauthorized.
Otherwise check for a confirmation dialog on your device.' >&2; exit 1";
        for (state, df, trouble) in [
            (CONNECTED, PLENTY, Ok(vec![])),
            (CONNECTED, LITTLE, Err(Trouble::PhoneFull)),
            (
                &*refused("device 'SERIAL1' not found"),
                PLENTY,
                Err(Trouble::NotConnected),
            ),
            (
                &*refused("device offline"),
                PLENTY,
                Err(Trouble::NotConnected),
            ),
            (asks, PLENTY, Err(Trouble::NotAllowed)),
            ("echo unauthorized", PLENTY, Err(Trouble::NotAllowed)),
            ("echo recovery", PLENTY, Err(Trouble::NotConnected)),
            ("exit 1", PLENTY, Err(Trouble::NotConnected)),
            // It went away just then.
            (CONNECTED, "exit 1", Err(Trouble::NotConnected)),
            // Another way to say it. Nobody knows, but the phone is there.
            (CONNECTED, "echo odd; echo words", Ok(vec![])),
        ] {
            let phone = rig.phone(state, df, "");
            assert_eq!(phone.after(true, &always), trouble, "{state} {df}");
        }
        let no_adb = Both {
            adb: rig.0.join("no adb"),
            ..rig.phone("", "", "")
        };
        assert_eq!(no_adb.after(false, &always), Err(Trouble::NotConnected));
    }

    #[test]
    fn files_that_only_the_memory_of_the_phone_has_are_named() {
        let rig = Rig::new("cut there");
        for (found, files) in [
            (
                "echo './a b/é.mp4'; echo ./c.mp4; echo other",
                vec!["a b/é.mp4", "c.mp4"],
            ),
            ("true", vec![]),
            // Nobody knows.
            ("exit 1", vec![]),
        ] {
            for sent in [false, true] {
                let phone = rig.phone(CONNECTED, PLENTY, found);
                let named = phone.after(sent, &always).unwrap();
                assert_eq!(named, files, "{found}");
            }
        }
    }

    #[test]
    fn what_was_sent_is_written_before_the_space_is_asked_for() {
        let rig = Rig::new("sync");
        let phone = rig.phone(CONNECTED, PLENTY, "");
        phone.after(false, &always).unwrap();
        assert!(!rig.asked().contains("sync"), "{}", rig.asked());
        phone.after(true, &always).unwrap();
        assert!(rig.asked().contains("sync"), "{}", rig.asked());
        // One that needs too long for that is asked once more without.
        let phone = rig.phone(
            CONNECTED,
            &format!("case \"$*\" in *sync*) exit 1;; esac; {LITTLE}"),
            "",
        );
        assert_eq!(phone.after(true, &always), Err(Trouble::PhoneFull));
    }

    #[test]
    fn a_full_phone_gets_no_copy_and_one_that_is_gone_is_left_to_the_engine() {
        let rig = Rig::new("before");
        for (df, trouble) in [
            (PLENTY, Ok(())),
            (LITTLE, Err(Trouble::PhoneFull)),
            ("exit 1", Ok(())),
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
            assert!(phone.after(true, &is_wanted).is_err());
        });
        assert!(since.elapsed() < Duration::from_secs(2));
        // Nobody did.
        assert_eq!(phone.after(true, &always), Err(Trouble::NotConnected));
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
        // A file that never ends does not hold up a goal for good: more than this is never copied.
        part.write_all(&[0; 1000]).unwrap();
        let large = phone.look();
        part.write_all(&[0; 1000]).unwrap();
        assert_eq!(phone.look().signs[0], large.signs[0]);
        assert!(large.signs[0].is_some());

        // Another program puts files into the folder.
        fs::write(rig.part().with_file_name("photo.jpg"), "x").unwrap();
        assert_eq!(phone.look().signs[0], large.signs[0]);

        there("2");
        let look = phone.look();
        assert_ne!(look.signs[1], large.signs[1]);
        assert!(rig.asked().contains(".plan6-part"));
        // It does not answer just now, which is no sign.
        let gone = rig.phone(CONNECTED, "exit 1", "").look();
        assert_eq!((&gone.signs[1], gone.trouble), (&None, None));
        // It is there, so perhaps it is only slow.
        assert!(gone.is_unsure && !look.is_unsure);
        assert!(!rig.phone("exit 1", "exit 1", "").look().is_unsure);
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
        // Another program puts files there.
        fs::write(there.join("photo.jpg"), "x").unwrap();
        assert_eq!(phone.look().signs[1], more);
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
        assert_eq!(phone.doubtful(&always), [""; 0], "not there");
        phone.on_phone = "DCIM/Camera".into();
        fs::write(there.join("whole"), [1; 300_000]).unwrap();
        fs::write(there.join("small"), "x").unwrap();
        // More than it has on the disk, which is what a full phone leaves behind.
        for name in ["cut", "it's a  \\n cut"] {
            let cut = File::create(there.join(name)).unwrap();
            cut.set_len(400_000).unwrap();
        }
        assert_eq!(phone.doubtful(&always), [""; 0], "too large to be copied");
        phone.most = 500_000_000;
        let mut named = phone.doubtful(&always);
        named.sort();
        assert_eq!(named, ["a b/cut", "a b/it's a  \\n cut"]);
        let space = phone.free_there(true, &always).unwrap().unwrap();
        let real = free_here(&rig.0).unwrap();
        assert!(space.abs_diff(real) < 1_000_000_000, "{space} {real}");
    }
}
