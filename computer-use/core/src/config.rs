//! Settings, from plan6.toml.
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config { /** Folder for approvals, pictures and logs. */ #[serde(default = "runs")] pub runs: String, /** Our program for the phone or the desktop, when it is not where it is built. */ pub driver: Option<String>, pub phone: Option<PhoneConfig>, pub desktop: Option<DesktopConfig>, /** What the main device is for, when there are others. */ #[serde(default)] pub main: String, /** Other devices, by the name that the owner calls them. */ #[serde(default)] pub devices: std::collections::BTreeMap<String, DeviceConfig>, /** The one of `devices` that is used now. Empty for the main one. */ #[serde(skip)] pub on: String, /** Folders to keep the same here and on the device. */ pub files: Option<FilesConfig>, /** Pictures and recordings of the screen. */ #[serde(default)] pub keep: KeepConfig, /** Places that watched posts may be sent to. */ #[serde(default)] pub send: std::collections::BTreeMap<String, SendConfig>, pub planner: ModelConfig, pub decider: Option<JevConfig>, /** Sends questions, approvals and the live phone to the owner's own device. */ pub unstuck: Option<UnstuckConfig>, /** How the agent listens to music. */ pub music: Option<MusicConfig>, /** How it writes posts. */ #[serde(default)] pub content: ContentConfig, #[serde(default)] pub chat: ChatConfig, /** The one that the owner talks to. */ #[serde(default)] pub assistant: AssistantConfig, /** Speaking and own recordings. */ #[serde(default)] pub voice: VoiceConfig, #[serde(default)] pub memory: MemoryConfig, pub rules: Rules }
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
/// One more phone or desktop. The rest of the settings is the same for all.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceConfig { pub phone: Option<PhoneConfig>, pub desktop: Option<DesktopConfig>, /** What it is for, such as whose account is signed in there. */ #[serde(default)] pub about: String, /** Instead of rules.apps. */ pub apps: Option<Vec<String>> }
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
/// Where pictures and recordings that the agent makes of the screen are kept on this computer. Without `folder`: "kept" in the folder with the logs.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KeepConfig { pub folder: Option<String>, /** Keep nothing. */ pub off: bool, /** Also for goals that other agents give. Without it only for the owner's own. */ pub for_others: bool }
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
/// How messages in chats are written.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChatConfig {
    /// Language and tone, in words. `people` has another one for single people or groups.
    pub style: String, pub people: std::collections::BTreeMap<String, String>,
    /// What others may be told about the owner or their shop.
    pub about: String,
    /// How long to wait for an answer.
    pub minutes: u64,
}
impl Default for ChatConfig { fn default() -> Self { ChatConfig { style: String::new(), people: Default::default(), about: String::new(), minutes: 10 } } }
/// How posts are written.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContentConfig {
    /// Language, tone and length, in words. `apps` has another one for single apps, such as threads.
    pub style: String, pub apps: std::collections::BTreeMap<String, String>,
    /// What may be said about the owner or their shop.
    pub about: String,
    /// Always added, the most important first. And words that must never be in a post.
    pub hashtags: Vec<String>, pub never: Vec<String>,
    /// The posts are for a business, so only music that apps offer for that.
    pub business: bool,
}
/// What the microphone hears when the agent records something.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VoiceConfig {
    /// The computer's voice that reads out words, one of the names of Cloudflare's aura-1.
    pub speaker: String,
    /// Folders on this computer with the owner's own recordings.
    pub from: Vec<String>,
}
impl Default for VoiceConfig { fn default() -> Self { VoiceConfig { speaker: "asteria".into(), from: vec![] } } }
/// What the agent remembers about apps, in the folder with the logs.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MemoryConfig { /** Remember nothing and use nothing remembered. */ pub off: bool }
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AssistantConfig { /** When a page to write on is always open in Unstuck, such as "08:00-21:00". Each hour a new one with an alert. */ pub phone: String }
impl AssistantConfig {
    pub fn hours(&self) -> Result<Option<(jiff::civil::Time, jiff::civil::Time)>, String> {
        if self.phone.is_empty() { return Ok(None); } let time = |t: &str| jiff::civil::Time::strptime("%H:%M", t.trim()).ok();
        self.phone.split_once('-').and_then(|(a, b)| Some((time(a)?, time(b)?))).filter(|(a, b)| a != b).map(Some).ok_or(format!("assistant.phone: \"{}\" must look like \"08:00-21:00\"", self.phone))
    }
}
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
    /// Empty: the planner's own when that is at Cloudflare.
    pub url: String, pub key_env: String, /** Dollars per million tokens. */ pub price_in: f64,
}
impl Default for MusicConfig {
    fn default() -> Self { MusicConfig { off: false, theme: String::new(), seconds: 10, fits: 0.5, url: String::new(), key_env: String::new(), price_in: 0.15 } }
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
    /// The agent may read the notifications of the allowed apps.
    pub notifications: bool,
    pub max_steps: usize, pub max_plans: usize, pub max_dollars: f64,
    pub approval_minutes: u64,
    /// Where watched posts may be sent, by name. Filled from the [send.…] blocks.
    #[serde(skip)] pub store: Option<crate::files::Store>, /** Where pictures and recordings of the screen go. */ #[serde(skip)] pub keep: Option<crate::files::Keep>,
    #[serde(skip)] pub content: ContentConfig, #[serde(skip)] pub chat: ChatConfig, #[serde(skip)] pub voice: VoiceConfig,
    /// Where files for the camera and the microphone go. None when there is neither.
    #[serde(skip)] pub end: Option<crate::files::End>,
    /// The folder with the owner's standing permissions. None when all is asked, such as for tasks of other agents.
    #[serde(skip)] pub permits: Option<std::path::PathBuf>,
    /// The agent of an app that gave the goal. Only its own standing permissions count then.
    #[serde(skip)] pub from: Option<String>,
    #[serde(skip)] pub send: std::collections::BTreeMap<String, SendConfig>,
    /// Which device it is, when there are several and it is not the main one.
    #[serde(skip)] pub on: String,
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
            challenge: l("captcha,security code,verification code,enter the code,confirm it's you,confirm you're human,not a robot,unusual activity,suspicious login,two-factor,face verification,verify your face,scan your face,position your face,video selfie,verify your identity,identity verification,liveness check,verifikasi wajah,pindai wajah,posisikan wajah,selfie dengan ktp,verifikasi identitas,kode verifikasi,kode keamanan,masukkan kode,aktivitas mencurigakan"),
            sure: 0.8, notifications: true, max_steps: 60, max_plans: 20, max_dollars: 0.5, approval_minutes: 10, store: None, keep: None, content: Default::default(), chat: Default::default(), voice: Default::default(), end: None, permits: None, from: None, send: Default::default(), on: String::new(),
        }
    }
}
pub const MAIN: &str = "main";
/// The device that a goal begins with, and the rest of it.
pub fn aimed(goal: &str) -> Option<(&str, &str)> { let (n, rest) = goal.trim_start().strip_prefix("on ").or_else(|| goal.trim_start().strip_prefix("On "))?.split_once(':')?; (!n.is_empty() && !n.contains(char::is_whitespace)).then_some((n, rest.trim_start())) }
impl Rules { /** The app, and on which device when it is not the main one. */ pub fn place(&self, app: &str) -> String { if self.on.is_empty() { app.into() } else { format!("{app}, on the device \"{}\"", self.on) } } }
impl Config {
    pub fn parse(s: &str) -> Result<Config, String> {
        let c: Config = toml::from_str(s).map_err(|e| e.to_string())?;
        for (n, d) in &c.devices {
            if n.is_empty() || n.len() > 20 || !n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') || n == MAIN { return Err(format!("devices.{n}: a name has up to 20 small letters, digits and hyphens, and is not \"{MAIN}\"")); }
            if d.phone.is_some() == d.desktop.is_some() { return Err(format!("devices.{n} needs one of `phone` and `desktop`")); }
        }
        let all = c.clone().settle()?; for n in c.devices.keys() { c.other(n).map_err(|e| format!("devices.{n}: {e}"))?; } Ok(all)
    }
    fn other(&self, name: &str) -> Result<Config, String> {
        let d = self.devices.get(name).ok_or_else(|| format!("there is no device \"{name}\"; the settings have: {}", [MAIN].into_iter().chain(self.devices.keys().map(|k| k.as_str())).collect::<Vec<_>>().join(", ")))?; let mut c = self.clone();
        (c.phone, c.desktop, c.on, c.rules.on) = (d.phone.clone(), d.desktop.clone(), name.into(), name.into()); (c.rules.end, c.rules.store) = (None, None); if let Some(a) = &d.apps { c.rules.apps = a.clone(); }
        // What this kind of device cannot do is left out, not an error.
        if !c.hears() { c.music = None; }
        if matches!(c.phone, Some(PhoneConfig::Appium { .. })) || c.here() && c.files.as_ref().is_some_and(|f| f.from.is_empty()) { c.files = None; }
        c.settle()
    }
    /// The settings for one of the devices, by its name.
    pub fn device(&self, name: &str) -> Result<Config, String> { if name == MAIN || name == self.on { Ok(self.clone()) } else { self.other(name) } }
    /// A goal can begin with "on NAME: ". Gives the settings for that device and the goal without it.
    pub fn aim<'a>(&self, goal: &'a str) -> Result<(Config, &'a str), String> {
        match (self.devices.is_empty(), aimed(goal)) { (false, Some((n, rest))) => Ok((self.device(n)?, rest)), _ => Ok((self.clone(), goal)) }
    }
    /// The agent works on this computer's own desktop.
    pub fn here(&self) -> bool { matches!(self.desktop, Some(DesktopConfig::Here { .. })) }
    fn settle(mut self) -> Result<Config, String> {
        let c = &mut self;
        if let Some(u) = &c.unstuck { let local = ["ws://127.0.0.1", "ws://localhost"].iter().any(|p| u.relay.strip_prefix(p).is_some_and(|r| r.is_empty() || r.starts_with([':', '/']))); if !u.relay.starts_with("wss://") && !local { return Err("unstuck.relay must start with wss://".into()); } }
        if c.phone.is_some() == c.desktop.is_some() { return Err("name one device: a [phone] or a [desktop]".into()); }
        if let Some(m) = &c.music {
            if !(3..=20).contains(&m.seconds) { return Err("music.seconds must be from 3 to 20".into()); }
            if !(0.0..=1.0).contains(&m.fits) { return Err("music.fits must be from 0 to 1".into()); }
            if !m.off && !c.hears() { return Err("[music] works on an Android phone with our own driver and on Linux and Windows desktops so far, not on a Mac or through Appium: remove that block".into()); }
        }
        for (n, p) in &c.send { if n.trim() != n || n.is_empty() { return Err("a [send.…] block needs a name".into()); }
        if !p.url.starts_with("https://") && !p.local() { return Err(format!("send.{n}.url must start with https://")); }
        if p.key_in_body && p.key_env.is_empty() { return Err(format!("send.{n}.key_in_body needs key_env")); } }
        c.rules.send = c.send.clone(); c.rules.content = c.content.clone(); c.rules.chat = c.chat.clone(); c.rules.voice = c.voice.clone();
        if let Some(d) = c.voice.from.iter().find(|d| d.is_empty() || d.starts_with('~')) { return Err(format!("voice.from: write the whole path instead of \"{d}\"")); }
        if let Some(d) = c.keep.folder.iter().find(|d| d.is_empty() || d.starts_with('~')) { return Err(format!("keep.folder: write the whole path instead of \"{d}\"")); }
        c.rules.keep = c.kept(); if c.sounds() { c.rules.end = crate::files::End::of(c); }
        if c.assistant.hours()?.is_some() && c.unstuck.is_none() { return Err("assistant.phone needs an [unstuck] block".into()); }
        if !(1..=240).contains(&c.chat.minutes) { return Err("chat.minutes must be from 1 to 240".into()); }
        if let Some(f) = &c.files {
            if let Some(d) = f.from.iter().find(|d| d.is_empty() || d.starts_with('~')) { return Err(format!("files.from: write the whole path instead of \"{d}\"")); }
            if !(1..=500).contains(&f.newest) { return Err("files.newest must be from 1 to 500".into()); }
            if !f.from.is_empty() && !c.planner.images { return Err("files.from needs a planner that sees pictures (images = true)".into()); }
            // The folders that are the same on both sides are the owner's own too.
            let from: Vec<String> = f.from.iter().cloned().chain(f.folders.iter().filter(|_| !c.here()).map(|n| format!("{}/{n}", f.folder.trim_end_matches('/')))).collect();
            if let (true, Some(end)) = (c.planner.images, crate::files::End::of(c)) { c.rules.store = Some(crate::files::Store { from, newest: f.newest, max: f.max_mb * 1_000_000, end }); }
            for n in &f.folders { if n.is_empty() || n == "Android" || n.starts_with("Android/") || n.split('/').any(|p| p.is_empty() || p.starts_with('.') || p.chars().any(|c| c.is_control() || c == '\\' || c == ':')) { return Err(format!("files.folders: \"{n}\" is not a folder that can be kept the same")); } }
            if matches!(c.phone, Some(PhoneConfig::Appium { .. })) { return Err("[files] works with a phone container, a phone over ADB and desktops, not through Appium".into()); }
            if c.here() && f.from.is_empty() { return Err("[files] on this computer's own desktop needs `from`: the folders with your photos. Nothing has to be copied there".into()); }
        }
        if c.rules.apps.is_empty() { return Err("rules.apps is empty: list the apps the agent may use".into()); }
        Ok(self)
    }
    pub fn target(&self) -> Target<'_> { match (&self.phone, &self.desktop) { (Some(p), _) => Target::Phone(p), (_, Some(d)) => Target::Desktop(d), _ => unreachable!("parse() has seen to it") } }
    /// Where pictures and recordings of the screen go.
    /// On the owner's own desktop a recording would hold what every program plays, such as a call. So there it has sound only when they let the agent listen.
    pub fn kept(&self) -> Option<crate::files::Keep> { (!self.keep.off).then(|| crate::files::Keep { dir: self.keep.folder.as_ref().map_or_else(|| std::path::Path::new(&self.runs).join("kept"), Into::into), end: crate::files::End::of(self), sound: !self.here() || self.music.as_ref().is_some_and(|m| !m.off), others: self.keep.for_others }) }
    /// Only our own driver on a phone can record sound so far.
    fn sounds(&self) -> bool { matches!(self.phone, Some(PhoneConfig::Container { .. } | PhoneConfig::Adb { .. })) }
    /// What it plays can be heard.
    fn hears(&self) -> bool { self.sounds() || self.desktop.is_some() && self.kind() != crate::screen::Kind::Macos }
    /// How to listen. Without a [music] block only when the planner is at Cloudflare too, because then the screen goes there already.
    pub fn ears(&self) -> Option<MusicConfig> {
        if !self.hears() || self.here() && self.music.is_none() { return None; } // on the owner's own desktop other things may be heard, such as a call
        let same = self.planner.url.strip_prefix("https://api.cloudflare.com/").and_then(|u| u.split_once("/ai/")).map(|(account, _)| (format!("https://api.cloudflare.com/{account}{EARS}"), self.planner.key_env.clone()));
        let mut m = match &self.music { Some(m) if m.off => return None, Some(m) => m.clone(), None => { same.as_ref()?; MusicConfig::default() } };
        let (url, key) = same.unwrap_or((format!("https://api.cloudflare.com/client/v4/accounts/{{CLOUDFLARE_ACCOUNT_ID}}{EARS}"), "CLOUDFLARE_API_TOKEN".into())); if m.url.is_empty() { m.url = url; }
        if m.key_env.is_empty() { m.key_env = key; } Some(m)
    }
    /// What the device is, before there is a connection.
    pub fn kind(&self) -> crate::screen::Kind { use crate::screen::Kind::*; match self.target() { Target::Phone(_) => Android, Target::Desktop(DesktopConfig::Here { .. }) => crate::screen::Kind::here(), Target::Desktop(_) => Linux } }
}

/// Android's own notifications and quick settings. They lie over the app, which is still where it was.
pub const SHADE: &str = "com.android.systemui";
/// Windows calls the same program "notepad" or "Notepad", depending on how it was started. Android's names have dots, and there capitals make another app.
fn same_app(a: &str, b: &str) -> bool { a == b || (!b.contains('.') && a.eq_ignore_ascii_case(b)) }
impl Rules {
    /// The notifications of the allowed apps: these apps, what they told, and how many others there are.
    #[allow(clippy::type_complexity)]
    pub fn notices(&self, d: &mut dyn crate::device::Device) -> Result<(Vec<String>, Vec<crate::device::Notice>, usize), crate::device::DeviceError> {
        let apps = if self.everything() { d.apps()?.into_iter().filter(|a| self.allows(a)).collect() } else { self.apps.clone() }; let (l, others) = d.notices(&apps)?; Ok((apps, l.into_iter().filter(|n| self.allows(&n.app)).collect(), others))
    }
    /// For a goal that is not the owner's own.
    pub fn for_others(&mut self) { self.from.get_or_insert_with(|| "another agent".into()); if self.keep.as_ref().is_some_and(|k| !k.others) { self.keep = None; } }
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
    #[test] fn pictures_of_the_screen_go_into_a_folder_of_their_own() {
        let with = |t: &str| Config::parse(&format!("{ONE}\n{t}")); let k = with("").unwrap().rules.keep.unwrap(); assert_eq!(k.dir, std::path::Path::new("runs/kept")); assert!(matches!(k.end, Some(crate::files::End::Phone(_))));
        assert_eq!(with("[keep]\nfolder = \"/p/q\"").unwrap().rules.keep.unwrap().dir, std::path::Path::new("/p/q")); assert!(with("[keep]\noff = true").unwrap().rules.keep.is_none()); assert!(with("[keep]\nfolder = \"~/x\"").unwrap_err().contains("whole path"));
    }
    #[test] fn several_devices() {
        let with = |d: &str| Config::parse(&format!("{ONE}\n{d}")); let two = "[devices.shop]\nphone = { connect = \"container\", name = \"phone2\" }\nabout = \"the shop\"\napps = [\"com.shop\"]\n[devices.old-pc]\ndesktop = { connect = \"here\" }";
        let c = with(two).unwrap(); assert!(c.on.is_empty() && c.rules.place("x") == "x"); let (s, goal) = c.aim("On shop: post it: now").unwrap(); assert_eq!((s.on.as_str(), goal, s.rules.apps.as_slice(), s.rules.place("x").as_str()), ("shop", "post it: now", &["com.shop".to_string()][..], "x, on the device \"shop\""));
        assert!(matches!(s.phone, Some(PhoneConfig::Container { ref name, .. }) if name == "phone2")); let p = c.device("old-pc").unwrap(); assert!(p.kind().desktop() && p.phone.is_none() && p.files.is_none() && p.rules.end.is_none()); assert_eq!(p.rules.apps, c.rules.apps);
        for g in ["post it", "on main: post it"] { let (m, g) = c.aim(g).unwrap(); assert_eq!((m.on.as_str(), g), ("", "post it")); } assert!(c.aim("on shpo: post it").unwrap_err().contains("main, old-pc, shop"), "never on another device than was meant");
        assert_eq!(c.aim("on Monday evening: post").unwrap().1, "on Monday evening: post"); let one = Config::parse(ONE).unwrap(); assert_eq!(one.aim("on monday: post").unwrap().1, "on monday: post");
        for bad in ["[devices.Shop]\nphone = { connect = \"adb\", serial = \"x\" }", "[devices.main]\nphone = { connect = \"adb\", serial = \"x\" }", "[devices.a]\nabout = \"x\"", "[devices.a]\nphone = { connect = \"adb\", serial = \"x\" }\napps = []"] { assert!(with(bad).is_err(), "{bad}"); }
    }
    #[test] fn it_can_listen_without_any_setting_when_the_planner_is_at_cloudflare() {
        let m = Config::parse(ONE).unwrap().ears().unwrap(); assert_eq!(m.url, "https://api.cloudflare.com/client/v4/accounts/{CLOUDFLARE_ACCOUNT_ID}/ai/run/@cf/cloudflare/clef-omni"); assert_eq!((m.key_env.as_str(), m.theme.as_str(), m.seconds), ("CLOUDFLARE_API_TOKEN", "", 10));
        let other = ONE.replace("https://api.cloudflare.com/client", "https://example.com/client"); assert!(Config::parse(&other).unwrap().ears().is_none(), "sound goes nowhere new unless the owner says so");
        let with = |c: &str, m: &str| Config::parse(&format!("{c}\n[music]\n{m}")); let m = with(&other, "theme = \"calm\"\nfits = 0.5").unwrap().ears().unwrap(); assert_eq!((m.theme.as_str(), m.fits), ("calm", 0.5)); assert!(m.url.ends_with(EARS) && m.key_env == "CLOUDFLARE_API_TOKEN");
        let m = with(&ONE.replace("CLOUDFLARE_API_TOKEN", "MY_KEY"), "theme = \"calm\"").unwrap().ears().unwrap(); assert_eq!((m.key_env.as_str(), m.theme.as_str()), ("MY_KEY", "calm"), "a theme alone keeps the planner's key");
        assert!(with(ONE, "off = true").unwrap().ears().is_none()); for bad in ["seconds = 60", "seconds = 1", "fits = 7", "them = \"x\""] { assert!(with(ONE, bad).is_err(), "{bad}"); }
        let desk = include_str!("../../plan6.linux.example.toml"); assert!(Config::parse(desk).unwrap().ears().is_none()); // on the owner's own desktop only when they ask for it, and only where it can be done
        let own = with(desk, "theme = \"calm\""); if !cfg!(target_os = "macos") { assert_eq!(own.unwrap().ears().unwrap().theme, "calm"); } else { assert!(own.unwrap_err().contains("[music]")); } let apart = Config::parse(include_str!("../../plan6.desktop.example.toml")).unwrap(); assert!(apart.ears().is_some() && apart.rules.end.is_none()); assert!(with(desk, "off = true").is_ok());
    }
    #[test] fn recordings_and_notifications_follow_the_settings() {
        let c = Config::parse(ONE).unwrap(); let k = c.rules.keep.as_ref().unwrap(); assert!(c.rules.notifications && k.sound && !k.others, "a phone of the agent's own"); let mut r = c.rules.clone(); r.for_others(); assert!(r.keep.is_none() && r.from.is_some(), "a goal over MCP is not the owner's own"); r.from = Some("x".into()); r.for_others(); assert_eq!(r.from.as_deref(), Some("x"));
        let c = Config::parse(&format!("{ONE}\n[keep]\nfor_others = true")).unwrap(); let mut r = c.rules; r.for_others(); assert!(r.keep.is_some()); assert!(!Config::parse(&ONE.replace("max_steps = 60", "notifications = false\nmax_steps = 60")).unwrap().rules.notifications);
        let desk = include_str!("../../plan6.linux.example.toml"); let sound = |more: &str| Config::parse(&format!("{desk}\n{more}")).unwrap().rules.keep.unwrap().sound; assert!(!sound("")); assert!(!sound("[music]\noff = true")); if !cfg!(target_os = "macos") { assert!(sound("[music]\ntheme = \"calm\"")); } assert!(Config::parse(include_str!("../../plan6.desktop.example.toml")).unwrap().rules.keep.unwrap().sound, "the separate desktop plays only what the agent does");
    }
    #[test] fn the_example_works() { let c = Config::parse(ONE).unwrap(); assert_eq!(c.planner.api, Api::Openai); assert_eq!(c.kind(), crate::screen::Kind::Android); assert!(c.decider.is_some()); assert!(c.rules.risky.contains(&"publish".to_string()), "word lists keep their defaults"); }
    #[test] fn the_hours_of_the_chat_are_checked() {
        let h = |p: &str| AssistantConfig { phone: p.into() }.hours(); assert_eq!(h("").unwrap(), None); assert_eq!(h("08:00 - 21:30").unwrap(), Some((jiff::civil::time(8, 0, 0, 0), jiff::civil::time(21, 30, 0, 0)))); for bad in ["8", "08:00", "08:00-08:00", "25:00-26:00"] { assert!(h(bad).is_err(), "{bad}"); }
    }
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
        assert_eq!(with("").unwrap().rules.store.unwrap().from.len(), with("").unwrap().files.unwrap().folders.len(), "the synced folders can be chosen from"); let s = with("from = [\"/p/q\"]").unwrap().rules.store.unwrap(); assert!(s.from.len() > 1); assert_eq!((s.from[0].as_str(), s.newest, s.max), ("/p/q", 100, 500_000_000)); for r in ["from = [\"~/x\"]", "from = [\"\"]", "from = [\"/x\"]\nnewest = 0"] { assert!(with(r).is_err(), "{r}"); }
        let own = |r: &str| Config::parse(&format!("{}\n[files]\n{r}", include_str!("../../plan6.linux.example.toml"))); assert!(own("").unwrap_err().contains("needs `from`")); let c = own("from = [\"/p\"]").unwrap(); let s = c.rules.store.as_ref().unwrap(); assert_eq!(s.from, ["/p"]); assert!(matches!(s.end, crate::files::End::Here(_)) && c.here());
        assert!(crate::files::sync(&c, std::path::Path::new("/nowhere")).unwrap_err().contains("nothing has to be copied"));
        let m = Config::parse(&format!("{ONE}\n[files]\nfrom = [\"/p\"]\n[devices.pc]\ndesktop = {{ connect = \"here\" }}\n")).unwrap(); assert!(m.device("pc").is_ok_and(|d| d.rules.store.is_some_and(|s| s.from == ["/p"])));
    }
    #[test] fn the_voice_and_where_its_files_go() {
        let of = |phone: &str, more: &str| Config::parse(&format!("[phone]\n{phone}\n[planner]\napi = \"openai\"\nurl = \"https://m/v1\"\nmodel = \"m\"\nkey_env = \"K\"\nprice_in = 1\nprice_out = 1\n[rules]\napps = [\"a\"]\n{more}")); let own = "connect = \"container\"\nname = \"x\"";
        let c = of(own, "").unwrap(); assert_eq!(c.rules.voice.speaker, "asteria"); assert!(c.rules.end.is_some() && c.rules.store.is_none()); let c = of(own, "[voice]\nspeaker = \"orion\"\nfrom = [\"/v\"]\n").unwrap(); assert_eq!((c.rules.voice.speaker.as_str(), c.rules.voice.from.len()), ("orion", 1));
        for bad in ["from = [\"~/v\"]", "from = [\"\"]", "name = \"x\""] { assert!(of(own, &format!("[voice]\n{bad}\n")).is_err(), "{bad}"); } assert!(of("connect = \"appium\"\nurl = \"http://127.0.0.1:4723\"", "").is_ok_and(|c| c.rules.end.is_none()));
    }
    #[test] fn how_messages_are_written() {
        let base = "[phone]\nconnect = \"container\"\nname = \"x\"\n[planner]\napi = \"openai\"\nurl = \"https://m/v1\"\nmodel = \"m\"\nkey_env = \"K\"\nprice_in = 1\nprice_out = 1\n[rules]\napps = [\"a\"]\n";
        let c = Config::parse(base).unwrap(); assert_eq!((c.rules.chat.minutes, c.rules.chat.style.as_str()), (10, ""));
        let c = Config::parse(&format!("{base}[chat]\nstyle = \"warm\"\nabout = \"a shop\"\nminutes = 30\npeople = {{ Ibu = \"polite\" }}\n")).unwrap(); assert_eq!((c.rules.chat.minutes, c.rules.chat.people["Ibu"].as_str()), (30, "polite"));
        for bad in ["minutes = 0", "minutes = 241", "tone = \"x\""] { assert!(Config::parse(&format!("{base}[chat]\n{bad}\n")).is_err(), "{bad}"); }
    }
}
