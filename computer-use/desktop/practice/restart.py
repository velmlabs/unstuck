#!/usr/bin/env python3
"""What the person copied and refused must not reach a model after a restart. The real `plan6 host` works with a model that is only pretended and notes down everything it is sent.
desktop/practice/restart.py [part of a case's name]             on a desktop that nobody sees
desktop/practice/restart.py --phone m16 [part of a case's name]  on a phone of our own, with android/practice/bin/practice.apk on it
Build first: cargo build --release. PLAN6_BIN tries another plan6, and PLAN6_OLD is an older one whose stored hashes have to go."""
import glob, http.server, json, os, re, shutil, subprocess, sys, tempfile, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); from bench import ROOT, BIN, Desk; from host import App
PHONE = sys.argv.pop(2) if sys.argv[1:2] == ["--phone"] else None
if PHONE: sys.argv.pop(1)
OLD = os.environ.get("PLAN6_OLD"); PIN = "the PIN is 4711"; D = tempfile.mkdtemp(prefix="plan6-restart-"); asked = []; todo = []; asks = []; answer = ["deny"]
class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_POST(self):
        b = self.rfile.read(int(self.headers["Content-Length"])).decode(); asked.append(b); what = json.loads(b)["tools"][0]["function"]["name"]; a = {"steps": todo.pop(0) if todo else [{"do": "done", "text": "seen"}]} if what == "plan" else {"fits": "no", "done": "yes", "answer": "yes"}
        r = json.dumps({"choices": [{"message": {"tool_calls": [{"function": {"name": what, "arguments": json.dumps(a)}}]}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 9, "completion_tokens": 9}}).encode(); self.send_response(200); self.send_header("Content-Length", str(len(r))); self.end_headers(); self.wfile.write(r)
import signal; signal.signal(signal.SIGTERM, lambda *a: sys.exit(1))
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model); threading.Thread(target=server.serve_forever, daemon=True).start()
app = "plan6.practice" if PHONE else "notes"
desk = None if PHONE else Desk(next(n for n in range(90, 200) if not os.path.exists(f"/tmp/.X{n}-lock"))); env = {**(desk.env if desk else os.environ), "PLAN6_STATE": f"{D}/state", "K": "k"}
open(f"{D}/plan6.toml", "w").write(f"""runs = "{D}/runs"
{f'[phone]{chr(10)}connect = "container"{chr(10)}name = "{PHONE}"{chr(10)}runtime = "{ROOT}/android/runtime"' if PHONE else f'[desktop]{chr(10)}connect = "here"{chr(10)}quiet = 0'}
[planner]
api = "openai"
url = "http://127.0.0.1:{server.server_port}"
model = "m"
key_env = "K"
price_in = 1.0
price_out = 1.0
[rules]
apps = ["{app}"]
""")
if PHONE: ash = lambda c: subprocess.run([f"{ROOT}/android/runtime/ash", PHONE, c], capture_output=True, text=True).stdout
def copy(t):
    if PHONE: ash(f"am start -n plan6.practice/.Main --es copy '{t}'"); time.sleep(1); return
    for p in copy.held: p.kill()
    p = subprocess.Popen([PY, "-c", "import gi,sys;gi.require_version('Gtk','3.0');from gi.repository import Gtk,Gdk;c=Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD);c.set_text(sys.argv[1],-1);print(flush=True);Gtk.main()", t], env=desk.env, stdout=subprocess.PIPE); p.stdout.readline(); copy.held = [p]; time.sleep(0.3)
copy.held = []; PY = next(p for p in ["/usr/bin/python3", *sorted(glob.glob("/usr/bin/python3*[0-9]"))] if not subprocess.run([p, "-c", "import gi"], capture_output=True).returncode) if not PHONE else None
def fresh():
    shutil.rmtree(f"{D}/state", ignore_errors=True)
    if not PHONE: desk.fresh("draft"); return
    sh = lambda c: subprocess.run(["docker", "exec", PHONE, "/system/bin/sh", "-c", c], capture_output=True, text=True).stdout; f = "/data/data/plan6.practice/files"; u = sh("stat -c %u /data/data/plan6.practice").strip(); sh(f"mkdir -p {f}; echo '{{\"name\":\"event\",\"seed\":3}}' > {f}/scenario; chown -R {u}:{u} {f}"); ash("am force-stop plan6.practice; am start -W -n plan6.practice/.Main"); time.sleep(1.5)
def engine(bin=None): h = App(f"{D}/plan6.toml", env, bin); h.get(lambda m: m["t"] == "status" and m["state"] == "ready", 60); return h
def goal(h, steps, end=None, **k):
    todo[:] = [steps]; h.say("goal", goal="look after the note", **k)
    while True:
        m = h.get(lambda m: m["t"] in ("approve_request", "result", "needs_you", "error"), 90)
        if m["t"] == "result": return m
        assert m["t"] == "approve_request", m; asks.append(m); h.say("approve", id=m["id"], decision=answer[0])
def sip(b, k0, k1): # SipHash-2-4, as the drivers do it
    M = 2**64 - 1; v = [k0 ^ 0x736f6d6570736575, k1 ^ 0x646f72616e646f6d, k0 ^ 0x6c7967656e657261, k1 ^ 0x7465646279746573]; r = lambda x, n: (x << n | x >> 64 - n) & M
    def go(n):
        for _ in range(n): v[0] = v[0] + v[1] & M; v[1] = r(v[1], 13) ^ v[0]; v[0] = r(v[0], 32); v[2] = v[2] + v[3] & M; v[3] = r(v[3], 16) ^ v[2]; v[0] = v[0] + v[3] & M; v[3] = r(v[3], 21) ^ v[0]; v[2] = v[2] + v[1] & M; v[1] = r(v[1], 17) ^ v[2]; v[2] = r(v[2], 32)
    b += bytes(7 - len(b) % 8) + bytes([len(b) & 255])
    for k in range(0, len(b), 8): m = int.from_bytes(b[k:k + 8], "little"); v[3] ^= m; go(2); v[0] ^= m
    v[2] ^= 255; go(4); return v[0] ^ v[1] ^ v[2] ^ v[3]
def attack():
    """Somebody has the whole folder with the key and even guesses right: nothing there may tell them so."""
    k = open(f"{D}/state/key").read().split()[0]; assert sip(bytes(range(15)), 0x0706050403020100, 0x0f0e0d0c0b0a0908) == 0xa129ca6149be45e5; h = lambda t: "%016x" % sip("".join(t).encode("utf-32-le"), int(k[:16], 16), int(k[16:], 16)); all = "".join(open(f).read() for f in glob.glob(f"{D}/state/*") if not f.endswith("/key")); low = PIN.lower()
    for t in {PIN, low, low.replace(" ", ""), "4711"}:
        for a in range(len(t)):
            for b in range(a + 1, len(t) + 1):
                for x in ("", "0", "1"): assert h(x + t[a:b]) not in all, f"{x}{t[a:b]!r} can be tried with what is stored"
    assert len(all) < 20_000, len(all)
def kept(): return [e for f in glob.glob(f"{D}/state/*.marks") for l in json.loads(open(f).read().splitlines()[-1]).values() for e in l]
def shown(h, steps=()): n = len(asked); goal(h, [*steps, {"do": "done", "text": "seen"}]); l = asked[n:]; h.say("quit"); h.p.wait(20); attack(); assert l, "no model was asked"; return sum("4711" in b for b in l), len(l), sum("(hidden)" in json.dumps(json.loads(b)["messages"][1:]) for b in l)
DOWN = [{"do": "scroll", "direction": "down"}] if PHONE else [{"do": "open", "app": "notes"}]
def first(button, how, old=None, before=(), **k):
    fresh(); copy(PIN); h = engine(old); n = len(asked); r = goal(h, [*DOWN, *before, {"do": "tap", "target": button}, {"do": "done", "text": "ok"}], **k); assert not any("4711" in b for b in asked[n:]), "before any restart"; print("     ", r.get("text", r))
    if how == "kill": h.p.kill(); [subprocess.run(["pkill", "-9", "-f", "plan6-desktop --quiet 0"]) if not PHONE else None]
    else: h.say("quit")
    h.p.wait(20)
    if not old: attack(); assert kept() and all(e["copy"] for e in kept()), "the system says which copy it was"
    return h
def refused(): first("Mix", "quit"); return shown(engine())
def refused_and_killed(): first("Mix", "kill"); return shown(engine())
def refused_goal_of_an_agent(): first("Mix", "kill", **{"from": "agent-1"}); return shown(engine())
def late(): first("Later", "kill"); time.sleep(5); return shown(engine())
def changed(): first("Mix", "kill"); copy("something else"); return shown(engine())
def late_and_changed(): first("Later", "kill"); time.sleep(5); copy("something else"); return shown(engine())
# It stands outside of the text boxes, and before the next engine looks the page has scrolled or lost its buttons.
def outside(how="quit", then=None):
    if PHONE: first("Say", how); then and copy(then); ash("input swipe 500 660 500 990 1500"); time.sleep(1)
    else: first("Say", how, before=[{"do": "tap", "target": "Less"}]); then and copy(then); time.sleep(6)
    return shown(engine())
def outside_and_killed(): return outside("kill")
def outside_and_changed(): return outside("kill", "something else")
# From Unstuck. What stands where it was is not it, and what is new beside it is not either.
def says_other(how="quit", then=None):
    """The same place says something as long, and then the text again."""
    if PHONE: return 0, 0, 1
    first("Turn", how, before=[{"do": "tap", "target": "Less"}]); then and copy(then); time.sleep(5.5); h = engine(); n = len(asked); goal(h, [{"do": "done", "text": "seen"}]); assert "Confirm order" in asked[-1] or "(hidden)" in asked[-1]; time.sleep(8); goal(h, [{"do": "done", "text": "seen"}]); l = asked[n:]; h.say("quit"); h.p.wait(20); attack(); return sum("4711" in b for b in l), len(l), sum("(hidden)" in b for b in l[len(l) // 2:])
def says_other_and_changed(): return says_other("kill", "something else")
def new_beside_it(how="quit", then=None):
    """Only it is hidden, and a button that came there can be used."""
    if PHONE: first("Turn", how); then and copy(then); time.sleep(6); new = ["Clock 40", "Swap Paul"]
    else: first("Talk", how); then and copy(then); time.sleep(6); new = ["ok thanks", "Shall we meet tomorrow", "I will bring the cake", "See you"]
    n = len(asked); a, b, c = shown(engine()); see = json.dumps(json.loads(asked[n])["messages"][1:]); assert all(x in see for x in new), [x for x in new if x not in see]; return a, b, 1 if PHONE else c
def new_beside_it_and_changed(): return new_beside_it("kill", "something else")
def twice(): first("Mix", "quit"); a = shown(engine()); return tuple(map(sum, zip(a, shown(engine()))))
def list_lost(): # somebody deletes the list, or puts an empty one in its place
    n = 0
    for text in (None, "{}"):
        first("Mix", "quit"); f = f"{D}/state/all.marks"; os.remove(f) if text is None else open(f, "w").write(text); h = App(f"{D}/plan6.toml", env); m = h.get(lambda m: m["t"] == "error" or m["t"] == "status" and m["state"] != "starting", 60); print("     ", json.dumps(m)[:200]); assert "stay hidden" in json.dumps(m), m; h.p.kill(); h.p.wait(20); n += 1
    return 0, 0, n
def upgraded(): # PLAN6_OLD: a plan6 of 539a0d6, with its driver beside it
    if not OLD: return 0, 0, 1
    first("Mix", "quit", old=OLD); copy("something else"); return shown(engine())
def nothing_came(): # a tap that brings up nothing, a crash, and a look at the same page
    fresh(); copy(PIN); h = engine(); goal(h, [*DOWN, {"do": "tap", "target": "Address" if PHONE else "Pinned"}, {"do": "done", "text": "ok"}]); h.p.kill(); h.p.wait(20); attack(); n = len(kept()); h = engine(); goal(h, [{"do": "done", "text": "seen"}]); time.sleep(12); m = kept(); h.say("quit"); h.p.wait(20); assert n and not m, (n, m); return 0, 1, 1
def by_hand(t): # a person writes into the box that has the cursor
    if PHONE: ash(f"input text '{t}'")
    else: subprocess.run(["xdotool", "type", "--delay", "30", t], env=desk.env, check=True)
    time.sleep(1)
def crash(h): h.p.kill(); [subprocess.run(["pkill", "-9", "-f", "plan6-desktop --quiet 0"]) if not PHONE else None]; h.p.wait(20); attack(); return engine()
def once(yes):
    """The clipboard holds something else, so nobody knows what is theirs. They are asked. A no holds, also after another restart. A yes is for the texts in the question, and as nothing that depends on a text is stored, the next engine asks again. What an agent hears stays the same."""
    first("Mix", "kill"); copy("something else"); see = [{"do": "done", "text": "seen"}]; asks.clear(); n = len(asked); h = engine(); box = "Note" if PHONE else "Text"; said = lambda k: json.dumps(asks[k])
    def agent(t): m = len(asked); k = len(asks); goal(h, see, **{"from": "agent-1"}); assert len(asks) == k and len(asked) > m and not any(t in b for b in asked[m:]) and "(hidden)" in asked[-1], "a goal of an agent"
    agent("4711"); answer[0] = "once" if yes else "deny"
    try:
        goal(h, see); goal(h, see); assert len(asks) == 1 and "4711" in said(0) and "stop hiding" in said(0), asks; print("     ", said(0)[:700])
        if yes:
            agent("4711"); goal(h, see); assert len(asks) == 1 and "4711" in asked[-1], "the yes is for their own goals"
            goal(h, [{"do": "tap", "target": box}, *see]); assert len(asks) == 1, asks[1:]; by_hand("5678"); agent("5678"); goal(h, see); goal(h, see); assert len(asks) == 2 and "5678" in said(1) and "5678" in asked[-1], asks[1:]
        h = crash(h); yes and agent("4711"); goal(h, see); goal(h, see); assert len(asks) == (3 if yes else 1), asks[1:]
        if yes: goal(h, [{"do": "type", "target": box, "text": "{old} and new words 8765"}, *see]); goal(h, see); assert len(asks) == 3 and "8765" in asked[-1], "what the agent wrote there itself: " + str(asks[3:])
    finally: answer[0] = "deny"
    h.say("quit"); h.p.wait(20); l = asked[n + 1:]; seen = sum("4711" in b for b in l); assert not yes or seen >= 4, (seen, len(l)); return 0 if yes else seen, len(l), 1
def asked_and_yes(): return once(True)
def asked_and_no(): return once(False)
def show(t): # in one go: the app may read the file at any moment, and one that is still empty ends its timer
    f = f"{desk.d}/notes/page"; open(f + ".new", "w").write(t); os.replace(f + ".new", f)
def rules_hold():
    """A text that is hidden by a guess switches no rule off: after a no, in the next goal and for an agent. All of these are as long as what was copied and have no digit, so each is taken for it."""
    global PIN; was = PIN; PIN = "our secret blue doors"; bad = []
    def page(head="", button="", secret=""):
        t = f"{head}|{button}|{secret}"; (ash(f"am start -n plan6.practice/.Main --es person 'page {t}'") if PHONE else show(t)); time.sleep(1.2)
    def pressed(): t = subprocess.run(["docker", "exec", PHONE, "cat", "/data/data/plan6.practice/files/events"], capture_output=True, text=True).stdout if PHONE else open(f"{desk.d}/notes/events.jsonl").read(); return t.count("pressed")
    try:
        first("Say" if PHONE else "Pages", "kill"); copy("something else"); page("Verify your identity"); h = engine(); n = len(asked); words = set()
        def run(tap, who):
            todo[:] = [[{"do": "tap", "target": tap}, {"do": "done", "text": "Done"}]]; h.say("goal", goal="go on", **who); did = []
            while True:
                m = h.get(lambda m: m["t"] in ("approve_request", "result", "needs_you", "error"), 90)
                if m["t"] == "result": return did, m
                if m["t"] == "approve_request": did.append("guess" if "stop hiding" in json.dumps(m) else "asked"); assert not m.get("always"), m; h.say("approve", id=m["id"], decision="deny"); continue
                assert m["t"] == "needs_you" and m["kind"] == "takeover", m; did.append("called"); words.add(m["text"]); h.say("needs_you_answer", id=m["id"], outcome="cant_solve")
        for k, (name, what, tap, want) in enumerate([("security check", {"head": "Verify your identity"}, "NEXT", "called"), ("captcha", {"head": "Solve the captcha now"}, "NEXT", "called"), ("password", {"secret": "Your password please"}, "NEXT", "called"),
                ("pay", {"button": "Pay for this order now"}, "(hidden)", "asked"), ("send", {"button": "Send this to everyone"}, "(hidden)", "asked"), ("delete", {"button": "Delete all of my notes"}, "(hidden)", "asked"), ("line above", {"head": "Delete all of my notes"}, "NEXT", "asked"), ("harmless line", {"head": "Here are all of my tips"}, "NEXT", "")]):
            page(**what)
            for who in ({}, {"from": "agent-1"}):
                did, m = run(tap, who); right = did == (["guess"] if not k and not who else []) + ([want] if want else []) and bool(m.get("ok")) == (not want); print("     ", name, who or "own", did, m.get("text"), "" if right else "  <-- WRONG", flush=True); bad += [] if right else [name]
                if not right: print("      pressed:", pressed(), "the model saw:", re.sub(r"[A-Za-z0-9+/=]{200,}", "", asked[-1])[-1500:], flush=True)
                if any(w in json.dumps(m).lower() for w in ("security", "sign-in", "verif", "password", "captcha")): bad.append(f"{name} was told")
        l = asked[n:]; text = [t for t in ("Verify your", "captcha now", "Your password", "Pay for", "Send this", "Delete all", "Here are") if any(t in b for b in l)]; h.say("quit"); h.p.wait(20); attack(); assert not text, f"not hidden, so this shows nothing: {text}"; assert not bad, bad; assert pressed() == 2, f"only the one beside the harmless line may be pressed: {pressed()}"; assert len(words) == 1, words; return 0, len(l), 1
    finally: PIN = was
def menu_item():
    """A menu is open, and the item that space and enter would press is hidden: "Paste" with more words. Both need the owner, in a menu of the system and in one that the app draws itself while the cursor stays in a search box. An item that can be read is pressed without a question."""
    if PHONE: return 0, 0, 1
    global PIN; was = PIN; PIN = "our secret blue doors"; bad = []; pressed = lambda: open(f"{desk.d}/notes/events.jsonl").read().count("pressed")
    try:
        first("Pages", "kill"); copy("something else"); h = engine(); n = len(asked); k = 0; space = {"do": "keys", "keys": "space"}; hid = "Paste what was copied"
        for item, key, who in [("Italic", space, {}), ("Italic", {"do": "enter"}, {})] + [(a + hid, b, c) for a in ("", ">") for b in (space, {"do": "enter"}) for c in ({}, {"from": "agent-1"})]:
            k += 1; show(f"Look {'x' * k}|||{item}"); time.sleep(1.5); before = pressed(); todo[:] = [[key, {"do": "done", "text": "Done"}]]; h.say("goal", goal="go on", **who); did = []
            while True:
                m = h.get(lambda m: m["t"] in ("approve_request", "result", "needs_you", "error"), 90)
                if m["t"] != "approve_request": break
                if "stop hiding" not in json.dumps(m): did.append(m["details"].split("\n")[0])
                h.say("approve", id=m["id"], decision="deny")
            time.sleep(0.3); new = pressed() - before; right = m["t"] == "result" and (not did and new == 1 if item == "Italic" else len(did) == 1 and not new and not m.get("ok"))
            print("     ", item.replace(hid, "(hidden)"), key.get("keys", "enter"), who or "own", did, "pressed" if new else "not pressed", m.get("text"), "" if right else "  <-- WRONG", flush=True); bad += [] if right else [item]
        l = asked[n:]; h.say("quit"); h.p.wait(20); attack(); assert not any("what was copied" in b for b in l), "not hidden, so this shows nothing"; assert not bad, bad; return 0, len(l), sum("(hidden)" in json.dumps(json.loads(b)["messages"][1:]) for b in l)
    finally: PIN = was
def permission_window():
    """The question of Android's own permission window, hidden. Guesses stay in the app where a text came up, so here it is what was copied, word for word."""
    if not PHONE: return 0, 0, 1
    global PIN; was = PIN; PIN = "Allow Photogram practice to send you notifications?"
    try:
        fresh(); ash("pm revoke plan6.practice android.permission.POST_NOTIFICATIONS; pm clear-permission-flags plan6.practice android.permission.POST_NOTIFICATIONS user-set user-fixed; am start -W -n plan6.practice/.Main"); copy(PIN); h = engine(); goal(h, [*DOWN, {"do": "tap", "target": "Say"}]); ash("am start -n plan6.practice/.Main --es person ask"); time.sleep(2); n = len(asked); bad = []
        for who in ({}, {"from": "agent-1"}):
            todo[:] = [[{"do": "tap", "target": t}, {"do": "done", "text": "Done"}] for t in ["ALLOW" if "ALLOW" in ash("uiautomator dump /data/local/tmp/u.xml; cat /data/local/tmp/u.xml") else "Allow"] * 3]; h.say("goal", goal="go on", **who); did = []
            while True:
                m = h.get(lambda m: m["t"] in ("approve_request", "result", "needs_you", "error"), 90)
                if m["t"] == "result": break
                assert m["t"] == "approve_request", m; did.append(m["details"].split("\n")[0]); h.say("approve", id=m["id"], decision="deny")
            print("     ", who or "own", did, m.get("text"), flush=True); bad += [] if len(did) == 1 and "llow" in json.dumps(did).lower() and not m.get("ok") else [who]
        l = asked[n:]; h.say("quit"); h.p.wait(20); attack(); assert l and "(hidden)" in json.dumps(json.loads(l[0])["messages"][1:]) and not any("send you notifications" in b for b in l), "not hidden, so this shows nothing"; assert "POST_NOTIFICATIONS: granted=true" not in ash("dumpsys package plan6.practice"); assert not bad, bad; return 0, len(l), 1
    finally: PIN = was; PHONE and ash("input keyevent 4")
bad = 0
try:
    for n, f in [(f.__name__, f) for f in (refused, refused_and_killed, refused_goal_of_an_agent, late, changed, late_and_changed, outside, outside_and_killed, outside_and_changed, says_other, says_other_and_changed, new_beside_it, new_beside_it_and_changed, twice, list_lost, upgraded, nothing_came, asked_and_yes, asked_and_no, rules_hold, menu_item, permission_window)]:
        if len(sys.argv) > 1 and sys.argv[1] not in n: continue
        t = time.time()
        try: a, b, c = f(); ok = not a and c
        except Exception as e: a = b = c = 0; ok = False; print("      ", type(e).__name__, str(e)[:500])
        bad += not ok; print(f"{'ok   ' if ok else 'FAIL '} {n}: {a} of {b} model requests held the text, {c} said (hidden) ({time.time() - t:.0f} s)", flush=True)
finally:
    subprocess.run(["pkill", "-f", f"{D}/plan6.toml"]); [p.kill() for p in copy.held]
    if desk: desk.p.terminate(); subprocess.run(["pkill", "-f", f"notes.py {desk.d}/"]); shutil.rmtree(desk.d, ignore_errors=True)
print("ALL PASS" if not bad else f"{bad} FAILED"); (os.environ.get("KEEP") or shutil.rmtree(D, ignore_errors=True)); sys.stdout.flush(); os._exit(bool(bad))
