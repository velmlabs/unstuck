//! Copies files with a real Android phone and the engine built in `computer-use/target`, while that engine is connected
//! to the same phone. It only touches a folder of its own below `Unstuck` on the phone, and removes it at the end.
//!
//! `UNSTUCK_TEST_PHONE=<serial> cargo test --test storage_phone -- --ignored`, with `adb` on the path.

use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use unstuck_desktop_lib::computer_use::CuSpawn;
use unstuck_desktop_lib::cu_copy::record::Record;
use unstuck_desktop_lib::cu_copy::sides::Both;
use unstuck_desktop_lib::cu_copy::{Copied, Copies, CopyError, Job};

const PATIENCE: Duration = Duration::from_secs(60);

struct Rig {
    serial: String,
    program: PathBuf,
    /// Everything of this test on this computer.
    dir: PathBuf,
    /// The shared folder below the storage of the phone, which is also its name below `dir`.
    shared: String,
    host: Option<Child>,
}

impl Rig {
    fn new(serial: String) -> Self {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let program = repo.join("computer-use/target/release/plan6");
        assert!(program.is_file(), "build the engine first");
        let name = format!("storage-test-{}", std::process::id());
        let dir = std::env::temp_dir().join(&name);
        let shared = format!("Unstuck/{name}");
        fs::create_dir_all(dir.join(&shared)).unwrap();
        let rig = Self {
            serial,
            program,
            dir,
            shared,
            host: None,
        };
        let driver = repo.join("computer-use/android/driver/bin/driver.jar");
        rig.settings("plan6", &rig.dir.join("runs"), &driver, "");
        let files = format!(
            "[files]\nfolder = {:?}\nfolders = [{:?}]\nmax_mb = 5\n",
            rig.dir, rig.shared
        );
        // As the app does it: with a folder of its own, or the engine that is connected would be in the way.
        rig.settings("copy", &rig.dir.join("copy"), &driver, &files);
        rig
    }

    fn settings(&self, name: &str, runs: &Path, driver: &Path, files: &str) {
        let text = format!(
            "runs = {runs:?}\ndriver = {driver:?}\n[phone]\nconnect = \"adb\"\nserial = {:?}\n\
             [planner]\napi = \"openai\"\nurl = \"http://127.0.0.1:1/v1\"\nmodel = \"none\"\nkey_env = \"NONE\"\n\
             price_in = 0.1\nprice_out = 0.1\n\
             [decider]\nurl = \"http://127.0.0.1:1\"\nmodel = \"none\"\nkey_env = \"NONE\"\nprice_in = 0.1\n\
             [rules]\napps = [\"none\"]\nmax_steps = 5\nmax_dollars = 1.0\n{files}",
            self.serial
        );
        fs::write(self.toml(name), text).unwrap();
    }

    fn toml(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.toml"))
    }

    /// Returns once the engine has reached the phone.
    fn connect(&mut self) {
        let mut host = Command::new(&self.program)
            .arg("--config")
            .arg(self.toml("plan6"))
            .arg("host")
            .env("NONE", "none")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let said = BufReader::new(host.stdout.take().unwrap());
        self.host = Some(host);
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in said.lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
        let end = Instant::now() + PATIENCE;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = rx.recv_timeout(left).expect("the engine gets ready");
            let ev: Value = serde_json::from_str(&line).unwrap_or_default();
            assert_ne!(ev["t"], "error", "{line}");
            if ev["t"] == "status" && ev["state"] == "ready" {
                return;
            }
        }
    }

    fn is_connected(&mut self) -> bool {
        let host = self.host.as_mut().unwrap();
        host.try_wait().unwrap().is_none()
    }

    fn copy(&self) -> Copied {
        self.try_copy().unwrap()
    }

    fn try_copy(&self) -> Result<Copied, CopyError> {
        let spawn = CuSpawn {
            program: self.program.clone(),
            args: vec![
                "--config".into(),
                self.toml("copy").to_str().unwrap().into(),
                "files".into(),
            ],
            env: vec![],
            path: std::env::var_os("PATH"),
            serial: Some(self.serial.clone()),
            blocked: Vec::new,
            log: None,
            runs: None,
            state: self.dir.join("state"),
        };
        let sides = Both {
            adb: "adb".into(),
            here: self.here(""),
            serial: self.serial.clone(),
            on_phone: self.shared.clone(),
            most: 5_000_000,
        };
        let job = Job {
            spawn,
            sides: Arc::new(sides),
            record: Record::begin(&self.dir.join("copy"), true).unwrap(),
        };
        Arc::new(Copies::default()).run("phone", job)
    }

    fn here(&self, name: &str) -> PathBuf {
        self.dir.join(&self.shared).join(name)
    }

    fn there(&self, name: &str) -> String {
        format!("/sdcard/{}/{name}", self.shared)
    }

    /// In a shell of the phone.
    fn shell(&self, command: &str) -> String {
        let mut adb = Command::new("adb");
        let out = adb.args(["-s", &self.serial, "shell", command]).output();
        String::from_utf8(out.expect("adb is on the path").stdout).unwrap()
    }

    fn read_there(&self, name: &str) -> String {
        self.shell(&format!("cat '{}'", self.there(name)))
    }

    fn write_there(&self, name: &str, text: &str) {
        self.shell(&format!("printf %s '{text}' > '{}'", self.there(name)));
    }

    fn names_here(&self) -> Vec<String> {
        let entries = fs::read_dir(self.here("")).unwrap();
        let name = |entry: fs::DirEntry| entry.file_name().into_string().unwrap();
        let mut names: Vec<_> = entries.map(|entry| name(entry.unwrap())).collect();
        names.sort();
        names
    }

    fn names_there(&self) -> Vec<String> {
        let listed = self.shell(&format!("ls -A '{}'", self.there("")));
        let mut names: Vec<_> = listed.lines().map(String::from).collect();
        names.sort();
        names
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        if let Some(mut host) = self.host.take() {
            let _ = host.kill();
            let _ = host.wait();
        }
        self.shell(&format!("rm -r '/sdcard/{}'", self.shared));
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn counts(copied: &Copied) -> (u32, u32, u32) {
    assert!(copied.skipped.is_empty(), "{copied:?}");
    (copied.to_phone, copied.from_phone, copied.kept_both)
}

#[test]
#[ignore = "needs a phone: UNSTUCK_TEST_PHONE=<serial>"]
fn files_go_both_ways_while_the_engine_is_connected() {
    let serial = std::env::var("UNSTUCK_TEST_PHONE").expect("UNSTUCK_TEST_PHONE names a serial");
    let mut rig = Rig::new(serial);
    rig.connect();

    // Android looks at the name of a picture, not at what is in it.
    let photo = "cangkir baru ☕.jpg";
    fs::write(rig.here(photo), "a photo").unwrap();
    fs::write(rig.here("both.txt"), "first").unwrap();
    assert_eq!(counts(&rig.copy()), (2, 0, 0));
    assert_eq!(rig.read_there(photo), "a photo");
    let list = "content query --uri content://media/external/images/media --projection relative_path:_display_name";
    let listed = |rig: &Rig| {
        let rows = rig.shell(list);
        rows.lines()
            .any(|row| row.contains(&rig.shared) && row.contains(photo))
    };
    let end = Instant::now() + PATIENCE;
    while !listed(&rig) {
        assert!(Instant::now() < end, "the photo is in no list of the phone");
        thread::sleep(Duration::from_millis(200));
    }

    rig.write_there("from the phone.txt", "hello");
    assert_eq!(counts(&rig.copy()), (0, 1, 0));
    let arrived = fs::read_to_string(rig.here("from the phone.txt")).unwrap();
    assert_eq!(arrived, "hello");

    // Of another length each, and here with a time that is new for sure.
    fs::write(rig.here("both.txt"), "changed here").unwrap();
    let later = SystemTime::now() + Duration::from_secs(5);
    let file = File::options().write(true).open(rig.here("both.txt"));
    file.unwrap().set_modified(later).unwrap();
    rig.write_there("both.txt", "changed on the phone");
    assert_eq!(rig.copy().kept_both, 1);
    for (name, text) in [
        ("both.txt", "changed here"),
        ("both (phone).txt", "changed on the phone"),
    ] {
        assert_eq!(fs::read_to_string(rig.here(name)).unwrap(), text);
        assert_eq!(rig.read_there(name), text);
    }

    // Nothing is deleted, and nothing comes back.
    fs::remove_file(rig.here(photo)).unwrap();
    rig.shell(&format!("rm '{}'", rig.there("from the phone.txt")));
    for _ in 0..2 {
        assert_eq!(counts(&rig.copy()), (0, 0, 0));
    }
    let both = ["both (phone).txt", "both.txt"];
    assert_eq!(rig.names_here(), [both[0], both[1], "from the phone.txt"]);
    assert_eq!(rig.names_there(), [both[0], both[1], photo]);
    assert!(rig.is_connected());
}
