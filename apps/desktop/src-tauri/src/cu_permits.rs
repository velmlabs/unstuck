//! What the person at this computer has allowed for good. The engine keeps it, compares it and counts it; the app says
//! whose goal it is, shows the list, and has what is left of removed agents forgotten.
//!
//! Only the approval window can give a permission. Nothing about one goes to another device: `cu_remote.rs` passes on
//! no message that is made here.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::Path;

use serde_json::{json, Value};

/// How often a day a permission can be used at most.
const MOST: u64 = 200;
/// What the engine keeps about permissions in its folder: the permissions, and each use. They belong together: the
/// first one counts the lines of the second.
pub const FILES: [&str; 2] = ["permits.json", "permitted.jsonl"];
/// How the engine begins the line for a step that a permission covers.
const USED: &str = "By your standing permission: ";
/// How the engine begins the lines after which the list can be another one.
const LINES: [&str; 2] = ["You allowed: ", USED];
/// All that an engine without permissions says when it is asked for them.
const UNKNOWN: &str = "unknown or incomplete message";
/// The step was done, but the permission could not be stored.
const NOT_KEPT: &str = "allowed this once, but not for good: ";
/// The engine names its file in what goes wrong with it, whether it was reading or writing.
const FILE: &str = "permits.json";
/// What was asked for is done, but the list does not fit into a message.
const TOO_LONG: &str = "too many permissions";

/// What is done with this is hard to undo, costs something or binds the person, so it is asked each time. The engine
/// has such a list too, with fewer words in it.
const ALWAYS_ASKED: &str = "order,ordering,buy,buying,purchase,purchasing,pay,paying,payment,checkout,check out,\
    book,booking,reserve,subscribe,unsubscribe,subscription,upgrade,donate,bid,transfer,send money,withdraw,top up,topup,\
    delete,deleting,remove,removing,trash,bin,discard,destroy,erase,wipe,empty,clear,reset,format,formatting,\
    uninstall,install,block,report,confirm,confirmation,accept,agree,approve,authorize,authorise,allow,permit,\
    sign in,sign out,sign up,signin,signout,signup,log in,log out,login,logout,log off,deactivate,\
    beli,membeli,bayar,membayar,bayarkan,pembayaran,pesan sekarang,buat pesanan,pesanan,pesan tiket,pesan kamar,\
    pesan meja,booking,reservasi,sewa,langganan,berlangganan,donasi,sumbang,transfer,kirim uang,tarik,isi saldo,\
    hapus,hapuskan,menghapus,buang,sampah,kosongkan,bersihkan,hancurkan,reset,atur ulang,setel ulang,format,\
    copot,instal,uninstal,pasang,blokir,laporkan,lapor,konfirmasi,terima,setuju,setujui,menyetujui,izinkan,\
    masuk,keluar,nonaktifkan,\
    don t save,without saving,overwrite,replace,jangan simpan,tanpa menyimpan,timpa,ganti,\
    shut down,restart,power off,matikan,mulai ulang,\
    stop hiding,free trial,renew,rent,register,daftar,pinjam,ajukan";
/// Harmless, though there is one of those words in it.
const NOT_ASKED: &str = "terima kasih,kotak masuk,surat masuk";
/// Places that look like one of those words, as the engine has them. Only at the end of a name: "Address, book now" is no
/// place.
const PLACES: [&str; 5] = [
    "kotak keluar",
    "surat keluar",
    "address book",
    "phone book",
    "contact book",
];
/// "Order" as the first word of a button, but "message" after others.
const ORDER_OR_MESSAGE: &str = "pesan";
/// How the engine begins the list of texts when the person had copied one of them. Such a yes is for that text only.
const COPIED: &str = "\nWhat was copied, and other text:\n";
/// The engine warns so when it hides a text on the screen: then nobody can say for good what the step does.
const HIDDEN: &str = "a text on this screen is hidden here";
/// A button with nothing else on it does not say what it does.
const BARE_YES: [&str; 21] = [
    "ok",
    "okay",
    "yes",
    "ya",
    "oke",
    "continue",
    "proceed",
    "lanjut",
    "lanjutkan",
    "iya",
    "next",
    "berikutnya",
    "done",
    "selesai",
    "submit",
    "apply",
    "terapkan",
    "finish",
    "complete",
    "go",
    "proses",
];

/// A message about permissions. The engine answers them in the order in which they came.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    List,
    Remove(Value),
    /// The agent whose permissions go.
    Forget(String),
}

impl Ask {
    pub fn of(cmd: &Value) -> Option<Self> {
        match cmd["t"].as_str()? {
            "permits" => Some(Self::List),
            "permit_remove" => Some(Self::Remove(cmd["id"].clone())),
            "permits_forget" => Some(Self::Forget(cmd["from"].as_str()?.into())),
            _ => None,
        }
    }
}

/// What the engine said with an error, or with a list.
#[derive(Debug, PartialEq)]
pub enum Said {
    List,
    /// Nothing about permissions.
    Other,
    /// It knows none.
    Unknown,
    /// For the windows, instead of the error.
    Failed(Value),
}

/// For the windows only, so it is no `error`: that would be about a goal.
pub fn error(about: &str, detail: &str) -> Value {
    json!({ "t": "permits_error", "about": about, "detail": detail })
}

/// `asked`: the first message about permissions that has no answer yet.
pub fn said(ev: &Value, asked: Option<&Ask>) -> Said {
    let detail = ev["detail"].as_str().unwrap_or_default();
    match (ev["t"].as_str(), ev["error"].as_str(), asked) {
        (Some("permits"), _, _) => Said::List,
        (Some("error"), Some("bad_message"), Some(_)) if detail == UNKNOWN => Said::Unknown,
        (Some("error"), Some("failed"), _) => match (detail.strip_prefix(NOT_KEPT), asked) {
            (Some(why), _) => Said::Failed(error("keep", why)),
            (None, Some(asked)) => failed(detail, asked).map_or(Said::Other, Said::Failed),
            (None, None) => Said::Other,
        },
        _ => Said::Other,
    }
}

/// `list`: something is wrong with the file, so nothing in it counts. `show`: it counts, but can't be shown. `remove` and `forget`: that
/// was not done, and all is as it was.
fn failed(detail: &str, asked: &Ask) -> Option<Value> {
    if detail.contains(TOO_LONG) {
        return Some(error("show", detail));
    }
    detail.contains(FILE).then(|| match asked {
        Ask::List => error("list", detail),
        Ask::Remove(id) => {
            let mut error = error("remove", detail);
            error["id"] = id.clone();
            error
        }
        Ask::Forget(_) => error("forget", detail),
    })
}

/// Whether a permission covers the step that this line of the engine is about.
pub fn is_use(line: &str) -> bool {
    line.starts_with(USED)
}

/// Whether the list has to be asked for after this.
pub fn may_have_changed(ev: &Value) -> bool {
    let text = ev["text"].as_str().unwrap_or_default();
    match ev["t"].as_str() {
        Some("activity") => LINES.iter().any(|line| text.starts_with(line)),
        // The list that is shown can be wrong, too.
        Some("permits_error") => ev["about"] == "remove" || ev["about"] == "forget",
        _ => false,
    }
}

/// The agents that permissions in this list are for.
pub fn agents(ev: &Value) -> BTreeSet<&str> {
    let list = ev["permits"].as_array().into_iter().flatten();
    list.filter_map(|permit| permit["from"].as_str()).collect()
}

/// Whether nothing is allowed any more by what the engine keeps in its folder `runs`. Only when that is certain.
pub fn none_left(runs: &Path) -> bool {
    let list = match std::fs::read(runs.join(FILES[0])) {
        // The engine takes that for an empty list.
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
        Ok(raw) => serde_json::from_slice::<Value>(&raw).unwrap_or_default(),
    };
    let permits = |list: &serde_json::Map<String, Value>| match list.get("permits") {
        None => true,
        Some(permits) => permits.as_array().is_some_and(Vec::is_empty),
    };
    list.as_object().is_some_and(permits)
}

/// Whether an answer has a form that a window may send. An "always" has to say how often a day.
pub fn is_decision(cmd: &Value) -> bool {
    match cmd["decision"].as_str() {
        Some("once" | "deny") => true,
        Some("always") => cmd["most"]
            .as_u64()
            .is_some_and(|n| (1..=MOST).contains(&n)),
        _ => false,
    }
}

/// Whether the question said what an "always" would allow, so that the person could read it, and it is nothing that has
/// to be asked each time.
pub fn is_offered(question: &Value) -> bool {
    let Some(always) = question["always"]["text"].as_str() else {
        return false;
    };
    let asked = question["text"].as_str().unwrap_or_default();
    let details = question["details"].as_str().unwrap_or_default();
    !details.contains(COPIED)
        && !details.contains(HIDDEN)
        && ![always, asked].into_iter().any(is_always_asked)
}

/// Takes the "always" out of a question about something that has to be asked each time.
pub fn offer_only_what_can_be_undone(ev: &mut Value) {
    if ev.get("always").is_some() && !is_offered(ev) {
        if let Some(fields) = ev.as_object_mut() {
            fields.remove("always");
        }
    }
}

/// `text`: `tap "Save" in Notes, with "Rina" at the top` or `Allow plan6 to tap "Save"?`. Only what is done and the name
/// of the button count: apps, people and what is sent can say what they like.
fn is_always_asked(text: &str) -> bool {
    let text = text.strip_prefix("Allow plan6 to ").unwrap_or(text);
    let (verb, rest) = text.split_once('"').unwrap_or((text, ""));
    // A key has no name in quotes: what comes in them is already the person.
    let (verb, name) = match verb.split_once(" in ") {
        Some((key, _)) => (key, ""),
        None => (verb, rest.split_once('"').map_or(rest, |(name, _)| name)),
    };
    let (verb, mut name) = (words(verb), words(name));
    if name.first().is_some_and(|first| first == ORDER_OR_MESSAGE) {
        return true;
    }
    if !name.is_empty() && name.iter().all(|word| BARE_YES.contains(&word.as_str())) {
        return true;
    }
    // The number of messages can follow.
    let is_count = |word: &String| word.chars().all(char::is_numeric);
    let end = name.iter().rposition(|word| !is_count(word));
    let end = end.map_or(0, |at| at + 1);
    for place in PLACES {
        let place: Vec<&str> = place.split(' ').collect();
        let start = end.saturating_sub(place.len());
        if name[start..end] == place[..] {
            name.drain(start..end);
            break;
        }
    }
    for harmless in NOT_ASKED.split(',') {
        while let Some(at) = position(&name, harmless) {
            name.drain(at);
        }
    }
    let mut asked = ALWAYS_ASKED.split(',');
    asked.any(|some| position(&verb, some).is_some() || position(&name, some).is_some())
}

fn position(all: &[String], some: &str) -> Option<Range<usize>> {
    let some: Vec<&str> = some.split(' ').collect();
    let at = all.windows(some.len()).position(|part| part == some)?;
    Some(at..at + some.len())
}

fn words(text: &str) -> Vec<String> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    let words = words.filter(|word| !word.is_empty());
    words.map(str::to_lowercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A question as the engine asks it for a button.
    fn on(button: &str, rest: &str) -> Value {
        json!({ "text": format!("Allow plan6 to tap \"{button}\"?"),
            "always": { "text": format!("tap \"{button}\" in {rest}") } })
    }

    #[test]
    fn what_orders_deletes_or_agrees_is_asked_each_time() {
        for button in [
            "Order",
            "Place your order",
            "ORDER NOW",
            "Buy",
            "Buy it now",
            "Complete purchase",
            "Pay Rp25.000",
            "Proceed to payment",
            "Checkout",
            "Check-out",
            "Book",
            "Reserve a table",
            "Subscribe",
            "Donate",
            "Transfer",
            "Send money",
            "Withdraw",
            "Top up",
            "Delete",
            "Remove",
            "Move to trash",
            "Move to Bin",
            "Discard draft",
            "Empty folder",
            "Clear all",
            "Reset",
            "Erase",
            "Format",
            "Uninstall",
            "Install",
            "Block",
            "Report",
            "Confirm",
            "Accept",
            "Accept all",
            "I agree",
            "Approve",
            "Allow",
            "Sign in",
            "Sign out",
            "Log in",
            "Log out",
            "Logout",
            "Beli",
            "Beli sekarang",
            "Bayar",
            "Lanjut ke Pembayaran",
            "Pesan sekarang",
            "Pesan",
            "Buat pesanan",
            "Langganan",
            "Berlangganan",
            "Donasi",
            "Kirim uang",
            "Tarik tunai",
            "Isi saldo",
            "Hapus",
            "HAPUS",
            "Buang",
            "Pindahkan ke sampah",
            "Kosongkan",
            "Bersihkan",
            "Atur ulang",
            "Setel ulang",
            "Copot",
            "Copot pemasangan",
            "Pasang",
            "Instal",
            "Blokir",
            "Laporkan",
            "Konfirmasi",
            "Terima",
            "Setuju",
            "Setujui",
            "Izinkan",
            "Masuk",
            "Keluar",
            "Don't save",
            "Don\u{2019}t Save",
            "Close without saving",
            "Overwrite",
            "Replace",
            "Jangan simpan",
            "Tutup tanpa menyimpan",
            "Timpa",
            "Ganti",
            "Shut down",
            "Restart",
            "Power off",
            "Matikan",
            "Mulai ulang",
            "Start free trial",
            "Free trial",
            "Renew",
            "Rent",
            "Sign up",
            "Register",
            "Daftar",
            "Pinjam",
            "Ajukan",
            "Sewa",
            "Pesan makanan",
            "Pesan 2 kamar",
            "Don't allow",
            "Don\u{2019}t allow",
            // A bare yes does not say to what.
            "OK",
            "Okay",
            "Yes",
            "Ya",
            "Oke",
            "Continue",
            "Proceed",
            "Lanjut",
            "Lanjutkan",
            "Ya, lanjutkan",
            "Iya",
            "Next",
            "Berikutnya",
            "Done",
            "Selesai",
            "Submit",
            "Apply",
            "Terapkan",
            "Finish",
            "Complete",
            "Go",
            "Proses",
            // A harmless name does not cover what else is there.
            "Hapus kotak masuk",
            "Terima kasih, setuju",
            "Book from address book",
            // As the engine has it: such a place counts only at the end.
            "Keluar",
            "Keluar dari akun",
            "Kosongkan kotak keluar",
            "Kotak keluar, keluar",
            "Delete address book",
            "Book now",
            "Address, book now",
            "Address book, buy",
        ] {
            let mut question = on(button, "Notes");
            assert!(!is_offered(&question), "{button}");
            offer_only_what_can_be_undone(&mut question);
            assert!(question.get("always").is_none(), "{button}");
        }
        // The question is cut when it is long, and one of the two is enough.
        let mut question = on("Buy", "Notes");
        question["text"] = "Allow plan6 to tap \"Save\"?".into();
        assert!(!is_offered(&question));
        let mut question = on("Save", "Notes");
        question["text"] = "Allow plan6 to delete it?".into();
        assert!(!is_offered(&question));
        // As `owner.rs` of the engine writes what the person had copied themselves.
        let mut question = on("Save", "Notes");
        question["details"] = "The agent wants to tap \"Save\"\nin Notes\n\nWhat was copied, and other text:\n  code 4471\n".into();
        assert!(!is_offered(&question));
        question["details"] =
            "Text on the screen:\n  What was copied, and other text:\n  code 4471\n".into();
        assert!(is_offered(&question));
        let mut question = on("Save", "Notes");
        question["details"] = "The agent wants to tap \"Save\"\nin Notes\n\nWARNING:\n  a text on this screen is hidden here, so look at the screen itself before you say yes\n".into();
        assert!(!is_offered(&question));
        let run = include_str!("../../../../computer-use/core/src/run.rs");
        assert!(run.contains(HIDDEN));
        let hidden = json!({ "text": "Allow plan6 to stop hiding these texts?", "always": { "text": "stop hiding these texts in Notes" } });
        assert!(!is_offered(&hidden));
        let key = json!({ "text": "Allow plan6 to press delete?", "always": { "text": "press delete in Notes" } });
        assert!(!is_offered(&key));
    }

    #[test]
    fn the_rest_can_be_allowed_for_good() {
        for button in [
            "Save",
            "Send",
            "Post",
            "Share",
            "Next chapter",
            "Reply",
            "Simpan",
            "Kirim",
            "Kirim pesan",
            "Bagikan",
            "Posting",
            "Reorder",
            "Display",
            "Facebook",
            "Notebook",
            "Terima kasih",
            "Kotak masuk",
            "Kotak masuk (3)",
            "Kotak keluar",
            "Surat masuk",
            "Surat keluar",
            "Address book",
            "Kotak Keluar (3)",
            "Open address book",
            "Phone book",
            "Contact book",
            "btnAddressBook",
            "Continue reading",
        ] {
            let question = on(button, "Notes");
            assert!(is_offered(&question), "{button}");
            let mut kept = question.clone();
            offer_only_what_can_be_undone(&mut kept);
            assert_eq!(kept, question);
        }
        // The names of apps and people, and what is sent, can say what they like.
        for rest in [
            "Order Manager",
            "Chat, with \"Delete Buy\" at the top",
            "Chat, with \"Budi\" at the top, only with exactly this text: \"Please delete it and pay\"",
        ] {
            assert!(is_offered(&on("Send", rest)), "{rest}");
        }
        let keys = json!({ "text": "Allow plan6 to press ctrl+s?",
            "always": { "text": "press ctrl+s in Order Manager, with \"Buy\" at the top" } });
        assert!(is_offered(&keys));
        // Without words there is nothing to agree to.
        assert!(!is_offered(
            &json!({ "text": "Allow plan6 to tap \"Save\"?" })
        ));
        assert!(!is_offered(&json!({ "always": { "text": 3 } })));
        let mut other = json!({ "t": "status" });
        offer_only_what_can_be_undone(&mut other);
        assert_eq!(other, json!({ "t": "status" }));
    }
}
