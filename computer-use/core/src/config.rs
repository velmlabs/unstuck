//! Settings, from plan6.toml.
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config { /** Folder for approvals, pictures and logs. */ #[serde(default = "runs")] pub runs: String, /** Our program for the phone or the desktop, when it is not where it is built. */ pub driver: Option<String>, pub phone: Option<PhoneConfig>, pub desktop: Option<DesktopConfig>, pub planner: ModelConfig, pub decider: Option<JevConfig>, /** Sends questions, approvals and the live phone to the owner's own device. */ pub unstuck: Option<UnstuckConfig>, pub rules: Rules }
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
            sure: 0.8, max_steps: 60, max_plans: 20, max_dollars: 0.5, approval_minutes: 10,
        }
    }
}
impl Config {
    pub fn parse(s: &str) -> Result<Config, String> {
        let c: Config = toml::from_str(s).map_err(|e| e.to_string())?;
        if let Some(u) = &c.unstuck { let local = ["ws://127.0.0.1", "ws://localhost"].iter().any(|p| u.relay.strip_prefix(p).is_some_and(|r| r.is_empty() || r.starts_with([':', '/']))); if !u.relay.starts_with("wss://") && !local { return Err("unstuck.relay must start with wss://".into()); } }
        if c.phone.is_some() == c.desktop.is_some() { return Err("name one device: a [phone] or a [desktop]".into()); }
        if c.rules.apps.is_empty() { return Err("rules.apps is empty: list the apps the agent may use".into()); }
        Ok(c)
    }
    pub fn target(&self) -> Target<'_> { match (&self.phone, &self.desktop) { (Some(p), _) => Target::Phone(p), (_, Some(d)) => Target::Desktop(d), _ => unreachable!("parse() has seen to it") } }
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
}
