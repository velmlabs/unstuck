#!/usr/bin/env python3
"""Tests the separate desktop with real apps: makes one named plan6-test-<number> and deletes it at the end.   desktop/linux/test.py
Needs Docker or Podman, and python3 with "cryptography". BASE and BUILD_NETWORK are passed on to start.sh."""
import json, os, re, socket, struct, subprocess, sys, time, traceback
from cryptography.hazmat.primitives.ciphers import Cipher, modes
try: from cryptography.hazmat.decrepit.ciphers.algorithms import TripleDES
except ImportError: from cryptography.hazmat.primitives.ciphers.algorithms import TripleDES
HERE = os.path.dirname(os.path.abspath(__file__)); N = f"plan6-test-{os.getpid()}"
E = "docker" if subprocess.run(["sh", "-c", "docker --version 2>/dev/null | grep -qvi podman"]).returncode == 0 else "podman"
def run(*a, ok=True, **k): r = subprocess.run(a, capture_output=True, text=True, **k); assert not ok or r.returncode == 0, (a, r.stdout, r.stderr); return r
def script(name, *a, **k): return run(f"{HERE}/{name}", *a, **k)
def inside(*a, **k): return run(E, "exec", N, "plan6-desktop-here", *a, **k).stdout
def look(what): return json.loads(run(E, "inspect", N).stdout)[0][what]

class Driver: # as plan6 starts it
    def __init__(self): self.p = subprocess.Popen([E, "exec", "-i", N, "plan6-desktop-here"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True); self.hello = json.loads(self.p.stdout.readline())
    def ask(self, cmd, **k): self.p.stdin.write(json.dumps({"id": 1, "cmd": cmd, **k}) + "\n"); self.p.stdin.flush(); return json.loads(self.p.stdout.readline())
    def look(self): return self.ask("look")["screen"]
    def act(self, kind, name=None, s=None, **k):
        s = s or self.look(); k = {**k, "i": find(s, name)["i"]} if name else k; r = self.ask("act", kind=kind, screen=s["number"], **k); assert "error" not in r, (r["error"], r["why"]); return r
    def until(self, f, sec=30):
        end = time.time() + sec
        while time.time() < end:
            s = self.look()
            if f(s): self.ask("wait"); return self.look()
            time.sleep(0.2)
        raise AssertionError((s["app"], s["title"], names(s)))
    def quiet(self): time.sleep(5.3) # it waits for a person to be done, and a new desktop counts as just used
    def close(self): self.p.stdin.close(); self.p.wait(10)
def names(s): return [e.get("text") or e.get("label") or e.get("hint") for e in s["elements"]]
def find(s, name): e = next((e for e in s["elements"] if name in (e.get("text"), e.get("label"), e.get("hint"))), None); assert e, (name, s["app"], names(s)); return e

class View: # a very small VNC viewer
    def __init__(self, address, password):
        h, p = address.rsplit(":", 1); self.s = socket.create_connection((h, int(p)), 10); assert self.read(12) == b"RFB 003.008\n"; self.s.sendall(b"RFB 003.008\n"); kinds = self.read(self.read(1)[0]); assert set(kinds) == {2}, "a password is needed"; self.s.sendall(b"\x02")
        key = bytes(int(f"{b:08b}"[::-1], 2) for b in password.encode()[:8].ljust(8, b"\0")); c = Cipher(TripleDES(key * 3), modes.ECB()).encryptor(); self.s.sendall(c.update(self.read(16))); self.ok = self.read(4) == b"\0\0\0\0"
        if self.ok: self.s.sendall(b"\x01"); self.size = struct.unpack(">HH", self.read(4)); self.read(16); self.read(struct.unpack(">I", self.read(4))[0])
    def read(self, n):
        b = b""
        while len(b) < n:
            d = self.s.recv(n - len(b))
            if not d: raise EOFError
            b += d
        return b
    def click(self, x, y):
        for held in (0, 1, 0): self.s.sendall(struct.pack(">BBHH", 5, held, x, y)); time.sleep(0.1)
    def type(self, t): [self.s.sendall(struct.pack(">BBxxI", 4, d, ord(c))) for c in t for d in (1, 0)]; time.sleep(0.5)
def listening(): return any(l.split()[1].endswith(":170C") and l.split()[3] == "0A" for f in ("tcp", "tcp6") for l in inside("cat", f"/proc/net/{f}", ok=False).splitlines())
def view(*a): o = script("view.sh", N, *a).stdout; return re.search(r"address: +(\S+)", o)[1], re.search(r"password: (\S+)", o)[1]

def test_it_has_no_rights_on_the_computer():
    h, c = look("HostConfig"), look("Config"); assert not h["Privileged"] and h["CapDrop"] and not h["CapAdd"] and any("no-new-privileges" in o for o in h["SecurityOpt"]) and c["User"] == "owner", h; assert not [m for m in look("Mounts") if m["Type"] != "volume"], "no folder of the computer"
    assert inside("id", "-u").strip() == "1000"; assert "CapEff:\t0000000000000000" in inside("cat", "/proc/self/status")
    a = [x for l in look("NetworkSettings")["Ports"].values() for x in l]; assert [x["HostIp"] for x in a] == ["127.0.0.1"], a; assert not listening(), "nobody can look until view.sh"
def test_writes_and_saves_a_note(d):
    l = d.ask("apps")["apps"]; assert {"firefox-esr", "mousepad", "thunar"} <= set(l) and "x11vnc" not in l, l; r = d.act("open", app="mousepad"); s = d.until(lambda s: s["app"] == "mousepad" and s["elements"]); box = next(e for e in s["elements"] if e.get("edit")); text = "Halo — “dunia” ☕\nline 2"
    r = d.ask("act", kind="type", i=box["i"], text=text, screen=s["number"]); assert r.get("typed"), r; d.act("keys", keys="ctrl+s"); s = d.until(lambda s: "Save" in names(s)); name = next(e for e in s["elements"] if e.get("edit")); r = d.ask("act", kind="type", i=name["i"], text="/home/owner/note.txt", screen=s["number"]); assert r.get("typed"), r
    d.act("tap", "Save"); d.until(lambda s: "note.txt" in s["title"]); assert inside("cat", "note.txt").strip() == text
def test_the_file_manager_is_the_file_manager(d): d.act("open", app="thunar"); s = d.until(lambda s: s["app"] == "thunar" and "note.txt" in names(s)); assert "Rename" not in s["title"], s["title"]
def test_the_browser_opens_and_reads_a_page(d):
    page = "<title>Tea shop</title><h1>Green tea</h1><p>Only today</p><form onsubmit=\"document.title='Ordered '+q.value;return false\"><input id=q aria-label=Amount><button>Order</button></form>"
    web = subprocess.Popen([E, "exec", N, "sh", "-c", 'mkdir -p /tmp/web && printf %s "$1" > /tmp/web/page && for i in 1 2 3 4 5; do { printf "HTTP/1.0 200 OK\\r\\nContent-Type: text/html\\r\\nConnection: close\\r\\n\\r\\n"; cat /tmp/web/page; } | nc -l -p 8000 >/dev/null; done', "sh", page]); time.sleep(0.5)
    try:
        d.act("link", app="firefox-esr", url="http://127.0.0.1:8000/tea"); s = d.until(lambda s: "Green tea" in names(s), 60); assert s["app"] == "firefox-esr" and "Tea shop" in s["title"], s["title"]; assert not [n for n in names(s) if n and ("￼" in n or "Welcome" in n or "security features" in n)], names(s)
        r = d.act("type", "Amount", text="3 bags"); assert r["typed"], r; d.act("tap", "Order"); d.until(lambda s: "Ordered 3 bags" in s["title"])
    finally: web.kill()
def test_watching_changes_nothing(d):
    a, p = view("--watch"); v = View(a, p); assert v.ok and v.size == (1280, 800), v.ok; n = d.look()["number"]; v.click(640, 400); v.type("zzz"); time.sleep(0.5); assert d.look()["number"] == n; d.act("hover", x=5, y=5); v.s.close()
def test_a_wrong_password_shows_nothing(): a, _ = view("--watch"); assert not View(a, "wrong123").ok
def test_a_person_can_use_it_and_the_agent_waits(d):
    d.act("open", app="mousepad"); s = d.until(lambda s: s["app"] == "mousepad" and s["elements"]); a, p = view(); v = View(a, p); assert v.ok; v.click(640, 400); v.type("hand made "); r = d.ask("act", kind="hover", x=5, y=5, screen=d.look()["number"]); assert r.get("error") == "person", r
    assert any("hand made" in (n or "") for n in names(d.look())), names(d.look()); v.s.close(); end = time.time() + 8
    while listening(): assert time.time() < end, "the way in closes with the viewer"; time.sleep(0.3)
def test_its_files_stay():
    script("stop.sh", N); assert look("State")["Status"] == "exited"; r = script("view.sh", N, ok=False); assert r.returncode == 1 and "start.sh" in r.stderr, r; assert "running again" in script("start.sh", N).stdout; assert "is running" in script("start.sh", N).stdout; assert "line 2" in inside("cat", "note.txt")
    script("stop.sh", N); script("start.sh", N, env={**os.environ, "SIZE": "1000x700"}); assert "line 2" in inside("cat", "note.txt"); d = Driver(); r = d.ask("look", whole=True); d.close(); assert r["screen"]["size"] == [1000, 700], r
def test_other_containers_are_left_alone():
    o = f"{N}-other"; run(E, "create", "--name", o, os.environ.get("BASE", "docker.io/library/alpine:3.23"), "true")
    try:
        for a in (("start.sh", o), ("stop.sh", o), ("stop.sh", o, "--forget"), ("view.sh", o)): assert script(*a, ok=False).returncode == 1, a
        run(E, "inspect", o)
    finally: run(E, "rm", o)
def test_wrong_use():
    for a in (("start.sh",), ("start.sh", "a b"), ("start.sh", "--rm"), ("view.sh",), ("view.sh", N, "--x"), ("stop.sh", N, "--x"), ("stop.sh", "../x")): r = script(*a, ok=False); assert r.returncode == 2 and ".sh <name>" in r.stderr, (a, r)
def test_forgetting_deletes_it(): script("stop.sh", N, "--forget"); assert run(E, "inspect", N, ok=False).returncode and run(E, "volume", "inspect", f"plan6-desktop-{N}", ok=False).returncode

bad = 0; d = None
try:
    t = time.time(); print(script("start.sh", N).stdout.strip(), f"({time.time() - t:.0f} s)"); d = Driver(); assert d.hello == {"ready": True, "protocol": 1, "hides": 3, "eyes": True, "device": "linux"}, d.hello; d.quiet()
    for n, f in [x for x in globals().items() if x[0].startswith("test_")]:
        t = time.time()
        try: f(*([d] if f.__code__.co_argcount else [])); print(f"ok    {n[5:]} ({time.time() - t:.1f} s)", flush=True)
        except Exception as e: bad += 1; print(f"FAIL  {n[5:]}: {type(e).__name__} {str(e)[:900]}\n      line", [x.lineno for x in traceback.extract_tb(e.__traceback__)], flush=True)
finally: run(E, "rm", "-f", N, ok=False); run(E, "volume", "rm", f"plan6-desktop-{N}", ok=False)
print(f"{bad} FAILED" if bad else "ALL PASS"); sys.exit(bool(bad))
