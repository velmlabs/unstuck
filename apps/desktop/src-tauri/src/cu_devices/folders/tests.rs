use std::collections::VecDeque;
use std::future::Future;
use std::sync::mpsc::channel;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::json;
use tauri::async_runtime::block_on;
use tauri::Listener;

#[cfg(target_os = "linux")]
use super::super::tests::{adb_of, real_engine};
#[cfg(unix)]
use super::super::tests::{has_node, Page};
use super::super::tests::{save_phone, save_storage, PHONE};
use super::*;
use crate::computer_use::{lock, CU_EVENT_NAME};
use crate::cu_storage::tests::Hanging;
#[cfg(unix)]
use crate::cu_storage::{IS_MEDIA, IS_SHARED};
use crate::test_app::{until, TestApp};

const OTHER: &str = "phone-0000000b";
const KEYS: &str = "This folder cannot be shared: programs keep passwords and keys there.";
const TWICE: &str =
    "Another phone already uses this folder, or one inside or around it. Choose another folder.";
const SHARED_IN_DROPBOX: &str = "This folder is in Dropbox. Files that come from the phone are uploaded there too, and appear on your other devices. Files that are only in the cloud may be downloaded first.";
const MEDIA_IN_DROPBOX: &str = "This folder is in Dropbox. Photos and videos that are only in the cloud may be downloaded when the agent looks through them.";

/// A person who answers at once.
#[derive(Default)]
struct Person {
    /// What each window gets, `None` when it is closed. One that is not expected is an error.
    picks: Mutex<VecDeque<Option<PathBuf>>>,
    says: Mutex<VecDeque<bool>>,
    asked: Mutex<Vec<String>>,
    /// Happens while a window is open.
    meanwhile: Option<Box<dyn Fn() + Send + Sync>>,
}

impl Person {
    fn picks(folder: &Path) -> Self {
        Self {
            picks: Mutex::new([Some(folder.to_path_buf())].into()),
            ..Self::default()
        }
    }

    fn says(self, use_it: bool) -> Self {
        lock(&self.says).push_back(use_it);
        self
    }

    fn while_open(mut self, happens: impl Fn() + Send + Sync + 'static) -> Self {
        self.meanwhile = Some(Box::new(happens));
        self
    }

    fn asked(&self) -> Vec<String> {
        lock(&self.asked).clone()
    }

    fn happens(&self) {
        self.meanwhile.iter().for_each(|happens| happens());
    }
}

impl Dialogs for Person {
    fn pick(&self, _: &str, answer: Answer<Option<PathBuf>>) {
        let folder = lock(&self.picks).pop_front().expect("no window");
        self.happens();
        // As the plugin does it.
        std::thread::spawn(move || answer(folder));
    }

    fn ask(&self, question: String, answer: Answer<bool>) {
        lock(&self.asked).push(question);
        let says = lock(&self.says).pop_front().expect("no question");
        self.happens();
        std::thread::spawn(move || answer(says));
    }
}

fn nobody() -> Person {
    Person::default()
}

/// A home folder of its own that goes away with the test.
struct Home(PathBuf);

impl Home {
    fn new(app: &TestApp, name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("chooses {name} é {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let home = std::fs::canonicalize(dir).unwrap();
        app.manage(Places {
            home: home.clone(),
            app_data: app.data_dir.clone(),
            state: app.data_dir.join("computer-use-state"),
        });
        Self(home)
    }

    fn make(&self, path: &str) -> PathBuf {
        let folder = self.0.join(path);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The app with two phones that are switched off, so that no engine is needed.
struct Rig {
    app: TestApp,
    home: Home,
}

impl Rig {
    fn new(name: &str) -> Self {
        let app = TestApp::new(name);
        let home = Home::new(&app, name);
        save_phone(&app.data_dir, PHONE, false);
        save_phone(&app.data_dir, OTHER, false);
        give_media_consent(&app.data_dir).unwrap();
        Self { app, home }
    }

    fn storage(&self, id: &str) -> Storage {
        let list = Phones::load(&self.app.data_dir).unwrap();
        list.get(id).unwrap().storage.clone()
    }

    fn set(&self, shared: Option<Shared>, media: &[&Path]) {
        let media = media.iter().map(|folder| folder.to_path_buf()).collect();
        save_storage(&self.app.data_dir, PHONE, Storage { shared, media });
    }

    fn file(&self) -> Vec<u8> {
        std::fs::read(self.app.data_dir.join(PHONES_FILE)).unwrap()
    }

    fn share(&self, on: bool, person: &Person) -> Result<bool, String> {
        block_on(share(&self.app, PHONE.into(), on, person))
    }

    fn choose(&self, person: &Person) -> Result<bool, String> {
        block_on(choose_shared(&self.app, PHONE.into(), person))
    }

    fn on_phone(&self, name: &str) -> Result<bool, String> {
        let change = Change::OnPhone(name.into());
        block_on(change_shared(&self.app, PHONE, &nobody(), change))
    }

    fn add(&self, person: &Person) -> Result<bool, String> {
        block_on(add_media(&self.app, PHONE.into(), person))
    }
}

fn shared(parent: &Path, on: bool) -> Shared {
    Shared {
        on,
        parent: parent.into(),
        on_phone: "Unstuck".into(),
    }
}

/// The answers of all commands for `id`, with a person who picks `folder`.
fn all(app: &TestApp, id: &str, folder: &Path) -> Vec<Result<(), String>> {
    fn done<T>(work: impl Future<Output = Result<T, String>>) -> Result<(), String> {
        block_on(work).map(drop)
    }
    let picks = || Person::picks(folder);
    let on_phone = Change::OnPhone("DCIM".into());
    vec![
        done(share(app, id.into(), true, &nobody())),
        done(share(app, id.into(), false, &nobody())),
        done(choose_shared(app, id.into(), &picks())),
        done(change_shared(app, id, &nobody(), on_phone)),
        done(add_media(app, id.into(), &picks())),
        remove_media(app, id, 0, &folder.to_string_lossy()),
        done(check_again(app, id.into())),
        copy_now(app, id),
        open_shared(app, id, |_| panic!("opened")),
    ]
}

#[test]
fn only_phones_in_the_list_have_folders() {
    let rig = Rig::new("unknown");
    let before = rig.file();
    for id in [HERE, "phone-0000000c", "../x"] {
        for answer in all(&rig.app, id, &rig.home.make("Pictures")) {
            assert_eq!(answer, Err(NO_DEVICE.into()), "{id}");
        }
    }
    assert_eq!(rig.file(), before);
}

#[test]
fn nothing_is_changed_during_a_goal_or_a_copy() {
    let rig = Rig::new("busy");
    let pictures = rig.home.make("Pictures");
    rig.set(Some(shared(&pictures, true)), &[&pictures]);
    let before = rig.file();
    let engines = rig.app.state::<CuEngines>();
    let refused = |why: &str| {
        // The last two are no changes.
        for answer in &all(&rig.app, PHONE, &pictures)[..7] {
            assert_eq!(answer, &Err(why.into()));
        }
        assert_eq!(rig.file(), before);
    };
    let copy = engines.copies().begin(PHONE).unwrap();
    refused("Wait until the files are copied.");
    // The one before a goal is a part of that.
    engines
        .engine(PHONE)
        .record(&json!({ "t": "status", "state": "agent", "goal": "x" }));
    refused("Wait until the agent is done.");
    engines.engine(PHONE).record(&json!({ "t": "result" }));
    drop(copy);
    let status = |state: &str| json!({ "t": "status", "state": state, "goal": "x" });
    engines.engine(PHONE).record(&status("agent"));
    refused("Wait until the agent is done.");
    engines.engine(PHONE).record(&json!({ "t": "result" }));

    // One that begins while a window is open.
    let app = (*rig.app).clone();
    let goal = move || {
        let engine = app.state::<CuEngines>().engine(PHONE);
        engine.record(&json!({ "t": "status", "state": "agent", "goal": "x" }));
    };
    let videos = rig.home.make("Videos");
    let person = || Person::picks(&videos).while_open(goal.clone());
    assert_eq!(rig.choose(&person()), Err(BUSY.into()));
    engines.engine(PHONE).record(&json!({ "t": "result" }));
    assert_eq!(rig.add(&person()), Err(BUSY.into()));
    assert_eq!(rig.file(), before);
    // The other phone does not matter.
    let person = Person::picks(&rig.home.make("Other"));
    let other = block_on(choose_shared(&rig.app, OTHER.into(), &person));
    assert_eq!(other, Ok(true));
}

#[test]
fn a_refused_or_closed_choice_changes_nothing() {
    let rig = Rig::new("refused");
    let (ssh, taken) = (rig.home.make(".ssh"), rig.home.make("taken"));
    let mine = rig.home.make("mine");
    rig.set(Some(shared(&mine, true)), &[&mine]);
    let other = Storage {
        // Off counts too: it may be turned on again.
        shared: Some(shared(&taken, false)),
        media: vec![],
    };
    save_storage(&rig.app.data_dir, OTHER, other);
    let before = rig.file();
    let closed = Person {
        picks: Mutex::new([None, None].into()),
        ..Person::default()
    };
    assert_eq!(rig.choose(&closed), Ok(false));
    assert_eq!(rig.add(&closed), Ok(false));
    let keys = || Err(KEYS.to_string());
    assert_eq!(rig.choose(&Person::picks(&ssh)), keys());
    assert_eq!(rig.add(&Person::picks(&ssh)), keys());
    assert_eq!(rig.choose(&Person::picks(&taken)), Err(TWICE.into()));
    #[cfg(unix)]
    {
        let link = rig.home.0.join("link");
        std::os::unix::fs::symlink(&taken, &link).unwrap();
        assert_eq!(rig.choose(&Person::picks(&link)), Err(TWICE.into()));
    }
    let gone = rig.home.0.join("gone");
    for answer in [
        rig.choose(&Person::picks(&gone)),
        rig.add(&Person::picks(&gone)),
    ] {
        assert!(answer.unwrap_err().contains("is not there"));
    }
    let slow = rig.home.make("dead disk");
    let _hanging = Hanging::new(&slow);
    let no_answer = rig.add(&Person::picks(&slow)).unwrap_err();
    assert!(no_answer.contains("does not answer"), "{no_answer}");
    for name in ["Android", "../x", "", "a/b/c/d"] {
        assert!(rig.on_phone(name).unwrap_err().contains("on the phone"));
    }
    assert_eq!(rig.file(), before);
}

#[test]
fn the_folder_that_is_offered_first_is_shared_with_one_click() {
    let rig = Rig::new("first");
    assert_eq!(rig.share(true, &nobody()), Ok(true));
    let offered = rig.home.0.join("Unstuck").join(format!("Phone {PHONE}"));
    assert_eq!(rig.storage(PHONE).shared, Some(shared(&offered, true)));
    assert!(offered.is_dir());
    // The name on the phone is the last part here too.
    assert_eq!(rig.on_phone("DCIM/Camera"), Ok(true));
    let now = rig.storage(PHONE).shared.unwrap();
    assert_eq!(now.here(), offered.join("DCIM").join("Camera"));
    assert!(now.on);
    assert_eq!(rig.share(false, &nobody()), Ok(true));
    let off = Shared { on: false, ..now };
    assert_eq!(rig.storage(PHONE).shared, Some(off));

    // Another phone that has it already.
    let left = rig.home.0.join("Unstuck").join(format!("Phone {OTHER}"));
    let mine = Storage {
        shared: Some(shared(&left, false)),
        media: vec![],
    };
    save_storage(&rig.app.data_dir, PHONE, mine);
    let person = nobody();
    let taken = block_on(share(&rig.app, OTHER.into(), true, &person));
    assert_eq!(taken, Err(TWICE.into()));
    assert_eq!(rig.storage(OTHER), Storage::default());
    assert!(!left.exists());
}

#[test]
fn a_chosen_folder_stays_off_or_on_and_is_stored_with_links_followed() {
    let rig = Rig::new("chosen");
    let photos = rig.home.make("Photos");
    let picked = if cfg!(unix) {
        let link = rig.home.0.join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&photos, &link).unwrap();
        link
    } else {
        photos.clone()
    };
    assert_eq!(rig.choose(&Person::picks(&picked)), Ok(true));
    assert_eq!(rig.storage(PHONE).shared, Some(shared(&photos, false)));
    assert_eq!(rig.share(true, &nobody()), Ok(true));
    let videos = rig.home.make("Videos");
    assert_eq!(rig.choose(&Person::picks(&videos)), Ok(true));
    assert_eq!(rig.storage(PHONE).shared, Some(shared(&videos, true)));
    assert_eq!(rig.add(&Person::picks(&picked)), Ok(true));
    assert_eq!(rig.storage(PHONE).media, [photos]);
}

/// Notes about what was copied before, as the engine keeps them.
fn note_a_copy(rig: &Rig) -> PathBuf {
    let copy = engine_dir(&rig.app.data_dir, PHONE).join("copy");
    std::fs::create_dir_all(&copy).unwrap();
    let notes = copy.join("files-phone-serial.json");
    std::fs::write(&notes, "{}").unwrap();
    notes
}

#[test]
fn what_was_copied_before_is_forgotten_with_the_folder() {
    let rig = Rig::new("forgotten");
    let (first, second) = (rig.home.make("first"), rig.home.make("second"));
    assert_eq!(rig.choose(&Person::picks(&first)), Ok(true));
    type Change<'a> = &'a dyn Fn() -> Result<bool, String>;
    let changes: [(&str, Change); 2] = [
        ("here", &|| rig.choose(&Person::picks(&second))),
        ("on the phone", &|| rig.on_phone("DCIM")),
    ];
    for (what, change) in changes {
        let notes = note_a_copy(&rig);
        assert_eq!(change(), Ok(true), "{what}");
        assert!(!notes.exists(), "{what}");
    }
    // The same folders again: a file that was deleted on one side must not come back.
    let notes = note_a_copy(&rig);
    for on in [true, false, true] {
        assert_eq!(rig.share(on, &nobody()), Ok(true));
        assert!(notes.exists(), "{on}");
    }
}

#[test]
fn a_folder_is_not_changed_when_the_last_copy_cannot_be_forgotten() {
    let rig = Rig::new("not forgotten");
    rig.set(Some(shared(&rig.home.make("first"), false)), &[]);
    let notes = note_a_copy(&rig);
    // Not even an administrator can delete this like a file.
    std::fs::remove_file(&notes).unwrap();
    std::fs::create_dir(&notes).unwrap();
    let before = rig.file();
    let refused = || Err(NOT_FORGOTTEN.to_string());
    let second = rig.home.make("second");
    assert_eq!(rig.choose(&Person::picks(&second)), refused());
    assert_eq!(rig.on_phone("DCIM"), refused());
    assert_eq!(rig.file(), before);
}

/// The app with the engine from `computer-use`, and a phone that is a folder of this computer.
#[cfg(target_os = "linux")]
struct RealRig {
    rig: Rig,
    phone: PathBuf,
}

#[cfg(target_os = "linux")]
impl RealRig {
    fn new(name: &str) -> Option<Self> {
        let program = real_engine()?;
        let rig = Rig::new(name);
        let phone = rig.home.make("phone");
        let adb = rig.app.data_dir.join("adb");
        crate::test_app::script(&adb, &adb_of(&phone));
        rig.app.manage(Tools {
            program,
            driver: rig.app.data_dir.join(DRIVER),
            adb,
        });
        Some(Self { rig, phone })
    }

    fn copy(&self) -> crate::cu_copy::Copied {
        let job = prepare_copy(&self.rig.app, PHONE).unwrap().unwrap();
        let engines = self.rig.app.state::<CuEngines>();
        engines.copies().run(PHONE, job).unwrap()
    }
}

/// With a time, so that no two of them look the same by chance.
#[cfg(target_os = "linux")]
fn write(file: &Path, text: &str, seconds: u64) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
    let time = std::time::UNIX_EPOCH + Duration::from_secs(seconds);
    let file = std::fs::File::options().write(true).open(file).unwrap();
    file.set_modified(time).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_that_was_deleted_stays_deleted_after_sharing_was_off() {
    let Some(real) = RealRig::new("real off") else {
        return;
    };
    let RealRig { rig, phone } = &real;
    let first = rig.home.make("first");
    assert_eq!(rig.choose(&Person::picks(&first)), Ok(true));
    assert_eq!(rig.share(true, &nobody()), Ok(true));
    write(&first.join("Unstuck/a.txt"), "a", 1_000);
    write(&first.join("Unstuck/b.txt"), "b", 1_000);
    real.copy();
    std::fs::remove_file(phone.join("Unstuck/a.txt")).unwrap();
    std::fs::remove_file(first.join("Unstuck/b.txt")).unwrap();
    assert_eq!(rig.share(false, &nobody()), Ok(true));
    assert_eq!(rig.share(true, &nobody()), Ok(true));
    let copied = real.copy();
    assert_eq!(copied, crate::cu_copy::Copied::default());
    assert!(!phone.join("Unstuck/a.txt").exists());
    assert!(!first.join("Unstuck/b.txt").exists());
}

/// The words are the engine's own, and what it copied before that stays known.
#[cfg(target_os = "linux")]
#[test]
fn a_file_that_does_not_fit_is_said_and_the_next_copy_goes_on_from_there() {
    let Some(real) = RealRig::new("real full") else {
        return;
    };
    let RealRig { rig, phone } = &real;
    let here = rig.home.make("first").join("Unstuck");
    assert_eq!(rig.choose(&Person::picks(here.parent().unwrap())), Ok(true));
    assert_eq!(rig.share(true, &nobody()), Ok(true));
    write(&here.join("a.txt"), "a", 1_000);
    let film = std::fs::File::create(here.join("film.mp4")).unwrap();
    film.set_len(60_000_000).unwrap();
    let df = rig.app.data_dir.join("df");
    crate::test_app::script(
        &df,
        "echo Filesystem 1K-blocks Used Available Use% Mounted on; echo /dev/fuse 9 9 146485 99% /",
    );
    let adb = format!(
        "PATH='{}':\"$PATH\"\n{}",
        rig.app.data_dir.display(),
        adb_of(phone)
    );
    crate::test_app::script(&rig.app.data_dir.join("adb"), &adb);
    let job = prepare_copy(&rig.app, PHONE).unwrap().unwrap();
    let engines = rig.app.state::<CuEngines>();
    let Err(crate::cu_copy::CopyError::Failed(said)) = engines.copies().run(PHONE, job) else {
        panic!("it was copied");
    };
    let plain = crate::cu_copy::trouble(&said).map(|why| why.text());
    assert_eq!(
        plain.as_deref(),
        Some("The phone does not have enough space for the next file: 160 MB must be free, and 150 MB is. Make space on it and try once more."),
        "{said}"
    );
    assert!(phone.join("Unstuck/a.txt").exists() && !phone.join("Unstuck/film.mp4").exists());

    std::fs::remove_file(df).unwrap();
    std::fs::remove_file(phone.join("Unstuck/a.txt")).unwrap();
    assert_eq!(real.copy().to_phone, 1, "only the film");
    assert!(!phone.join("Unstuck/a.txt").exists(), "it was deleted");
}

#[cfg(target_os = "linux")]
#[test]
fn another_folder_gets_all_files_and_loses_none_of_its_own() {
    let Some(real) = RealRig::new("real change") else {
        return;
    };
    let RealRig { rig, phone } = &real;
    let (first, second) = (rig.home.make("first"), rig.home.make("second"));
    assert_eq!(rig.choose(&Person::picks(&first)), Ok(true));
    assert_eq!(rig.share(true, &nobody()), Ok(true));
    let there = phone.join("Unstuck");
    write(&there.join("photo.jpg"), "a photo", 1_000);
    write(&first.join("Unstuck/notes.txt"), "new notes", 2_000);
    real.copy();
    write(&second.join("Unstuck/notes.txt"), "old", 500);
    assert_eq!(rig.choose(&Person::picks(&second)), Ok(true));
    let copied = real.copy();
    let read = |file: PathBuf| std::fs::read_to_string(file).unwrap_or_default();
    let here = second.join("Unstuck");
    assert_eq!(read(here.join("photo.jpg")), "a photo", "{copied:?}");
    for side in [&here, &there] {
        assert_eq!(read(side.join("notes.txt")), "old");
        assert_eq!(read(side.join("notes (phone).txt")), "new notes");
    }
    assert_eq!(read(first.join("Unstuck/notes.txt")), "new notes");

    // The same when the settings were changed in another way: another phone, and folder, than in the last copy.
    write(&second.join("Unstuck/notes.txt"), "newest", 3_000);
    real.copy();
    write(&first.join("Unstuck/notes.txt"), "older", 600);
    let mut list = Phones::load(&rig.app.data_dir).unwrap();
    list.get_mut(PHONE).unwrap().storage.shared = Some(shared(&first, true));
    list.save(&rig.app.data_dir).unwrap();
    real.copy();
    assert_eq!(read(there.join("notes.txt")), "older");
    assert_eq!(read(first.join("Unstuck/notes (phone).txt")), "new notes");
    assert_eq!(read(first.join("Unstuck/notes (phone 2).txt")), "newest");
}

/// In the engine's own words, so that a new one of it with others is noticed.
#[cfg(target_os = "linux")]
#[test]
fn links_and_names_that_differ_only_in_capitals_are_told_in_plain_words() {
    let Some(real) = RealRig::new("real twins") else {
        return;
    };
    let RealRig { rig, phone } = &real;
    let here = rig.home.make("first").join("Unstuck");
    let there = phone.join("Unstuck");
    assert_eq!(rig.choose(&Person::picks(here.parent().unwrap())), Ok(true));
    assert_eq!(rig.share(true, &nobody()), Ok(true));
    write(&here.join("A.txt"), "a", 1_000);
    write(&there.join("a.txt"), "b", 1_000);
    write(&here.join("d/x.txt"), "x", 1_000);
    write(&here.join("y.txt"), "y", 1_000);
    std::os::unix::fs::symlink("/nowhere", there.join("d")).unwrap();
    std::fs::create_dir(there.join("y.txt")).unwrap();
    let copied = real.copy();
    let plain = |said: &String| {
        let (_, why) = crate::cu_copy::odd_reason(said).unwrap();
        crate::cu_copy::left_out_because(why).unwrap_or_else(|| panic!("{said}"))
    };
    let why: Vec<String> = copied.skipped.iter().map(plain).collect();
    let has = |part: &str| why.iter().filter(|why| why.contains(part)).count();
    assert_eq!(why.len(), 4, "{copied:?}");
    assert_eq!(has("rename this file"), 2);
    assert_eq!(has("through links"), 1);
    assert_eq!(has("in its place"), 1);

    // The lines that a stopped copy left count only together with the record. Alone they say nothing, so a file that was
    // deleted here comes back, and nothing is lost.
    write(&here.join("z.txt"), "z", 1_000);
    real.copy();
    let notes = engine_dir(&rig.app.data_dir, PHONE).join("copy");
    let files = std::fs::read_dir(notes).unwrap().flatten();
    let notes = files
        .map(|file| file.path())
        .find(|file| file.extension().is_some_and(|end| end == "json"))
        .unwrap();
    let noted: Value = serde_json::from_slice(&std::fs::read(&notes).unwrap()).unwrap();
    let z = &noted["known"]["Unstuck"]["z.txt"];
    assert!(z.is_object() || z.is_array(), "{noted}");
    let lines = format!(
        "{}\n{}\n",
        noted["folder"],
        json!(["Unstuck", "z.txt", z, false])
    );
    std::fs::write(notes.with_extension("lines"), lines).unwrap();
    std::fs::remove_file(&notes).unwrap();
    std::fs::remove_file(here.join("z.txt")).unwrap();
    assert_eq!(real.copy().from_phone, 1);
    assert_eq!(std::fs::read_to_string(here.join("z.txt")).unwrap(), "z");
    // Whatever is in its lines now, it is read with the new record.
    assert!(notes.exists());
    assert_eq!((real.copy().from_phone, real.copy().to_phone), (0, 0));

    // A shared folder that is a link itself.
    std::fs::rename(&there, phone.join("other")).unwrap();
    std::os::unix::fs::symlink(phone.join("other"), &there).unwrap();
    let job = prepare_copy(&rig.app, PHONE).unwrap().unwrap();
    let engines = rig.app.state::<CuEngines>();
    let Err(crate::cu_copy::CopyError::Failed(said)) = engines.copies().run(PHONE, job) else {
        panic!("it was copied");
    };
    let plain = crate::cu_copy::trouble(&said).map(|why| why.text());
    assert!(
        plain.is_some_and(|plain| plain.contains("is a link")),
        "{said}"
    );
}

#[test]
fn a_cloud_folder_is_used_only_after_the_person_was_told() {
    let rig = Rig::new("cloud");
    let photos = rig.home.make("Dropbox/Photos");
    let before = rig.file();
    let picks = |use_it| Person::picks(&photos).says(use_it);

    let person = picks(false);
    assert_eq!(rig.choose(&person), Ok(false));
    assert_eq!(person.asked(), [SHARED_IN_DROPBOX]);
    let person = picks(false);
    assert_eq!(rig.add(&person), Ok(false));
    assert_eq!(person.asked(), [MEDIA_IN_DROPBOX]);
    assert_eq!(rig.file(), before);

    assert_eq!(rig.choose(&picks(true)), Ok(true));
    let other = rig.home.make("Dropbox/Media");
    let person = Person::picks(&other).says(true);
    assert_eq!(rig.add(&person), Ok(true));
    let storage = rig.storage(PHONE);
    assert_eq!(storage.shared, Some(shared(&photos, false)));
    assert_eq!(storage.media, [other]);
    // Also when it is turned on: nobody knows whether it was in the cloud when it was chosen.
    let person = nobody().says(false);
    assert_eq!(rig.share(true, &person), Ok(false));
    assert_eq!(person.asked(), [SHARED_IN_DROPBOX]);
    assert!(!rig.storage(PHONE).shared.unwrap().on);
    assert_eq!(rig.share(true, &nobody().says(true)), Ok(true));
}

#[test]
fn a_name_on_the_phone_that_leads_into_the_cloud_is_asked_about() {
    let rig = Rig::new("cloud name");
    rig.set(Some(shared(&rig.home.make("Stuff"), true)), &[]);
    let before = rig.file();
    let rename = |name: &str, person: &Person| {
        let change = Change::OnPhone(name.into());
        block_on(change_shared(&rig.app, PHONE, person, change))
    };
    let person = nobody().says(false);
    assert_eq!(rename("Dropbox", &person), Ok(false));
    assert_eq!(person.asked(), [SHARED_IN_DROPBOX]);
    assert_eq!(rig.file(), before);
    // Not beside another window of the system.
    let only = OnlyOne::begin(&rig.app).unwrap();
    assert_eq!(rename("Dropbox", &nobody()), Ok(false));
    drop(only);
    assert_eq!(rename("Dropbox", &nobody().says(true)), Ok(true));
    // The same service, another one, and none.
    assert_eq!(rename("Dropbox/a", &nobody()), Ok(true));
    let person = nobody().says(true);
    assert_eq!(rename("OneDrive", &person), Ok(true));
    assert!(person.asked()[0].starts_with("This folder is in OneDrive."));
    assert_eq!(rename("Unstuck", &nobody()), Ok(true));
}

#[test]
fn a_folder_that_does_not_say_whether_it_is_in_the_cloud_is_not_used() {
    let rig = Rig::new("slow cloud");
    let places = places(&rig.app).unwrap();
    let folder = rig.home.make("Photos");
    let _hanging = Hanging::new(&folder);
    let no_answer = cloud_sign(&folder, &places).unwrap_err();
    assert!(no_answer.contains("does not answer"), "{no_answer}");
}

/// The folder that the person knows of is the one that is saved. `Change::Folder` and media folders come from a link
/// that is `from` at the first look and `to` at the second.
#[cfg(unix)]
#[test]
fn a_folder_that_is_another_one_by_now_is_not_used() {
    let rig = Rig::new("another");
    let before = rig.file();
    let link = rig.home.0.join("link");
    let point = |to: &str| {
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(rig.home.make(to), &link).unwrap();
    };
    for (from, to) in [
        ("Dropbox/A", "Dropbox/B"),
        ("Plain A", "Plain B"),
        ("Plain A", "Dropbox/A"),
        ("Dropbox/A", "Plain A"),
    ] {
        let places = places(&rig.app).unwrap();
        let list = Phones::load(&places.app_data).unwrap();
        point(from);
        let change = Change::Folder(link.clone());
        let (_, seen) = change.look(&list, PHONE, &places, false).unwrap();
        let media = look_at_media(&list, &link, &places).unwrap();
        point(to);
        let saved = save_change(&rig.app, PHONE, &change, &seen);
        assert_eq!(saved, Err(CHANGED.into()), "{from} {to}");
        let saved = save_media(&rig.app, PHONE, &link, &media);
        assert_eq!(saved, Err(CHANGED.into()), "{from} {to}");
        assert_eq!(rig.file(), before);
        // As it was, it is saved.
        point(from);
        assert_eq!(change.look(&list, PHONE, &places, false).unwrap().1, seen);
        assert_eq!(look_at_media(&list, &link, &places).unwrap(), media);
    }
}

#[test]
fn another_name_on_the_phone_while_the_question_is_open_is_not_turned_on() {
    let rig = Rig::new("renamed");
    let photos = rig.home.make("Dropbox/Photos");
    rig.set(Some(shared(&photos, false)), &[]);
    let main = rig.app.window("main");
    let rename = move || {
        let renamed = cu_storage_phone_folder(main.clone(), PHONE.into(), "DCIM".into());
        assert_eq!(block_on(renamed), Ok(true));
    };
    // Not from within the runtime of the test.
    let rename = move || std::thread::scope(|s| s.spawn(&rename).join().unwrap());
    let person = nobody().says(true).while_open(rename);
    assert_eq!(rig.share(true, &person), Err(CHANGED.into()));
    let now = rig.storage(PHONE).shared.unwrap();
    assert_eq!((now.on, now.on_phone.as_str()), (false, "DCIM"));
}

#[test]
fn a_likely_cloud_folder_is_said_to_be_that() {
    let cloud = Cloud {
        name: "iCloud Drive",
        maybe: true,
    };
    assert!(shared_text(cloud).starts_with("This folder may be in iCloud Drive. Files that come"));
    assert!(media_text(cloud).starts_with("This folder may be in iCloud Drive. Photos and videos"));
}

#[cfg(unix)]
#[test]
fn the_folder_that_is_offered_first_can_be_in_the_cloud_too() {
    let rig = Rig::new("cloud first");
    let (dropbox, before) = (rig.home.make("Dropbox/Unstuck"), rig.file());
    std::os::unix::fs::symlink(&dropbox, rig.home.0.join("Unstuck")).unwrap();
    let person = nobody().says(false);
    assert_eq!(rig.share(true, &person), Ok(false));
    assert_eq!(person.asked(), [SHARED_IN_DROPBOX]);
    assert_eq!(rig.file(), before);
    assert_eq!(std::fs::read_dir(&dropbox).unwrap().count(), 0, "not made");
    assert_eq!(rig.share(true, &nobody().says(true)), Ok(true));
    let real = dropbox.join(format!("Phone {PHONE}"));
    assert_eq!(rig.storage(PHONE).shared, Some(shared(&real, true)));
}

/// What the person was told has to be true for what is saved.
#[cfg(unix)]
#[test]
fn a_folder_that_moves_into_the_cloud_while_a_window_is_open_is_not_used() {
    let rig = Rig::new("moves");
    let (cloud, before) = (rig.home.make("Dropbox/Photos"), rig.file());
    let picked = rig.home.0.join("link");
    let point = |to: &Path| {
        let _ = std::fs::remove_file(&picked);
        std::os::unix::fs::symlink(to, &picked).unwrap();
    };
    for add in [false, true] {
        point(&cloud);
        let (link, plain) = (picked.clone(), rig.home.make("Plain"));
        let asked = Mutex::new(false);
        let moves = move || {
            // Not while it is picked, but while the question is open.
            if std::mem::replace(&mut *lock(&asked), true) {
                std::fs::remove_file(&link).unwrap();
                std::os::unix::fs::symlink(&plain, &link).unwrap();
            }
        };
        let person = Person::picks(&picked).says(true).while_open(moves);
        let answer = if add {
            rig.add(&person)
        } else {
            rig.choose(&person)
        };
        assert_eq!(answer, Err(CHANGED.into()));
        assert_eq!(rig.file(), before);
    }
}

#[test]
fn the_first_media_folder_needs_an_agreement_of_its_own() {
    let app = TestApp::new("media consent");
    let home = Home::new(&app, "media consent");
    save_phone(&app.data_dir, PHONE, false);
    let add = |person: Person| block_on(add_media(&app, PHONE.into(), &person));
    let main = app.window("main");
    let agreed = || block_on(cu_storage_media_consent(main.clone()));
    assert_eq!(agreed(), Ok(false));
    // No window opens.
    assert_eq!(add(nobody()), Err(NO_MEDIA_CONSENT.into()));
    // It does not take the place of the other agreements, nor they of it.
    block_on(cu_give_consent(app.clone(), Kind::Phone)).unwrap();
    assert_eq!(agreed(), Ok(false));
    block_on(cu_storage_give_media_consent(main.clone())).unwrap();
    let list = Phones::load(&app.data_dir).unwrap();
    assert!(list.has_agreed() && list.complete);
    assert_eq!(list.media_consent_version, MEDIA_CONSENT_VERSION);
    assert!(!cu_settings::has_agreed(&app.data_dir));
    assert_eq!(add(Person::picks(&home.make("Pictures"))), Ok(true));
    assert_eq!(agreed(), Ok(true));
    // Who agreed to an older text is asked again.
    let mut list = Phones::load(&app.data_dir).unwrap();
    list.media_consent_version = MEDIA_CONSENT_VERSION - 1;
    list.save(&app.data_dir).unwrap();
    assert_eq!(add(nobody()), Err(NO_MEDIA_CONSENT.into()));
}

#[cfg(unix)]
#[test]
fn a_folder_is_never_both_shared_and_a_media_folder() {
    let rig = Rig::new("both");
    let phone = rig.home.make("Phone");
    let photos = rig.home.make("Phone/Unstuck/Photos");
    let other = rig.home.make("Other");
    let link = rig.home.0.join("link");
    std::os::unix::fs::symlink(&photos, &link).unwrap();
    let is_media = Err(IS_MEDIA.to_string());
    let is_shared = Err(IS_SHARED.to_string());

    // The one that is there first counts, on or off, also for another phone, and links are followed.
    for on in [true, false] {
        for sharing in [PHONE, OTHER] {
            let storage = Storage {
                shared: Some(shared(&phone, on)),
                media: vec![],
            };
            save_storage(&rig.app.data_dir, sharing, storage);
            let before = rig.file();
            for folder in [&photos, &link, &phone, &phone.join("Unstuck")] {
                assert_eq!(rig.add(&Person::picks(folder)), is_shared, "{folder:?}");
            }
            assert_eq!(rig.file(), before);
            save_storage(&rig.app.data_dir, sharing, Storage::default());
        }
    }
    for with_media in [PHONE, OTHER] {
        for media in [&photos, &phone] {
            let storage = |shared| Storage {
                shared,
                media: vec![media.clone()],
            };
            save_storage(&rig.app.data_dir, with_media, storage(None));
            let before = rig.file();
            assert_eq!(rig.choose(&Person::picks(&phone)), is_media, "{media:?}");
            assert_eq!(rig.file(), before);
            // One beside them.
            assert_eq!(rig.choose(&Person::picks(&other)), Ok(true));
            save_storage(&rig.app.data_dir, with_media, Storage::default());
            save_storage(&rig.app.data_dir, PHONE, Storage::default());
        }
    }
    // Both from before this was checked: nothing is copied, and the page says why.
    rig.set(Some(shared(&phone, true)), &[&photos]);
    let list = Phones::load(&rig.app.data_dir).unwrap();
    let places = places(&rig.app).unwrap();
    let refused = shared_of(&list.folders(), PHONE, &places).err();
    assert_eq!(refused, is_media.err());
}

#[test]
fn a_media_folder_is_kept_once_and_there_are_at_most_twenty() {
    let rig = Rig::new("twenty");
    for n in 0..MOST_MEDIA_FOLDERS {
        let folder = rig.home.make(&format!("Pictures/{n}"));
        assert_eq!(rig.add(&Person::picks(&folder)), Ok(true));
        if n < 2 {
            assert_eq!(rig.add(&Person::picks(&folder)), Ok(true));
        }
    }
    assert_eq!(rig.storage(PHONE).media.len(), 20);
    // No window opens.
    assert_eq!(rig.add(&nobody()), Err(TOO_MANY.into()));
    // One that another phone has is fine: it is only read.
    let person = Person::picks(&rig.home.make("Pictures/0"));
    let other = block_on(add_media(&rig.app, OTHER.into(), &person));
    assert_eq!(other, Ok(true));
}

#[test]
fn a_media_folder_is_removed_only_when_it_is_the_one_that_is_shown() {
    let rig = Rig::new("remove");
    let (here, gone) = (rig.home.make("here"), rig.home.0.join("gone"));
    rig.set(None, &[&gone, &here]);
    let remove = |index, folder: &Path| {
        let folder = folder.to_string_lossy();
        remove_media(&rig.app, PHONE, index, &folder)
    };
    let before = rig.file();
    for (index, folder) in [(0, &here), (1, &gone), (2, &here), (usize::MAX, &here)] {
        assert_eq!(remove(index, folder), Err(NOT_LISTED.into()));
    }
    assert_eq!(rig.file(), before);
    // Another one is missing.
    assert_eq!(remove(1, &here), Ok(()));
    assert_eq!(rig.storage(PHONE).media, std::slice::from_ref(&gone));
    // So is this one.
    assert_eq!(remove(0, &gone), Ok(()));
    assert!(rig.storage(PHONE).media.is_empty());
}

/// All that the windows are told from now on.
fn events(app: &TestApp) -> std::sync::mpsc::Receiver<Value> {
    let (tx, said) = channel();
    app.listen_any(CU_EVENT_NAME, move |e| {
        let _ = tx.send(serde_json::from_str(e.payload()).unwrap());
    });
    said
}

#[test]
fn a_folder_is_taken_away_also_when_the_engine_cannot_be_started() {
    let rig = Rig::new("no engine");
    if block_on(cu_support(rig.app.clone())).computer {
        eprintln!("skipped: this computer has an engine");
        return;
    }
    let mut list = Phones::load(&rig.app.data_dir).unwrap();
    list.get_mut(PHONE).unwrap().settings.enabled = true;
    list.save(&rig.app.data_dir).unwrap();
    let (gone, here) = (rig.home.0.join("gone"), rig.home.make("here"));
    rig.set(Some(shared(&gone, true)), &[&gone, &here]);
    let said = events(&rig.app);
    let removed = remove_media(&rig.app, PHONE, 1, &here.to_string_lossy());
    assert_eq!(removed, Ok(()));
    assert_eq!(rig.storage(PHONE).media, std::slice::from_ref(&gone));
    let error = said.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(
        (&error["error"], &error["detail"]),
        (&json!("failed"), &json!(NO_PROGRAM))
    );
    // Goals are not refused for ever.
    assert!(rig.app.state::<CuEngines>().engine(PHONE).begin_restart());
    assert_eq!(rig.share(false, &nobody()), Ok(true));
    assert!(!rig.storage(PHONE).shared.unwrap().on);
}

#[test]
fn only_one_window_is_open_at_a_time() {
    /// Keeps its window open.
    #[derive(Default)]
    struct Slow(Mutex<Option<Answer<Option<PathBuf>>>>);
    impl Dialogs for Slow {
        fn pick(&self, _: &str, answer: Answer<Option<PathBuf>>) {
            *lock(&self.0) = Some(answer);
        }
        fn ask(&self, _: String, _: Answer<bool>) {}
    }
    /// Its windows go away without an answer.
    struct Gone;
    impl Dialogs for Gone {
        fn pick(&self, _: &str, _: Answer<Option<PathBuf>>) {}
        fn ask(&self, _: String, _: Answer<bool>) {}
    }
    let rig = Rig::new("one");
    let folder = rig.home.make("Pictures");
    let slow = Arc::<Slow>::default();
    let (app, person) = ((*rig.app).clone(), Arc::clone(&slow));
    let first = std::thread::spawn(move || block_on(add_media(&app, PHONE.into(), &*person)));
    until("the first window", || lock(&slow.0).is_some());
    let before = rig.file();
    assert_eq!(rig.add(&nobody()), Ok(false));
    assert_eq!(rig.choose(&nobody()), Ok(false));
    assert_eq!(rig.share(true, &nobody()), Ok(false));
    let other = block_on(choose_shared(&rig.app, OTHER.into(), &nobody()));
    assert_eq!(other, Ok(false));
    assert_eq!(rig.file(), before);
    // Nothing else waits for it.
    assert_eq!(rig.on_phone("DCIM"), Ok(true));
    lock(&slow.0).take().unwrap()(Some(folder.clone()));
    assert_eq!(first.join().unwrap(), Ok(true));
    assert_eq!(rig.storage(PHONE).media, [folder]);
    // Also after an error, and after a window that went away without an answer.
    let gone = block_on(choose_shared(&rig.app, PHONE.into(), &Gone));
    assert_eq!(gone, Ok(false));
    assert!(rig.choose(&Person::picks(&rig.home.0)).is_err());
    let person = Person::picks(&rig.home.make("Videos"));
    assert_eq!(rig.choose(&person), Ok(true));
}

#[test]
fn the_shared_folder_is_opened_only_as_it_is_stored() {
    let rig = Rig::new("open");
    let opened = || {
        let mut folder = None;
        let answer = open_shared(&rig.app, PHONE, |at| {
            folder = Some(at.to_path_buf());
            true
        });
        answer.map(|()| folder.unwrap())
    };
    assert_eq!(opened(), Err(NOT_SHARED.into()));
    let photos = rig.home.make("Photos");
    let here = photos.join("Unstuck");
    // Also while it is off.
    rig.set(Some(shared(&photos, false)), &[]);
    assert_eq!(opened(), Err(NOT_MADE.into()));
    std::fs::write(&here, "a file").unwrap();
    assert!(opened().is_err());
    std::fs::remove_file(&here).unwrap();
    std::fs::create_dir(&here).unwrap();
    assert_eq!(opened(), Ok(here.clone()));
    let not_opened = open_shared(&rig.app, PHONE, |_| false);
    assert_eq!(not_opened, Err(NOT_OPENED.into()));
    #[cfg(unix)]
    {
        std::fs::remove_dir(&here).unwrap();
        std::os::unix::fs::symlink(rig.home.make(".ssh"), &here).unwrap();
        assert_eq!(opened(), Err(KEYS.into()));
    }
}

#[test]
fn a_mac_shows_the_folder_beside_others_and_never_opens_it() {
    let here = Path::new("/photos/Unstuck/");
    for (is_mac, expected) in [(true, "reveal"), (false, "open")] {
        for works in [true, false] {
            let used = std::cell::RefCell::new(vec![]);
            let by = |way: &'static str| {
                let used = &used;
                move |folder: &Path| {
                    used.borrow_mut().push((way, folder.to_path_buf()));
                    works
                }
            };
            let shown = show_folder(is_mac, here, by("open"), by("reveal"));
            assert_eq!(shown, works);
            assert_eq!(used.into_inner(), [(expected, here.to_path_buf())]);
        }
    }
}

#[test]
fn copying_now_needs_a_phone_that_is_on_and_shares_something() {
    let rig = Rig::new("copy refused");
    let copy = || copy_now(&rig.app, PHONE);
    assert_eq!(copy(), Err(SWITCHED_OFF.into()));
    let mut list = Phones::load(&rig.app.data_dir).unwrap();
    list.get_mut(PHONE).unwrap().settings.enabled = true;
    list.save(&rig.app.data_dir).unwrap();
    assert_eq!(copy(), Err(NOT_SHARED.into()));
    rig.set(Some(shared(&rig.home.make("a"), false)), &[]);
    assert_eq!(copy(), Err(NOT_SHARED.into()));
    rig.set(Some(shared(&rig.home.make("a"), true)), &[]);
    // Its engine was never started.
    assert_eq!(copy(), Err("computer use is not running".into()));
}

#[test]
fn other_windows_may_do_nothing_with_folders() {
    let rig = Rig::new("windows");
    let before = rig.file();
    for label in ["approve", "cu-approve", "cu-needs-you", "viewer"] {
        let window = rig.app.window(label);
        let (w, id) = (|| window.clone(), || PHONE.to_string());
        let answers = [
            block_on(cu_storage_share(w(), id(), true)).map(drop),
            block_on(cu_storage_choose_shared(w(), id())).map(drop),
            block_on(cu_storage_phone_folder(w(), id(), "DCIM".into())).map(drop),
            block_on(cu_storage_add_media(w(), id())).map(drop),
            block_on(cu_storage_remove_media(w(), id(), 0, "x".into())),
            block_on(cu_storage_open_shared(w(), id())),
            block_on(cu_storage_copy_now(w(), id())),
            block_on(cu_storage_check_again(w(), id())).map(drop),
            block_on(cu_storage_media_consent(w())).map(drop),
            block_on(cu_storage_give_media_consent(w())),
        ];
        for answer in answers {
            assert_eq!(answer, Err(ONLY_MAIN.into()), "{label}");
        }
    }
    assert_eq!(rig.file(), before);
}

/// Without a window of the system.
#[test]
fn the_main_window_may_use_the_commands() {
    let rig = Rig::new("main window");
    let window = rig.app.window("main");
    let (w, id) = (|| window.clone(), || PHONE.to_string());
    block_on(cu_storage_phone_folder(w(), id(), "DCIM".into())).unwrap();
    assert_eq!(rig.storage(PHONE).shared.unwrap().on_phone, "DCIM");
    assert_eq!(block_on(cu_storage_share(w(), id(), false)), Ok(true));
    assert_eq!(block_on(cu_storage_check_again(w(), id())), Ok(false));
    let copy = block_on(cu_storage_copy_now(w(), id()));
    assert_eq!(copy, Err(SWITCHED_OFF.into()));
    let open = block_on(cu_storage_open_shared(w(), id()));
    assert_eq!(open, Err(NOT_MADE.into()));
    let folder = rig.home.make("Pictures");
    rig.set(None, &[&folder]);
    let shown = folder.to_string_lossy().into_owned();
    block_on(cu_storage_remove_media(w(), id(), 0, shown)).unwrap();
    assert!(rig.storage(PHONE).media.is_empty());
    block_on(cu_storage_give_media_consent(w())).unwrap();
    rig.app.state::<Choosing>().0.store(true, SeqCst);
    assert_eq!(block_on(cu_storage_choose_shared(w(), id())), Ok(false));
    assert_eq!(block_on(cu_storage_add_media(w(), id())), Ok(false));
}

/// A phone that is on. Its engine notes each start, and copies one file.
#[cfg(unix)]
fn page(name: &str) -> (Page, Home) {
    let fake = &crate::test_app::stand_in().args[0];
    let engine = format!(
        "if [ \"$3\" = files ]; then echo 'sent Unstuck/a'; exit; fi
        echo started >> \"$(dirname \"$0\")/starts\"
        PLAN6_FAKE_MS=10 exec node '{fake}' \"$@\""
    );
    let page = Page::new(name, &engine);
    let home = Home::new(&page.app, name);
    give_media_consent(&page.app.data_dir).unwrap();
    // Its first engine is not from that program, and nobody knows what that has read.
    assert_eq!(block_on(check_again(&page.app, PHONE.into())), Ok(true));
    is_ready(&page);
    assert_eq!(starts(&page), 1);
    (page, home)
}

#[cfg(unix)]
fn is_ready(page: &Page) {
    while page.next("status")["state"] != "ready" {}
}

#[cfg(unix)]
fn starts(page: &Page) -> usize {
    let starts = std::fs::read_to_string(page.app.data_dir.join("starts")).unwrap();
    starts.lines().count()
}

#[cfg(unix)]
#[test]
fn the_engine_starts_again_only_for_media_folders() {
    if !has_node() {
        return;
    }
    let (page, home) = page("starts");
    let app = &page.app;
    let read = || engine_media(&engine_dir(&app.data_dir, PHONE)).unwrap();
    let (pictures, id) = (home.make("Pictures"), || PHONE.to_string());
    let add = || block_on(add_media(app, id(), &Person::picks(&pictures)));
    assert_eq!(add(), Ok(true));
    is_ready(&page);
    assert_eq!((starts(&page), read()), (2, vec![pictures.clone()]));
    assert_eq!(add(), Ok(true));
    assert_eq!(starts(&page), 2, "it was there already");

    assert_eq!(block_on(share(app, id(), true, &nobody())), Ok(true));
    let person = Person::picks(&home.make("Shared"));
    assert_eq!(block_on(choose_shared(app, id(), &person)), Ok(true));
    let on_phone = Change::OnPhone("DCIM".into());
    let changed = block_on(change_shared(app, PHONE, &nobody(), on_phone));
    assert_eq!(changed, Ok(true));
    assert_eq!(block_on(share(app, id(), false, &nobody())), Ok(true));

    // Its drive goes and comes back.
    let again = || block_on(check_again(app, id())).unwrap();
    assert!(!again());
    std::fs::remove_dir(&pictures).unwrap();
    assert!(again());
    is_ready(&page);
    assert!(!again());
    assert_eq!((starts(&page), read()), (3, vec![]));
    std::fs::create_dir(&pictures).unwrap();
    assert!(again());
    is_ready(&page);
    assert_eq!((starts(&page), read()), (4, vec![pictures.clone()]));

    remove_media(app, PHONE, 0, &pictures.to_string_lossy()).unwrap();
    is_ready(&page);
    assert_eq!((starts(&page), read()), (5, vec![]));
    // It still takes goals.
    page.goal("models");
    page.next("result");
}

#[cfg(target_os = "linux")]
#[test]
fn the_last_copy_is_forgotten_with_the_folder() {
    if !has_node() {
        return;
    }
    let (page, home) = page("forgets");
    let app = &page.app;
    crate::test_app::script(&app.data_dir.join("adb"), &adb_of(&home.make("phone")));
    let id = || PHONE.to_string();
    let kept = || {
        let engine = app.state::<CuEngines>().engine(PHONE);
        let kept = engine.snapshot();
        kept.into_iter().find(|ev| ev["t"] == "files")
    };
    let copied = |state: &str| {
        copy_now(app, PHONE).unwrap();
        let mut said = page.next("files");
        while said["state"] == "copying" {
            said = page.next("files");
        }
        assert_eq!(said["state"], state, "{said}");
        until("the copy is over", || {
            !app.state::<CuEngines>().is_copying(PHONE)
        });
    };
    let drive = home.make("drive");
    let person = Person::picks(&drive);
    assert_eq!(block_on(choose_shared(app, id(), &person)), Ok(true));
    assert_eq!(block_on(share(app, id(), true, &nobody())), Ok(true));
    // The drive goes and comes back.
    std::fs::remove_dir(&drive).unwrap();
    copied("failed");
    std::fs::create_dir(&drive).unwrap();
    copied("done");
    assert_eq!(kept().unwrap()["to_phone"], 1);
    let copy = app.state::<CuEngines>().copies().begin(PHONE);
    assert_eq!(copy_now(app, PHONE), Err(COPYING.into()));
    drop(copy);

    assert_eq!(block_on(share(app, id(), false, &nobody())), Ok(true));
    let said = page.next("files");
    assert_eq!(
        (&said["state"], &said["device"]),
        (&json!("none"), &json!(PHONE))
    );
    assert_eq!(kept(), None);
    assert_eq!(block_on(share(app, id(), true, &nobody())), Ok(true));
    copied("done");
    let person = Person::picks(&home.make("other"));
    assert_eq!(block_on(choose_shared(app, id(), &person)), Ok(true));
    assert_eq!(page.next("files")["state"], "none");
    assert_eq!(kept(), None);
}
