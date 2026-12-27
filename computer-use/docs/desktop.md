# Using the agent on a desktop

The same agent that uses a phone can use a desktop: it reads the windows, clicks and types, and asks you before anything others will see, before deleting, paying, and before everything in a terminal. There are two ways, and `plan6.toml` picks one:

| | A separate desktop | Your own desktop |
|---|---|---|
| Setting | `connect = "container"` | `connect = "here"` |
| What it is | Linux in a container, on any computer with Docker or Podman, without a GPU | the Mac, Windows PC or Linux desktop (X11) that plan6 runs on |
| What the agent can reach | only what you put in there | the apps in your list, with your files and sign-ins |
| You and the agent | both at once, you keep your own screen | take turns: there is one mouse |

Start with the separate one. Use your own desktop for apps that only you have.

## A separate desktop

```bash
cargo build --release
desktop/linux/start.sh desk1                 # the first time it downloads and builds, about 1 GB
desktop/linux/view.sh desk1                  # see and use it; --watch only shows it
cp plan6.desktop.example.toml plan6.toml     # then edit: models, allowed apps
target/release/plan6 apps                    # the names for rules.apps
target/release/plan6 owner                   # window 1: answers go here
target/release/plan6 run "In Mousepad, write a shopping list and save it as list.txt"   # window 2
```

- **Apps:** Firefox, the file manager Thunar and the editor Mousepad. For others, give any packages of Alpine Linux: `APPS="chromium libreoffice" desktop/linux/start.sh desk1`.
- **Sign-ins:** do them yourself in the window of `view.sh`, once. They stay in the volume `plan6-desktop-desk1`, also after `stop.sh desk1`. `stop.sh desk1 --forget` deletes them for good.
- **Several:** give each its own name.
- **Safety:** the container has no special rights and cannot see your files. It can reach the internet and your network; `NETWORK=<name>` puts it in a Docker network of your own, which can limit that. The port for `view.sh` is open to this computer only, with a new password each time.
- Firefox normally adds a second wall inside itself. It needs a right that containers don't get, so here the container is the only wall, and Firefox's notice about it is switched off.

## Your own desktop

Build with `cargo build --release` on that computer, and put this in `plan6.toml`:

```toml
[desktop]
connect = "here"
quiet = 5          # the agent waits until you left the mouse and keyboard alone for so many seconds
```

**A Mac without Rust or Xcode:** on GitHub, open Releases and download `plan6-mac.tar.gz` from the draft *plan6 for Mac* (Apple Silicon only). For a newer version, start *mac download* under Actions first. Then, in Terminal:

```bash
cd ~/Downloads
tar xf plan6-mac.tar* && cd plan6-mac        # Safari may have made a .tar of it already
xattr -dr com.apple.quarantine .             # it is not signed by Apple; this says that you trust it
./plan6 look screen.jpg
```

Settings are in its `plan6.toml`. Where this page says `target/release/plan6`, write `./plan6`.

**Linux without Rust:** on GitHub, open Releases and download `plan6-linux.tar.gz` from the draft *plan6 for Linux* (64-bit Intel or AMD, Ubuntu 22.04 or as new). For a newer version, start *linux download* under Actions first. Then, in a terminal:

```bash
echo $XDG_SESSION_TYPE                       # has to say x11, see below
cd ~/Downloads
tar xf plan6-linux.tar.gz && cd plan6-linux
./plan6 apps                                 # the names for rules.apps in plan6.toml
sleep 5; ./plan6 look screen.jpg             # click another window meanwhile: writes what is in it
```

Settings are in its `plan6.toml`, which allows the editors Mousepad and Text Editor.

**Windows without Rust:** on GitHub, open Releases and download `plan6-windows.zip` from the draft *plan6 for Windows* (64-bit). For a newer version, start *windows download* under Actions first. Then, in PowerShell:

```powershell
cd ~\Downloads
Expand-Archive plan6-windows.zip . ; cd plan6-windows
Get-ChildItem | Unblock-File                 # it is not signed; this says that you trust it
.\plan6.exe look screen.jpg                  # writes what is in the front window, here PowerShell itself
start screen.jpg
```

Settings are in its `plan6.toml`, which allows only Notepad. Then open PowerShell twice in that folder:

```powershell
.\plan6.exe owner                            # window 1: answers go here
```

```powershell
$env:CLOUDFLARE_ACCOUNT_ID = "..."           # window 2. The keys are forgotten when it closes
$env:CLOUDFLARE_API_TOKEN = "..."
$env:TYPESAFE_API_KEY = "..."
.\plan6.exe run "In Notepad, write a shopping list with milk, eggs and bread, and save it on the Desktop as Shopping List"
```

These lines are for PowerShell. In a bash window, such as Git Bash or MSYS2, write `export CLOUDFLARE_ACCOUNT_ID="..."` and `./plan6.exe` instead; plan6 was not tried there, so use PowerShell if `owner` does not take your answers.

Notepad on Windows 11 opens again what was open before: save and close your own notes first. Then leave the mouse and keyboard alone: the agent starts once they have been still for 5 seconds. Where this page says `target/release/plan6`, write `.\plan6.exe`.

`target/release/plan6 look screen.jpg` shows whether it works, before any model is involved.

- **Mac** (Apple Silicon or Intel, macOS 14 or newer): macOS asks twice, for *Accessibility* (to click and read) and *Screen & System Audio Recording* (to see). Switch both on in System Settings, Privacy & Security, for the app you start plan6 from, such as Terminal, then quit that app and start it again.
- **Windows** 10 or 11: nothing to allow. Windows does not let plan6 use windows of programs that run as administrator; don't run plan6 as administrator to get around that.
- **Linux:** needs X11. Wayland doesn't tell a program where windows are, so plan6 refuses to start there. Choose an "Xorg" session at the sign-in screen, or use a separate desktop. Building needs the package `libxkbcommon-dev`.

**You come first.** When you touch the mouse or keyboard, the agent stops before its next click and goes on once you are done. `target/release/plan6 pause` holds it for longer, `resume` lets it go on. You can answer its questions in a window on the same desktop: it brings its app back to the front, and your yes counts only if that window is still exactly as you were shown.

## What the agent sees

Only the window in front, with its menus and dialogs. Other windows are black in its pictures and not in its lists. If the window in front belongs to an app that is not in `rules.apps`, no model sees it. The names of windows are shown to the models, for allowed apps.

You see everything when you take over with `plan6 takeover` or [Unstuck](unstuck.md).

## Photos, notifications and sound

| | Separate desktop | Your own Linux desktop | Windows | Mac |
|---|---|---|---|---|
| Choose from your own photos and videos | with `[files]` | with `[files] from` | with `[files] from` | with `[files] from` |
| Read notifications and react to them | yes | yes | no | no |
| Hear what is played, and choose music | yes | only with a `[music]` block | only with a `[music]` block | no |
| Record the screen | yes | yes, with sound only with a `[music]` block | the same | no |

**Your own photos.** Name the folders that the agent may choose from, then say "attach the newest beach photo":

```toml
[files]
from = ["/home/you/Pictures"]
```

On your own desktop the chosen file is copied to `Pictures/Plan6`, and the agent picks that copy in the app's file window. Your originals stay as they are. How it chooses is in [Post one of your own photos](agent.md#post-one-of-your-own-photos).

**Notifications.** "What is new in my notifications?" and "whenever a backup fails, tell me" work as on a phone, see [agent.md](agent.md). You get only those of the apps in `rules.apps`. An app's own name in the notification has to match its name in `plan6 apps`; others are only counted. On Linux plan6 begins to listen when a goal first asks for notifications and stops when that goal ends; for `plan6 when` it listens while `plan6 chat` is open. It keeps only the messages of the allowed apps and just counts the others. `notifications = false` under `[rules]` switches all of it off. What came before it listened is known only where the notification program is dunst, as on the separate desktop; Ubuntu's own does not tell. Windows and macOS don't let a program like this one read the notifications of others.

**Sound.** The agent hears what the desktop plays, never a microphone. Your own desktop plays everything through one output, so a call or another app would be recorded too. That is why it listens there only if you add a `[music]` block. Recordings of the screen have no sound either without it. On Linux it needs the program `parec`, on Ubuntu and Debian in the package `pulseaudio-utils`; the separate desktop has it already. Windows needs nothing for it. Recording the screen needs the program `ffmpeg` on both; on Windows, get it with `winget install Gyan.FFmpeg` and open a new terminal. Everything else is in [Choosing music](agent.md#choosing-music).

## When something gets in the way

The agent gets back on its way as described in [agent.md](agent.md#when-something-gets-in-the-way). On a desktop also:

- A window that opens behind another one, as Windows does right after you used a different window, is brought to the front.
- An app that is slow to open is started once and waited for, up to a minute at a time; it is started again after three minutes at the earliest. If it still does not open, the agent makes a new plan instead of stopping.

What it never does by itself: press what needs your approval, type a password, or get past a sign-in, a security check or an administrator prompt.

## What needs you

The same as on a phone ([agent.md](agent.md)): publishing, sending, deleting, paying, installing, links to sites that are not in `rules.links`. In addition:

- **Terminals and other apps that run commands** are not part of `apps = ["*"]`. If you name one, you are asked before everything the agent does in it.
- **The app you start plan6 from**, such as Unstuck or a terminal, is never read, shown to a model or used, even if you name it in `apps`. While it is in front, the agent sees nothing there and opens the app it needs. That is only the nearest program above plan6 that has a window: a browser whose link opened Unstuck can be used as usual. A terminal under `tmux` or `screen` can't be told that way.
- **Passwords, codes, and the system's own permission windows:** you do these yourself. The agent never types a password.

A browser needs a special word of care: with Firefox or Chrome in the list, the agent can also type an address into the address bar, and `rules.links` does not cover that. It still asks before it sends, buys or publishes something. If that is too much, use a separate desktop whose browser is signed in to nothing you would miss.

## Limits

- Apps that tell nothing about their windows (some games, drawings, remote screens) can only be used by the picture: the agent asks you before each click on a place that has no name.
- On a Mac and on Linux, an app that is minimised is started again instead; most then show their window. On Windows the window is brought back.
- On a Mac the agent uses the menus of the app, not the Apple menu. Menus and icons at the right of the bar, and the Dock, are not used; apps are opened by name.
- On macOS 26 an app can freeze when it is told to save while it still saves by itself what was just typed (seen with TextEdit). The agent therefore waits 4 seconds between typing and a Cmd shortcut or a menu. That makes it rare, not impossible. If it happens, the log says that the app does not say what is in its window; quit the app with Cmd+Option+Escape and start again.
- On Windows, apps are found through the Start menu, those from the Store by the name you see there. `./plan6 apps` lists the names.
- With several screens on a Mac, the agent sees the one with the window in front.
- macOS gives pictures of the screen to one program of the same name at a time. Run one plan6 at a time.
- Files are chosen by typing or clicking in the app's own window. The agent opens no files behind an app's back; only the folders in `[files] from` are looked through for photos and videos.
- There is no microphone or camera for the agent on desktops, and it does not use the quick settings of the system.

## Tests

`desktop/driver/test/run.py` tests the driver with real apps on Linux, `desktop/linux/test.py` the container, `desktop/practice/hard.py` everyday work in Firefox, Thunar and Mousepad with real models, `desktop/practice/bench.py` the whole agent with real models and a pretend notes app and bank. `desktop/driver/test/own.py` tests a Mac or Windows PC; `desktop/driver/test/notepad.py` runs the whole agent with a pretend model on Windows or Linux; `desktop/driver/test/behind.py` checks on Windows that an app comes to the front. GitHub runs them when you start the workflow *desktops* by hand. Results are in [desktop-design.md](desktop-design.md).
