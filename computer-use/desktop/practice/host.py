#!/usr/bin/env python3
"""Plays the app at the other end of `plan6 host`, on a desktop that nobody sees: gives a goal, watches, says yes, takes over, stops, says goodbye.
desktop/practice/host.py --config plan6.toml [--out folder]      Uses the models of that file, for about one cent. Build first: cargo build --release"""
import argparse, base64, json, os, queue, re, subprocess, sys, tempfile, threading, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__))); from bench import BIN, ROOT, SHARE, Desk
class App:
    log = [] # both directions, in order
    def __init__(self, cfg, env): self.p = subprocess.Popen([BIN, "--config", cfg, "host"], cwd=ROOT, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE); self.q = queue.Queue(); self.all = []; threading.Thread(target=lambda: [self.q.put(json.loads(l)) for l in self.p.stdout], daemon=True).start()
    def say(self, t, **k): self.log.append(("app", {"t": t, **k})); self.p.stdin.write((json.dumps({"t": t, **k}) + "\n").encode()); self.p.stdin.flush()
    def get(self, f, sec=30):
        """The next message that fits. Draws the pictures on the way."""
        end = time.time() + sec
        while True:
            m = self.q.get(timeout=max(0.1, end - time.time())); self.all.append(m); self.log.append(("plan6", m))
            if m["t"] == "picture": self.say("drawn", n=m["n"])
            if f(m): return m
def record(log, f):
    """What was said, for whoever builds the other end. Of the live pictures only the first."""
    seen = False
    with open(f, "w") as o:
        for who, m in log:
            if m["t"] == "drawn" and m["n"] > 1 or m["t"] == "picture" and seen: continue
            seen |= m["t"] == "picture"; o.write(json.dumps({"from": who, "m": m}, ensure_ascii=False) + "\n")
def main():
    p = argparse.ArgumentParser(); p.add_argument("--config", required=True); p.add_argument("--out", default=tempfile.mkdtemp()); p.add_argument("--record", help="write the conversation to this file"); a = p.parse_args(); os.makedirs(a.out, exist_ok=True); desk = Desk(next(n for n in range(90, 200) if not os.path.exists(f"/tmp/.X{n}-lock")))
    try:
        cfg = re.sub(r"\n\[(phone|desktop)\].*?(?=\n\[|\n# Plans)", "\n[desktop]\nconnect = \"here\"\nquiet = 1\n", "\n" + open(a.config).read(), count=1, flags=re.S); cfg = re.sub(r"\n(runs|apps) = .*", lambda m: '\napps = ["notes"]' if m[1] == "apps" else "", cfg); open(f"{a.out}/plan6.toml", "w").write(f'runs = "{a.out}/runs"' + cfg)
        desk.fresh(""); h = App(f"{a.out}/plan6.toml", desk.env); s = h.get(lambda m: m["t"] == "status" and m["state"] == "ready"); assert s["device"] == "linux"; print("ready")
        h.say("apps"); l = h.get(lambda m: m["t"] == "apps")["apps"]; assert {"name": "notes", "allowed": True, "commands": False} in l and any(x["name"] == "bank" and not x["allowed"] for x in l), l; print("apps")
        h.say("watch", on=True); pic = h.get(lambda m: m["t"] == "picture"); assert base64.b64decode(pic["jpeg"])[:2] == b"\xff\xd8" and pic["w"] > 500; print(f"picture, {pic['w']} x {pic['h']}, {len(pic['jpeg']) // 1024} KB")
        h.say("goal", goal=SHARE); t = time.time()
        while True:
            m = h.get(lambda m: m["t"] in ("approve_request", "result", "needs_you", "error"), 120)
            if m["t"] == "result": break
            assert m["t"] == "approve_request", m; print("asked:", m["text"]); assert m["picture"] and m["details"]; h.say("approve", id=m["id"], decision="once")
        print(f"result after {time.time() - t:.0f} s:", m); assert m["ok"] and m["confirmed"]; assert [(e["title"], e["to"]) for e in desk.events("notes") if e["do"] == "send"] == [("Meeting", "rina@example.com")]
        n = sum(x["t"] == "picture" for x in h.all); assert n > 5, n; print(n, "pictures;", *[x["text"][:90] for x in h.all if x["t"] == "activity"], sep="\n   ")
        h.say("takeover"); q = h.get(lambda m: m["t"] == "needs_you"); b = (400, 300); [h.say("mouse", action=k, x=b[0], y=b[1], button="left") for k in ("move", "down", "up")]; h.say("needs_you_answer", id=q["id"], outcome="done"); assert h.get(lambda m: m["t"] == "closed")["how"] == "resolved"; print("takeover")
        h.say("goal", goal=SHARE); h.get(lambda m: m["t"] == "activity" and m["text"].startswith("Planned"), 60); h.say("stop_agent"); m = h.get(lambda m: m["t"] == "result", 60); assert m["cancelled"], m; print("stopped"); assert len([e for e in desk.events("notes") if e["do"] == "send"]) == 1
        t = time.time(); h.say("quit"); assert h.p.wait(6) == 0; print(f"goodbye after {time.time() - t:.1f} s\nALL PASS")
        if a.record: record(h.log, a.record)
    finally: desk.close()
if __name__ == "__main__": main()
