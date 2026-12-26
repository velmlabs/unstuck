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
| `approve_request` | `id`, `text`, `details`, `seconds`, `picture` | May the agent do this? `details` has the action, warnings, reasons and all text on the screen. `picture` is a JPEG in base64; it is missing if there is none |
| `needs_you` | `id`, `kind`, `text`, `seconds` | `kind` is `question` (wants a written answer) or `takeover` (the person has to do something on the device) |
| `closed` | `id`, `how` | That question is over: `answered`, `resolved`, `cancelled` or `timed_out`. Close its window, also when the answer came from elsewhere |
| `activity` | `at`, `text` | One line of what happens; `at` is milliseconds since 1970 |
| `result` | `ok`, `confirmed`, `cancelled`, `text`, `seconds`, `dollars` | The end of a goal. `ok` without `confirmed`: the agent thinks it is done but did not see it; say so |
| `apps` | `apps`: `name`, `allowed`, `commands` | Answer to `apps`. `commands`: it can run commands, so everything in it needs a yes |
| `picture` | `n`, `w`, `h`, `jpeg` | The live picture. `w` and `h` are the size of the device's screen, which can be more than the JPEG has |
| `fields`, `focus` | as in Unstuck's viewer | Where text boxes are and which one has the cursor, never what is in them. For the keyboard on a touch screen |
| `error` | `error`, `detail` | `busy`, `bad_message`, `too_late` (that question is no longer open), `device`, `models` (such as a missing key), `failed` |

The order can surprise:

- A question comes before the `status` with `needs_you`, and `closed` before the `status` that follows. A question is open from its own message until its `closed`, whatever the status says.
- Right after you send a goal, a `status` with `ready` from before can still arrive. The goal is over at its `result`, not at `ready`.
- After `stop_agent` a question can still come, followed at once by `closed` with `cancelled`.

After `result`, `apps`, or an `error` that ends the work, the next request can be sent at once. A goal that cannot start sends its `error` first and then its `result`: wait for the `result`.

Lines are never longer than 1 MiB. A question whose picture would not fit comes without it. Ignore types and fields you don't know; later versions may add some.

## What it understands

| `t` | Fields | Effect |
|---|---|---|
| `goal` | `goal` | Works on it. One at a time, else `busy` |
| `approve` | `id`, `decision` | `once` or `deny`. There is no "always" |
| `needs_you_answer` | `id` and `text`, or `id` and `outcome` | `text` answers a question. `outcome` is `done` or `cant_solve` |
| `stop_agent` | | Ends the goal before its next step. A `result` with `cancelled` follows; it can take until the model has answered |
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
← {"t":"approve_request","id":"4711-1","text":"Allow plan6 to tap \"Send\"?","details":"…","seconds":600,"picture":"/9j/…"}
← {"t":"status","state":"needs_you",…}
→ {"t":"approve","id":"4711-1","decision":"once"}
← {"t":"closed","id":"4711-1","how":"answered"}
← {"t":"result","ok":true,"confirmed":true,"cancelled":false,"text":"The note was shared.","seconds":26,"dollars":0.0066}
← {"t":"status","state":"ready",…}
```

## Building it into Unstuck Desktop

The work plan, message types, a stand-in for plan6 and a recorded conversation are in [handover/unstuck](../handover/unstuck/README.md) of the Plan6 repository.

## What matters for safety

- **Show `details` in full,** as plain text and never as HTML: it holds whatever is on the screen, and that can be written by strangers. Don't let the "Allow once" button have the focus when the window opens, so that a key pressed for something else doesn't allow it.
- **Never answer for the person,** and add no "always allow". plan6 decides what needs a yes; the app only carries the answer.
- **The computer's own desktop:** the approval window comes to the front of the app the agent uses. That is fine: after the answer plan6 waits until the mouse is left alone, brings the app back, and does it only if nothing there has changed. If something has, it asks again. Close the window after the answer so that it doesn't cover the app. Don't put Unstuck Desktop itself in `rules.apps`.
- **Live picture:** offer it for phones and separate desktops. For the desktop the person sits at it would show itself.
