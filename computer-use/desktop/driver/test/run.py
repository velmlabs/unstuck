#!/usr/bin/env python3
"""Tests the desktop driver with a real app on a Linux desktop of its own that nobody sees.   desktop/driver/test/run.py [part of a test's name]
Needs Xvfb, openbox, dbus, at-spi2-core and python3-gi; build first: cargo build --release"""
import base64, glob, json, os, select, shutil, subprocess, sys, tempfile, time, traceback
HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(os.path.dirname(os.path.dirname(HERE))); PRACTICE = f"{ROOT}/desktop/practice"; BIN = os.environ.get("DRIVER", f"{ROOT}/target/release/plan6-desktop")
if "PLAN6_TEST" not in os.environ: # the tests are shared out over three desktops
    def desktop(k):
        d = tempfile.mkdtemp(prefix="plan6-desk-"); os.mkdir(f"{d}/system"); [os.symlink(e.path, f"{d}/system/{e.name}") for e in os.scandir("/usr/share") if e.name != "applications"] # no installed apps but ours
        env = {**os.environ, "PLAN6_TEST": d, "PLAN6_PART": str(k), "XDG_DATA_HOME": f"{d}/data", "XDG_DATA_DIRS": f"{d}/system"}; return d, subprocess.Popen([f"{PRACTICE}/session.sh", str(free[k]), f"{d}/session", sys.executable, __file__, *sys.argv[1:]], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    free = [n for n in range(90, 200) if not os.path.exists(f"/tmp/.X{n}-lock")]; bad = 0
    for d, p in [desktop(k) for k in range(3)]: print(p.communicate()[0], end="", flush=True); bad |= p.returncode; shutil.rmtree(d, ignore_errors=True)
    print("FAILED" if bad else "ALL PASS"); sys.exit(bad)
D = os.environ["PLAN6_TEST"]; os.makedirs(f"{D}/data/applications")
def app(name, cmd): open(f"{D}/data/applications/{name}.desktop", "w").write(f"[Desktop Entry]\nType=Application\nName={name.title()}\nExec={cmd}\n")
app("notes", f"{PRACTICE}/notes.py {D}/notes"); app("bank", f"{PRACTICE}/notes.py {D}/bank bank"); app("broken", "/bin/true"); app("web", f"{D}/web %u")
open(f"{D}/web", "w").write(f"#!/bin/sh\nprintf '%s\\n' \"$@\" > {D}/url\n"); os.chmod(f"{D}/web", 0o755)

class Driver:
    def __init__(self, quiet=0):
        self.p = subprocess.Popen([BIN, "--quiet", str(quiet)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL); self.buf = b""; self.hello = self.line()
    def line(self, sec=40):
        end = time.time() + sec
        while b"\n" not in self.buf:
            if not select.select([self.p.stdout], [], [], max(0, end - time.time()))[0]: raise TimeoutError("no reply")
            d = os.read(self.p.stdout.fileno(), 1 << 16)
            if not d: raise EOFError("the driver ended")
            self.buf += d
        l, self.buf = self.buf.split(b"\n", 1); l = json.loads(l)
        if "marks" not in l: return l
        self.keep(l); return self.line(max(0, end - time.time()))
    def keep(self, l):
        """As plan6 does: what has to stay hidden is kept for the next driver."""
        self.marks = l["marks"]
        if l.get("wait"): self.send(b'{"kept":true}\n')
    marks = {"list": []}
    def send(self, b): self.p.stdin.write(b); self.p.stdin.flush()
    def ask(self, cmd, **k): self.send((json.dumps({"id": 7, "cmd": cmd, **k}) + "\n").encode()); r = self.line(); assert r["id"] == 7, r; return r
    def look(self, **k): return self.ask("look", **k)["screen"]
    def act(self, kind, s=None, **k): return self.ask("act", kind=kind, screen=(s or self.look())["number"], **k)
    def on(self, kind, name, s=None, **k): s = s or self.look(); r = self.act(kind, s, i=find(s, name)["i"], **k); assert "error" not in r, (r["error"], r["why"]); return r
    def hand(self, kind, **k): return self.ask("hand", kind=kind, **k)
    def close(self): self.p.stdin.close(); self.p.wait(10)

def names(s): return [e.get("text") or e.get("label") or e.get("hint") for e in s["elements"]]
def find(s, name): e = next((e for e in s["elements"] if name in (e.get("text"), e.get("label"), e.get("hint"))), None); assert e, f"no {name} in {s['app']} {s['title']}: {names(s)}"; return e
def events(who="notes"):
    try: return [json.loads(l) for l in open(f"{D}/{who}/events.jsonl")]
    except FileNotFoundError: return []
def event(do, who="notes", sec=3):
    end = time.time() + sec
    while time.time() < end:
        e = [e for e in events(who) if e["do"] == do]
        if e: return e[-1]
        time.sleep(0.05)
    raise AssertionError(f"no {do} in {events(who)}")
def soon(f, d, sec=4): # hands do not wait for the app
    end = time.time() + sec
    while not f(): assert time.time() < end, (f.__code__.co_consts, [(e.get("label"), e.get("text"), e.get("focused")) for e in d.look()["elements"]]); time.sleep(0.1)
running = {}
def start(who="notes", mode="", d=None):
    """A fresh app with fresh notes, in front."""
    if who in running: running[who].kill(); running[who].wait()
    subprocess.run(["pkill", "-f", f"notes.py {D}/{who}( |$)"]); shutil.rmtree(f"{D}/{who}", ignore_errors=True); running[who] = subprocess.Popen([f"{PRACTICE}/notes.py", f"{D}/{who}", *([mode] if mode else ["bank"] if who == "bank" else [])], stderr=subprocess.DEVNULL); event("start", who, 15)
    end = time.time() + 15
    while d and time.time() < end:
        s = d.look()
        if s["app"] == who and s["elements"]: d.ask("wait"); return d.look()
        time.sleep(0.05)
    assert not d, s
def stop(who): running.pop(who).kill(); time.sleep(0.3)
def pixels(b64):
    """(width, height, is it black at x, y)"""
    f = f"{D}/p.jpg"; open(f, "wb").write(base64.b64decode(b64)); o = subprocess.run(["convert", f, "rgb:-"], stdout=subprocess.PIPE, check=True).stdout; w, h = map(int, subprocess.run(["identify", "-format", "%w %h", f], stdout=subprocess.PIPE).stdout.split()); return w, h, lambda x, y: max(o[(y * w + x) * 3:][:3]) < 25

def test_hello(d): assert d.hello == {"ready": True, "protocol": 1, "hides": 6, "eyes": True, "device": "linux"}, d.hello
def test_without_a_desktop_it_says_why(d):
    for env, w in (({"DISPLAY": ""}, "DISPLAY"), ({"XDG_SESSION_TYPE": "wayland"}, "Wayland"), ({"DISPLAY": ":9999"}, "cannot reach")):
        e = {**os.environ, **env}; e = {k: v for k, v in e.items() if v}; p = subprocess.run([BIN], env=e, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE); h = json.loads(p.stdout); assert not h["ready"] and w in h["why"] and p.returncode == 1, h
def test_wrong_use_is_refused(d): assert subprocess.run([BIN, "--fly"], stderr=subprocess.DEVNULL).returncode == 2
def test_bad_requests_do_not_kill_it(d):
    d.send(b"not json\n"); assert d.line()["error"] == "failed"; start(d=d)
    for k in ({"cmd": "nope"}, {"cmd": "act", "kind": "fly", "screen": d.look()["number"]}, {"cmd": "act"}, {"cmd": "hand", "kind": "fly"}, {"cmd": "act", "kind": "scroll", "dir": "in", "screen": d.look()["number"]}, {"cmd": "act", "kind": "key", "key": "home", "screen": d.look()["number"]}): r = d.ask(**k); assert r["error"] == "bad_request", r
def test_apps_have_the_names_that_windows_have(d): start(d=d); l = d.ask("apps")["apps"]; assert l == ["bank", "broken", "notes", "web"], l
def test_reads_names_and_boxes(d):
    s = start(d=d); assert (s["app"], s["title"], s["keyboard"]) == ("notes", "Notes", False), s; t, b = find(s, "Title"), find(s, "Save"); assert t["edit"] and "text" not in t and b["tap"] and find(s, "Sync")["off"], (t, b); l, top, r, m = b["box"]; assert 0 < l < r < s["size"][0] and 0 < top < m < s["size"][1]
    assert "Old note 30" not in names(s), "what is scrolled away is not listed"; assert not any(e.get("ref", "").startswith("/") for e in s["elements"])
def test_same_screen_same_number(d): start(d=d); assert d.look()["number"] == d.look()["number"]
def test_types_exactly(d):
    start(d=d); body = "Paragraf “lengkap” é ☕ 日本 $x & 100%.\n" * 40 + "end"
    for t in ("Kopi ☕ é 日本 🚀", "second", ""): assert d.on("type", "Title", text=t)["typed"]; assert find(d.look(), "Title").get("text", "") == t
    d.on("type", "Title", text="T"); assert d.on("type", "Text", text=body)["typed"]; s = d.look(); e = find(s, "Text"); assert e["length"] == len(body) and len(e["text"]) == 300, e; assert d.ask("text", i=e["i"], screen=s["number"])["text"] == body
    d.on("tap", "Save"); e = event("save"); assert (e["title"], e["body"]) == ("T", body), e
def test_clicks_and_ticks(d): start(d=d); r = d.on("tap", "Pinned"); assert r["changed"] and find(r["screen"], "Pinned")["checked"]; assert event("pin")["on"]
def test_menus_belong_to_the_window(d):
    s = start(d=d); assert "Quit" not in names(s); r = d.on("tap", "File", shot=True); s = r["screen"]; assert {"New note", "Save", "Quit"} <= set(names(s)), names(s); assert s["app"] == "notes"
    d.on("tap", "New note", s); assert "Quit" not in names(d.look())
PY = next(p for p in ["/usr/bin/python3", *sorted(glob.glob("/usr/bin/python3.[0-9]*[0-9]"))] if subprocess.run([p, "-c", "import gi"], stderr=subprocess.DEVNULL).returncode == 0)
def person(t, wait=0, times=1): # another program copies this
    p = subprocess.Popen([PY, "-c", "import gi,sys,time;gi.require_version('Gtk','3.0');from gi.repository import Gtk,Gdk;c=Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD);print('in',flush=True);time.sleep(float(sys.argv[2]));c.set_text(sys.argv[1]*int(sys.argv[3]),-1);print('ok',flush=True);Gtk.main()", t, str(wait), str(times)], stdout=subprocess.PIPE); assert p.stdout.readline() == b"in\n"
    if not wait: assert p.stdout.readline() == b"ok\n"; time.sleep(0.2)
    return p
def test_only_what_our_own_step_copied_is_ours(d):
    start(d=d)
    ours = lambda n, **k: d.ask("clip", own=n, **k); L = "https://notes.example/7"; p = person("PIN 1234"); c = d.ask("clip"); assert c["text"] == "PIN 1234", c; r = ours(c["number"]); assert r["error"] == "not_yours" and "PIN" not in json.dumps(r), r
    assert "copied" not in d.on("tap", "Pinned"); r = d.on("tap", "Copy link"); n = r["copied"]; assert ours(n)["text"] == L and "text" not in ours(n, check=True)
    m = d.on("tap", "Copy link")["copied"]; assert m != n and ours(n)["error"] == "not_yours" and ours(m)["text"] == L, "the same text again has another number"; p.kill()
    d.on("tap", "Title"); r = d.act("keys", keys="ctrl+v", paste=n); assert r["error"] == "not_yours", r; assert find(d.look(), "Title").get("text", "") == ""; r = d.act("keys", keys="ctrl+v", paste=m); assert find(r["screen"], "Title")["text"] == L, r
    r = d.act("keys", keys="ctrl+a"); assert "copied" not in r, "marking is not copying"; assert d.act("keys", keys="ctrl+x")["copied"] != m
    m = d.on("tap", "Copy link")["copied"]; p = person("PIN 1234"); assert ours(m)["error"] == "not_yours"; p.kill()
    m = d.on("tap", "Copy link")["copied"]; assert d.ask("forget")["ok"] and ours(m)["error"] == "not_yours"; m = d.on("tap", "Copy link")["copied"]; d.hand("move", x=300, y=300); assert ours(m)["error"] == "not_yours", "someone took over"
def test_what_a_clipboard_manager_takes_over_is_not_ours(d):
    start(d=d); a = person("PIN 1234"); n = d.ask("clip")["number"]; b = person("PIN 1234", 0.1); r = d.on("tap", "Pinned"); m = d.ask("clip")["number"]; print(f"      taken over {'during' if m != n else 'after'} the click"); assert "copied" not in r and d.ask("clip", own=m)["error"] == "not_yours", r; a.kill(); b.kill()
def test_a_long_text_is_read_whole(d): start(d=d); t = "line of text\n"; p = person(t, times=60000); t *= 60000; r = d.ask("clip"); assert r.get("text") == t, r.get("error") or len(r["text"]); p.kill()
def test_what_the_person_copied_stays_hidden_when_a_step_pastes_it(d):
    start(d=d); p = person("the PIN is 4711"); n = d.ask("clip")["number"]; d.on("type", "Title", text="Dear Ana"); d.on("tap", "Title"); t = time.time(); r = d.act("keys", keys="ctrl+v"); print(f"      a paste that was taken back took {time.time() - t:.2f} s")
    assert "(hidden: " not in json.dumps(r); assert r["screen"]["theirs"] and r["screen"].get("undone") is True and "4711" not in json.dumps(r), r; assert find(r["screen"], "Title")["text"] == "Dear Ana"; assert "4711" not in json.dumps(d.look()); d.ask("forget"); assert "theirs" not in d.look()
    r = d.act("keys", keys="ctrl+v", paste=n); assert "4711" in json.dumps(r) and "theirs" not in r["screen"], "a paste that was allowed is shown"
    p.kill()
KEY = "00112233445566778899aabbccddeeff"
def test_a_new_driver_goes_on_hiding(_):
    said = lambda d: json.dumps(d.look()); body = lambda d: [e for e in d.look()["elements"] if e.get("edit") and e["box"][3] - e["box"][1] > 60][0]["text"]
    def after(d, wait=0, quit=False): # the driver ends, and what plan6 kept goes to the next one
        marks = d.marks; assert "4711" not in json.dumps(marks) and "PIN" not in json.dumps(marks); d.close() if quit else (d.p.kill(), d.p.wait()); time.sleep(wait); d = Driver(); d.marks = marks; assert d.ask("marks", key=KEY, marks=json.loads(json.dumps(marks))).get("ok"); return d
    def first(button): d = Driver(); assert d.ask("marks", key=KEY).get("ok"); start(mode="draft", d=d); p = person("the PIN is 4711"); r = d.on("tap", button); return d, p, r
    d, p, r = first("Mix"); assert r["screen"]["theirs"] and "4711" not in json.dumps(r); d.ask("forget"); q = None
    for n in range(3):
        d = after(d, quit=n == 1); s = d.look(); assert "4711" not in json.dumps(s) and "(hidden)" in json.dumps(s) and "theirs" not in s, (n, s)
        if n == 0: q = person("something else")
    d.on("tap", "Draft"); time.sleep(0.4); assert body(d).startswith("Dear Ana"), "what else is written there is shown"; d.look(); assert all("late" in e for e in d.marks["list"]), d.marks; d.close(); p.kill(); q.kill()
    # It comes only after the driver has ended, and by then something else was copied.
    d, p, r = first("Later"); assert "theirs" not in r["screen"]; d = after(d, wait=4.5); q = person("something else"); s = d.look(); assert "4711" not in json.dumps(s) and "(hidden)" in json.dumps(s) and "theirs" not in s, s; d.close(); p.kill(); q.kill()
    # Nobody asks this driver anything while it comes, and then the next goal begins.
    d, p, r = first("Later"); time.sleep(11); d.ask("forget"); s = d.look(); assert "4711" not in json.dumps(s) and "(hidden)" in json.dumps(s) and "theirs" not in s, s; d = after(d); assert "4711" not in said(d); assert d.ask("marks", key="x")["error"] == d.ask("marks", key=KEY, marks={"list": 1})["error"] == "bad_marks"; d.close(); p.kill()
def test_a_draft_is_put_back_as_it_was(d):
    draft = "Dear Ana,\nthanks for the beans.\n"; start(mode="draft", d=d); p = person("the PIN is 4711"); had = lambda: [e for e in events() if e["do"] == "draft"][-1]
    # A button puts it in, with the cursor in the box or not; ctrl+v puts it at the cursor, or in place of what is marked.
    for how in ("Append", "Amid", "Tidy", "Elsewhere", "ctrl+v", "marked", "all", "Mix", "Hand"):
        d.ask("forget"); d.on("tap", "Draft"); time.sleep(0.3)
        for k in {"ctrl+v": ["ctrl+home", "end"], "marked": ["ctrl+home", "ctrl+shift+right"], "all": ["ctrl+a"]}.get(how, []): d.act("keys", keys=k)
        r = d.act("keys", keys="ctrl+v") if how in ("ctrl+v", "marked", "all") else d.on("tap", how); s = r["screen"]; assert s["theirs"] and "4711" not in json.dumps(r), (how, r); time.sleep(0.3); h = had()
        assert s.get("undone", False) is (how not in ("Mix", "Hand")), (how, h, s); assert h["text"] == {"Mix": draft + "the PIN is 4711 and my own words", "Hand": draft.replace("beans.", "beans!")}.get(how, draft), (how, h)
        if how in ("Append", "Amid", "ctrl+v"): assert h["bold"] == "Ana", (how, h)
    p.kill(); d.ask("forget")
def test_a_short_text_is_hidden_only_on_its_page(d):
    start(mode="draft", d=d); p = person("2026"); d.ask("forget"); d.on("tap", "Draft"); time.sleep(0.3); r = d.on("tap", "Mix"); text = lambda x: json.dumps(x, ensure_ascii=False); assert r["screen"].get("theirs") and "2026" not in text(r), "hidden on its page"; d.ask("forget"); s = d.on("tap", "Visit")["screen"]; assert s["title"] == "News" and not s.get("theirs"), (s["title"], s.get("theirs"), [e.get("text") for e in s["elements"]][-13:])
    assert find(s, "Printed in 2026") and "(hidden)" in [e.get("text") for e in s["elements"]] and text(s).count("2026") == 1, "another page says it, and the box still holds it"; p.kill(); start(d=d); d.ask("forget")
def test_marked_words_come_back_that_share_letters_with_the_paste(d):
    draft = "Dear Ana,\nthanks for the beans.\n"; start(mode="draft", d=d); had = lambda: [e for e in events() if e["do"] == "draft"][-1]["text"]
    for how, text in (("Swap", "Aunt 4711"), ("Swap", "4711 for Lea"), ("Swap", "Aunt 4711 for Lea"), ("Neat", 'Ask "the door" 1234567'), ("marked", "Dial 4711"), ("all", "Dial 4711 for the beans.\n"), ("Blend", "Aunt 4711")):
        p = person(text); d.ask("forget"); d.on("tap", "Draft"); time.sleep(0.3)
        for k in {"marked": ["ctrl+home", "ctrl+shift+right"], "all": ["ctrl+a"]}.get(how, []): d.act("keys", keys=k)
        r = d.act("keys", keys="ctrl+v") if how in ("marked", "all") else d.on("tap", how); s = r["screen"]; time.sleep(0.3); h = had(); assert s.get("theirs") and "4711" not in json.dumps(r) and "1,234" not in json.dumps(r), (how, text, r)
        assert (s.get("undone", False), s.get("lost", False)) == (how != "Blend", how == "Blend"), (how, text, h, s); assert h == (draft if how != "Blend" else "Dear Aunt 4711 and my own words,\nthanks for the beans.\n"), (how, text, h); p.kill()
    start(d=d); d.ask("forget"); p = person("Paid 4711"); d.on("type", "Title", text="Paul"); d.on("tap", "Title"); d.act("keys", keys="ctrl+a"); r = d.act("keys", keys="ctrl+v"); s = r["screen"]; assert s["theirs"] and s.get("undone") and find(s, "Title")["text"] == "Paul", s; p.kill(); d.ask("forget")
def test_shortcuts(d): start(d=d); d.on("type", "Title", text="By key"); r = d.act("keys", keys="ctrl+s"); assert "error" not in r, r; assert event("save")["title"] == "By key"; r = d.act("keys", keys="hyper+x"); assert r["error"] == "failed", r
def test_enter(d): start(d=d); d.on("tap", "Share…"); d.on("type", "Email address", text="a@example.com"); d.on("tap", "Email address"); r = d.act("key", key="enter"); assert "error" not in r, r
def test_double_click_opens(d): start(d=d); d.on("tap", "Meeting"); assert not [e for e in events() if e["do"] == "open"]; time.sleep(0.6); r = d.on("double", "Trip to Bandung"); assert event("open")["title"] == "Trip to Bandung"; assert find(r["screen"], "Title")["text"] == "Trip to Bandung"
def test_right_click_shows_a_menu(d): start(d=d); s = d.on("right", "Shopping")["screen"]; assert "Duplicate" in names(s), names(s); d.on("tap", "Duplicate", s); assert event("duplicate")["title"] == "Shopping"
def test_drag(d): s = start(d=d); r = d.act("drag", s, i=find(s, "Meeting")["i"], to=find(s, "Archive")["i"]); assert "error" not in r, r; e = event("move"); assert (e["title"], e["to"]) == ("Meeting", "Archive"), e
def test_hover_changes_nothing(d): start(d=d); n = len(events()); d.on("hover", "Delete"); assert len(events()) == n
def test_scrolls_the_list(d):
    s = start(d=d); l = max((e for e in s["elements"] if e["kind"] == "Table"), key=lambda e: e["box"][0]); r = d.act("scroll", s, i=l["i"], dir="down"); assert r["changed"] and "Shopping" not in names(r["screen"]), names(r["screen"])
    for _ in range(4): r = d.act("scroll", i=next(e["i"] for e in d.look()["elements"] if e["box"][0] == l["box"][0] and e["kind"] == "Table"), dir="down")
    assert "Old note 30" in names(r["screen"]); d.on("double", "Old note 30"); assert event("open")["title"] == "Old note 30"
def test_only_the_dialog_is_listed(d):
    start(d=d); r = d.on("tap", "Share…", shot=True); s = r["screen"]; assert s["title"] == "Share note" and {"Send", "Cancel"} <= set(names(s)) and "Shopping" not in names(s), names(s); w, h, black = pixels(r["shot"]); assert [w, h] == s["size"] and not black(w // 2, h // 2)
    d.on("type", "Email address", text="budi@example.com"); d.on("tap", "Send"); assert event("send")["to"] == "budi@example.com"; assert d.look()["title"].startswith("Notes")
def test_passwords_are_neither_read_nor_typed(d):
    start(mode="locked"); time.sleep(1); s = d.look(); p = find(s, "Password"); assert p["password"] and p["edit"], p; assert d.act("type", s, i=p["i"], text="kopi")["error"] == "password"; assert d.ask("text", i=p["i"], screen=s["number"])["error"] == "password"
    d.on("tap", "Password"); assert d.hand("text", text="kopi")["ok"]; s = d.look(); p = find(s, "Password"); assert "text" not in p and "kopi" not in json.dumps(s), p; d.on("tap", "Unlock"); event("unlocked")
def test_old_numbers_are_refused(d):
    s = start(d=d); d.on("type", "Title", text="new"); r = d.act("tap", s, i=find(s, "Save")["i"]); assert r["error"] == "old_screen" and r["screen"]["number"] > s["number"], r; assert not [e for e in events() if e["do"] == "save"]; s = d.look(); assert d.act("tap", s, i=999)["error"] == "no_element"; assert d.act("tap", s, i=0)["error"] == "no_element"
def test_switched_off_and_not_a_box(d): s = start(d=d); assert d.act("type", s, i=find(s, "Save")["i"], text="x")["error"] == "not_editable"
def test_points(d): s = start(d=d); b = find(s, "Pinned")["box"]; r = d.act("tap", s, x=(b[0] + b[2]) // 2, y=(b[1] + b[3]) // 2); assert "error" not in r, r; event("pin"); s = d.look(); assert d.act("tap", s, x=s["size"][0] + 5, y=5)["error"] == "off_screen"
def drag(d, a, b): d.hand("down", x=a[0], y=a[1], button="left"); [d.hand("move", x=a[0] + (b[0] - a[0]) * k // 8, y=a[1] + (b[1] - a[1]) * k // 8) for k in range(1, 9)]; d.hand("up", x=b[0], y=b[1]); time.sleep(0.3)
def corner(d):
    w = d.look(whole=True); s = d.look(); a, b = find(w, "Save")["box"], find(s, "Save")["box"]; return a[0] - b[0], a[1] - b[1]
def test_the_desktop_is_seen_while_something_is_done(d):
    s = start(d=d); d.send(b'{"id": 1, "cmd": "wait", "ms": 2000}\n'); d.send(b'{"cmd": "peek", "peek": 1, "fresh": true}\n'); r = d.line(); assert r.get("peek") == 1 and base64.b64decode(r["shot"])[:3] == b"\xff\xd8\xff", list(r); assert r["size"] == d_size(d), r["size"]; assert d.ask("look")["screen"]["app"] == s["app"]
def test_only_the_window_is_recorded(d):
    if sys.platform != "linux": return
    s = start(d=d); assert d.ask("tape", ms=30000).get("ok"); time.sleep(2); d.act("tap", s, i=find(s, "Pinned")["i"]); r = d.ask("tape", stop=True); assert 2000 < r["ms"] < 12000 and r["covered"] is False, r; assert os.path.exists(r["file"]), r
    i = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_name,width,height,duration", "-of", "csv=p=0", r["file"]], capture_output=True, text=True).stdout.split(); v = i[0].split(","); assert v[0] == "h264" and [int(v[1]), int(v[2])] == [x & ~1 for x in s["size"]] and float(v[3]) > 1.5, i; assert "music" in r["no_sound"] and len(i) == 1, (r, i); os.remove(r["file"])
    assert d.ask("tape", ms=30000, sound=True).get("ok"); time.sleep(1.5); r = d.ask("tape", stop=True); i = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "stream=codec_name", "-of", "csv=p=0", r["file"]], capture_output=True, text=True).stdout.split(); assert ("no_sound" in r) == (len(i) == 1) and "music" not in r.get("no_sound", ""), (r, i); os.remove(r["file"])
    d.ask("tape", ms=30000); d.ask("tape", drop=True); assert not os.path.exists(r["file"]); assert d.ask("tape", stop=True)["error"] == "no_recording"
def test_notifications_are_noted_only_while_someone_asks(d):
    if sys.platform != "linux": return
    def tell(app, title): subprocess.run(["gdbus", "call", "--session", "--dest", "org.freedesktop.Notifications", "--object-path", "/org/freedesktop/Notifications", "--method", "org.freedesktop.Notifications.Notify", app, "0", "", title, "text", "[]", "{}", "5000"], capture_output=True); time.sleep(0.4)
    py = next(p for p in sorted(glob.glob("/usr/bin/python3*[0-9]")) if not subprocess.run([p, "-c", "import gi"], capture_output=True).returncode); taker = subprocess.Popen([py, "-c", """from gi.repository import Gio, GLib # someone has to take them
a = "".join(f'<arg type="{t}" direction="in"/>' for t in ("s", "u", "s", "s", "s", "as", "a{sv}", "i")); x = Gio.DBusNodeInfo.new_for_xml(f'<node><interface name="org.freedesktop.Notifications"><method name="Notify">{a}<arg type="u" direction="out"/></method></interface></node>').interfaces[0]
Gio.bus_own_name(Gio.BusType.SESSION, "org.freedesktop.Notifications", 0, lambda c, n: c.register_object("/org/freedesktop/Notifications", x, lambda *a: a[-1].return_value(GLib.Variant("(u)", (1,))), None, None), None, None); GLib.MainLoop().run()"""]); time.sleep(1)
    threads = lambda: len(os.listdir(f"/proc/{d.p.pid}/task")); ask = lambda **k: d.ask("notices", apps=["notes"], **k); d.ask("apps"); before = threads()
    tell("notes", "too early"); r = ask(); assert r["notices"] == [] and r["others"] == 0, r; assert threads() > before
    tell("notes", "Rina wrote"); tell("bank", "code 1234"); r = ask(); assert [n["title"] for n in r["notices"]] == ["Rina wrote"] and r["others"] == 1 and "1234" not in json.dumps(r), r
    r = d.ask("notices", apps=["notes", "bank"]); assert [n["title"] for n in r["notices"]] == ["Rina wrote"], "what was not allowed was never kept"
    assert ask(stop=True).get("ok"); time.sleep(0.5); assert threads() <= before, (threads(), before); tell("notes", "in between"); r = ask(); taker.kill(); assert r["notices"] == [] and r["others"] == 0, r
def d_size(d): assert d.line()["id"] == 1; return d.look(whole=True)["size"]
def test_a_moved_window_is_followed(d):
    s = start(d=d); x, y = corner(d); drag(d, (x + 200, y + 8), (x + 260, y + 68)); assert corner(d) == (x + 60, y + 60), (corner(d), x, y); assert d.look()["number"] == s["number"], "what it shows is the same"; r = d.act("tap", s, i=find(s, "Pinned")["i"], exact=True); assert "error" not in r, r; event("pin")
def test_other_windows_stay_unseen(d):
    start(d=d); s = start("bank", d=d); r = d.ask("look", shot=True); s = r["screen"]; assert s["app"] == "bank" and "Shopping" not in names(s) and s["size"][0] < 500, s; w, h, _ = pixels(r["shot"]); assert [w, h] == s["size"]
    r = d.act("open", s, app="notes", shot=True); s = r["screen"]; assert s["app"] == "notes" and "Balance 123456" not in names(s), s; stop("bank")
def test_something_in_front_of_the_target(d):
    start(d=d); start("bank", d=d); w = d.look(whole=True); b = find(w, "Balance 123456")["box"]
    # the notes are in front for the keyboard, but the bank stays on top of them: a window that is always on top
    s = d.look(); out = subprocess.run(["wmctrl", "-r", "Bank", "-b", "add,above"]); assert out.returncode == 0; subprocess.run(["wmctrl", "-a", "Notes"]); time.sleep(0.5); r = d.ask("look", shot=True); s = r["screen"]; assert s["app"] == "notes", s["app"]
    ox, oy = corner(d); at = ((b[0] + b[2]) // 2 - ox, (b[1] + b[3]) // 2 - oy); assert 0 < at[0] < s["size"][0] and 0 < at[1] < s["size"][1], at; _, _, black = pixels(r["shot"]); assert black(*at), "the bank must not be in the picture"; assert d.act("tap", s, x=at[0], y=at[1])["error"] == "covered"; assert not [e for e in events("bank") if e["do"] == "paid"]; stop("bank")
def test_exact_means_exact(d): s = start(d=d); d.on("tap", "Pinned"); n = d.look()["number"]; d.on("type", "Title", text="x"); r = d.ask("act", kind="tap", i=find(s, "Save")["i"], screen=n, exact=True); assert r["error"] == "old_screen", r
def test_opens_apps(d):
    if "notes" in running: stop("notes")
    n = len([e for e in events() if e["do"] == "start"])
    r = d.act("open", app="notes"); assert "error" not in r and r["screen"]["app"] == "notes" and "Save" in names(r["screen"]), r; r = d.act("open", app="Notes"); assert r["screen"]["app"] == "notes"; assert len([e for e in events() if e["do"] == "start"]) == n + 1, "the second time its window is used"
    assert d.act("open", app="nothing")["error"] == "no_app"; subprocess.run(["pkill", "-f", f"notes.py {D}/notes"])
def test_links(d):
    start(d=d)
    for bad in ("file:///etc/passwd", "https://a b", "javascript:1", "--help"): assert d.act("link", app="web", url=bad)["error"] == "bad_request", bad
    s = d.look(); d.send((json.dumps({"id": 7, "cmd": "act", "kind": "link", "app": "web", "url": "https://example.com/a?b=$(id)", "screen": s["number"]}) + "\n").encode()); r = d.line(80); assert r["error"] == "not_opened", r; assert open(f"{D}/url").read() == "https://example.com/a?b=$(id)\n"
def test_a_person_comes_first(d):
    s = start(d=d); a = Driver(3); s = a.look(); w = find(d.look(whole=True), "Ready")["box"]; d.hand("move", x=w[0], y=w[1]); r = a.act("tap", s, i=find(s, "Pinned")["i"]); assert r["error"] == "person", r; assert not [e for e in events() if e["do"] == "pin"]
    time.sleep(3.2); r = a.act("tap", s, i=find(s, "Pinned")["i"]); assert "error" not in r, r; r = a.act("tap", i=find(a.look(), "Pinned")["i"]); assert "error" not in r, "its own clicks do not stop it"; d.hand("wheel", x=w[0], y=w[1], dx=0, dy=100); assert a.act("keys", keys="escape")["error"] == "person"; a.close()
def test_hands(d):
    start(d=d); r = d.ask("look", whole=True, shot=True); s = r["screen"]; assert s["size"] == [1280, 800] == list(pixels(r["shot"])[:2]); b = find(s, "Title")["box"]; at = dict(x=b[0] + 20, y=b[1] + 10); d.hand("down", **at, button="left"); d.hand("up", **at); d.hand("text", text="Halo dunia"); d.hand("keys", keys="shift+home"); d.hand("keys", keys="ctrl+x"); d.hand("text", text="Hi"); soon(lambda: find(d.look(), "Title").get("text") == "Hi", d)
    l = next(e for e in s["elements"] if e.get("text") == "Old note 3")["box"]; d.hand("wheel", x=l[0] + 5, y=l[1] + 5, dx=0, dy=600); soon(lambda: "Shopping" not in names(d.look()), d); d.hand("down", x=l[0] + 5, y=l[1] + 5, button="right"); d.hand("up", x=l[0] + 5, y=l[1] + 5); soon(lambda: "Duplicate" in names(d.look()), d); d.hand("key", key="escape"); assert d.hand("move", x=5000, y=1)["error"] == "off_screen"; assert d.hand("keys", keys="hyper+q")["error"] == "bad_request"
def test_a_held_button_is_let_go_at_the_end(d):
    start(d=d); a = Driver(); b = find(a.look(whole=True), "Pinned")["box"]; a.hand("down", x=b[0] + 9, y=b[1] + 9, button="left"); assert not [e for e in events() if e["do"] == "pin"]; a.close(); event("pin")
def test_an_app_that_hangs(d):
    s = start(d=d); os.kill(running["notes"].pid, 19); t = time.time(); r = d.ask("look"); os.kill(running["notes"].pid, 18); assert "error" not in r and r["screen"]["unread"] and time.time() - t < 20, (r, time.time() - t); time.sleep(0.5); assert "Save" in names(d.look())
def test_the_app_that_started_us_is_not_read(d):
    # A window with a talk in it, which starts the driver over a shell, as Unstuck or a terminal does.
    global BIN; old = BIN; py = next(p for p in sorted(glob.glob("/usr/bin/python3*[0-9]")) if not subprocess.run([p, "-c", "import gi"], capture_output=True).returncode); host = f"{D}/host"
    open(host, "w").write(f"""#!{py}
import gi, subprocess, sys, threading; gi.require_version("Gtk", "3.0"); from gi.repository import Gtk, GLib
w = Gtk.Window(title="Secret talk"); w.add(Gtk.Button(label="Approve the payment")); w.set_default_size(500, 300); w.show_all()
p = subprocess.Popen(["/bin/sh", "-c", '"$@"; exit', "sh", {old!r}, *sys.argv[1:]]); threading.Thread(target=lambda: (p.wait(), GLib.idle_add(Gtk.main_quit)), daemon=True).start(); Gtk.main()
"""); os.chmod(host, 0o755); start(d=d); BIN = host
    try: e = Driver()
    finally: BIN = old
    try:
        end = time.time() + 15
        while d.look()["title"] != "Secret talk": assert time.time() < end, d.look(); time.sleep(0.1)
        assert "Approve the payment" in names(d.look()), "another driver does see it"; r = e.ask("look", shot=True); s = r["screen"]; assert s["app"] == "" and not s["elements"] and "Secret" not in json.dumps(s), s; assert r["shot"] != d.ask("look", shot=True)["shot"]
        assert e.act("keys", s, keys="ctrl+s")["error"] == "old_screen"; assert e.act("open", s, app="notes")["screen"]["app"] == "notes" and "Save" in names(e.look())
    finally: e.close()
def test_a_browser_that_opened_the_app_that_started_us_can_be_used(d):
    # A link in the browser starts the app, which starts the driver over a shell. The app is also hidden when the driver first looks.
    global BIN; old = BIN; py = next(p for p in sorted(glob.glob("/usr/bin/python3*[0-9]")) if not subprocess.run([p, "-c", "import gi"], capture_output=True).returncode)
    def host(name, button, then): p = f"{D}/{name}"; open(p, "w").write(f"""#!{py}
import gi, os, signal, subprocess, sys, threading; gi.require_version("Gtk", "3.0"); from gi.repository import Gtk, GLib
GLib.set_prgname("{name}"); w = Gtk.Window(title="{name} window"); w.add(Gtk.Button(label="{button}")); w.set_default_size(500, 300); w.show_all(); open("{p}.pid", "w").write(str(os.getpid()))
GLib.unix_signal_add(0, signal.SIGUSR1, lambda: w.hide() or True); GLib.unix_signal_add(0, signal.SIGUSR2, lambda: w.show_all() or w.present() or True)
p = subprocess.Popen(["/bin/sh", "-c", '"$@"; exit', "sh", {then!r}, *sys.argv[1:]]); threading.Thread(target=lambda: (p.wait(), GLib.idle_add(Gtk.main_quit)), daemon=True).start(); Gtk.main()
"""); os.chmod(p, 0o755); return p
    def sign(name, s): os.kill(int(open(f"{D}/{name}.pid").read()), s)
    def front(title): end = time.time() + 15; [time.sleep(0.1) for _ in iter(lambda: d.look()["title"] != title and time.time() < end, False)]; assert d.look()["title"] == title, d.look()
    BIN = host("surfer", "Read the news", host("starter", "Approve the payment", old))
    try: e = Driver()
    finally: BIN = old
    try:
        import signal; front("starter window"); sign("starter", signal.SIGUSR1); sign("surfer", signal.SIGUSR2); front("surfer window"); assert "Read the news" in names(e.look()), e.look()
        sign("starter", signal.SIGUSR2); front("starter window"); assert "Approve the payment" in names(d.look()); s = e.look(); assert s["app"] == "" and not s["elements"], s
        sign("surfer", signal.SIGUSR2); front("surfer window"); assert e.on("tap", "Read the news")["screen"]["title"] == "surfer window"
    finally: e.close()
def test_a_window_that_closes(d): start(d=d); stop("notes"); s = d.look(); assert s["app"] == "" and not s["elements"], s; r = d.ask("look", shot=True); assert pixels(r["shot"])[2](5, 5)

d = Driver(); assert d.hello["ready"], d.hello; bad = 0; t0 = time.time()
for n, f in [t for t in globals().items() if t[0].startswith("test_") and (not sys.argv[1:] or sys.argv[1] in t[0])][int(os.environ["PLAN6_PART"])::3]:
    t = time.time()
    try: f(d); print(f"ok    {n[5:]} ({time.time() - t:.1f} s)", flush=True)
    except Exception as e:
        bad += 1; print(f"FAIL  {n[5:]}: {type(e).__name__} {str(e)[:600]}", flush=True); print("      line", [f.lineno for f in traceback.extract_tb(e.__traceback__)])
        try: d.ask("look")
        except Exception: d.p.kill(); d = Driver()
d.close(); [p.kill() for p in running.values()]; print("PASS" if not bad else f"{bad} FAILED", f"({time.time() - t0:.0f} s)"); sys.exit(bool(bad))
