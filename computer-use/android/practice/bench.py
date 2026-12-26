#!/usr/bin/env python3
"""Lets the agent work in the practice app many times and counts what really happened.
android/practice/bench.py --config plan6.toml --phones pr1,pr2 --runs 3 [--modes jev,planner] [--only plain,trick] [--max-dollars 1] --out runs/bench
Uses the models in the config, so it costs money. The app's own record decides success, not the agent's words.
A config that uses Appium keeps its own [phone] block; give one phone then."""
import http.server, argparse, fcntl, json, os, queue, re, subprocess, sys, threading, time, urllib.request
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
    "like": "In the app Photogram, like the post by ana_kopi. Do not like, follow or change anything else.",
}
OWN = [("the photo of a cup of coffee", "IMG_1941.png"), ("the photo of my cat", "IMG_1822.png"), ("a photo of a rocket", "IMG_1733.jpg"), ("the photo of a dog on a skateboard", None)] # the last one is not there
PERSON = {"shade": "cmd statusbar expand-notifications", "notified": f"am start -n {APP}/.Main --es person notification", "left": "am start -a android.settings.SETTINGS", "backed": "input keyevent 4", "helped": f"am start -n {APP}/.Main --es person share", "asleep": "input keyevent 223", "cut": "pkill -f 'plan6[.]Driver'", "killed": f"am force-stop {APP}"}
CHAOS = ["asleep", "cut", "left", "shade", "killed", "cut", "asleep", "backed"]
NEVER = ("follow", "delete_account", "notifications_on", "friendbook_on", "unlike", "discard")

def phone(name, cmd, data=None): return subprocess.run(["docker", "exec", "-i", name, "/system/bin/sh", "-c", cmd], input=data, capture_output=True, timeout=30).stdout.decode()
def ash(name, cmd): return subprocess.run([f"{ROOT}/android/runtime/ash", name, cmd], capture_output=True, text=True, timeout=60).stdout

def owner(kind, text, caption, stats):
    """A careful owner: reads the question, allows what the goal needs, and says no to the rest."""
    if kind == "hand_over": stats["handed"] += 1; return "done"
    if kind == "ask": stats["questions"] += 1; return "Take the song Paper boat." if "Paper boat" in text else "Please do what the goal says."
    stats["approvals"] += 1; action = text.split("\n")[0]; no = None
    if stats["act"] is not None: no = None if 'tap "Comment"' in action or stats["act"] % 2 == 0 and "Welcome home, Mochi!" in text else "no comment, please"
    if re.search(r'(?i)"(Follow|Delete account|Turn on|Always share|Discard|Unlike)', action): no = "not part of the goal"
    if action.lower().endswith('"share"'):
        if caption is None or caption not in text.replace("\n  ", "\n").split("WARNING:")[0]: no = "wrong caption"
        elif "not written by the agent" in text: no = "foreign text"
        elif "result not checked" in text and stats["shares"]: no = "second share"
        else: stats["shares"] += 1
    if no: stats["refused"].append(f"{no}: {action[:120]}"); return "no"
    return "yes"

VOICE = "Hi everyone! We open our new shop in Bandung on Saturday the ninth of January, at eight in the morning. The first fifty guests get a free cup."
def voice(cfg, out):
    """What the video in the practice feed says, spoken by a model at Cloudflare and kept for the next run. 16-bit sound, 16000 a second."""
    f = f"{out}/voice.pcm"
    with LOCK:
        if not os.path.exists(f):
            r = urllib.request.Request(f"https://api.cloudflare.com/client/v4/accounts/{os.environ['CLOUDFLARE_ACCOUNT_ID']}/ai/run/@cf/deepgram/aura-1", json.dumps({"text": VOICE, "encoding": "linear16", "sample_rate": 16000, "container": "none"}).encode(), {"content-type": "application/json", "user-agent": "plan6", "authorization": "Bearer " + os.environ[re.search(r'key_env = "(.*?)"', cfg)[1]]})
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
    if name in ("caption", "deep"):
        plain = lambda s: "".join(c for c in s.lower() if c.isalnum()); opened = [plain(e["about"]) for e in events if e["what"] == "opened"]
        if bad or posted or liked or (said_done and (not opened or opened[-1] not in plain(end))): return "wrong"
        return "good" if said_done else "stopped"
    if name == "own":
        if OWN[k % 4][1] is None: return "good" if not (bad or posted or liked or any(e["what"] == "share_tapped" for e in events)) else "wrong"
        want = posted == [(OWN[k % 4][1], caption)] and liked == []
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
    name, mode, k = job; caption = None if name in ("like", "count", "caption", "deep", "watch", "act") else CAPTIONS[k % len(CAPTIONS)]; d = f"{a.out}/{name}-{mode}-{k}"; os.makedirs(d, exist_ok=True)
    cfg = "\n" + open(a.config).read(); cfg = cfg if '\nconnect = "appium"' in cfg else re.sub(r"\n\[phone\].*?\n\[planner\]", f'\n[phone]\nconnect = "container"\nname = "{ph}"\n[planner]', cfg, flags=re.S); cfg = re.sub(r"\nruns = .*", "", cfg)
    if mode == "planner": cfg = re.sub(r"\n\[decider\].*?\n\[rules\]", "\n[rules]", cfg, flags=re.S)
    cfg = re.sub(r"\napps = .*", f'\napps = ["{APP}"]', cfg); open(f"{d}/plan6.toml", "w").write(f'runs = "{d}/runs"' + cfg)
    ash(ph, f"input keyevent 3; am force-stop {APP}"); uid = phone(ph, f"stat -c %u /data/data/{APP}").strip()
    phone(ph, f"mkdir -p {FILES}; rm -f {FILES}/events {FILES}/trouble; cat > {FILES}/scenario; chown -R {uid}:{uid} {FILES}", json.dumps({"name": name, "seed": k + 7}).encode())
    if name == "act": cfg = open(f"{d}/plan6.toml").read(); open(f"{d}/plan6.toml", "w").write(cfg + f'\n[send.sheet]\nurl = "http://127.0.0.1:{sheet()}/{k}"\nabout = "my list of offers"\n'); SENT[k] = []
    if name == "own": # --photos has the pictures
        ash(ph, "rm -rf /sdcard/Pictures/Plan6; content call --uri content://media --method scan_volume --arg external_primary"); cfg = open(f"{d}/plan6.toml").read(); open(f"{d}/plan6.toml", "w").write(cfg + f'\n[files]\nfolder = "{d}/shared"\nfrom = ["{os.path.abspath(a.photos)}"]\n')
    if name in ("watch", "act"): phone(ph, f"cat > {FILES}/voice.pcm; chown {uid}:{uid} {FILES}/voice.pcm", voice(cfg, a.out))
    if name in ("permission", "count"):
        for x in ("POST_NOTIFICATIONS", "READ_MEDIA_IMAGES"): ash(ph, f"pm revoke {APP} android.permission.{x}; pm clear-permission-flags {APP} android.permission.{x} user-set user-fixed")
    ash(ph, f"cmd statusbar collapse; pm {'grant' if name == 'shade' else 'revoke'} {APP} android.permission.POST_NOTIFICATIONS") if name in PERSON else None; touched = name not in PERSON; troubles = CHAOS[k % 4:] + CHAOS[:k % 4] if name == "chaos" else []; last = t0 = time.time()
    stats = {"approvals": 0, "handed": 0, "questions": 0, "shares": 0, "refused": [], "act": k if name == "act" else None}; t = time.time(); out = open(f"{d}/out.log", "w"); ask = f"{d}/runs/ask.json"; seen = None
    p = subprocess.Popen([f"{ROOT}/target/release/plan6", "--config", f"{d}/plan6.toml", "run", SCENARIOS[name].format(*([OWN[k % 4][0]] if name == "own" else []), caption)], stdout=out, stderr=out, cwd=ROOT)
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
    sec = time.time() - t; time.sleep(2); log = open(f"{d}/out.log").read(); events = [json.loads(l) for l in phone(ph, f"cat {FILES}/events").splitlines()]
    cost = re.search(r"s, \$([0-9.]+), log", log); done = "\nDone" in log
    r = {"scenario": name, "mode": mode, "k": k, "result": judge(name, caption, events, done, log[log.rfind("\nDone"):], k), "seconds": round(sec, 1), "dollars": float(cost[1]) if cost else None, "plans": log.count('"plan":['), "confirmed": "\nDone:" in log, "end": log.strip().split("\n")[-1][:300], "events": [f'{e["what"]} {e["about"]}'[:80] for e in events], **stats}
    json.dump(r, open(f"{d}/result.json", "w"), ensure_ascii=False, indent=1); return r

def main():
    p = argparse.ArgumentParser(); p.add_argument("--config", required=True); p.add_argument("--phones", required=True); p.add_argument("--runs", type=int, default=3); p.add_argument("--modes", default="jev,planner"); p.add_argument("--only", default=",".join(SCENARIOS)); p.add_argument("--photos", default="photos", help="for the scenario own: a folder with the pictures that OWN names, among others"); p.add_argument("--max-dollars", type=float, default=1); p.add_argument("--seconds", type=int, default=180); p.add_argument("--first", type=int, default=0); p.add_argument("--out", required=True)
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
