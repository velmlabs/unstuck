#!/usr/bin/env python3
"""What the person copied and refused must not reach a model after a restart. The real `plan6 host` works with a model that is only pretended and notes down everything it is sent.
desktop/practice/restart.py [part of a case's name]             on a desktop that nobody sees
desktop/practice/restart.py --phone m16 [part of a case's name]  on a phone of our own, with android/practice/bin/practice.apk on it
Build first: cargo build --release. PLAN6_BIN tries another plan6."""
import glob, http.server, json, os, re, shutil, subprocess, sys, tempfile, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); from bench import ROOT, BIN, Desk; from host import App
PHONE = sys.argv.pop(2) if sys.argv[1:2] == ["--phone"] else None
if PHONE: sys.argv.pop(1)
PIN = "the PIN is 4711"; D = tempfile.mkdtemp(prefix="plan6-restart-"); asked = []; todo = []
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
    if not PHONE: desk.fresh("draft"); return
    sh = lambda c: subprocess.run(["docker", "exec", PHONE, "/system/bin/sh", "-c", c], capture_output=True, text=True).stdout; f = "/data/data/plan6.practice/files"; u = sh("stat -c %u /data/data/plan6.practice").strip(); sh(f"mkdir -p {f}; echo '{{\"name\":\"event\",\"seed\":3}}' > {f}/scenario; chown -R {u}:{u} {f}"); ash("am force-stop plan6.practice; am start -W -n plan6.practice/.Main"); time.sleep(1.5)
def engine(): h = App(f"{D}/plan6.toml", env); h.get(lambda m: m["t"] == "status" and m["state"] == "ready", 60); return h
def goal(h, steps, end=None, **k):
    todo[:] = [steps]; h.say("goal", goal="look after the note", **k)
    while True:
        m = h.get(lambda m: m["t"] in ("approve_request", "result", "needs_you", "error"), 90)
        if m["t"] == "result": return m
        assert m["t"] == "approve_request", m; h.say("approve", id=m["id"], decision="deny")
def shown(h, steps=()): n = len(asked); goal(h, [*steps, {"do": "done", "text": "seen"}]); l = asked[n:]; h.say("quit"); h.p.wait(20); assert l, "no model was asked"; return sum("4711" in b for b in l), len(l), sum("(hidden)" in json.dumps(json.loads(b)["messages"][1:]) for b in l)
DOWN = [{"do": "scroll", "direction": "down"}] if PHONE else [{"do": "open", "app": "notes"}]
def first(button, how, **k):
    fresh(); copy(PIN); h = engine(); n = len(asked); r = goal(h, [*DOWN, {"do": "tap", "target": button}, {"do": "done", "text": "ok"}], **k); assert not any("4711" in b for b in asked[n:]), "before any restart"; print("     ", r.get("text", r))
    if how == "kill": h.p.kill(); [subprocess.run(["pkill", "-9", "-f", "plan6-desktop --quiet 0"]) if not PHONE else None]
    else: h.say("quit")
    h.p.wait(20); return h
def refused(): first("Mix", "quit"); return shown(engine())
def refused_and_killed(): first("Mix", "kill"); return shown(engine())
def refused_goal_of_an_agent(): first("Mix", "kill", **{"from": "agent-1"}); return shown(engine())
def late(): first("Later", "kill"); time.sleep(5); return shown(engine())
def changed(): first("Mix", "kill"); copy("something else"); return shown(engine())
def late_and_changed(): first("Later", "kill"); time.sleep(5); copy("something else"); return shown(engine())
def twice(): first("Mix", "quit"); a = shown(engine()); return tuple(map(sum, zip(a, shown(engine()))))
bad = 0
try:
    for n, f in [(f.__name__, f) for f in (refused, refused_and_killed, refused_goal_of_an_agent, late, changed, late_and_changed, twice)]:
        if len(sys.argv) > 1 and sys.argv[1] not in n: continue
        t = time.time()
        try: a, b, c = f(); ok = not a and c
        except Exception as e: a = b = c = 0; ok = False; print("      ", type(e).__name__, str(e)[:500])
        bad += not ok; print(f"{'ok   ' if ok else 'FAIL '} {n}: {a} of {b} model requests held the text, {c} said (hidden) ({time.time() - t:.0f} s)", flush=True)
finally:
    subprocess.run(["pkill", "-f", f"{D}/plan6.toml"]); [p.kill() for p in copy.held]
    if desk: desk.p.terminate(); subprocess.run(["pkill", "-f", f"notes.py {desk.d}/"]); shutil.rmtree(desk.d, ignore_errors=True)
print("ALL PASS" if not bad else f"{bad} FAILED"); (os.environ.get("KEEP") or shutil.rmtree(D, ignore_errors=True)); sys.stdout.flush(); os._exit(bool(bad))
