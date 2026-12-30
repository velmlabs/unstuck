# Controlling plan6 from Unstuck Desktop

For whoever builds this into Unstuck Desktop, or into any other app. plan6 needs no changes for it, and nothing in Unstuck has been changed.

The app starts one program and talks to it over standard input and output, one JSON object per line, each with its type in `t`. That is the way Unstuck Desktop already talks to `unstuck-engine`:

```bash
plan6 --config plan6.toml host
```

`desktop/practice/host.py` is a small example of the other end, and a test: it gives a goal, watches, says yes, takes over, stops and says goodbye.

## Starting it

- **Programs:** ship `plan6` and, for the computer's own desktop, `plan6-desktop` in the same folder. In Tauri both go into `externalBin`. On a Mac sign both with a Developer ID: macOS ties the permissions to the signature and the app that starts them, so the person allows *Unstuck Desktop*, once.
- **Settings:** a `plan6.toml` that the app writes, one per device. `plan6.desktop.example.toml` and `plan6.example.toml` explain every setting. Set `runs` to a full path in the app's own data folder: logs, `paused` and pictures of questions are kept there.
- **Keys** go into the environment of the program, under the names that `plan6.toml` gives. Never in the arguments or the file.
- **Several devices:** one `plan6 host` each, each with its own `runs` folder. Use only one for the computer's own desktop.
- `[unstuck]` in `plan6.toml` also sends questions to the person's paired phones. The first answer counts, wherever it comes from.

If `plan6.toml` or a key for `[unstuck]` is missing or wrong, the program ends at once with exit code 2 and the reason on standard error, without any message. Show the reason; starting again doesn't help until it is fixed. A missing key for a model shows only when a goal starts, as the error `models`.

The program ends by itself when its input closes. After `quit` it takes at most 4 seconds, so the 5 seconds that Unstuck Desktop waits are enough. If it ends without that, start it again with the same growing pauses as `unstuck-engine`. A goal is not continued after that.

## What it says

| `t` | Fields | Meaning |
|---|---|---|
| `status` | `state`, `device`, `goal`, `paused`, `watching`, `takeover`, `protocol` | Sent at the start and at every change. `state`: `ready`, `agent` (works on `goal`), `needs_you` (a question is open), `offline` (the device cannot be reached). `device`: `android`, `linux`, `macos`, `windows`. `takeover`: input moves the device now. `protocol` is 1 |
| `approve_request` | `id`, `text`, `details`, `seconds`, `picture`, `always` | May the agent do this? `details` has the action, warnings, reasons and all text on the screen. `picture` is a JPEG in base64; it is missing if there is none. `always` is there only when this may be allowed for good: `{"text": "tap \"Save\" in Notes"}` says what exactly that would allow, in at most 200 characters |
| `permits` | `permits`: `id`, `from`, `text`, `most`, `today` | The standing permissions, after `permits`, `permit_remove` and `permits_forget`. `id` is a number. `from` is the agent a permission is for, `null` for the person's own. `most` is how often a day it counts, `today` how often it was used today |
| `needs_you` | `id`, `kind`, `text`, `seconds` | `kind` is `question` (wants a written answer) or `takeover` (the person has to do something on the device) |
| `closed` | `id`, `how` | That question is over: `answered`, `resolved`, `cancelled` or `timed_out`. Close its window, also when the answer came from elsewhere |
| `activity` | `at`, `text` | One line of what happens; `at` is milliseconds since 1970. When the agent begins to wait for a message: "Waits for an answer from Dewi, at most 30 minutes" |
| `result` | `ok`, `confirmed`, `cancelled`, `text`, `seconds`, `dollars` | The end of a goal. `ok` without `confirmed`: the agent thinks it is done but did not see it; say so |
| `apps` | `apps`: `name`, `allowed`, `commands` | Answer to `apps`. `commands`: it can run commands, so everything in it needs a yes |
| `picture` | `n`, `w`, `h`, `jpeg` | The live picture. `w` and `h` are the size of the device's screen, which can be more than the JPEG has. One comes whenever the screen changed, about 0.3 s later, also while a model thinks, a step is being done or a question is open. An unchanged screen is sent again every 5 s. Through Appium, pictures come only when the agent looks itself |
| `fields`, `focus` | as in Unstuck's viewer | Where text boxes are and which one has the cursor, never what is in them. For the keyboard on a touch screen |
| `error` | `error`, `detail` (one of our fixed sentences; the real error is in the log in `runs`) | `busy`, `bad_message`, `too_late` (that question is no longer open), `device`, `models` (such as a missing key), `failed` |

The order can surprise:

- A question comes before the `status` with `needs_you`, and `closed` before the `status` that follows. A question is open from its own message until its `closed`, whatever the status says.
- Right after you send a goal, a `status` with `ready` from before can still arrive. The goal is over at its `result`, not at `ready`.
- After `stop_agent` a question can still come, followed at once by `closed` with `cancelled`.

After `result`, `apps`, or an `error` that ends the work, the next request can be sent at once. A goal that cannot start sends its `error` first and then its `result`: wait for the `result`.

Lines are never longer than 1 MiB. A question whose picture would not fit comes without it. One that is too long even so is not sent: an `error` with `failed` says so, and it counts as not allowed. A `result` whose text would not fit is cut. Ignore types and fields you don't know; later versions may add some.

## What it understands

| `t` | Fields | Effect |
|---|---|---|
| `goal` | `goal`, `from` | Works on it. One at a time, else `busy`. `from` (optional, 1 to 64 characters) says whose goal it is when an agent in the app gives it: an id that you choose and never change. It is only compared, never shown and never given to a model. Without it the goal is the person's own |
| `approve` | `id`, `decision`, `most` | `once`, `deny`, or `always` when the question carried `always`: does it now and keeps the permission for goals with the same `from`. `most` (optional, 1 to 200, else 20) is how often a day it may be used. A wrong `most`, or `always` where it was not offered, is a `bad_message` and the question stays open. If the permission can't be kept, the step is done once and an error `failed` says why |
| `permits` | | Asks for the standing permissions. Works at any time, also during a goal and while the device is away |
| `permit_remove` | `id` | Takes one away. The answer is the new list, also when it was gone already. Counts from the next step on, also in the goal under way |
| `permits_forget` | `from` | Takes away all of that agent, for example when it is deleted. Answers in the same way |
| `needs_you_answer` | `id` and `text`, or `id` and `outcome` | `text` answers a question. `outcome` is `done` or `cant_solve` |
| `stop_agent` | | Ends the goal at once, also while a model is still answering: its connection is closed and a late answer is thrown away. A `result` with `cancelled` follows, normally within 0.1 seconds. See [how long a stop takes](#how-long-a-stop-takes) for what can take longer |
| `pause`, `resume` | | While paused the person can use the device, and `takeover` in the status is true |
| `takeover` | | Gives the person the device when no goal is under way. Ends with `needs_you_answer`, `done` |
| `watch` | `on` | Starts and stops the live picture |
| `drawn` | `n` | That picture was shown. At most 3 are sent ahead; without receipts one comes per second |
| `mouse`, `wheel`, `key`, `text` | as Unstuck's viewer sends them | Input, in the device's own pixels (`w`, `h`). Counts only while `takeover` is true, and is ignored otherwise |
| `apps` | | Asks for the list of apps |
| `quit` | | Goodbye |

Input looks like this; `modifiers` adds up 1 alt, 2 ctrl, 4 cmd or Windows key, 8 shift:

```json
{"t":"mouse","action":"down","x":310,"y":220,"button":"left"}
{"t":"wheel","x":310,"y":220,"dx":0,"dy":120}
{"t":"key","action":"down","key":"s","text":"s","modifiers":2}
{"t":"text","text":"Selamat pagi"}
```

A whole goal:

```
← {"t":"status","state":"ready","device":"macos","goal":null,"paused":false,"watching":false,"takeover":false,"protocol":1}
→ {"t":"goal","goal":"In Notes, share the note Meeting with rina@example.com"}
← {"t":"status","state":"agent","goal":"In Notes, share …",…}
← {"t":"activity","at":1798152000000,"text":"Planned 4 steps"}
← {"t":"approve_request","id":"4711-1","text":"Allow plan6 to tap \"Send\"?","details":"…","seconds":600,"picture":"/9j/…"}      (no `always`: the words of a note would go out)
← {"t":"status","state":"needs_you",…}
→ {"t":"approve","id":"4711-1","decision":"once"}
← {"t":"closed","id":"4711-1","how":"answered"}
← {"t":"result","ok":true,"confirmed":true,"cancelled":false,"text":"The note was shared.","seconds":26,"dollars":0.0066}
← {"t":"status","state":"ready",…}
```

A goal of an agent, with a permission that stays:

```
→ {"t":"goal","goal":"In Notes, write \"Buy milk\" and save it","from":"agent-7"}
← {"t":"approve_request","id":"4711-2","text":"Allow plan6 to tap \"Save\"?","details":"…","seconds":600,"always":{"text":"tap \"Save\" in Notes, whatever text is there"}}
→ {"t":"approve","id":"4711-2","decision":"always","most":20}
← {"t":"closed","id":"4711-2","how":"answered"}
← {"t":"result","ok":true,…}
→ {"t":"goal","goal":"In Notes, write \"Call Rina\" and save it","from":"agent-7"}
← {"t":"activity","at":1798152060000,"text":"By your standing permission: tap \"Save\""}
← {"t":"result","ok":true,…}
→ {"t":"permits"}
← {"t":"permits","permits":[{"id":1,"from":"agent-7","text":"tap \"Save\" in Notes, whatever text is there","most":20,"today":1}]}
```

## Building it into Unstuck Desktop

The work plan, message types, a stand-in for plan6 and a recorded conversation are in [handover/unstuck](../handover/unstuck/README.md) of the Plan6 repository.

## What matters for safety

- **Show `details` in full,** as plain text and never as HTML: it holds whatever is on the screen, and that can be written by strangers. Don't let the "Allow once" button have the focus when the window opens, so that a key pressed for something else doesn't allow it.
- **Never answer for the person.** plan6 decides what needs a yes and what may be allowed for good; the app only carries the answer. Send `always` only after the person chose it for this question, and show `always.text` next to that choice, as plain text: it is what they agree to.
- **What "always" covers** is one action in one app, with the person, group or page at the top of the screen if there is one. These are compared by plan6 itself, letter by letter; a name on a button can't widen it. A model has to be at least 90 % sure on top of that, and every use is counted before it is done.
- **Words that others will see** are never allowed in general. For a button that sends or posts, "always" covers exactly the same words to exactly the same place, and `text` quotes them. It is not offered when it can't be said who gets them, when they have more than one line, or when `text` would be too long. Saving is different: it covers whatever text is there.
- **Never offered, and never done by a permission:** paying, buying, deleting, installing, calling and the like, links, amounts of money, warnings, system windows, apps that run commands, private screens, and text in which the agent may have made something up.
- **Only the app can say "always".** A phone that answers through `[unstuck]` still has "Allow once" and "No".
- **Where permissions are:** `permits.json` in the `runs` folder, and `permitted.jsonl` next to it, which lists every use. Keep both when the person deletes logs; everything else there except `paused` may go while plan6 is not running. Each device has its own `runs` folder and so its own permissions. If `permits.json` can't be read, everything is asked.
- **The computer's own desktop:** the approval window comes to the front of the app the agent uses. That is fine: after the answer plan6 waits until the mouse is left alone, brings the app back, and does it only if nothing there has changed. If something has, it asks again. Close the window after the answer so that it doesn't cover the app. Don't put Unstuck Desktop itself in `rules.apps`.
- **Live picture:** offer it for phones and separate desktops. For the desktop the person sits at it would show itself. Switched off, no pictures are taken for it.
- **Typing in a takeover:** send every key as it is pressed; there is no need to collect them. Letters that wait are put in together, and taps, enter, backspace and arrows keep their place between them. All arrive in order, also 2,000 at once; an app on a phone may take only one letter per picture of its screen, so that can take a while, and the live picture shows how far it is. If letters are lost, because the app hangs, the connection breaks, the person gives the device back before all is typed, or more than 20,000 keys and touches wait, an `error` with `failed` says so. Show its `detail`; the takeover goes on. The same goes for enter, backspace, other keys and taps that were on their way when the connection broke: they are never sent twice, because nobody can say whether a message has gone out, so the `detail` says how many may be missing.
- **What the person copied is never given to a goal.** `{clipboard}` and pasting work only for what the agent's own step copied during the goal. If the person's own goal (without `from`) clearly asks for what they copied, they get one `approve_request` with the exact text in `details` and without `always`. A goal with `from` never gets it and nobody is asked. If a step brings it up without anyone knowing before, the driver hides it: a goal with `from` ends with a `result` that says only "This task needed something that only the owner may use, so it ended here.", and the person's own goal asks in the same way, also when it never mentioned the clipboard. A yes is for exactly the text in `details`. The question, and after a no the `result`, say whether the text was taken back, or that it may still be there and that words of their own may be missing: show that as it is. After a pause or a takeover, what was copied before no longer counts. The live picture is for the person and is not covered. What was hidden stays hidden after a restart of the engine; for that it needs a folder of its own to write in, see [what is kept](agent.md#copy-from-one-place-to-another). Leave it there when the app is updated. `PLAN6_STATE` names another one. After such a restart the driver can't always tell which text was theirs, and hides others too: then a goal of their own sends one more `approve_request`, with the text "Allow plan6 to stop hiding these texts?" and those texts in `details`, without `always`. Show all of `details`: a yes is for exactly these texts, only in goals without `from`, and lasts until plan6 starts anew on that device. Another text that comes up there gets a question of its own, at most three in a goal. A no keeps them hidden and is remembered, no answer keeps them hidden too, and the goal goes on in both cases. A goal with `from` doesn't ask and nothing in its messages says so. When it can't be read or written, connecting ends with an `error`, and a running goal ends too. The sentence names the file, `key` or `all.marks`, but never its folder. [How plan6 knows who copied](agent.md#copy-from-one-place-to-another).
- **A goal with `from` keeps nothing.** No pictures, recordings, saved posts or compiled videos, unless the settings say `for_others = true` under `[keep]`. The same holds over MCP.
- **Results name a kept file, never its folder.** You know the folder: it is `folder` under `[keep]`, else `kept` in the folder `runs`.
- **Notifications** on desktops are read only on Linux, only those of allowed apps, and only from the moment a goal asks for them until it ends. `notifications = false` under `[rules]` switches this off.
- **Recordings on the person's own desktop have no sound** unless there is a `[music]` block.

## How long a stop takes

It is the same for `stop_agent`, `quit`, the end of the input, `plan6 stop`, "stop" in the chat and a cancelled MCP call. After a stop nothing more is done on the device, nothing is asked and no standing permission is used.

| What it is doing | A stop takes |
|---|---|
| Asking a model: connecting, waiting for the first word, in the middle of the answer, or waiting before another try | under 0.1 s |
| Looking at the device, watching a video, listening | under 0.1 s. The driver may finish on its own; after a film or a recording it is started anew for the next goal, which costs that goal a few seconds |
| Waiting for you to leave the mouse alone, for a reply in a chat, for a page to load, or for your answer | under 0.1 s |
| Connecting again to a device that dropped off | under 0.1 s between two tries, up to a minute during one |
| Doing something: a click, a drag, typing, a voice message | until that is finished, so that no key stays pressed. Mostly under a second. A long text, or an app that opens slowly, takes longer: at most 40 s, 90 s for opening, 200 s for a recording |
| Sending to a table or an address of yours (`send`) | until the other side has answered, at most 40 s: otherwise nobody could say whether it arrived |
| Sending a question to your phone through Unstuck | until the relay has answered, at most a few seconds each |
| A device over Appium | until its server has answered |

A request that was broken off is not in `dollars` unless the server had already said what it used. The log says so then (`cost`).
