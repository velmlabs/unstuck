# Computer use in Unstuck Desktop

An agent works for you in the apps on an Android phone or on this computer. You give it a goal, watch it, and can stop it at any time. It asks you before it does anything that others will see.

It is all on one page: **Devices**. **This computer** is the first device; the others are the phones you add.

**Not in version 0.1.10 or earlier.** Your version has it when **Devices** lists **This computer** and you can switch it on. If it can't, [build it yourself](#build-it-yourself).

## This computer

- **macOS** 14 or newer. macOS asks you to allow Unstuck twice, for **Accessibility** (to click and read) and **Screen & System Audio Recording** (to see). Switch both on in System Settings › Privacy & Security, then quit Unstuck and open it again. **You have to do this again after each update** for as long as Unstuck is not signed with an Apple Developer ID: macOS then takes every version for a different app. If a switch is on but nothing works, remove Unstuck from that list and allow it again. Phones need neither permission.
- **Windows** 10 or 11: nothing to allow.
- **Linux:** only with X11, not with Wayland. There is no Linux installer; build it yourself.

## Add a phone

You need a phone with Android 13 or newer (11 and 12 were not tried) and a cable. An Android emulator that runs on this computer works too. There is nothing for the iPhone.

You also need keys for two model services, which you pay directly: an API token and the account ID from Cloudflare, and an API key from TypeSafe.

1. **Get adb**, a small program from Google that reaches the phone. Unstuck doesn't come with it. Download [SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools), unpack it, and put the folder `platform-tools` here:

   | System | Folder |
   |---|---|
   | macOS | `~/Library/Android/sdk` (or `brew install --cask android-platform-tools`) |
   | Windows | `%LOCALAPPDATA%\Android\Sdk` |
   | Linux | `~/Android/Sdk` |

   Already have it? An `adb` in your `PATH` or in the SDK of Android Studio is found too.
2. **On the phone,** open **Settings › About phone** and tap **Build number** seven times. Then open **Developer options** and turn on **USB debugging**. Unstuck never does this for you.
3. **Connect the phone** by cable and tap **Allow** on it.
4. **In Unstuck,** open **Devices** and click **+ Add a phone**. Read what is sent to the model services, tick **I agree**, give the phone a name and click **Add**.
5. **In the phone's Settings in Unstuck,** save both keys and the Cloudflare account ID, and tick the apps the agent may use. It can use no others. All devices share the keys.

With USB debugging on, every computer you allowed can control the phone. Turn it off when you no longer need it.

## Watch it live

Choose a phone to see its screen. For this computer, turn on **Show live picture**.

- **Live:** the picture is new.
- **Last picture:** the agent is at work and the screen has not been read again. What you see can be some minutes old.
- **Waiting for the picture…** or **Not connected** over the picture: it is old. It comes back by itself when the phone does. After you unplug a phone it can take up to about 45 seconds until this shows.

Pictures are only made while you look: not when you are on another page or the window is hidden.

This computer is **View only**: you can't control it from its own picture, because the picture shows Unstuck too. Use your mouse and keyboard as always.

## Take over and give back

Click **Take over** to use the phone with your mouse and keyboard. If the agent is at work, it pauses before its next step. When you see **You control this phone**, click, scroll and type in the picture. **Back** and **Home** are below it.

- Press **Escape** twice to leave the picture with your keyboard. Once is **Back** on the phone.
- **Copy and paste:** Ctrl+C and Ctrl+X (Cmd on a Mac) copy and cut on the phone. Ctrl+V or Cmd+V pastes what you copied on this computer, not what you copied on the phone.
- Click **Give back** when you are done. If the agent was at work, it goes on. Unstuck waits a moment, 3 seconds at most, so that what you just typed still arrives. After a long text, wait until you see it on the phone.
- If you leave the page while you have the phone during a task, the agent stays paused until you come back and click **Resume**.
- Without a task under way, a takeover ends by itself after 10 minutes. After you take over during a task, the agent waits until you give the phone back.

The agent can also ask you to do something on the phone yourself, such as a sign-in. Do it and click **Done**, or click **I can't**. That question ends after 10 minutes.

## Remove a phone

Choose the phone, open **Settings** and click **Remove this phone**. A task that is under way ends, and the phone's activity and pictures on this computer are deleted. Your apps and data on the phone stay. Then turn off USB debugging on the phone.

## What leaves this computer

Text and pictures of the phone's screen, and sound it plays when the agent listens, are sent to the model services shown in Settings: Cloudflare and TypeSafe by default. For this computer it is text and pictures of the window in front, never sound.

- **Cloudflare (Workers AI)** plans the steps. It gets your goal, your answers to the agent's questions, what was done so far, the text on the screen and pictures of it.
- **TypeSafe (api.typesafe.ai)** makes the quick decisions. It gets your goal, the step, what was done so far with your answers to the agent's questions, what the agent wrote or read, and the text on the screen. To find a button by its looks or to check a result, it also gets a picture of the screen, and cut-outs of the buttons.
- **Sound of a phone** goes to Cloudflare. When the agent listens to a piece of music or watches a video, it records what the phone plays, never its microphone. The phone is silent meanwhile.

All of this can include names, messages and anything else that is on the screen. While an app that you did not tick is in front, the agent sends only its name, except for the system's own permission windows. The terms of both services apply. **Settings** shows their addresses; the app has no choice of other services.

**Nothing of this goes to Unstuck:** no goal, text, picture or sound, and no question of the agent or your answer. Questions show on this computer only, not as an alert on your phone.

These stay on this computer: the live picture, and the logs and pictures of questions, until you click **Delete logs and pictures** in the device's settings.

## What it can't do

- It makes no virtual phones. Connect a phone or start an emulator yourself.
- It doesn't hide that a phone is controlled, and doesn't change what the phone says it is. Apps can notice, and their terms still apply.
- It works on this computer only while you leave the mouse and keyboard alone: there is one mouse.

## Build it yourself

You need what [Unstuck Desktop](../apps/desktop/README.md#development) needs, on Linux also `libxkbcommon-dev`, and for phones a JDK (11 or newer), bash, curl and `sha256sum`. On Windows, Git for Windows has the last three. If your Mac has no `sha256sum`: `brew install coreutils`.

```bash
pnpm install
pnpm --filter @velmlabs/unstuck-engine build
pnpm desktop:dev
```

`desktop:dev` also builds the engine (`plan6` and `plan6-desktop`; some minutes the first time) and `driver.jar`, the program that the engine puts on a phone. When one of them can't be built, the app starts all the same and the **Devices** page says what it can't use. `UNSTUCK_PLAN6_BIN` names a `plan6` from elsewhere, with its `plan6-desktop` beside it, and `UNSTUCK_PLAN6_DRIVER` a `driver.jar`.
