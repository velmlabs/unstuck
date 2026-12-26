//! Settings, from plan6.toml.
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config { /** Folder for approvals, pictures and logs. */ #[serde(default = "runs")] pub runs: String, /** Our program for the phone or the desktop, when it is not where it is built. */ pub driver: Option<String>, pub phone: Option<PhoneConfig>, pub desktop: Option<DesktopConfig>, /** Folders to keep the same here and on the device. */ pub files: Option<FilesConfig>, /** Places that watched posts may be sent to. */ #[serde(default)] pub send: std::collections::BTreeMap<String, SendConfig>, pub planner: ModelConfig, pub decider: Option<JevConfig>, /** Sends questions, approvals and the live phone to the owner's own device. */ pub unstuck: Option<UnstuckConfig>, /** How the agent listens to music. */ pub music: Option<MusicConfig>, pub rules: Rules }
/// Unstuck Cloud, or a relay of your own.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnstuckConfig { /** Name of the environment variable with the key. */ pub key_env: String, #[serde(default = "cloud")] pub relay: String, /** Who is asking, as the person sees it. */ #[serde(default = "agent_name")] pub name: String, /** For tests: where alerts go. */ #[serde(default)] pub alerts: Option<String> }
fn cloud() -> String { "wss://relay.unstuck.sh".into() }
fn agent_name() -> String { "plan6".into() }
impl UnstuckConfig {
    fn is_cloud(&self) -> bool { self.relay.trim_end_matches('/') == cloud() }
    /// The page that the link opens. A relay of your own brings its own page.
    pub fn viewer(&self) -> Option<&str> { self.is_cloud().then_some("https://view.unstuck.sh/v/0.7.0") }
    pub fn api(&self) -> Option<&str> { self.alerts.as_deref().or(self.is_cloud().then_some("https://unstuck.sh")) }
}
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "connect", rename_all = "lowercase", deny_unknown_fields)]
pub enum PhoneConfig {
    /// Our own runtime. `runtime` is the folder with boot.sh.
    Container { name: String, #[serde(default = "runtime")] runtime: String },
    /// Any phone ADB can reach.
    Adb { serial: String },
    /// A phone behind an Appium server. `{NAME}` in the address is replaced by the environment variable NAME.
    Appium { #[serde(default = "appium")] url: String, /** Added to the ones we set, e.g. "appium:udid". */ #[serde(default)] capabilities: serde_json::Map<String, serde_json::Value> },
}
fn runs() -> String { "runs".into() }
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "connect", rename_all = "lowercase", deny_unknown_fields)]
pub enum DesktopConfig {
    /// The computer that this program runs on.
    Here { /** The agent waits until the mouse and keyboard were left alone for so many seconds. */ #[serde(default = "quiet")] quiet: u64 },
    /// A desktop of its own, made with desktop/linux/start.sh.
    Container { name: String },
}
fn quiet() -> u64 { 5 }
/// The one device that the settings name.
pub enum Target<'a> { Phone(&'a PhoneConfig), Desktop(&'a DesktopConfig) }
fn appium() -> String { "http://127.0.0.1:4723".into() }
fn runtime() -> String { "android/runtime".into() }
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Api { Openai, Anthropic }
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelConfig {
    pub api: Api,
    /// Base address. `{NAME}` is replaced by the environment variable NAME.
    pub url: String,
    pub model: String,
    /// Name of the environment variable that holds the key. Never the key itself.
    pub key_env: String,
    #[serde(default = "yes")] pub images: bool,
    #[serde(default = "limit")] pub max_tokens: u32,
    /// Newer OpenAI models call it max_completion_tokens.
    #[serde(default = "limit_name")] pub max_tokens_name: String,
    /// Dollars per million tokens, for the spending limit.
    pub price_in: f64, pub price_out: f64,
    /// Added to every request as it is.
    #[serde(default)] pub extra: serde_json::Map<String, serde_json::Value>,
}
fn yes() -> bool { true }
fn limit() -> u32 { 8000 }
fn limit_name() -> String { "max_tokens".into() }
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JevConfig { pub url: String, pub model: String, pub key_env: String, pub price_in: f64, /** Send pictures too, to find things whose name does not help. */ #[serde(default = "yes")] pub images: bool }
/// Folders that are kept the same on this computer and on the phone or the separate desktop.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesConfig { /** The folder on this computer. Each of `folders` is a folder in it. */ #[serde(default = "shared")] pub folder: String, /** In the phone's storage or the desktop's home folder. */ #[serde(default = "plan6")] pub folders: Vec<String>, /** Larger files are not copied. */ #[serde(default = "large")] pub max_mb: u64, /** Folders on this computer that the agent may take photos and videos from. They are only read. */ #[serde(default)] pub from: Vec<String>, /** It looks at this many of the newest. */ #[serde(default = "hundred")] pub newest: usize }
fn shared() -> String { "shared".into() } fn plan6() -> Vec<String> { vec!["Plan6".into()] } fn large() -> u64 { 500 } fn hundred() -> usize { 100 }
/// A place of the owner's own that watched posts may be sent to without asking each time.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendConfig {
    pub url: String, /** What it is, for the planning model. */ #[serde(default)] pub about: String,
    /// The environment variable with its key, sent as "Authorization: Bearer". Empty when it needs none.
    #[serde(default)] pub key_env: String, /** Send the key as `key` in the body, for servers that cannot see headers, such as Google scripts. */ #[serde(default)] pub key_in_body: bool,
}
impl SendConfig { /** On this computer. */ pub fn local(&self) -> bool { self.url.strip_prefix("http://").is_some_and(|r| ["127.0.0.1", "localhost"].iter().any(|h| r.strip_prefix(h).is_some_and(|r| r.is_empty() || r.starts_with([':', '/'])))) } }
/// The model that listens to music, and what the owner likes. The recordings go to that model.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MusicConfig {
    /// Never listen.
    pub off: bool,
    /// What the owner likes, for goals that do not say it.
    pub theme: String,
    /// How long to listen to each piece.
    pub seconds: u64,
    /// The least that is good enough, 0 to 1.
    pub fits: f64,
    pub url: String, pub key_env: String, /** Dollars per million tokens. */ pub price_in: f64,
}
impl Default for MusicConfig {
    fn default() -> Self { MusicConfig { off: false, theme: String::new(), seconds: 10, fits: 0.5, url: format!("https://api.cloudflare.com/client/v4/accounts/{{CLOUDFLARE_ACCOUNT_ID}}{EARS}"), key_env: "CLOUDFLARE_API_TOKEN".into(), price_in: 0.15 } }
}
const EARS: &str = "/ai/run/@cf/cloudflare/clef-omni";
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    /// The only apps the agent may use.
    pub apps: Vec<String>,
    /// The system's own permission windows: every tap there needs the owner.
    pub ask_apps: Vec<String>,
    /// Permissions with one of these words in the question are refused at once, unless the goal has such a word too.
    pub refuse: Vec<String>,
    /// Sites that links may be opened to without asking.
    pub links: Vec<String>,
    /// Words on a button that need the owner's approval, and phrases that contain one but are harmless.
    pub risky: Vec<String>, pub harmless: Vec<String>,
    /// The same for desktops only, where these words stand on other buttons.
    pub risky_desktop: Vec<String>,
    /// Apps that run commands. "*" does not include them, and everything done in them needs the owner.
    pub commands: Vec<String>,
    /// Shortcuts that need no approval. On a Mac, ctrl stands for cmd.
    pub keys: Vec<String>,
    /// Text that means a sign-in or security check.
    pub challenge: Vec<String>,
    /// How sure the decision model must be.
    pub sure: f64,
    pub max_steps: usize, pub max_plans: usize, pub max_dollars: f64,
    pub approval_minutes: u64,
    /// Where watched posts may be sent, by name. Filled from the [send.…] blocks.
    #[serde(skip)] pub store: Option<crate::files::Store>,
    #[serde(skip)] pub send: std::collections::BTreeMap<String, SendConfig>,
}
impl Default for Rules {
    fn default() -> Self {
        let l = |s: &str| s.split(',').map(|w| w.trim().to_string()).collect();
        Rules {
            apps: vec![], ask_apps: l("com.android.permissioncontroller,com.google.android.permissioncontroller,com.android.packageinstaller,com.google.android.packageinstaller,\
                UserNotificationCenter,SecurityAgent,CoreServicesUIAgent,universalAccessAuthWarn,xdg-desktop-portal,xdg-desktop-portal-gtk,xdg-desktop-portal-gnome,xdg-desktop-portal-kde,CredentialUIBroker"), refuse: l("notification,notifications,notifikasi"), links: vec![],
            risky: l("post,share,send,publish,submit,upload,delete,remove,discard,buy,purchase,pay,order,subscribe,unsubscribe,follow,unfollow,like,unlike,comment,reply,repost,block,report,confirm,accept,agree,allow,grant,install,uninstall,transfer,log out,sign out,deactivate,tweet,invite,call,try again,retry,resend,\
                kirim,bagikan,posting,terbitkan,unggah,hapus,buang,beli,bayar,pesan,langganan,ikuti,berhenti mengikuti,suka,komentar,balas,blokir,laporkan,konfirmasi,setuju,izinkan,pasang,keluar,undang,telepon,coba lagi,kirim ulang"),
            harmless: l("new post,create post,buat postingan,postingan baru"),
            risky_desktop: l("trash,recycle bin,erase,overwrite,replace,don't save,close without saving,restart,shut down,log off,run,print,sampah,timpa,ganti,jangan simpan,mulai ulang,matikan,jalankan,cetak"),
            commands: l("terminal,console,konsole,xterm,uxterm,terminator,tilix,kitty,alacritty,ghostty,wezterm,foot,iterm,iterm2,warp,powershell,pwsh,cmd,conhost,openconsole,script editor,automator,regedit,mmc,taskmgr,run,xfrun4,xfce4-appfinder,krunner"),
            keys: l("ctrl+a,ctrl+c,ctrl+x,ctrl+z,ctrl+y,ctrl+shift+z,ctrl+f,ctrl+g,ctrl+l,ctrl+n,ctrl+o,ctrl+s,ctrl+t,ctrl+b,ctrl+i,ctrl+u,ctrl+tab,ctrl+shift+tab,ctrl+home,ctrl+end,ctrl+left,ctrl+right,ctrl+up,ctrl+down,tab,shift+tab,escape,up,down,left,right,shift+up,shift+down,shift+left,shift+right,home,end,shift+home,shift+end,page_up,page_down"),
            challenge: l("captcha,security code,verification code,enter the code,confirm it's you,confirm you're human,not a robot,unusual activity,suspicious login,two-factor,kode verifikasi,kode keamanan,masukkan kode,aktivitas mencurigakan"),
            sure: 0.8, max_steps: 60, max_plans: 20, max_dollars: 0.5, approval_minutes: 10, store: None, send: Default::default(),
        }
    }
}
impl Config {
    pub fn parse(s: &str) -> Result<Config, String> {
        let mut c: Config = toml::from_str(s).map_err(|e| e.to_string())?;
        if let Some(u) = &c.unstuck { let local = ["ws://127.0.0.1", "ws://localhost"].iter().any(|p| u.relay.strip_prefix(p).is_some_and(|r| r.is_empty() || r.starts_with([':', '/']))); if !u.relay.starts_with("wss://") && !local { return Err("unstuck.relay must start with wss://".into()); } }
        if c.phone.is_some() == c.desktop.is_some() { return Err("name one device: a [phone] or a [desktop]".into()); }
        if let Some(m) = &c.music {
            if !(3..=20).contains(&m.seconds) { return Err("music.seconds must be from 3 to 20".into()); }
            if !(0.0..=1.0).contains(&m.fits) { return Err("music.fits must be from 0 to 1".into()); }
            if !m.off && !c.sounds() { return Err("[music] works only on an Android phone with our own driver so far, not on desktops or through Appium: remove that block".into()); }
        }
        for (n, p) in &c.send { if n.trim() != n || n.is_empty() { return Err("a [send.…] block needs a name".into()); }
        if !p.url.starts_with("https://") && !p.local() { return Err(format!("send.{n}.url must start with https://")); }
        if p.key_in_body && p.key_env.is_empty() { return Err(format!("send.{n}.key_in_body needs key_env")); } }
        c.rules.send = c.send.clone();
        if let Some(f) = &c.files {
            if let Some(d) = f.from.iter().find(|d| d.is_empty() || d.starts_with('~')) { return Err(format!("files.from: write the whole path instead of \"{d}\"")); }
            if !(1..=500).contains(&f.newest) { return Err("files.newest must be from 1 to 500".into()); }
            if !f.from.is_empty() && !c.planner.images { return Err("files.from needs a planner that sees pictures (images = true)".into()); }
            if let (false, Some(end)) = (f.from.is_empty(), crate::files::End::of(&c)) { c.rules.store = Some(crate::files::Store { from: f.from.clone(), newest: f.newest, max: f.max_mb * 1_000_000, end }); }
            for n in &f.folders { if n.is_empty() || n == "Android" || n.starts_with("Android/") || n.split('/').any(|p| p.is_empty() || p.starts_with('.') || p.chars().any(|c| c.is_control() || c == '\\' || c == ':')) { return Err(format!("files.folders: \"{n}\" is not a folder that can be kept the same")); } }
            if matches!(c.phone, Some(PhoneConfig::Appium { .. })) || matches!(c.desktop, Some(DesktopConfig::Here { .. })) { return Err("[files] works with a phone container, a phone over ADB and a separate Linux desktop. This computer's own desktop has its files already".into()); }
        }
        if c.rules.apps.is_empty() { return Err("rules.apps is empty: list the apps the agent may use".into()); }
        Ok(c)
    }
    pub fn target(&self) -> Target<'_> { match (&self.phone, &self.desktop) { (Some(p), _) => Target::Phone(p), (_, Some(d)) => Target::Desktop(d), _ => unreachable!("parse() has seen to it") } }
    /// Only our own driver on a phone can record sound so far.
    fn sounds(&self) -> bool { matches!(self.phone, Some(PhoneConfig::Container { .. } | PhoneConfig::Adb { .. })) }
    /// How to listen. Without a [music] block only when the planner is at Cloudflare too, because then the screen goes there already.
    pub fn ears(&self) -> Option<MusicConfig> {
        if !self.sounds() { return None; }
        if let Some(m) = &self.music { return (!m.off).then(|| m.clone()); }
        let (account, _) = self.planner.url.strip_prefix("https://api.cloudflare.com/").and_then(|u| u.split_once("/ai/"))?;
        Some(MusicConfig { url: format!("https://api.cloudflare.com/{account}{EARS}"), key_env: self.planner.key_env.clone(), ..Default::default() })
    }
    /// What the device is, before there is a connection.
    pub fn kind(&self) -> crate::screen::Kind { use crate::screen::Kind::*; match self.target() { Target::Phone(_) => Android, Target::Desktop(DesktopConfig::Here { .. }) => crate::screen::Kind::here(), Target::Desktop(_) => Linux } }
}

/// Android's own notifications and quick settings. They lie over the app, which is still where it was.
pub const SHADE: &str = "com.android.systemui";
/// Windows calls the same program "notepad" or "Notepad", depending on how it was started. Android's names have dots, and there capitals make another app.
fn same_app(a: &str, b: &str) -> bool { a == b || (!b.contains('.') && a.eq_ignore_ascii_case(b)) }
impl Rules {
    /// Whether the agent may use this app. "*" stands for all of them, but two kinds have to be named: Android's notifications, because they show messages and codes from everywhere, and apps that run commands.
    pub fn allows(&self, app: &str) -> bool { !app.is_empty() && self.apps.iter().any(|a| same_app(a, app) || (a == "*" && app != SHADE && !self.commands(app))) }
    /// "gnome-terminal-server", "WindowsTerminal" and "Terminal" are all a "terminal".
    pub fn commands(&self, app: &str) -> bool { let w = crate::rules::words(app); self.commands.iter().any(|c| app.eq_ignore_ascii_case(c) || crate::rules::position(&w, c).is_some()) }
    /// Whether it is one of the system's own permission windows.
    pub fn system(&self, app: &str) -> bool { self.ask_apps.iter().any(|a| same_app(a, app)) }
    pub fn everything(&self) -> bool { self.apps.iter().any(|a| a == "*") }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ONE: &str = include_str!("../../plan6.example.toml");
    #[test] fn it_can_listen_without_any_setting_when_the_planner_is_at_cloudflare() {
        let m = Config::parse(ONE).unwrap().ears().unwrap(); assert_eq!(m.url, "https://api.cloudflare.com/client/v4/accounts/{CLOUDFLARE_ACCOUNT_ID}/ai/run/@cf/cloudflare/clef-omni"); assert_eq!((m.key_env.as_str(), m.theme.as_str(), m.seconds), ("CLOUDFLARE_API_TOKEN", "", 10));
        let other = ONE.replace("https://api.cloudflare.com/client", "https://example.com/client"); assert!(Config::parse(&other).unwrap().ears().is_none(), "sound goes nowhere new unless the owner says so");
        let with = |c: &str, m: &str| Config::parse(&format!("{c}\n[music]\n{m}")); let m = with(&other, "theme = \"calm\"\nfits = 0.5").unwrap().ears().unwrap(); assert_eq!((m.theme.as_str(), m.fits), ("calm", 0.5)); assert_eq!(m.url, MusicConfig::default().url);
        assert!(with(ONE, "off = true").unwrap().ears().is_none()); for bad in ["seconds = 60", "seconds = 1", "fits = 7", "them = \"x\""] { assert!(with(ONE, bad).is_err(), "{bad}"); }
        let desk = include_str!("../../plan6.linux.example.toml"); assert!(Config::parse(desk).unwrap().ears().is_none()); assert!(with(desk, "theme = \"calm\"").unwrap_err().contains("[music]")); assert!(with(desk, "off = true").is_ok());
    }
    #[test] fn the_example_works() { let c = Config::parse(ONE).unwrap(); assert_eq!(c.planner.api, Api::Openai); assert_eq!(c.kind(), crate::screen::Kind::Android); assert!(c.decider.is_some()); assert!(c.rules.risky.contains(&"publish".to_string()), "word lists keep their defaults"); }
    #[test] fn unstuck_needs_a_safe_relay() {
        let with = |r: &str| Config::parse(&format!("{ONE}\n[unstuck]\nkey_env = \"K\"\n{r}")); let u = with("").unwrap().unstuck.unwrap(); assert!(u.viewer().is_some() && u.api().is_some());
        let u = with("relay = \"wss://relay.example.com\"").unwrap().unstuck.unwrap(); assert!(u.viewer().is_none() && u.api().is_none()); assert!(with("relay = \"ws://127.0.0.1:8787\"").is_ok());
        for bad in ["ws://relay.example.com", "ws://localhost.example.com", "https://x.example"] { assert!(with(&format!("relay = \"{bad}\"")).is_err(), "{bad}"); }
    }
    #[test] fn a_star_is_the_whole_phone() { let r = |a: &str| Rules { apps: vec![a.into()], ..Default::default() }; assert!(r("*").allows("any.app") && !r("*").allows("") && !r("*").allows(SHADE) && r(SHADE).allows(SHADE) && r("a").allows("a") && !r("a").allows("b")); }
    #[test] fn capitals_make_another_app_only_on_android() {
        let r = Rules { apps: vec!["Notepad".into(), "com.a.App".into()], ask_apps: vec!["CredentialUIBroker".into()], ..Default::default() };
        for a in ["notepad", "NOTEPAD", "com.a.App"] { assert!(r.allows(a), "{a}"); } for a in ["notepad2", "com.a.app", "", "credentialuibroker"] { assert!(!r.allows(a), "{a}"); }
        assert!(r.system("credentialuibroker") && !r.system("notepad"));
    }
    #[test] fn the_other_examples_fit() {
        for t in [include_str!("../../plan6.windows.example.toml"), include_str!("../../plan6.linux.example.toml")] { assert!(matches!(Config::parse(t).unwrap().target(), Target::Desktop(DesktopConfig::Here { quiet: 5 }))); }
        let c = Config::parse(include_str!("../../plan6.android.example.toml")).unwrap(); assert!(matches!(c.target(), Target::Phone(PhoneConfig::Adb { .. }))); assert_eq!(c.driver.as_deref(), Some("android/driver/bin/driver.jar"));
    }
    #[test] fn the_example_for_a_mac_fits() { let c = Config::parse(include_str!("../../plan6.mac.example.toml")).unwrap(); assert!(matches!(c.target(), Target::Desktop(DesktopConfig::Here { quiet: 5 }))); assert!(c.rules.allows("TextEdit") && !c.rules.allows("Finder") && c.decider.is_some()); }
    #[test] fn one_device_only() {
        let with = |d: &str| Config::parse(&ONE.replace("[phone]\nconnect = \"container\"", &format!("{d}\n[phone]\nconnect = \"container\""))); assert!(with("").is_ok()); assert!(with("[desktop]\nconnect = \"here\"").unwrap_err().contains("one device"));
        let two = include_str!("../../plan6.desktop.example.toml"); let c = Config::parse(two).unwrap(); assert!(matches!(c.target(), Target::Desktop(DesktopConfig::Container { name }) if name == "desk1")); assert_eq!(c.kind(), crate::screen::Kind::Linux);
        let c = Config::parse(&two.replace("connect = \"container\"", "connect = \"here\"").replace("name = \"desk1\"", "")).unwrap(); assert!(matches!(c.target(), Target::Desktop(DesktopConfig::Here { quiet: 5 }))); assert_eq!(c.kind(), crate::screen::Kind::here());
        assert!(Config::parse(&two.replace("[desktop]", "[other]")).is_err()); assert!(Config::parse(&format!("[planner]{}", two.split_once("[planner]").unwrap().1)).unwrap_err().contains("one device"));
    }
    #[test] fn apps_that_run_commands_have_to_be_named() {
        let all = Rules { apps: vec!["*".into()], ..Default::default() };
        for a in ["Terminal", "gnome-terminal-server", "xfce4-terminal", "WindowsTerminal", "iTerm2", "cmd", "cmd.exe", "powershell", "Script Editor", "konsole", "Run"] { assert!(!all.allows(a) && all.commands(a), "{a}"); assert!(Rules { apps: vec![a.into()], ..Default::default() }.allows(a), "{a}"); }
        for a in ["mousepad", "Firefox", "TextEdit", "notepad", "com.instagram.android", "Commander", "Runner"] { assert!(all.allows(a), "{a}"); }
    }
    #[test] fn mistakes_are_not_ignored() { assert!(Config::parse(&ONE.replace("max_dollars", "max_dolars")).unwrap_err().contains("max_dolars")); assert!(Config::parse(&ONE.replace("apps = [\"org.chromium.webview_shell\"]", "apps = []")).unwrap_err().contains("apps")); }
    #[test] fn places_to_send_to() {
        let with = |r: &str| Config::parse(&format!("{ONE}\n[send.sheet]\n{r}")); let c = with("url = \"https://x.y/z\"\nabout = \"my prices\"\nkey_env = \"K\"\nkey_in_body = true").unwrap(); assert_eq!(c.rules.send["sheet"].about, "my prices"); assert!(Config::parse(ONE).unwrap().rules.send.is_empty());
        for (r, ok) in [("url = \"http://127.0.0.1:8/x\"", true), ("url = \"http://localhost\"", true), ("url = \"http://localhost.evil.com\"", false), ("url = \"http://x.y\"", false), ("url = \"https://x\"\nkey_in_body = true", false), ("about = \"x\"", false), ("url = \"https://x\"\nkey = \"no\"", false)] { assert_eq!(with(r).is_ok(), ok, "{r}"); }
    }
    #[test] fn folders_to_keep_the_same() {
        let with = |r: &str| Config::parse(&format!("{ONE}\n[files]\n{r}")); let f = with("").unwrap().files.unwrap(); assert_eq!((f.folder.as_str(), f.folders, f.max_mb), ("shared", vec!["Plan6".to_string()], 500)); assert!(with("folders = [\"DCIM/Camera\", \"Download\"]").is_ok());
        for n in ["", "..", "a/../b", "/x", "Android", "Android/data", ".x", "a:b"] { assert!(with(&format!("folders = [\"{n}\"]")).is_err(), "{n}"); }
        assert!(with("").unwrap().rules.store.is_none()); let s = with("from = [\"/p/q\"]").unwrap().rules.store.unwrap(); assert_eq!((s.from[0].as_str(), s.newest, s.max), ("/p/q", 100, 500_000_000)); for r in ["from = [\"~/x\"]", "from = [\"\"]", "from = [\"/x\"]\nnewest = 0"] { assert!(with(r).is_err(), "{r}"); }
        assert!(Config::parse(&format!("{}\n[files]", include_str!("../../plan6.linux.example.toml"))).is_err());
    }
}
