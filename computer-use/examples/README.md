# One example, every platform

`try.mjs` is the smallest app at the other end of `plan6 host`: it starts plan6, shows what happens and asks you before anything others will see. It is the same program for a phone and for every desktop; only the settings differ. It needs Node 20 and nothing else.

```bash
cargo build --release
cp plan6.linux.example.toml plan6.toml                     # the settings for your platform, see below
node examples/try.mjs plan6.toml                           # looks only: lists the apps, saves screen.jpg. Needs no keys
node examples/try.mjs plan6.toml "In TextEdit, write a note that says Hello"
```

The second form works on a goal. It needs the keys that the settings name, costs money (`max_dollars` is the limit) and may use only the apps in `rules.apps`.

| Platform | Settings | Before you start | Practice app |
|---|---|---|---|
| **Android**, a phone or an emulator | `plan6.android.example.toml` | Android 13 or newer (11 and 12 were not tried) with USB debugging, `adb`. Build the program for the phone once: `android/driver/build.sh` (needs a JDK) | `android/practice`: Photogram, a pretend photo app. `build.sh` needs x86-64 Linux; then `adb install android/practice/bin/practice.apk`, and allow `plan6.practice` |
| **Linux**, the desktop you sit at | `plan6.linux.example.toml` | X11, not Wayland | `desktop/practice/notes.py`, a notes app and a bank. `desktop/practice/host.py` and `bench.py` start it on a desktop nobody sees |
| **Linux, a separate desktop** in a container | `plan6.desktop.example.toml` | Docker or Podman, also on a Mac: `desktop/linux/start.sh desk1` | Mousepad, Firefox and Thunar are in it |
| **macOS** | `plan6.mac.example.toml` | Allow Accessibility and Screen Recording for the app that starts it, such as your terminal | `desktop/practice/Notes.swift`, built by `desktop/driver/test/own.py` (needs Xcode's tools) |
| **Windows** 10 or 11 | `plan6.windows.example.toml` | Nothing | `desktop/practice/Notes.cs`, built by `desktop/driver/test/own.py` |

There is nothing for the iPhone: plan6 has no driver for iOS.

## Where it was tried

| | Looks | Works on a goal, with real models |
|---|---|---|
| Android 13 over ADB, in a container | yes | yes, a question about the practice app |
| Linux, hidden X11 desktop | yes | yes, with two approvals |
| macOS and Windows, GitHub's machines | yes, `.github/workflows/desktops.yml` | not with this program, there are no keys there. `plan6 run` did on a person's own Mac and on a person's own Windows laptop, where it wrote and saved a text in the tabbed Notepad |

A real phone over USB was not tried with this program.
