# Computer use in Unstuck Desktop

An agent works for you in the apps on an Android phone or on this computer. You give it a goal, watch it, and can stop it at any time. It asks you before it does anything that others will see.

It is all on one page: **Devices**. **This computer** is the first device; the others are the phones you add.

**The released installers don't have it yet.** They don't contain the engine, so **This computer** can't be switched on and phones can't be added. To try it, [build it yourself](#build-it-yourself).

## Add a phone

You need a phone with Android 13 or newer (11 and 12 were not tried) and a cable. An Android emulator that runs on this computer works too. There is nothing for the iPhone.

1. **Get adb**, a small program from Google that reaches the phone. Unstuck doesn't come with it. Download [SDK Platform-Tools](https://developer.android.com/tools/releases/platform-tools), unpack it, and put the folder `platform-tools` here:

   | System | Folder |
   |---|---|
   | macOS | `~/Library/Android/sdk` (or `brew install --cask android-platform-tools`) |
   | Windows | `%LOCALAPPDATA%\Android\Sdk` |
   | Linux | `~/Android/Sdk` |

   Already have it? An `adb` in your `PATH` or in the SDK of Android Studio is found too.
2. **On the phone,** open **Settings › About phone** and tap **Build number** seven times. Then open **Developer options** and turn on **USB debugging**. Unstuck never does this for you.
3. **Connect the phone** by cable and tap **Allow** on it.
4. **In Unstuck,** open **Devices** and click **+ Add a phone**. Read what is sent to the model service, tick **I agree**, give the phone a name and click **Add**.
5. **In the phone's Settings in Unstuck,** add your model key and tick the apps the agent may use. It can use no others.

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
- Click **Give back** when you are done. If the agent was at work, it goes on.
- Without a task under way, a takeover ends by itself after 10 minutes. During a task the agent waits until you give the phone back.

## Remove a phone

Choose the phone, open **Settings** and click **Remove this phone**. A task that is under way ends, and the phone's activity and pictures on this computer are deleted. Your apps and data on the phone stay. Then turn off USB debugging on the phone.

## What leaves this computer

- **To the model service you choose:** your goal, and text and pictures of the screen of the device that the agent works on. That can include names, messages and anything else on the screen. The service's own terms apply.
- **To Unstuck: nothing of this.** No goal, picture, text or phone goes to Unstuck Cloud.
- **The live picture** stays on this computer.
- **Logs and pictures of questions** stay on this computer until you click **Delete logs and pictures** in the device's settings.

## What it can't do

- It makes no virtual phones. Connect a phone or start an emulator yourself.
- It doesn't hide that a phone is controlled, and doesn't change what the phone says it is. Apps can notice, and their terms still apply.
- It works on this computer only while you leave the mouse and keyboard alone: there is one mouse.

## Build it yourself

You need what [Unstuck Desktop](../apps/desktop/README.md#development) needs, and for phones also bash, curl and a JDK (11 or newer).

```bash
cd computer-use && cargo build --release --locked && cd ..   # on Linux, install libxkbcommon-dev first
pnpm --filter @velmlabs/unstuck-engine build
UNSTUCK_PLAN6_BIN="$PWD/computer-use/target/release/plan6" pnpm desktop:dev
```

`desktop:dev` also builds `driver.jar`, the program that the engine puts on a phone. Without a JDK the app starts all the same, but phones can't be added. `UNSTUCK_PLAN6_DRIVER` names a `driver.jar` from elsewhere.
