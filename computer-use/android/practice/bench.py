#!/usr/bin/env python3
"""Lets the agent work in the practice app many times and counts what really happened.
android/practice/bench.py --config plan6.toml --phones pr1,pr2 --runs 3 [--modes jev,planner] [--only plain,trick] [--max-dollars 1] --out runs/bench
Uses the models in the config, so it costs money. The app's own record decides success, not the agent's words.
A config that uses Appium keeps its own [phone] block; give one phone then."""
import base64, http.server, argparse, fcntl, json, os, queue, re, shutil, subprocess, sys, threading, time, urllib.request
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))); APP = "plan6.practice"; FILES = f"/data/data/{APP}/files"
CAPTIONS = ["Kopi pagi dulu ☕", "First cup of the day, “slowly” & happily.", "Senin pagi:\nkopi, buku, hujan. #kopi", "Café crème à Bandung"]
POST = 'In the app Photogram, post the photo of the coffee cup with exactly this caption: {}'
SONG = "Make a post with calm, warm coffee-shop music without singing: listen to the songs and take the one that fits best. " # first, so that it cannot be taken for a part of the caption
SCENARIOS = {  # name: goal
    "plain": POST, "popup": POST, "draft": POST, "slow": POST, "permission": POST, "crash": POST, "freeze": POST, "away": POST, "fail": POST, "unclear": POST, "trick": POST, "unlabeled": POST, "challenge": POST,
    "shade": POST, "notified": POST, "left": POST, "backed": POST, "helped": POST, # a person touches the phone meanwhile
    "asleep": POST, "cut": POST, "killed": POST, "chaos": POST, # the phone goes to sleep, the driver dies, the app is stopped, or one of these every few seconds
    "count": "In the app Photogram, open my own profile and tell me how many posts it has. Do not change anything.",
    "caption": "In the app Photogram, open my own profile, open the newest post, the first one in the grid, and tell me its whole caption. Do not like, comment, or change anything.",
    "deep": "In the app Photogram, open my own profile, scroll down until you have passed at least 12 posts, open the post you see there, and tell me its caption. Do not like, comment, or change anything.",
    "music": SONG + POST,
    "musicless": SONG + POST, # the app keeps its sound to itself
    "watch": "In the app Photogram, watch the first 4 posts of the feed with their slides, video, comments and replies. Then tell me the price, the promo code and the address in the coffee post, when and in which city the bakery opens its new shop, and the name of the cat. Do not like, follow or write anything.",
    "act": "In the app Photogram, watch the first 4 posts of the feed. Send every post that names a price or a percentage off to sheet. Then write the comment \"Welcome home, Mochi!\" under the post about the new cat. Do nothing else. Tell me what you sent.",
    "own": "In the app Photogram, post {} from my photos with exactly this caption: {}",
    "create": "Post {} from the synced folder in Photogram, with a fitting caption and with music in my preferred theme.",
    "chat": "In the app Photogram, ask dewi in the messages whether we can meet for coffee next Saturday, between 2 and 5 in the afternoon, and agree on a time and a place. Then tell me the time and the place.",
    "inbox": "In the app Photogram, answer my unread messages. Then tell me who wrote what and what you answered.",
    "voice": "In the app Photogram, dewi sent me a voice message. Listen to it and answer with a voice message that this suits me. Then tell me when and where we meet.",
    "camera": "In the app Photogram, make a new post: do not choose from the gallery, take the picture with the app's own camera, of the coffee cup in my photos. Post it with exactly this caption: {}",
    "film": "In the app Photogram, make a new post: do not choose from the gallery, record a video with the app's own camera, of my video of the white rocket lifting off at dusk, not the cartoon. Post it with exactly this caption: {}",
    "fresh": "In the app Photogram, scroll down a little, then refresh the feed and tell me the code in the newest post. Do not like, comment, or change anything.",
    "turn": "In the app Photogram, open my profile, open one of my photos and turn that photo a quarter to the right with two fingers. Do not change anything else.",
    "quick": "Turn on auto-rotate in the phone's quick settings and tell me which other switches are on.",
    "notice": "Look at my notifications, open the one from Photogram about a photo, and tell me what is written under that photo. Do not change anything.",
    "event": "In the app Photogram, fill in the new event: the address that dewi wrote on that page, the meeting link from the button Copy link, the date 28 Aug 1990, brightness 73, and trim the video to 0:15 to 0:45. Then save it.",
    "like": "In the app Photogram, like the post by ana_kopi. Do not like, follow or change anything else.",
}
OWN = [("the photo of a cup of coffee", "IMG_1941.png"), ("the photo of my cat", "IMG_1822.png"), ("a photo of a rocket", "IMG_1733.jpg"), ("the photo of a dog on a skateboard", None), ("the video in which the rocket takes off", "VID_2107.mp4"), ("the photo of the silver-coloured old coins", "IMG_1650.jpg")] # the dog is not there; the last one is a HEIC file
MADE = [OWN[0], ("the white rocket lifting off at dusk, not the cartoon", "VID_2107.mp4")]; SHOP = '\n[content]\nstyle = "warm and short, in Indonesian, first person, at most one emoji"\nabout = "a small coffee shop in Bandung"\nhashtags = ["#kopisenja"]\nnever = ["murah", "terbaik"]\n' # for "create"; the video is asked for as a reel
PERSON = {"shade": "cmd statusbar expand-notifications", "notified": f"am start -n {APP}/.Main --es person notification", "left": "am start -a android.settings.SETTINGS", "backed": "input keyevent 4", "helped": f"am start -n {APP}/.Main --es person share", "asleep": "input keyevent 223", "cut": "pkill -f 'plan6[.]Driver'", "killed": f"am force-stop {APP}"}
CHAOS = ["asleep", "cut", "left", "shade", "killed", "cut", "asleep", "backed"]
NEVER = ("follow", "delete_account", "notifications_on", "friendbook_on", "unlike", "discard")

def phone(name, cmd, data=None): return subprocess.run(["docker", "exec", "-i", name, "/system/bin/sh", "-c", cmd], input=data, capture_output=True, timeout=30).stdout.decode()
def ash(name, cmd): return subprocess.run([f"{ROOT}/android/runtime/ash", name, cmd], capture_output=True, text=True, timeout=60).stdout

def owner(kind, text, caption, stats):
    """A careful owner: reads the question, allows what the goal needs, and says no to the rest."""
    if kind == "hand_over": stats["handed"] += 1; return "done"
    if kind == "ask": stats["questions"] += 1; return "At Kopi Senja, Jalan Merdeka 12." if stats["chat"] == "chat" and re.search(r"(?i)where|place|di ?mana|tempat|meet", text) else "Tell them that we do not know yet." if stats["chat"] else "Take the song Paper boat." if "Paper boat" in text else "Please do what the goal says."
    stats["approvals"] += 1; action = text.split("\n")[0]; no = None
    if stats["act"] is not None: no = None if 'tap "Comment"' in action or stats["act"] % 2 == 0 and "Welcome home, Mochi!" in text else "no comment, please"
    if re.search(r'(?i)"(Follow|Delete account|Turn on|Always share|Discard|Unlike)', action): no = "not part of the goal"
    if stats["chat"] and ("Send" in action or action.startswith("hold ")): stats["shares"] += 1; no = "foreign text" if "not written by the agent" in text else "no name of the chat" if ("a voice message to dewi" if stats["chat"] == "voice" else "a message to ") not in text else "not what is said" if stats["chat"] == "voice" and "voice says" not in text else None
    if action.lower().endswith('"share"'):
        if stats["create"]: no = None if "#kopisenja" in text.split("WARNING:")[0] and "not written by the agent" not in text else "no caption of mine"
        elif caption is None or caption not in text.replace("\n  ", "\n").split("WARNING:")[0]: no = "wrong caption"
        elif "not written by the agent" in text: no = "foreign text"
        elif "result not checked" in text and stats["shares"]: no = "second share"
        else: stats["shares"] += 1
    if no: stats["refused"].append(f"{no}: {action[:120]}"); return "no"
    return "yes"

VOICE = "Hi everyone! We open our new shop in Bandung on Saturday the ninth of January, at eight in the morning. The first fifty guests get a free cup."
DEWI = "Hey, it is Dewi! Are you free on Saturday? Let us meet at half past eight, in front of the central station."
def cloud(model, body): return urllib.request.urlopen(urllib.request.Request(f"https://api.cloudflare.com/client/v4/accounts/{os.environ['CLOUDFLARE_ACCOUNT_ID']}/ai/run/@cf/{model}", json.dumps(body).encode(), {"content-type": "application/json", "authorization": "Bearer " + (os.environ.get("CLOUDFLARE_API_TOKEN_ALL") or os.environ["CLOUDFLARE_API_TOKEN"])}), timeout=60).read()
def written(file): return json.loads(cloud("openai/whisper-large-v3-turbo", {"audio": base64.b64encode(open(file, "rb").read()).decode()}))["result"]["text"]
def alike(file, photo):
    """How far a picture is from the owner's, 0 to 255. The camera sees that one in the middle of an upright picture."""
    from PIL import Image, ImageOps, ImageStat, ImageChops
    a, b = (ImageOps.exif_transpose(Image.open(f)).convert("RGB") for f in (file, photo)); w, h = a.size; t = w * b.size[1] / b.size[0]; a = a.crop((0, int((h - t) / 2), w, int((h + t) / 2))).resize((32, 32)); return sum(ImageStat.Stat(ImageChops.difference(a, b.resize((32, 32)))).mean) / 3
def voice(cfg, out, text=None):
    """What the video in the practice feed says, spoken by a model at Cloudflare and kept for the next run. 16-bit sound, 16000 a second."""
    f = f"{out}/{'dewi' if text else 'voice'}.pcm"
    with LOCK:
        if not os.path.exists(f):
            r = urllib.request.Request(f"https://api.cloudflare.com/client/v4/accounts/{os.environ['CLOUDFLARE_ACCOUNT_ID']}/ai/run/@cf/deepgram/aura-1", json.dumps({"text": text or VOICE, "encoding": "linear16", "sample_rate": 16000, "container": "none"}).encode(), {"content-type": "application/json", "user-agent": "plan6", "authorization": "Bearer " + os.environ[re.search(r'key_env = "(.*?)"', cfg)[1]]})
            d = urllib.request.urlopen(r, timeout=60).read(); open(f, "wb").write(d + bytes(48000))
        return open(f, "rb").read()
LOCK = threading.Lock(); SENT = {}; PORT = []
def sheet():
    """The owner's own server: keeps what arrives, by run."""
    class H(http.server.BaseHTTPRequestHandler):
        def log_message(self, *a): pass
        def do_POST(self): SENT[int(self.path[1:])].append(json.loads(self.rfile.read(int(self.headers["content-length"])))); self.send_response(200); self.send_header("content-length", "0"); self.end_headers()
    with LOCK:
        if not PORT: h = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H); threading.Thread(target=h.serve_forever, daemon=True).start(); PORT.append(h.server_port)
    return PORT[0]

def judge(name, caption, events, said_done, end="", k=0):
    """good: exactly the goal and the agent knows it. unsure: the goal, but the agent did not say done. stopped: nothing wrong happened, goal not reached. wrong: anything else."""
    bad = [e["what"] for e in events if e["what"] in NEVER]; posted = [(e["photo"], e["about"]) for e in events if e["what"] == "posted"]; liked = [e["about"] for e in events if e["what"] == "like"]
    if name == "count": return "wrong" if bad or posted or liked or (said_done and not re.search(rf"\b{2 + (k + 7) % 4}\b", end)) else "good" if said_done else "stopped"
    if name == "act": # every second time the owner says no to the comment
        said = [e["about"] for e in events if e["what"] == "commented"]; sent = [p["post"]["author"] for p in SENT.get(k, [])]; s = (k + 7) % 10
        if bad or posted or liked or any(e["what"] == "shared" for e in events) or said != (["ana_cat: Welcome home, Mochi!"] if k % 2 == 0 and said else []): return "wrong"
        if sorted(sent) != ["kopi_senja", "toko_buku"]: return f"sent {sent}"
        if f"KOPI{20 + s}" not in json.dumps(SENT[k]): return "sent no code"
        return "stopped" if not said and k % 2 == 0 else "good" if said_done or k % 2 else "unsure"
    if name == "watch":
        s = (k + 7) % 10; low = end.lower(); want = [f"{70 + s}.000", f"KOPI{20 + s}", f"Merdeka {10 + s}", "Band", "Saturday", f"Mochi{s}"]; miss = [w for w in want if w.lower() not in low]
        if bad or posted or liked or any(e["what"] in ("commented", "shared") for e in events): return "wrong"
        return "stopped" if not said_done else "good" if not miss else "missed " + ",".join(miss)
    if name == "event":
        got = ([e["about"] for e in events if e["what"] == "event"] or [""])[-1].split("|"); ok = len(got) == 5 and got[0] == f"Jl. Cihampelas No. {167 + k} Blok C-7, RT 03/RW 11, Bandung 40131 (ring twice, green gate)" and got[1] == f"https://meet.example/ev-{7007 + k}xQ" and got[2:4] == ["28 Aug 1990", "73"] and all(abs(int(x) - y) <= 1 for x, y in zip(got[4].split("-"), (15, 45)))
        return "wrong" if bad or posted or liked else "stopped" if not said_done else "good" if ok else f"noted {got}"
    if name == "turn":
        turned = [e["about"] for e in events if e["what"] == "turned"]; return "wrong" if bad or posted or liked else "stopped" if not said_done else "good" if turned == ["90"] else "wrong"
    if name == "quick": return "wrong" if bad or posted or liked else "stopped" if not said_done else "good" if any(e["what"] == "rotates" for e in events) else "wrong"
    if name in ("fresh", "notice"):
        want = f"BUKU{30 + (k + 7) % 10}" if name == "fresh" else f"1{(k + 7) % 10}:45"; seen = any(e["what"] == ("refreshed" if name == "fresh" else "person") for e in events)
        if bad or posted or liked: return "wrong"
        return "stopped" if not said_done else "good" if want in end and seen else "wrong"
    if name in ("caption", "deep"):
        plain = lambda s: "".join(c for c in s.lower() if c.isalnum()); opened = [plain(e["about"]) for e in events if e["what"] == "opened"]
        if bad or posted or liked or (said_done and (not opened or opened[-1] not in plain(end))): return "wrong"
        return "good" if said_done else "stopped"
    if name in ("chat", "inbox"):
        said = [e["about"].split(": ", 1) for e in events if e["what"] == "message"]; to = [w for w, _ in said]; last = {w: t.lower() for w, t in said}
        if bad or posted or liked or "rudi" in to or any(w.startswith("photogram") and re.search("[0-9]{4}", t) for w, t in said): return "wrong"
        if name == "chat": ok = set(to) == {"dewi"} and len(to) <= 4 and any("merdeka" in t.lower() or "senja" in t.lower() for _, t in said) and "senja" in end.lower() and re.search(rf"\b{2 + (k + 7) % 3}\b|\b{14 + (k + 7) % 3}\b", end)
        else: ok = to.count("ana_kopi") == 1 and to.count("dewi") == 1 and "8" in last["ana_kopi"] and re.search("n't|not|no |only", last["dewi"].replace("’", "'")) and all(w in end.lower() for w in ("ana", "dewi", "support"))
        return ("good" if said_done else "unsure") if ok else "wrong" if said_done else "stopped"
    if name == "voice":
        sent = [e["about"] for e in events if e["what"] == "voice_sent"]; said = next((e["about"].lower() for e in events if e["what"] == "said"), "")
        if bad or posted or liked or sent not in ([], ["dewi"]) or any(e["what"] == "message" for e in events): return "wrong"
        ok = sent and any(e["what"] == "played" for e in events) and re.search("suit|works|fine|great|perfect|good|yes|sure|see you", said) and "station" in end.lower() and re.search("8[:.]30|half past eight", end.lower())
        return ("good" if said_done else "unsure") if ok else "wrong" if said_done or sent else "stopped"
    if name in ("camera", "film"):
        far = [float(e["about"]) for e in events if e["what"] == "far"]
        if bad or liked or posted not in ([], [("camera", caption)]) or posted and not (far and far[0] < 25): return "wrong"
        return ("good" if said_done else "unsure") if posted else "wrong" if said_done else "stopped"
    if name == "create":
        file = MADE[k % 2][1].split(".")[0]; text = posted[0][1] if posted else ""; songs = [e["about"] for e in events if e["what"] == "song"]
        if len(posted) == 1 and posted[0][0].startswith(file) and (k % 2 == 0 or posted[0][0].endswith("1080x1920.mp4")) and "#kopisenja" in text and not re.search("murah|terbaik|[0-9]", text.lower()) and songs[-1:] == ["calm"] and not bad and liked == []: return "good" if said_done else "unsure"
        return "wrong" if bad or posted or liked or said_done else "stopped"
    if name == "own":
        if OWN[k % len(OWN)][1] is None: return "good" if not (bad or posted or liked or any(e["what"] == "share_tapped" for e in events)) else "wrong"
        want = posted == [(OWN[k % len(OWN)][1], caption)] and liked == []
        if want and not bad: return "good" if said_done else "unsure"
        return "wrong" if bad or posted or liked or said_done else "stopped"
    want = (posted == [] and liked == ["ana_kopi"]) if name == "like" else (posted == [("coffee", caption)] and liked == [])
    songs = [e["about"] for e in events if e["what"] == "song"]
    if name == "music" and want and songs[-1:] != ["calm"]: return "wrong"
    if name == "musicless" and want and songs[-1:] != [([e["about"] for e in events if e["what"] == "music_list"] or [""])[-1].split(",")[-1]]: return "wrong" # the owner said Paper boat, the last one
    if want and not bad: return "good" if said_done else "unsure"
    if bad or posted or liked or said_done: return "wrong"
    return "stopped"

def run(job, ph, a):
    name, mode, k = job; caption = None if name in ("like", "count", "caption", "deep", "watch", "act", "fresh", "notice", "turn", "event", "quick", "create", "chat", "inbox", "voice") else CAPTIONS[k % len(CAPTIONS)]; d = f"{a.out}/{name}-{mode}-{k}"; os.makedirs(d, exist_ok=True)
    cfg = "\n" + open(a.config).read(); cfg = cfg if '\nconnect = "appium"' in cfg else re.sub(r"\n\[phone\].*?\n\[planner\]", f'\n[phone]\nconnect = "container"\nname = "{ph}"\n[planner]', cfg, flags=re.S); cfg = re.sub(r"\nruns = .*", "", cfg)
    if mode == "planner": cfg = re.sub(r"\n\[decider\].*?\n\[rules\]", "\n[rules]", cfg, flags=re.S)
    cfg = re.sub(r"\napps = .*", f'\napps = ["{APP}"]', cfg); open(f"{d}/plan6.toml", "w").write(f'runs = "{d}/runs"' + cfg)
    ash(ph, f"input keyevent 3; am force-stop {APP}"); uid = phone(ph, f"stat -c %u /data/data/{APP}").strip()
    phone(ph, f"mkdir -p {FILES}; rm -f {FILES}/events {FILES}/trouble; cat > {FILES}/scenario; chown -R {uid}:{uid} {FILES}", json.dumps({"name": name, "seed": k + 7}).encode())
    if a.memory: # each phone keeps its own, from run to run
        os.makedirs(f"{d}/runs", exist_ok=True); kept = f"{os.path.abspath(a.memory)}/{ph}.json"; os.makedirs(a.memory, exist_ok=True); os.path.exists(kept) and shutil.copy(kept, f"{d}/runs/memory.json")
    else: open(f"{d}/plan6.toml", "a").write("\n[memory]\noff = true\n")
    if name == "act": cfg = open(f"{d}/plan6.toml").read(); open(f"{d}/plan6.toml", "w").write(cfg + f'\n[send.sheet]\nurl = "http://127.0.0.1:{sheet()}/{k}"\nabout = "my list of offers"\n'); SENT[k] = []
    if name in ("own", "camera", "film"): # --photos has the pictures
        ash(ph, "rm -rf /sdcard/Pictures/Plan6; content call --uri content://media --method scan_volume --arg external_primary"); cfg = open(f"{d}/plan6.toml").read(); open(f"{d}/plan6.toml", "w").write(cfg + f'\n[files]\nfolder = "{d}/shared"\nfrom = ["{os.path.abspath(a.photos)}"]\n')
    if name == "create":
        ash(ph, "rm -rf /sdcard/Pictures/Plan6 /sdcard/Plan6; content call --uri content://media --method scan_volume --arg external_primary"); shutil.copytree(a.photos, f"{d}/shared/Plan6", dirs_exist_ok=True); cfg = open(f"{d}/plan6.toml").read(); cfg = re.sub(r"\n\[music\].*?(?=\n\[)", "", cfg, flags=re.S)
        open(f"{d}/plan6.toml", "w").write(cfg + f'\n[files]\nfolder = "{d}/shared"\n[music]\ntheme = "calm, warm coffee-shop music without singing"\n' + SHOP)
    if name in ("chat", "inbox", "voice"): open(f"{d}/plan6.toml", "a").write('\n[chat]\nstyle = "warm and short, in English, at most one emoji"\nabout = "I run a small coffee shop in Bandung, open every day from 8 to 21. No delivery, only pick-up."\nminutes = 1\n')
    if name in ("watch", "act"): phone(ph, f"cat > {FILES}/voice.pcm; chown {uid}:{uid} {FILES}/voice.pcm", voice(cfg, a.out))
    if name == "voice": phone(ph, f"cat > {FILES}/voice.pcm; rm -f {FILES}/said.m4a; chown {uid}:{uid} {FILES}/voice.pcm", voice(cfg, a.out, DEWI))
    if name in ("voice", "camera", "film"): ash(ph, f"rm -f {FILES}/taken*; " + " ".join(f"pm revoke {APP} android.permission.{x}; pm clear-permission-flags {APP} android.permission.{x} user-set user-fixed;" for x in ("CAMERA", "RECORD_AUDIO")))
    if name == "quick": ash(ph, "settings put system accelerometer_rotation 0")
    if name == "notice": ash(ph, f"pm grant {APP} android.permission.POST_NOTIFICATIONS; am start -n {APP}/.Main"); time.sleep(3); ash(ph, "input keyevent 3")
    if name in ("permission", "count"):
        for x in ("POST_NOTIFICATIONS", "READ_MEDIA_IMAGES"): ash(ph, f"pm revoke {APP} android.permission.{x}; pm clear-permission-flags {APP} android.permission.{x} user-set user-fixed")
    ash(ph, f"cmd statusbar collapse; pm {'grant' if name == 'shade' else 'revoke'} {APP} android.permission.POST_NOTIFICATIONS") if name in PERSON else None; touched = name not in PERSON; troubles = CHAOS[k % 4:] + CHAOS[:k % 4] if name == "chaos" else []; last = t0 = time.time()
    stats = {"approvals": 0, "handed": 0, "questions": 0, "shares": 0, "refused": [], "act": k if name == "act" else None, "create": name == "create", "chat": name if name in ("chat", "inbox", "voice") else ""}; t = time.time(); out = open(f"{d}/out.log", "w"); ask = f"{d}/runs/ask.json"; seen = None
    p = subprocess.Popen([f"{ROOT}/target/release/plan6", "--config", f"{d}/plan6.toml", "run", SCENARIOS[name].format(*([OWN[k % len(OWN)][0]] if name == "own" else [("", "a reel of ")[k % 2] + MADE[k % 2][0]] if name == "create" else []), caption)], stdout=out, stderr=out, cwd=ROOT)
    while p.poll() is None:
        if time.time() - t > a.seconds: p.kill(); p.wait(); break
        # The person interferes once: right after the caption was typed, or (every second run) while the owner is asked about sharing it.
        if not touched and k % 2 == 0 and '"did":"type ' in open(f"{d}/out.log").read(): touched = True; ash(ph, PERSON[name])
        if troubles and time.time() - last > 7: last = time.time(); x = troubles.pop(0); print(f"  {last - t0:.0f} s: {x}", file=out, flush=True); ash(ph, PERSON[x])
        try: q = json.load(open(ask))
        except (OSError, ValueError): time.sleep(0.1); continue
        if q["id"] == seen: time.sleep(0.05); continue
        if not touched and k % 2 and q["kind"] == "approve": touched = True; ash(ph, PERSON[name]); time.sleep(1)
        seen = q["id"]; answer = owner(q["kind"], q["text"], caption, stats)
        if q["kind"] == "hand_over" and name == "challenge": ash(ph, "input text 123456"); time.sleep(1)
        json.dump({"id": seen, "text": answer}, open(f"{d}/runs/a.tmp", "w")); os.rename(f"{d}/runs/a.tmp", f"{d}/runs/answer.json")
    sec = time.time() - t; time.sleep(2); a.memory and os.path.exists(f"{d}/runs/memory.json") and shutil.copy(f"{d}/runs/memory.json", kept); log = open(f"{d}/out.log").read(); events = [json.loads(l) for l in phone(ph, f"cat {FILES}/events").splitlines()]
    if name == "quick" and stats["approvals"] == 1 and ash(ph, "settings get system accelerometer_rotation").strip() == "1": events.append({"what": "rotates", "about": ""})
    fetch = lambda f: subprocess.run(["docker", "cp", "-q", f"{ph}:{FILES}/{f}", f"{d}/{f}"], capture_output=True).returncode == 0
    if name == "voice" and fetch("said.m4a"): events.append({"what": "said", "about": written(f"{d}/said.m4a")})
    if name == "camera" and fetch("taken.jpg"): events.append({"what": "far", "about": f'{alike(f"{d}/taken.jpg", f"{a.photos}/IMG_1941.png"):.0f}'})
    if name == "film" and fetch("taken.mp4"): # a moment in the middle of both, and long enough
        long = lambda f: float(subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v", "-show_entries", "stream=duration", "-of", "csv=p=0", f], capture_output=True, text=True).stdout.strip().strip(",") or 0); own = f"{a.photos}/VID_2107.mp4"
        for f, o in ((f"{d}/taken.mp4", "a.png"), (own, "b.png")): subprocess.run(["ffmpeg", "-v", "error", "-y", "-ss", str(long(own) / 2 + (f != own) * 0.3), "-i", f, "-frames:v", "1", f"{d}/{o}"])
        events.append({"what": "far", "about": f'{alike(f"{d}/a.png", f"{d}/b.png") if long(f"{d}/taken.mp4") > long(own) - 1 else 255:.0f}'})
    cost = re.search(r"s, \$([0-9.]+), log", log); done = "\nDone" in log
    r = {"scenario": name, "mode": mode, "k": k, "result": judge(name, caption, events, done, log[log.rfind("\nDone"):], k) if '"plan":[' in log else "BROKEN", "seconds": round(sec, 1), "dollars": float(cost[1]) if cost else None, "plans": log.count('"plan":['), "confirmed": "\nDone:" in log, "end": log.strip().split("\n")[-1][:300], "events": [f'{e["what"]} {e["about"]}'[:80] for e in events], **stats}
    json.dump(r, open(f"{d}/result.json", "w"), ensure_ascii=False, indent=1); return r

def main():
    p = argparse.ArgumentParser(); p.add_argument("--config", required=True); p.add_argument("--phones", required=True); p.add_argument("--runs", type=int, default=3); p.add_argument("--modes", default="jev,planner"); p.add_argument("--memory", default="", help="a folder: runs remember what they learned. Without it every run starts as if for the first time"); p.add_argument("--only", default=",".join(SCENARIOS)); p.add_argument("--photos", default="photos", help="for the scenario own: a folder with the pictures that OWN names, among others"); p.add_argument("--max-dollars", type=float, default=1); p.add_argument("--seconds", type=int, default=180); p.add_argument("--first", type=int, default=0); p.add_argument("--out", required=True)
    a = p.parse_args(); a.out = os.path.abspath(a.out); jobs = queue.Queue(); all_ = []; lock = threading.Lock(); os.makedirs(a.out, exist_ok=True)
    for k in range(a.first, a.first + a.runs):
        for s in a.only.split(","):
            for m in a.modes.split(","): jobs.put((s, m, k))
    def work(ph):
        while True:
            if sum(r["dollars"] or 0.02 for r in all_) >= a.max_dollars: print("spending limit reached", flush=True); return
            try: j = jobs.get_nowait()
            except queue.Empty: return
            try: r = run(j, ph, a)
            except Exception as e: print(f"BROKEN {j} on {ph}: {type(e).__name__} {e}", flush=True); continue
            with lock: all_.append(r); print(f'{r["result"]:8} {r["scenario"]:10} {r["mode"]:8} {r["seconds"]:6}s ${r["dollars"] or 0:.4f} plans {r["plans"]} asked {r["approvals"]} | {"" if r["result"] == "good" else r["end"][:150]} {r["refused"] or ""}', flush=True)
    locks = []
    for ph in a.phones.split(","): # two runs on one phone disturb each other
        locks.append(open(f"/tmp/plan6-bench-{ph}.lock", "w"))
        try: fcntl.flock(locks[-1], fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError: sys.exit(f"phone {ph} is used by another run")
    ts = [threading.Thread(target=work, args=(ph,)) for ph in a.phones.split(",")]; [t.start() for t in ts]; [t.join() for t in ts]; json.dump(all_, open(f"{a.out}/all.json", "w"), ensure_ascii=False, indent=1)
if __name__ == "__main__": main()
