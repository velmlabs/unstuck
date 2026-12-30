# Computer use in Unstuck Desktop

An agent works for you in the apps on an Android phone or on this computer. You give it a goal, watch it, and can stop it at any time. [An agent of yours](#let-your-agent-use-this-computer) can give this computer a goal too. The agent on this computer asks you before it does anything that others will see, whoever gave it the goal.

It is all on one page: **Devices**. **This computer** is the first device; the others are the phones you add.

**Not in version 0.1.10 or earlier.** Your version has it when **Devices** lists **This computer** and you can switch it on. If it can't, [build it yourself](#build-it-yourself).

## This computer

- **macOS** 14 or newer. macOS asks you to allow Unstuck twice, for **Accessibility** (to click and read) and **Screen & System Audio Recording** (to see). Switch both on in System Settings › Privacy & Security, then quit Unstuck and open it again. **You have to do this again after each update** for as long as Unstuck is not signed with an Apple Developer ID: macOS then takes every version for a different app. If a switch is on but nothing works, remove Unstuck from that list and allow it again. Phones need neither permission.
- **Windows** 10 or 11: nothing to allow.
- **Linux:** only with X11, not with Wayland. Unstuck says so when it finds no X11. There is no Linux installer; build it yourself.
- **"The agent can't see or control this computer":** Unstuck says what is missing when it knows. Otherwise the reason is in the log, in the folder that Unstuck names there: `~/Library/Application Support/sh.unstuck.desktop/computer-use/runs` on macOS, `%APPDATA%\sh.unstuck.desktop\computer-use\runs` on Windows, `~/.local/share/sh.unstuck.desktop/computer-use/runs` on Linux. Open the newest file that has a number as its name, and look for `real_error`. The log also holds your goals and what was on the screen, so don't send all of it to anyone.
- **"A part of Unstuck is of another version":** quit Unstuck and open it again. If that does not help, install the newest version again. Nothing is lost, so delete nothing.
- **"What has to stay hidden on this device cannot be read or stored":** the agent doesn't use the device then, because it could see something that [you didn't allow](#what-stays-hidden). The page names the file, or only its folder. A file that is named can be in order: the disk may be full, or you may not be allowed to read or change the file or its folder. **First free some disk space, make sure that you can read and change the file and its folder, and start Unstuck again.** If the page names only the folder and that does not help, install the newest version again, and delete nothing. **Only if that does not help** and it names a file, a file there is damaged or missing, and Unstuck can't tell any more what has to be hidden. In that case, first remove from your apps what you copied and did not allow. Then delete all files in that folder, and start again.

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

- **Live:** the picture is new. The next one comes soon after something changes on the screen, also while the agent thinks.
- **Last picture:** the agent is at work and no new picture has come for 15 seconds, or the phone does not answer, so what you see can be old.
- **Waiting for the picture…** or **Not connected** over the picture: it is old. It comes back by itself when the phone does. After you unplug a phone it can take up to about 45 seconds until this shows.

Pictures are only made while you look: not when you are on another page or the window is hidden.

This computer is **View only**: you can't control it from its own picture, because the picture shows Unstuck too. Use your mouse and keyboard as always.

## Take over and give back

Click **Take over** to use the phone with your mouse and keyboard. If the agent is at work, it pauses before its next step. When you see **You control this phone**, click, scroll and type in the picture. **Back** and **Home** are below it.

- Press **Escape** twice to leave the picture with your keyboard. Once is **Back** on the phone.
- **Copy and paste:** Ctrl+C and Ctrl+X (Cmd on a Mac) copy and cut on the phone. Ctrl+V or Cmd+V pastes what you copied on this computer, not what you copied on the phone.
- Click **Give back** when you are done. If the agent was at work, it goes on. Unstuck first waits until what you typed has arrived. A long text can take minutes in some apps; the page says that it is still being typed. **Give back now** ends that at once. **The rest of a text is only lost when you click Give back now**, if the task ends or the connection breaks, or when the 10 minutes of a takeover without a task, or of the agent's question, are over. They count from its start. When the agent had asked for your help and you click **Done**, there is no such button: the agent goes on once all of your text has arrived. Unstuck goes on waiting also when nothing changes on the screen, as in an app that allows no pictures, and tells you so after 15 seconds if you took over while the agent was at work. After **Give back now** the page can tell you: "Check the screen of the phone." When letters, keys or taps were lost, such as when the connection broke, the page says so and how many it may be.
- If you leave the page while you have the phone during a task, the agent stays paused until you come back and click **Resume**.
- Without a task under way, a takeover ends by itself after 10 minutes. After you take over during a task, the agent waits until you give the phone back.

The agent can also ask you to do something on the phone yourself, such as a sign-in. Do it and click **Done**, or click **I can't**. That question ends after 10 minutes.

## Give the phone your files

The phone can use files from this computer, and you get what is made on the phone. Open the phone's **Settings** in Unstuck and go to **Storage**. Everything there is off until you turn it on, for each phone. This computer needs no such folders.

**Not in a release yet.**

### Shared folder

A folder on this computer and one on the phone get the same files. Tick **Shared folder**. Unstuck then uses `Unstuck/<name of the phone>/Unstuck` in your home folder and `Unstuck` in the phone's storage. **Change** takes other ones.

- **When it copies:** before and after each goal that you start, and when you click **Copy now**. The goal waits until the copy is over. **Stop** ends the copy; a goal that was waiting for it does not begin. If a copy fails, the goal begins all the same.
- **Both ways:** new and changed files go from here to the phone and back. A changed file replaces the older one on the other side. If it changed on both sides, both are kept: the one from the phone gets "(phone)" in its name.
- **Copying never deletes a file, on either side.** What you delete here stays on the phone, and the other way round. To be rid of a file, delete it on both. A file that you deleted on one side does not come back with the next copies. There are exceptions: after you changed one of the folders, and sometimes after an update of Unstuck. The page then says that such files may come back once.
- **Left out:** files over 500 MB, hidden files, links, and names that don't work on every system. The page says which files were left out, but not the hidden ones and the links. Nothing is copied through a link: not into a folder that is a link on the other side, and not at all when the shared folder is one. A file that changes during the copy waits for the next one.
- **Names that differ only in capital letters,** such as `Photo.jpg` and `photo.jpg`, are one file for the phone, and often for this computer. A file is left out when there is already one like that, and the page names it: rename one of the two. **Changing only the capitals of a name stops that file from being copied,** because the other side still has the old name. Give the file there the same new name, or use a name that differs in more than capitals.
- **Dates:** a file from the phone keeps its date here. A file from here gets the date of the copy on the phone.
- **Each file is checked.** It counts as copied only once it is stored whole on the other side. If a file on one side has lost its end, it does not replace the whole one: both are kept.
- **When a copy ends early:** a copy may take as long as it needs, but it ends when nothing has moved for 5 minutes, or up to 10 with a large file, and up to 40 while a slow phone still checks one; when the phone is connected but does not say for 30 minutes whether anything moves, when the phone goes away, or when the next file does not fit: 100 MB have to stay free on the phone and on this computer. The page says why. What has arrived stays, and the next copy goes on from there. Only the file that was being copied starts over.
- **It is not a backup.** Keep a copy of important files somewhere else. Leave the phone connected until the copy is over, and see that there is enough space on both sides.
- **Who can read the files:** every app on the phone that may read its storage. Photos also show in the phone's gallery. Put only files there that these apps may see.

### Media folders

The agent may choose photos and videos from these folders, for a goal such as "post the photo of the clay cup". Click **Add folder**. Before the first one, Unstuck asks whether you agree to what is sent.

- **Your files are only read.** Nothing is changed or added in these folders.
- **What is sent:** The agent may choose photos and videos from your media folders. When a goal needs one, small versions of the newest 100, with their names and dates, are sent to Cloudflare. So are larger versions of those that could fit, and of a video several moments. The name, the date and a description of what is chosen are sent to Cloudflare and TypeSafe. Your files are only read. Cloudflare and TypeSafe are the model services by default; Settings shows yours.
- **What goes to the phone:** only what the agent chose, in a folder of its own in **Pictures**. It stays there after the goal, and every app that may read the storage can read it.
- **Videos and HEIC photos** need a program that doesn't come with Unstuck: `ffmpeg` for videos, `libheif` for HEIC photos. Without it the agent knows such a file only by its name and date.

### Which folders you can choose

You choose a folder in your system's own window. An agent of yours, a phone or Unstuck Cloud can't choose one, and none of them is told which folders and files you use or what was copied.

- **Refused:** a whole drive, your home folder itself, folders of the system, and folders where programs are known to keep passwords and keys. So is a folder that is both shared and a media folder, also when one is inside the other.
- **Look before you share.** Unstuck knows such places by their names. It doesn't notice a key file that you saved in an ordinary folder, or a copy of such a place deep inside the folder you choose.
- **Cloud folders** (iCloud Drive, Dropbox, OneDrive, Google Drive): Unstuck asks before it uses one. In a shared folder, files that come from the phone are uploaded there too and appear on your other devices. Files that are only in the cloud may be downloaded: before a copy, or when the agent looks through a media folder. Unstuck knows these folders by their usual names and places; another service, or a folder you moved, may not be noticed.

### Turn it off and remove the copies

Take the tick from **Shared folder**, or click **Remove** beside a media folder. Nothing is copied from then on, and nothing is deleted: **the copies stay on the phone**, and what came from the phone stays here. The same goes when you remove the phone from Unstuck.

To remove the copies, first turn the shared folder off. Then delete the folder `Unstuck` in the phone's storage, or the one you chose, with the phone's own app for files. Chosen photos and videos are in **Pictures**. On this computer, delete the shared folder when you no longer need it.

## Allow something for good

Some questions also offer **Always allow…**. Click it, read what exactly it covers, set how many times a day it may be done (20 unless you change it, 200 at most) and click **Always allow**. From then on it is done without asking you.

**Not in a release yet.**

- **It belongs to one agent and one device.** Another agent is still asked about, and so is the same agent on another device. The goals that you type yourself have their own list.
- **The AI must be sure.** It has to be sure that the step is what you allowed. Otherwise you are asked, as before. You are also asked when the number for the day is used up.
- **Sending and posting** is covered only with exactly the same words to exactly the same place. Saving is covered whatever text is there; the question says so.
- **Always asked:** paying, buying, ordering, booking, renting, subscribing and moving money; deleting, replacing, clearing and resetting; closing without saving; accepting, agreeing and confirming; signing in and out, signing up, and passwords; permissions, installing and uninstalling; shutting down and restarting; calls; blocking and reporting. Unstuck tells these by the words on the button, in English and Indonesian. A button that only says **OK**, **Yes**, **Continue**, **Next**, **Done** or **Submit** is always asked too, even if you allowed it for good in an earlier version. So is what puts in a text that you copied yourself. A button that hides what it does can still slip through: look at what it does before you allow it for good.
- **Also asked each time:** anything on a screen that shows a warning, belongs to the system or where a text is hidden from the agent, in apps that run commands, with a link or an amount of money in the text, or with something the agent may have made up.
- **See it and take it back** on the device's page under **Allowed without asking**: who may do what, and how often it was done today. **Remove** takes it back. The activity shows each time it was used.
- **Removing an agent** also ends what you always allowed it. An agent that you add again starts with nothing.
- **Delete logs and pictures** keeps the list of what you allowed, and the list of its uses, with the texts that were saved or sent that way. To delete those texts too, remove everything under **Allowed without asking** first, then delete again.
- **It costs nothing extra.** A goal of an agent costs what it always does.

Only you can allow something for good, on this computer. An agent can't ask for it or see it. The AI can be wrong and take a step for one that you allowed, so start with something harmless, such as saving a note, and with a small number.

## Let your agent use this computer

An agent that runs somewhere else can give this computer a goal, for example from a server. Unstuck Desktop does the work in the apps you ticked, and you approve what needs approval, the same as for a goal that you type yourself. It works for this computer only, not for your phones.

**Not in a release yet.** You need a version of Unstuck Desktop, of the agent's Unstuck package and, if you use one, of your own relay that has it. The installed command has it when `unstuck desktop goal --help` shows its options.

1. In Unstuck, open **Devices › This computer** and switch on computer use. No other device can switch it on.
2. Under **Who may control this computer**, add the agent. Copy its [device key](https://unstuck.sh/docs/desktop/#device-keys) and set it as `UNSTUCK_DEVICE_KEY` where the agent runs. Without a device key it can't use this computer.
3. Give it a goal from the agent's shell:

```bash
unstuck desktop goal "Write a note"
```

```text
Device key confirmed: river-salt-moon-east. Compare them with the desktop's device list.
Goal: Write a note
Planned 4 steps
Waiting for a person to answer on the desktop.
The note "Meeting notes" is saved.
Done in 17 s.
```

In TypeScript:

```ts
import { openComputer } from '@velmlabs/unstuck';

const computer = await openComputer(); // reads UNSTUCK_DEVICE_KEY
try {
  const result = await computer.goal('Write a note');
  console.log(result.ok, result.text);
} finally {
  computer.close();
}
```

**What you see.** The device's page and every question say **Started by** and the name you gave the agent. Goals without that label are your own. **Stop** works on both. **Connected now** in the list of devices shows which agents are connected. The computer stays awake while an agent's goal runs, waits for you or is paused by you, but not while the agent itself has paused it.

**What the agent can do**

| Command | What it does |
|---|---|
| `goal "<text>"` | Starts a goal and waits for its result. Ctrl+C stops the goal; after 10 seconds without an answer it gives up and says that the goal may still be running |
| `status` | Shows what the computer is doing, and the agent's own goal |
| `pause`, `resume` | Pauses its own goal, or goes on with it. It can't undo a pause that you made |
| `stop` | Stops its own goal. For a goal of another shell this works only when that shell is gone |
| `apps` | Lists the apps and which ones you ticked. Refused while a goal runs |

All of them start with `unstuck desktop`.

**What it can't do.** It can never approve anything or answer a question; only you can, on this computer. It gets the progress of its own goal, and that can contain text from the screen, such as the names of buttons. What the agent types is left out, unless an app shows it again in another form. It gets no questions and no answers: it is only told that a person has to answer. After you wrote an answer or didn't allow something, it is only told whether the goal succeeded. The same goes when the result would tell where a file is on this computer. When its goal touched something that you had copied, it hears only that the task needed something that only you may use. After something you allowed, or a takeover, the text of the result can still say what happened. It can't see or stop the goals of others, yours included.

**One connection at a time.** For now, one agent at a time can be connected to this computer, for a browser or for computer use. So while `goal` runs in one shell, another shell can't connect to stop it. Press Ctrl+C in the first shell, or click **Stop** on the desktop; both always work. A stop ends the goal at once, also while the model is still thinking. Only something that is already under way, such as a click, typing a text or opening an app, is finished first. A connection without a goal under way ends after 10 minutes. When a shell has ended, it can take up to 30 seconds until the next one gets in; until then it is told `desktop_busy`. If the connection was lost, the goal goes on: connect again with `status` or `stop`. A result that came in the meantime is shown then, if the connection was closed. When the agent's machine only vanished, for example because it lost its network or power, the result can be lost.

**Waiting for a reply.** When your goal asks the agent to wait for an answer in a chat, it waits 10 minutes, or up to 4 hours if your goal says so. It can also wait on the list of chats for a message from anyone, and wait again when none came. Each wait is one step, so the most steps and the most dollars that you set still end the goal. You can click **Stop** the whole time. This computer can take no other goal for that long, and stays awake while an agent's goal runs.

**Remove an agent** under **Devices** and its connection ends at once. A goal of it that is under way is stopped.

**What it costs.** Nothing on your own relay. Through Unstuck Cloud, a goal of an agent costs 1 credit, taken once: when its plan is made, when something is done on the computer, or when you are asked or called for, whichever comes first. If the goal is stopped or ends before any of these, it costs nothing. Goals that you type on the desktop are free, and so is stopping. The first 100 takeovers and goals of agents in a month are free. You pay the model services yourself, as always.

## Remove a phone

Choose the phone, open **Settings** and click **Remove this phone**. A task that is under way ends, and the phone's activity, its pictures and what you always allowed there are deleted on this computer. [What stays hidden](#what-stays-hidden) there is kept. Your apps and data on the phone stay, and so do [files that were copied](#turn-it-off-and-remove-the-copies), on both sides. Then turn off USB debugging on the phone.

## What leaves this computer

Text and pictures of the phone's screen, and sound it plays when the agent listens, are sent to the model services shown in Settings: Cloudflare and TypeSafe by default. When a goal needs it, so are notifications of the apps you ticked, the names of quick settings, copied text and the words of voice messages. For this computer it is text and pictures of the window in front, and copied text when a goal needs it, never sound. Unstuck's own window is not among it.

When a new version sends more than you agreed to, Unstuck asks you once more before the next goal. Until then no goal starts, and agents are told that computer use is off. When an agent tried, Unstuck tells you.

- **Cloudflare (Workers AI)** plans the steps. It gets your goal, your answers to the agent's questions, what was done so far, the text on the screen and pictures of it.
- **TypeSafe (api.typesafe.ai)** makes the quick decisions. It gets your goal, the step, what was done so far with your answers to the agent's questions, what the agent wrote or read, and the text on the screen. To find a button by its looks or to check a result, it also gets a picture of the screen, and cut-outs of the buttons.
- **Sound of a phone** goes to Cloudflare. When the agent listens to a piece of music or watches a video, it records what the phone plays, never its microphone. The phone is silent meanwhile. The same goes for a voice message that your goal asks it to listen to. When your goal asks for a voice message to be sent, the words go to Cloudflare, and a computer's voice says them. TypeSafe gets the words of voice messages too.
- **Notifications, quick settings and copied text.** When your goal needs it, the agent can read the notifications of the apps you ticked and the names of the quick settings on a phone. On this computer it reads no notifications. On a phone and on this computer it can copy a text and paste it: what it copied itself during the same goal. What you copied is used only when a goal of your own clearly asks for it. Unstuck then shows you the whole text and asks first. A goal from an agent of yours never gets it. If a step brings it up on the screen anyway, it is hidden from the models. One or two common words, such as "Jakarta", are hidden only in the text box that they were put in, and so is a password made only of small letters. Text that is put in goes to the same two services.
- **Photos and videos for a goal.** When you added [media folders](#media-folders) for a phone and a goal needs a photo or a video, Cloudflare gets small versions of the newest 100, with their names and dates, and larger ones of those that could fit, of a video several moments. The name, the date and a description of what is chosen go to Cloudflare and TypeSafe, as part of what was done so far.

All of this can include names, messages and anything else that is on the screen. While an app that you did not tick is in front, the agent sends only its name, except for the system's own permission windows. The terms of both services apply. **Settings** shows their addresses; the app has no choice of other services.

**Nothing of this goes to Unstuck:** no goal, text, picture or sound, and no question of the agent or your answer. When [an agent of yours](#let-your-agent-use-this-computer) starts a goal, the goal, its progress and its result travel between that agent and this computer, encrypted with the device key. Unstuck Cloud can't read them. It keeps a record of each goal (which computer, when it began and ended, and whether the free allowance or a credit paid for it) and of the connection (its API key, its times and how much data went through). Questions show on this computer only, not as an alert on your phone.

These stay on this computer: the live picture, and the logs and pictures of questions, until you click **Delete logs and pictures** in the device's settings. What you [always allowed](#allow-something-for-good) stays there too, with the texts that were saved or sent that way, until you remove it and then delete the logs again. The agent keeps no notes about you or your apps from one goal to the next.

### What stays hidden

**What you did not allow stays hidden.** When a step brought up something that you had copied, the agent doesn't get to see it. If you then answer no, or if an agent's goal did it, which never gets such a text, it stays hidden from the agent in that app. That also holds after a restart or an update of Unstuck, and after you removed the phone and added it again. A phone that was reset to factory settings is a new one.

- **Until when:** until the text box where it was is shown again without it. When Unstuck can't see that, for example because the text was scrolled away, it ends 30 days after it was last seen.
- **After a restart** Unstuck asks the system whether that copy is still the last one. If it is, it knows the text and hides only that, wherever it is in that app. On Windows and Mac Unstuck cannot tell that, so there it always goes on as in the next sentence, and you are asked more often there. **If something else was copied since,** Unstuck knows only where the text was, and can hide too much:
- **The text box where it was stays hidden** then, also what you wrote there yourself, until it is empty. So does a new box on that page with enough text in it. To end that, empty the box **on the same page or in the same chat** where the text was: cut what you want to keep, let the agent look at the empty box, and put it back.
- **Outside of text boxes** Unstuck then hides new texts on that page, and on other pages of the app texts of exactly the same length. If the text had a digit, only texts with a digit are hidden. Otherwise nothing tells it from other words, so something harmless can be among them. The text itself **can come up again when another page of the app shows it inside a longer text**, for example in a message that was sent: remove it there first if the agent must not see it.
- **Unstuck asks you** about what it hides that way. The next goal of your own that comes to such a place shows you the texts that are on the screen then, never passwords, and asks: "May the agent see these texts?" **Look for what you copied first.** A yes is only for the texts in the list, at that place: what you copied stays hidden if it is not among them. Only what the agent then writes there itself isn't hidden from it. If another text comes up there, or one of these changes, Unstuck can ask again, up to three times in one goal. **A yes counts only in your own goals**, not in those of agents, until computer use starts again, for example with Unstuck, and on a phone until Unstuck connects to it again. Then Unstuck can ask you once more. A place with a text of more than 10,000 letters is not in the list; the question says how many there are. It stays hidden, also after a yes.
- **What you can answer:** **Show them to the agent**, or **Keep them hidden**. **If you are not sure, keep them hidden.** After that you are not asked about that place again. The goal waits for your answer, 2 minutes at most. Then it goes on, and they stay hidden; a later goal asks again. A goal of an agent never asks and isn't told what is hidden. What is still hidden after that ends as said above, at the latest after 30 days.
- **Before the agent taps a button or row whose text is hidden,** Unstuck asks you each time, also for a step that you always allow. It also asks before a tap on any other button there when a hidden text has a word such as send, pay or delete, or when it could not look for one. If there is a picture in the question, it is grey there, so look at the real screen first: at the app itself on this computer, or at the phone or its picture under **Devices**. Allow it only if you know what it does.
- **"Something on this screen needs you":** the hidden text may be a security check or a password, or Unstuck could not look for one. Look at the real screen, do what it asks if you want that, and click **Done**. An agent of yours only hears that a person is needed.
- **On a phone** the browser sometimes tells Unstuck nothing about a page. While something you copied may be on it, the whole page is grey for the agent. No question can free it; opening the page again often helps.
- **The same text** is hidden everywhere in that app until then, also where you wrote it yourself. A text with fewer than 8 letters and digits, such as a PIN, is hidden after the first time only in that box and on that page.
- **What is stored:** not the text and no fingerprint of it, so nobody can work out from it what you copied. It is the place: the app, the page and the text box, how long the text is, whether it has a digit, how many letters stand before and after it, and whether you said that it should stay hidden. Beside that it is what the system notes about that copy, such as its time, and how many letters the box held before. The names of the app and the box and other words of the page are mixed up with a secret key. That key lies beside them, so whoever has the folder can guess such names and words. Only your account on this computer can open it. Leave it out of your backups all the same: an older copy would bring back old places. It is the folder `computer-use-state`, on this computer in `~/Library/Application Support/sh.unstuck.desktop` on macOS, `%LOCALAPPDATA%\sh.unstuck.desktop` on Windows and `~/.local/share/sh.unstuck.desktop` on Linux. **Delete logs and pictures** and removing a phone leave it there. If you delete it yourself, the agent can see what was hidden.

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
