#!/usr/bin/env python3
"""Tests the driver on the desktop of a Mac or a Windows computer with a pretend notes app, which it builds first and deletes at the end.
desktop/driver/test/own.py [part of a test's name]      Leave the mouse and keyboard alone for the minute it takes. Build first: cargo build --release"""
import json, os, queue, shutil, struct, subprocess, sys, tempfile, threading, time, traceback, base64
HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(os.path.dirname(os.path.dirname(HERE))); MAC = sys.platform == "darwin"; HOME = os.path.expanduser("~"); LOG = f"{HOME}/plan6-notes.jsonl"; APP = "Plan6Notes"
BIN = os.environ.get("DRIVER", f"{ROOT}/target/release/plan6-desktop" + ("" if MAC else ".exe")); MAIN = "meta" if MAC else "ctrl"
sys.stdout.reconfigure(encoding="utf-8", errors="replace")
def build():
    """The app where the driver looks for apps. Returns what to delete."""
    if MAC:
        a = f"{HOME}/Applications/{APP}.app"; os.makedirs(f"{a}/Contents/MacOS", exist_ok=True); open(f"{a}/Contents/Info.plist", "w").write(f'<?xml version="1.0"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>{APP}</string><key>CFBundleIdentifier</key><string>plan6.notes</string><key>CFBundleName</key><string>{APP}</string><key>CFBundlePackageType</key><string>APPL</string><key>NSHighResolutionCapable</key><true/></dict></plist>')
        subprocess.run(["swiftc", "-O", "-o", f"{a}/Contents/MacOS/{APP}", f"{ROOT}/desktop/practice/Notes.swift"], check=True); return [a]
    d = tempfile.mkdtemp(); link = os.path.join(os.environ["APPDATA"], "Microsoft", "Windows", "Start Menu", "Programs", "Practice notes.lnk"); q = lambda s: "'" + s.replace("'", "''") + "'"
    subprocess.run(["powershell", "-NoProfile", "-Command", f"$ErrorActionPreference='Stop'; Add-Type -TypeDefinition (Get-Content -Raw -Encoding UTF8 {q(ROOT + '/desktop/practice/Notes.cs')}) -ReferencedAssemblies System.Windows.Forms,System.Drawing -OutputAssembly {q(f'{d}/{APP}.exe')} -OutputType WindowsApplication; $l=(New-Object -ComObject WScript.Shell).CreateShortcut({q(link)}); $l.TargetPath={q(os.path.join(d, APP + '.exe'))}; $l.Save()"], check=True); return [link, d]
class Driver:
    def __init__(self, quiet=0):
        self.p = subprocess.Popen([BIN, "--quiet", str(quiet)], stdin=subprocess.PIPE, stdout=subprocess.PIPE); self.q = queue.Queue(); threading.Thread(target=lambda: [self.q.put(l) for l in self.p.stdout], daemon=True).start(); self.hello = json.loads(self.q.get(timeout=60))
    def ask(self, cmd, **k): self.p.stdin.write((json.dumps({"id": 1, "cmd": cmd, **k}) + "\n").encode()); self.p.stdin.flush(); return json.loads(self.q.get(timeout=60))
    def look(self, **k): return self.ask("look", **k)["screen"]
    def act(self, kind, name=None, s=None, **k): s = s or self.look(); k = {**k, "i": find(s, name)["i"]} if name else k; return self.ask("act", kind=kind, screen=s["number"], **k)
    def ok(self, *a, **k): r = self.act(*a, **k); assert "error" not in r, (r["error"], r["why"]); return r
    def until(self, f, sec=10):
        end = time.time() + sec
        while True:
            s = self.look()
            if f(s): return s
            assert time.time() < end, (s["app"], s["title"], names(s)); time.sleep(0.1)
def names(s): return [e.get("text") or e.get("label") or e.get("hint") for e in s["elements"]]
def find(s, name): e = next((e for e in s["elements"] if name in (e.get("text"), e.get("label"), e.get("hint"))), None); assert e, f"no {name} in {s['app']} {s['title']}: {names(s)}"; return e
def event(do, sec=4):
    end = time.time() + sec
    while time.time() < end:
        e = [e for e in map(json.loads, open(LOG, encoding="utf-8")) if e["do"] == do] if os.path.exists(LOG) else []
        if e: return e[-1]
        time.sleep(0.05)
    raise AssertionError(f"no {do} in {open(LOG, encoding='utf-8').read() if os.path.exists(LOG) else 'nothing'}")
def quit_app(): subprocess.run(["pkill", "-x", APP] if MAC else ["taskkill", "/F", "/IM", f"{APP}.exe"], capture_output=True); time.sleep(0.5)
def fresh(d): quit_app(); os.path.exists(LOG) and os.remove(LOG); d.ok("open", app=APP); event("start", 30); return d.until(lambda s: s["app"] == APP and "Save" in names(s))

def test_knows_the_apps(d): l = d.ask("apps")["apps"]; assert APP in l and ("Finder" if MAC else "explorer") in l, l
def test_reads_the_window(d):
    t = time.time(); s = d.look(); took = time.time() - t; print(f"      a look takes {took:.2f} s, {len(s['elements'])} elements"); assert s["title"] == "Practice notes" and {"Save", "Delete", "Pinned", "Shopping", "File"} <= set(names(s)), names(s); assert find(s, "Title")["edit"] and find(s, "Secret")["password"] and "hidden" not in json.dumps(s); r = d.ask("look", shot=True); assert abs(r["shot_size"][0] / r["shot_size"][1] - s["size"][0] / s["size"][1]) < 0.05, (r["shot_size"], s["size"]); assert base64.b64decode(r["shot"])[:2] == b"\xff\xd8"; assert d.look()["number"] == d.look()["number"]
def test_types_and_saves(d):
    body = "Baris “satu” é ☕ 日本\nline 2 & 100%"; r = d.ok("type", "Title", text="Halo — dunia"); assert r["typed"], r; r = d.ok("type", "Text", text=body); assert r["typed"], r; d.ok("tap", "Save"); e = event("save"); assert (e["title"], e["body"]) == ("Halo — dunia", body), e
def test_refuses_passwords(d): assert d.act("type", "Secret", text="x")["error"] == "password"
def test_ticks(d): r = d.ok("tap", "Pinned"); assert event("pin")["on"]; assert find(d.until(lambda s: find(s, "Pinned").get("checked")), "Pinned")["checked"]
def test_menus(d): d.ok("tap", "File"); s = d.until(lambda s: "Delete note" in names(s)); d.ok("tap", "Delete note", s); event("delete")
def test_shortcuts(d): d.ok("type", "Title", text="By key"); d.ok("keys", keys=f"{MAIN}+s"); assert event("save")["title"] == "By key"
def person(t): subprocess.run(["pbcopy"] if MAC else ["clip"], input=t.encode(), check=True); time.sleep(0.5) # copies like the owner does
def test_what_the_person_copied_stays_hidden(d):
    person("the PIN is 4711"); r = d.ask("clip"); n = r["number"]; r = d.ask("clip", own=n); assert r["error"] == "not_yours" and "4711" not in json.dumps(r), r
    d.ok("type", "Title", text="Dear Ana"); d.ok("tap", "Title"); r = d.act("keys", keys=f"{MAIN}+v"); assert "4711" not in json.dumps(r) and r["screen"].get("theirs"), r; print("      undone:", r["screen"].get("undone")); s = d.look(); assert "4711" not in json.dumps(s), s
    d.ask("forget"); d.ok("type", "Title", text="Hello"); r = d.act("keys", keys=f"{MAIN}+v", paste=n); assert "4711" in json.dumps(d.look()), r
def test_what_a_step_copied_is_ours(d):
    person("the PIN is 4711"); d.ok("type", "Title", text="Number 12"); d.ok("tap", "Title"); d.ok("keys", keys=f"{MAIN}+a"); r = d.ok("keys", keys=f"{MAIN}+c"); assert r.get("copied"), {k: v for k, v in r.items() if k != "screen"}; r = d.ask("clip", own=r["copied"]); assert r.get("text") == "Number 12", r
    person("the PIN is 4711"); r = d.ask("clip", own=1); assert r["error"] == "not_yours" and "4711" not in json.dumps(r), r
def test_records_the_window(d):
    if MAC or not shutil.which("ffmpeg"): print("      not here"); return
    for sound in (False, True):
        r = d.ask("tape", ms=30000, sound=sound); assert r.get("ok"), r; time.sleep(2); r = d.ask("tape", stop=True); assert r["ms"] > 1500 and not r["covered"], r; i = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_name", "-of", "csv=p=0", r["file"]], capture_output=True, text=True).stdout.split(); print("     ", i, r.get("no_sound")); os.remove(r["file"])
        assert i[0] == "h264" and (len(i) == 2) == ("no_sound" not in r) and (sound or "music" in r["no_sound"]), (i, r)
def test_double_and_right_click(d): d.ok("double", "Meeting"); assert event("open")["title"] == "Meeting"; d.ok("right", "Shopping"); s = d.until(lambda s: "Duplicate" in names(s)); d.ok("tap", "Duplicate", s); assert event("duplicate")["title"] == "Shopping"
def test_scrolls(d): s = d.look(); d.ok("scroll", s=s, i=find(s, "Shopping")["i"], dir="down"); d.until(lambda s: "Shopping" not in names(s) and any("Old note" in (n or "") for n in names(s)))
def test_old_numbers(d): s = d.look(); d.ok("type", "Title", text="new"); assert d.act("tap", "Save", s)["error"] == "old_screen"
def mouse(x, y):
    """A person's mouse. On a Mac not by a second driver: macOS gives pictures to one of them only."""
    import ctypes as c; g = c.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices"); P = type("P", (c.Structure,), {"_fields_": [("x", c.c_double), ("y", c.c_double)]}); g.CGEventCreateMouseEvent.restype = c.c_void_p; g.CGEventCreateMouseEvent.argtypes = [c.c_void_p, c.c_uint32, P, c.c_uint32]; g.CGEventPost.argtypes = [c.c_uint32, c.c_void_p]; g.CGEventPost(0, g.CGEventCreateMouseEvent(None, 5, P(x, y), 0))
def test_hands_and_a_person(d):
    s = d.look(whole=True); b = find(s, "Title")["box"]; at = dict(x=b[0] + 20, y=b[1] + 10); [d.ask("hand", kind=k, **at) for k in ("down", "up")]; d.ask("hand", kind="text", text="by hand"); d.until(lambda s: find(s, "Title").get("text") == "by hand")
    if MAC: d.p.stdin.close(); d.p.wait(10)
    a = Driver(3); assert a.hello["ready"], a.hello; time.sleep(3.2); s = a.look(); mouse(at["x"], at["y"]) if MAC else d.ask("hand", kind="move", **at); r = a.act("tap", "Save", s); assert r["error"] == "person", r; time.sleep(3.3); r = a.act("tap", "Save", a.look()); assert "error" not in r, r; a.p.stdin.close(); a.p.wait(10)
    if MAC: d.__init__()
def test_comes_back_to_the_front(d): other = "TextEdit" if MAC else "notepad"; r = d.ok("open", app=other); d.until(lambda s: s["app"].lower() == other.lower()); assert "Shopping" not in names(d.look()); r = d.ok("open", app=APP); assert r["screen"]["app"] == APP, r["screen"]["app"]; subprocess.run(["pkill", "-x", other] if MAC else ["taskkill", "/F", "/IM", f"{other}.exe"], capture_output=True)

def textedit(d): subprocess.run(["pkill", "-x", "TextEdit"]); time.sleep(0.5); d.ok("open", app="TextEdit"); time.sleep(1); d.ok("keys", keys="escape"); d.ok("keys", keys="meta+n"); return d.until(lambda s: s["app"] == "TextEdit" and any(e.get("edit") for e in s["elements"]) and "Cancel" not in names(s))
def test_save_window(d): save_window(d, False)
def test_big_save_window(d): save_window(d, True)
def test_crowded_save_window(d):
    """With a folder of many files, and one of them open too."""
    if not MAC: return
    c = f"{HOME}/plan6-crowd"; os.makedirs(f"{c}/a/b")
    try:
        for i in range(3000): open(f"{c}/a/file {i}.py", "w").close(); i < 300 and os.makedirs(f"{c}/a/b/folder {i}")
        subprocess.run(["defaults", "write", "com.apple.TextEdit", "NSNavLastRootDirectory", f"{c}/a"], check=True); save_window(d, True, f"{c}/a/file 7.py")
    finally: subprocess.run(["defaults", "delete", "com.apple.TextEdit", "NSNavLastRootDirectory"]); shutil.rmtree(c)
def test_saves_on_the_desktop(d):
    """The whole way, once by a click on Desktop and once by its shortcut, from a folder with a few files."""
    if not MAC: return
    c = f"{HOME}/plan6-few"; os.makedirs(f"{c}/sub"); [open(f"{c}/{n}", "w").close() for n in ("one.py", "two.txt")]; out = f"{HOME}/Desktop/plan6 saved.rtf"; assert not os.path.exists(out)
    [subprocess.run(["defaults", "write", "-g", k, "-bool", "true"], check=True) for k in ("NSNavPanelExpandedStateForSaveMode", "NSNavPanelExpandedStateForSaveMode2")]
    try:
        for way in ("click", "keys"):
            subprocess.run(["defaults", "write", "com.apple.TextEdit", "NSNavLastRootDirectory", c], check=True); s = textedit(d); subprocess.run(["open", "-a", "TextEdit", f"{c}/two.txt"], check=True); time.sleep(2); d.ok("keys", keys="meta+n"); time.sleep(1); s = d.look(); d.ok("type", s=s, i=next(e["i"] for e in s["elements"] if e.get("edit")), text="Milk"); t = time.time(); d.ok("keys", keys="meta+s"); print(f"      cmd+s took {time.time() - t:.1f} s")
            s = d.until(lambda s: "Save" in names(s) and "sidebar" in names(s), 40); print("      files", [(e["kind"], e.get("text"), e.get("label"), e.get("edit"), e.get("off")) for e in s["elements"] if "one.py" in str(e) or "sub" in str(e)]); edits = [e.get("ref") for e in s["elements"] if e.get("edit")]; assert len(edits) < 5, edits; name = next(e for e in s["elements"] if e.get("ref") == "saveAsNameTextField"); r = d.ok("type", s=s, i=name["i"], text="plan6 saved"); s = d.look(); name = next(e for e in s["elements"] if e.get("ref") == "saveAsNameTextField"); print("      boxes", [(e.get("ref"), e.get("text"), e.get("focused"), e["kind"]) for e in s["elements"] if e.get("edit")])
            assert name.get("focused"), name; d.ok("tap", "Desktop", s) if way == "click" else d.ok("keys", keys="meta+d"); s = d.look(); print("      where", [e for e in s["elements"] if e["kind"] == "ComboBox"]); d.ok("tap", "Save", s); time.sleep(1); print("      then", d.look()["title"]); assert os.path.exists(out), way; os.remove(out)
    finally: subprocess.run(["pkill", "-x", "TextEdit"]); subprocess.run(["defaults", "delete", "com.apple.TextEdit", "NSNavLastRootDirectory"]); shutil.rmtree(c); os.path.exists(out) and os.remove(out)
def test_saves_right_after_typing(d):
    """macOS 26 freezes an app that is told to save while it still saves by itself."""
    if not MAC: return
    for k in range(5): s = textedit(d); d.ok("type", s=s, i=next(e["i"] for e in s["elements"] if e.get("edit")), text="Milk"); t = time.time(); r = d.ok("keys", keys="meta+s"); assert "Save" in names(d.look()) and not r["screen"].get("unread"), (k, time.time() - t)
    subprocess.run(["pkill", "-x", "TextEdit"])
def save_window(d, big, also=None):
    """The small one, or the one with folders and files."""
    if not MAC: return
    [subprocess.run(["defaults", "write", "-g", k, "-bool", str(big).lower()], check=True) for k in ("NSNavPanelExpandedStateForSaveMode", "NSNavPanelExpandedStateForSaveMode2")]
    try:
        s = textedit(d)
        if also: subprocess.run(["open", "-a", "TextEdit", also], check=True); time.sleep(2); d.ok("keys", keys="meta+n"); time.sleep(1); s = d.look()
        r = d.ok("type", s=s, i=next(e["i"] for e in s["elements"] if e.get("edit")), text="Milk"); assert r["typed"], r; d.ok("keys", keys="meta+s"); s = d.until(lambda s: "Save" in names(s) and "Cancel" in names(s)); print("      save window", s["size"], names(s)[:60]); assert ("sidebar" in names(s)) == big, s["size"]
        e = next(e for e in s["elements"] if e.get("edit") and "ntitled" in e.get("text", "")); r = d.ok("type", s=s, i=e["i"], text="plan6 test"); assert r["typed"], r; d.ok("tap", "Cancel"); d.until(lambda s: "Cancel" not in names(s) and any(e.get("text") == "Milk" for e in s["elements"]))
    finally: subprocess.run(["pkill", "-x", "TextEdit"])
def test_full_screen(d):
    if not MAC: return
    try: textedit(d); whole = d.look(whole=True)["size"]; d.ok("keys", keys="ctrl+meta+f"); time.sleep(2); s = d.until(lambda s: s["size"][0] == whole[0] and s["size"][1] > whole[1] * 0.8 and any(e.get("edit") for e in s["elements"])); print("      full screen", s["size"], whole); d.ok("type", s=s, i=next(e["i"] for e in s["elements"] if e.get("edit")), text="big"); d.ok("keys", keys="ctrl+meta+f"); time.sleep(2)
    finally: subprocess.run(["pkill", "-x", "TextEdit"])

made = build(); bad = 0
try:
    d = Driver(); print(d.hello); assert d.hello["ready"], d.hello
    for n, f in [t for t in globals().items() if t[0].startswith("test_") and (not sys.argv[1:] or sys.argv[1] in t[0])]:
        t = time.time()
        try: fresh(d); f(d); print(f"ok    {n[5:]} ({time.time() - t:.1f} s)", flush=True)
        except Exception as e: bad += 1; print(f"FAIL  {n[5:]}: {type(e).__name__} {str(e)[:900]}\n      line", [x.lineno for x in traceback.extract_tb(e.__traceback__)], flush=True)
finally:
    quit_app(); [shutil.rmtree(m, ignore_errors=True) if os.path.isdir(m) else os.path.exists(m) and os.remove(m) for m in made + [LOG]]
print(f"{bad} FAILED" if bad else "ALL PASS"); sys.exit(bool(bad))
