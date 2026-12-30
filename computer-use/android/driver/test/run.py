#!/usr/bin/env python3
"""Tests the driver on a running phone.   driver/test/run.py <container> [adb-serial]   (root: it enters the phone's network)
With a serial the driver is started over ADB; otherwise through the runtime's control socket.
WIRE=<settings file> tests the connection named there instead, e.g. Appium (cargo build --release --example wire)."""
import base64, json, os, re, select, socket, struct, subprocess, sys, tempfile, time, traceback
HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(os.path.dirname(os.path.dirname(HERE))); JAR = os.path.join(ROOT, "android/driver/bin/driver.jar")
NAME, SERIAL = sys.argv[1], (sys.argv[2:] or [None])[0]
WIRE = os.environ.get("WIRE")
ON = "/data/local/tmp/plan6-test.jar"; CMD = f"CLASSPATH={ON} exec app_process / plan6.Driver"; APP = "org.chromium.webview_shell"; WEB = "http://127.0.0.1:8099"

class Phone:
    def __init__(self, shell=os.environ.get("AS") == "shell"): # as on a real phone: without the rights of root
        cmd = f"su 2000 sh -c '{CMD}'" if shell else CMD
        if WIRE: self.p = subprocess.Popen([f"{ROOT}/target/release/examples/wire", WIRE], stdin=subprocess.PIPE, stdout=subprocess.PIPE); self.fd = self.p.stdout.fileno(); self.send = lambda b: (self.p.stdin.write(b), self.p.stdin.flush())
        elif SERIAL:
            subprocess.run(["adb", "-s", SERIAL, "push", JAR, ON], check=True, stdout=subprocess.DEVNULL)
            self.p = subprocess.Popen(["adb", "-s", SERIAL, "shell", "-T", CMD], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL); self.fd = self.p.stdout.fileno(); self.send = lambda b: (self.p.stdin.write(b), self.p.stdin.flush())
        else:
            subprocess.run(["docker", "exec", "-i", NAME, "/system/bin/sh", "-c", f"cat > {ON}"], stdin=open(JAR, "rb"), check=True)
            self.s = socket.socket(socket.AF_UNIX); old = os.getcwd(); os.chdir(f"{ROOT}/android/runtime/run/{NAME}"); self.s.connect("ctl.sock"); os.chdir(old); self.fd = self.s.fileno(); self.send = self.s.sendall; self.send(f"@{cmd}\n".encode())
        self.buf = b""; self.hello = self.line(20)
    def line(self, sec=20):
        end = time.time() + sec
        while b"\n" not in self.buf:
            if not select.select([self.fd], [], [], max(0, end - time.time()))[0]: raise TimeoutError("no reply")
            d = os.read(self.fd, 1 << 16)
            if not d: raise EOFError("driver ended: " + self.buf.decode())
            self.buf += d
        l, self.buf = self.buf.split(b"\n", 1); l = json.loads(l)
        if "marks" not in l: return l
        self.keep(l); return self.line(max(0, end - time.time()))
    def keep(self, l):
        """As plan6 does: what has to stay hidden is kept for the next driver."""
        self.marks = l["marks"]
        if l.get("wait"): self.send(b'{"kept":true}\n')
    marks = {"list": []}
    def ask(self, cmd, **k): self.send((json.dumps({"id": 7, "cmd": cmd, **k}) + "\n").encode()); r = self.line(); assert r["id"] == 7, r; return r
    def look(self, **k): return self.ask("look", **k)["screen"]
    def page(self, path, left=2):
        url = WEB + path + "?" + str(time.time()); r = self.ask("act", kind="link", app=APP, url=url, screen=self.look()["number"]); assert "error" not in r, r
        end = time.time() + 8
        while time.time() < end:
            s = self.look()
            if any(e.get("text", "").startswith(("New post", "Sign in", "Long list", "Jump", "Clock", "Dead", "Fingers", "Picky", "Tone", "Test blog")) for e in s["elements"]) and all(e["text"] == url for e in s["elements"] if e.get("ref") == "url_field"):
                return self.ask("wait", ms=1500)["screen"] # not the page before, and not while it still slides in
            time.sleep(0.1)
        e = s["elements"]; empty = e and (e[-1]["kind"] == "WebView" and not e[-1].get("text") or e[-1].get("label") == "About WebView" and any(x["text"] == url for x in e if x.get("ref") == "url_field")) # an empty page can be missing in the list
        if left and empty: # it shows, but the browser says nothing about it (docs/findings.md)
            print(f"      {path}: the browser says nothing about this page, so it is opened again", flush=True); return self.page(path, left - 1)
        raise AssertionError(f"{path} did not load: {s}")
    def close(self): (self.p.stdin.close(), self.p.wait(20)) if WIRE else self.p.kill() if SERIAL else self.s.close()

def find(s, **k):
    for e in s["elements"]:
        if all(e.get(a) == b for a, b in k.items()): return e
    raise AssertionError(f"no {k} in {[(e['kind'], e.get('text'), e.get('hint')) for e in s['elements']]}")
def has(s, text): return any(e.get("text") == text for e in s["elements"])

def test_hello(p): assert p.hello["ready"] and p.hello["protocol"] == 1 and p.hello["hides"] == 6, p.hello
def test_bad_requests_do_not_kill_it(p):
    p.send(b"not json\n"); assert p.line()["error"] == "failed"
    assert p.ask("nope")["error"] == "bad_request"; assert p.look()["number"] > 0
def test_reads_names_and_boxes(p):
    s = p.page("/new"); assert s["app"] == APP, s["app"]; t = find(s, hint="Title"); assert t["edit"] and "text" not in t, t; find(s, hint="Body"); b = find(s, text="Publish"); assert b["tap"]; l, t, r, m = b["box"]; assert 0 <= l < r <= s["size"][0] and 0 <= t < m <= s["size"][1]
def test_first_look_after_connecting_is_not_empty(p):
    p.page("/new")
    for _ in range(3): p.close(); p.__init__(); s = p.look(); find(s, text="Publish"); assert s["app"] == APP, s["app"]
def test_same_screen_same_number(p): p.page("/new"); p.ask("wait"); assert p.look()["number"] == p.look()["number"]
def test_types_exactly_right_after_load(p):
    body = "Paragraf “lengkap” é ☕ 日本 $x & 100%.\n" * 130
    for title in ("Kopi ☕ é 日本 🚀", "", "second"):
        s = p.page("/new")
        for hint, text in (("Title", title), ("Body", body)):
            r = p.ask("act", kind="type", i=find(s, hint=hint)["i"], text=text, screen=s["number"]); assert r.get("typed") is True, r; s = r["screen"]
        b = next(e for e in s["elements"] if e.get("hint") == "Body" or e.get("text", "").startswith("Paragraf")); assert b["length"] == len(body.encode("utf-16-le")) // 2, b.get("length")
        assert p.ask("text", i=b["i"], screen=s["number"])["text"] == body
def test_replaces_old_text(p):
    s = p.page("/new")
    for text in ("old draft", "new"): r = p.ask("act", kind="type", i=find(s, kind="EditText", **({"hint": "Title"} if text == "old draft" else {"text": "old draft"}))["i"], text=text, screen=s["number"]); assert r["typed"], r; s = r["screen"]
    assert has(s, "new")
def test_says_when_text_was_not_kept(p): s = p.page("/picky"); r = p.ask("act", kind="type", i=find(s, hint="Digits")["i"], text="12ab", screen=s["number"]); assert r["typed"] is False, r
def test_posts_once(p):
    if os.path.exists(POSTS): os.remove(POSTS)
    s = p.page("/new")
    for hint, text in (("Title", "Kopi pagi"), ("Body", "Halo")): s = p.ask("act", kind="type", i=find(s, hint=hint)["i"], text=text, screen=s["number"])["screen"]
    s = p.ask("act", kind="hide_keyboard", screen=s["number"])["screen"]; assert not s["keyboard"], s
    r = p.ask("act", kind="tap", i=find(s, text="Publish")["i"], screen=s["number"], exact=True); assert r.get("changed"), r
    time.sleep(1); assert json.load(open(POSTS)) == [["Kopi pagi", "Halo"]]
def test_with_keyboard_open_a_tap_lands_or_is_refused(p):
    if os.path.exists(POSTS): os.remove(POSTS)
    s = p.page("/new"); s = p.ask("act", kind="tap", i=find(s, hint="Body")["i"], screen=s["number"])["screen"]; end = time.time() + 5
    while not s["keyboard"] and time.time() < end: time.sleep(0.2); s = p.look()
    assert s["keyboard"], "keyboard did not open"; time.sleep(0.5); s = p.look(); r = p.ask("act", kind="tap", i=find(s, text="Publish")["i"], screen=s["number"]); time.sleep(1)
    assert r.get("error") in ("covered", "off_screen") or os.path.exists(POSTS), r
def test_refuses_old_number(p):
    s = p.page("/new"); p.page("/dead"); r = p.ask("act", kind="tap", i=1, screen=s["number"]); assert r["error"] == "old_screen" and r["screen"]["number"] != s["number"], r
def test_refuses_when_target_moved(p):
    s = p.page("/jump"); t = find(s, text="Target"); time.sleep(4.5); r = p.ask("act", kind="tap", i=t["i"], screen=s["number"]); assert r.get("error") == "old_screen", r; assert not has(r["screen"], "Tapped")
def test_moving_page_normal_tap_works_approved_tap_does_not(p):
    s = p.page("/tick"); time.sleep(0.5); r = p.ask("act", kind="tap", i=find(s, text="Stay")["i"], screen=s["number"], exact=True); assert r.get("error") == "old_screen", r
    s = r["screen"]; r = p.ask("act", kind="tap", i=find(s, text="Stay")["i"], screen=s["number"], ms=1000); assert "error" not in r and has(r["screen"], "Tapped") and (WIRE or r["settled"] is False), r
def test_says_when_nothing_changed(p):
    s = p.page("/dead"); p.ask("wait"); s = p.look(); r = p.ask("act", kind="tap", i=find(s, text="Nothing")["i"], screen=s["number"])
    if r["changed"]: s = r["screen"]; r = p.ask("act", kind="tap", i=find(s, text="Nothing")["i"], screen=s["number"])  # the first tap may only move the focus
    assert r["changed"] is False, r
def test_a_link_opens_although_android_clears_a_full_app_away(p): # each page lies on the one before, and at a weight of 300 (a page counts 1, its window 1) Android removes them all instead of opening the next
    if WIRE: return
    sh = lambda c: subprocess.run([f"{ROOT}/android/runtime/ash", NAME, c], capture_output=True, text=True).stdout; pages = lambda: int(sh(f"dumpsys activity activities | grep -c 'Hist .*{APP}'"))
    one = f"am start -a android.intent.action.VIEW -d {WEB}/dead?$k.$n -p {APP} >/dev/null 2>&1"; sh(f"am force-stop {APP}; for k in 1 2 3 4; do (n=0; while [ $n -lt 70 ]; do {one}; n=$((n+1)); done) & done; wait"); time.sleep(2); n = pages(); assert 270 <= n <= 281, n
    for _ in range(12): p.page("/dead")
    if p.hello["android"] < 34: print(f"      this Android clears nothing away: {pages()} pages"); return
    assert pages() < 12, "Android did not clear it away, so this tested nothing"
def test_scrolling_skips_nothing_and_does_not_wait_for_every_move(p):
    s = p.page("/long"); rows = lambda s: [int(e["text"][4:]) for e in s["elements"] if e.get("text", "").startswith("Row ")]; took = []
    for _ in range(4):
        old = rows(s); t = time.time(); r = p.ask("act", kind="scroll", dir="down", screen=s["number"]); took.append(time.time() - t); s = r["screen"]; new = rows(s); assert r["changed"] and old[0] < new[0] <= old[-1] < new[-1], (old, new)
    assert sorted(took)[1] < (4 if WIRE else 2), took # Appium reads the screen more slowly
def test_scrolls(p): s = p.page("/long"); r = p.ask("act", kind="scroll", dir="down", screen=s["number"]); assert not has(r["screen"], "Row 0"), [e.get("text") for e in r["screen"]["elements"]][:5]; r = p.ask("act", kind="scroll", dir="up", screen=r["screen"]["number"]); assert has(r["screen"], "Row 0")
def test_passwords_hidden_and_refused(p):
    p.page("/login"); p.ask("wait"); s = p.look(); e = next(e for e in s["elements"] if e.get("password")); assert "hunter2" not in json.dumps(s) and "•" not in json.dumps(s), s
    assert p.ask("act", kind="type", i=e["i"], text="x", screen=s["number"])["error"] == "password"; r = p.ask("text", i=e["i"], screen=s["number"]); assert r["error"] == "password" and "hunter2" not in json.dumps(r), r
def hand(p, kind, **k): r = p.ask("hand", kind=kind, **k); assert r.get("ok"), r
def press(p, e): l, t, r, b = e["box"]; at = dict(x=(l + r) // 2, y=(t + b) // 2); hand(p, "down", **at); hand(p, "up", **at); time.sleep(0.6)
def test_hands_tap_type_and_press_keys(p):
    if WIRE: return
    s = p.page("/new"); press(p, find(s, hint="Title")); assert p.look()["keyboard"]
    hand(p, "text", text="Kopi 1"); hand(p, "text", text=" ☕é"); hand(p, "text", text="x"); hand(p, "key", key="backspace"); time.sleep(0.4); assert has(p.look(), "Kopi 1 ☕é"), p.look()
def test_a_letter_right_after_a_sign_lands_behind_it(p):
    """Putting the cursor behind an emoji can take a browser a moment. The next letter must not get there first."""
    if WIRE: return
    for n in range(6):
        s = p.page("/busy"); press(p, find(s, hint="Title")); hand(p, "text", text="Kopi"); [hand(p, "key", key="left") for _ in range(2)]
        hand(p, "text", text="☕é"); hand(p, "text", text="xy"); hand(p, "key", key="backspace"); time.sleep(1.2); v = find(p.look(), hint="Title")["text"]; assert v == "Ko☕éxpi", (n, v)
    # A box that changes what it is given never holds what was typed, and is not waited for long.
    s = p.page("/loud"); press(p, find(s, hint="Title")); t = time.time(); hand(p, "text", text="kopi ☕"); assert time.time() - t < 4, time.time() - t; time.sleep(0.5); assert find(p.look(), hint="Title")["text"] == "KOPI ☕"
def test_hands_type_fast_and_in_order(p):
    s = p.page("/copy"); boxes = {h: find(s, hint=h)["box"] for h in ("Own", "Link")}
    def tap(h): l, t, r, b = boxes[h]; at = dict(x=r - 30, y=(t + b) // 2); hand(p, "down", **at); hand(p, "up", **at) # nothing waits after it
    def key(*l): [hand(p, "key", key=k) for k in l]
    tap("Own"); time.sleep(1); key("ctrl_a", "backspace"); t = time.time()
    for c in "The quick brown fox jumps over 13 dogs!?": hand(p, "text", text=c)
    assert time.time() - t < 2, time.time() - t # with ours 0.1 s, it was 5.5
    key("backspace", "backspace", *["left"] * 4); hand(p, "text", text="lazy "); tap("Link"); key("ctrl_a"); hand(p, "text", text="one"); tap("Own"); key("line_end"); hand(p, "text", text="."); tap("Link"); key("line_end", "enter"); hand(p, "text", text=" two☕"); hand(p, "text", text="!"); time.sleep(0.5)
    s = p.look(); e = [find(s, hint=h).get("text") for h in boxes]; assert e == ["The quick brown fox jumps over 13 lazy dogs.", "one two☕!"], e
    s = p.page("/keys"); boxes["Own"] = find(s, hint="Own")["box"]; tap("Own"); time.sleep(1); hand(p, "text", text="Ab!"); key("left", "ctrl_a", "backspace"); hand(p, "text", text="Z"); time.sleep(0.5); t = [e.get("text", "") for e in p.look()["elements"]]; assert re.search("Held: none of [5-9]", " ".join(t)), t
def test_hands_type_a_long_text_whole(p): # needs android/practice/bin/practice.apk on the phone
    if WIRE: return
    import random; r = random.Random(7); words = lambda n: "".join(r.choice("abcdefghijklmnopqrstuvwxyzABC0123456789,.?") for _ in range(n)); box = lambda: next(e for e in p.look()["elements"] if e.get("focused") and e.get("edit"))
    # At once, one by one without waiting, and in parts as plan6 sends them. An app of Android takes one letter per picture of the screen, a page is faster.
    for n, page in ((300, False), (2000, True), *([(2000, False)] if os.environ.get("LONG") else [])):
        if page: press(p, find(p.page("/new"), hint="Body"))
        else:
            photogram(p, "event"); end = time.time() + 8
            while not any(e.get("hint") == "Address" for e in p.look()["elements"]) and time.time() < end: time.sleep(0.2)
            press(p, find(p.look(), hint="Address"))
        w = words(n); t = time.time(); p.send((json.dumps({"id": 7, "cmd": "hand", "kind": "text", "text": w}) + "\n").encode()); a = p.line(200); assert a.get("ok"), a.get("why"); print(f"      {n} letters into {'a page' if page else 'an app'} took {time.time() - t:.1f} s"); time.sleep(0.7)
        s = p.look(); got = p.ask("text", i=next(e for e in s["elements"] if e.get("focused") and e.get("edit"))["i"], screen=s["number"])["text"]; assert got == w, (n, page, len(got))
def test_hands_type_a_password_that_stays_hidden(p):
    if WIRE: return
    s = p.page("/login"); press(p, next(e for e in s["elements"] if e.get("password"))); hand(p, "text", text="s3cret-Pw"); time.sleep(0.4); s = p.ask("wait")["screen"]; assert "s3cret" not in json.dumps(s), s
    r = p.ask("hand", kind="text", text="☕"); assert r["error"] == "password" and "☕" not in r["why"], r
def test_a_finger_left_on_the_screen_does_not_block_it(p):
    if WIRE or SERIAL: return
    p.page("/new"); subprocess.run([f"{ROOT}/android/runtime/ash", NAME, "input motionevent DOWN 5 600"], check=True, stdout=subprocess.DEVNULL)
    s = p.look(); r = p.ask("act", kind="tap", i=find(s, hint="Title")["i"], screen=s["number"]); assert r.get("changed") and r["screen"]["keyboard"], r
def test_no_shell_in_arguments(p):
    n = p.look()["number"]
    for k in ({"kind": "open", "app": "a;id"}, {"kind": "link", "app": APP, "url": "file:///data"}, {"kind": "link", "app": APP, "url": "intent://x"}): assert p.ask("act", screen=n, **k)["error"] == "bad_request", k
    assert p.ask("act", kind="open", app="no.such.app", screen=n)["error"] == "no_app"
def test_links_arrive_whole_and_run_nothing(p):
    mark = "/data/local/tmp/plan6-pwned"; bad = f"{WEB}/new?a=1&b='2';touch${{IFS}}{mark};c=$(touch${{IFS}}{mark})"; r = p.ask("act", kind="link", app=APP, url=bad, screen=p.look()["number"]); assert "error" not in r, r
    u = find(r["screen"], ref="url_field")["text"]; assert "&b=" in u and "c=$(touch" in u, u; assert subprocess.run(["docker", "exec", NAME, "/system/bin/sh", "-c", f"ls {mark}"], capture_output=True).returncode != 0, "it ran"
    r = p.ask("act", kind="share", app=APP, text=f"it's; touch {mark} $(touch {mark})", screen=r["screen"]["number"]); assert subprocess.run(["docker", "exec", NAME, "/system/bin/sh", "-c", f"ls {mark}"], capture_output=True).returncode != 0, "it ran"
def test_every_gesture_arrives_as_what_it_is(p):
    s = p.page("/fingers"); i = lambda t: next(e["i"] for e in s["elements"] if t in (e.get("text"), e.get("label")))
    for want, q in (("Double Heart", dict(kind="double", i="Heart")), ("Swiped Mail from Ana left", dict(kind="swipe", i="Mail from Ana", dir="left")), ("Swiped Mail from Ana right", dict(kind="swipe", i="Mail from Ana", dir="right")), ("Swiped Mail from Ana down", dict(kind="swipe", i="Mail from Ana", dir="down")), ("Swiped Archive up", dict(kind="swipe", i="Archive", dir="up")),
                    ("Dragged Mail from Ana to Archive", dict(kind="drag", i="Mail from Ana", to="Archive")), ("Larger", dict(kind="zoom")), ("Smaller", dict(kind="zoom", out=True)), ("Turned right", dict(kind="rotate", dir="right")), ("Turned left", dict(kind="rotate", dir="left"))):
        q = {k: i(v) if k in ("i", "to") else v for k, v in q.items()}; r = p.ask("act", screen=s["number"], **q); assert "error" not in r, (want, r); s = r["screen"]; assert has(s, want), (want, [e.get("text") for e in s["elements"]][-1:])
    assert p.ask("act", kind="swipe", i=i("Archive"), dir="in", screen=s["number"])["error"] == "bad_request"; assert p.ask("act", kind="rotate", dir="up", screen=p.look()["number"])["error"] == "bad_request"
def photogram(p, mode, *more):
    f = "/data/data/plan6.practice/files"; sh = lambda c: subprocess.run(["docker", "exec", NAME, "/system/bin/sh", "-c", c], capture_output=True, text=True).stdout
    u = sh("stat -c %u /data/data/plan6.practice").strip(); sh(f"mkdir -p {f}; rm -f {f}/events; echo '{{\"name\":\"{mode}\",\"seed\":3}}' > {f}/scenario; chown -R {u}:{u} {f}"); ash = lambda c: subprocess.run([f"{ROOT}/android/runtime/ash", NAME, c], capture_output=True, text=True).stdout
    ash("am force-stop plan6.practice; pm grant plan6.practice android.permission.POST_NOTIFICATIONS"); r = {"error": "old_screen"}; end = time.time() + 8
    while r.get("error") == "old_screen" and time.time() < end: r = p.ask("act", kind="open", app="plan6.practice", screen=p.look()["number"]) # the app that was stopped may still be leaving the screen
    assert "error" not in r, r; time.sleep(1); return p.ask("wait")["screen"], lambda: sh(f"cat {f}/events")
def test_pull_to_refresh_goes_to_the_top_and_loads_once(p): # needs android/practice/bin/practice.apk on the phone
    s, events = photogram(p, "fresh"); old = lambda s: any("Midnight" in e.get("text", "") for e in s["elements"]); assert not old(s)
    for _ in range(3): s = p.ask("act", kind="scroll", dir="down", screen=s["number"])["screen"]
    r = p.ask("act", kind="refresh", screen=s["number"]); assert r["changed"], r; time.sleep(1.5); assert old(p.look()), [e.get("text") for e in p.look()["elements"]]; assert events().count("refreshed") == 1, events()
def notices(p, n): # a busy phone posts them late
    end = time.time() + 10
    while len((r := p.ask("notices", apps=["plan6.practice"])).get("notices", [])) != n and time.time() < end: time.sleep(0.3)
    assert len(r.get("notices", [])) == n, (r, (t := p.look())["app"], [e.get("text") for e in t["elements"]][:8], subprocess.run([f"{ROOT}/android/runtime/ash", NAME, "cat /data/data/plan6.practice/files/events; cmd notification list"], capture_output=True, text=True).stdout[-600:]); return r
def test_notifications_only_of_allowed_apps(p):
    if WIRE: return
    s, events = photogram(p, "notice"); p.ask("act", kind="key", key="home", screen=p.look()["number"]); r = notices(p, 1); n = r["notices"][0]; assert (n["app"], n["title"], n["text"]) == ("plan6.practice", "rudi posted a photo", "See you soon"), n
    o = p.ask("notices", apps=["com.android.settings"]); assert o["notices"] == [] and o["others"] == r["others"] + 1, o; assert p.ask("notices", apps=["com.android.settings"], open=n["key"])["error"] == "no_notice"
    r = p.ask("notices", apps=["plan6.practice"], open=n["key"]); assert r["screen"]["app"] == "plan6.practice" and any("Medan" in e.get("text", "") for e in r["screen"]["elements"]), r; assert events().count('"notification"') == 1, events()
def test_opens_a_notification_that_is_folded_away_in_a_group(p): folded(p, "guest 3")
def test_opens_a_folded_notification_without_root(p):
    if WIRE or SERIAL: return
    p.close(); p.__init__(shell=True)
    try: folded(p, "guest 2") # further down than the screen shows
    finally: p.close(); p.__init__(shell=False)
def folded(p, who):
    if WIRE: return
    s, events = photogram(p, "notice"); subprocess.run([f"{ROOT}/android/runtime/ash", NAME, "am start -n plan6.practice/.Main --es person many"], capture_output=True); time.sleep(2); p.ask("act", kind="key", key="home", screen=p.look()["number"]); l = notices(p, 7)["notices"]
    assert len(l) == 7 and l[-1]["title"].startswith("rudi"), l; n = next(n for n in l if n["title"].startswith(who)); r = p.ask("notices", apps=["plan6.practice"], open=n["key"]); assert r.get("screen", {}).get("app") == "plan6.practice" and "error" not in r, {k: v for k, v in r.items() if k != "screen"}; assert events().count('"guest') == 1 and f'"{who}"' in events(), events()
def test_notifications_are_the_same_without_root(p):
    if WIRE or SERIAL: return
    s, events = photogram(p, "notice"); sh = lambda c: subprocess.run([f"{ROOT}/android/runtime/ash", NAME, "su 2000 sh -c \"" + c.replace('"', '\\"') + "\""], capture_output=True, text=True).stdout
    odd = "Line one ☕ (a=b)\nlast) line (end)"
    try:
        sh("cmd notification post -t 'Ana é' plain 'Halo, apa kabar?'"); sh("cmd notification post -S bigtext -t 'Long' long \"$(printf '" + odd.replace("\n", "\\n") + "')\""); sh("cmd notification post -S inbox --line 'one' --line 'two (2)' -t 'Inbox' inbox 'x'"); sh("cmd notification post -S messaging --conversation 'Trip' --message 'Ana:see you, text=no' --message 'Budi:ok' -t 'Chat' chat 'y'"); time.sleep(1.5)
        apps = ["plan6.practice", "com.android.shell"]; strip = lambda r: sorted((n["key"], n["app"], n["title"], n["text"]) for n in r["notices"]); a = p.ask("notices", apps=apps); p.close(); p.__init__(shell=True); q = p; b = q.ask("notices", apps=apps); assert "error" not in b, b; assert strip(a) == strip(b), [x for x in zip(strip(a), strip(b)) if x[0] != x[1]]; assert [n["key"] for n in a["notices"]] == [n["key"] for n in b["notices"]] and a["others"] == b["others"], "in the same order"; assert all(abs(x["minutes"] - y["minutes"]) <= 1 for x, y in zip(a["notices"], b["notices"]))
        t = {n["title"]: n["text"] for n in b["notices"]}; assert t["Ana é"] == "Halo, apa kabar?" and t["Long"] == odd and "two (2)" in t["Inbox"] and "Ana: see you, text=no" in str(t), t
        o = q.ask("notices", apps=["com.android.settings"]); assert o["notices"] == [] and o["others"] == a["others"] + len(a["notices"]), o; assert q.ask("notices", apps=["com.android.settings"], open=a["notices"][0]["key"])["error"] == "no_notice"
    finally: p.close(); p.__init__(shell=False)
def test_the_screen_is_seen_while_something_is_done(p):
    if WIRE: return
    s = p.page("/tick"); p.send(b'{"id": 1, "cmd": "wait", "ms": 3000}\n'); t = time.time(); seen = []; n = 0
    while time.time() - t < 2.5:
        n += 1; p.send(json.dumps({"cmd": "peek", "peek": n, "fresh": n == 1}).encode() + b"\n"); r = p.line()
        if r.get("id") == 1 and r.get("settled"): p.send(b'{"id": 1, "cmd": "wait", "ms": 3000}\n'); r = p.line() # the clock stood still for a moment, as it can on a busy computer
        assert r.get("peek") == n, r.keys(); assert "error" not in r, r; seen.append(r); time.sleep(0.1)
    assert seen[0]["size"] == s["size"] and max(seen[0]["shot_size"]) <= 1280 and base64.b64decode(seen[0]["shot"])[:3] == b"\xff\xd8\xff"; assert len({r["shot"] for r in seen if "shot" in r}) > 5, len(seen); assert p.line()["id"] == 1
    p.page("/dead"); time.sleep(1); r = []
    for k in range(4): p.send(json.dumps({"cmd": "peek", "peek": k, "fresh": k == 3}).encode() + b"\n"); r.append(p.line())
    assert r[1].get("same") and r[2].get("same") and "shot" in r[3], [list(x) for x in r]; assert p.look()["app"] == APP
def test_a_new_start_sweeps_up_what_was_left(p):
    if WIRE or SERIAL: return
    sh = lambda c: subprocess.run(["docker", "exec", NAME, "/system/bin/sh", "-c", c], capture_output=True, text=True).stdout; d = "/data/local/tmp"
    sh(f"cd {d}; touch -d '2024-01-01T00:00:00' plan6-lent-sound.mp3 plan6-lent-camera.mp4 .plan6-part; touch plan6-lent-sound.m4a"); p.close(); time.sleep(1); p.__init__(); left = sh(f"ls -A {d}"); sh(f"rm {d}/plan6-lent-sound.m4a"); assert "plan6-lent-sound.mp3" not in left and "camera.mp4" not in left and ".plan6-part" not in left and "plan6-lent-sound.m4a" in left, left
def setting(k): return subprocess.run([f"{ROOT}/android/runtime/ash", NAME, f"settings get {k}"], capture_output=True, text=True).stdout.strip() != "0"
def test_quick_settings_are_read_on_every_page(p):
    if WIRE: return
    app = p.page("/dead")["app"]; r = p.ask("quick"); assert "error" not in r, r; t = {x["name"]: x["on"] for x in r["tiles"]}; assert {"Wi-Fi", "Airplane mode", "Battery Saver", "Alarm", "Screen record"} <= set(t), t; assert t["Airplane mode"] is setting("global airplane_mode_on") and t["Alarm"] is None, t
    assert p.look()["app"] == app, "the panel is closed again"; assert {x["name"]: x["on"] for x in p.ask("quick")["tiles"]} == t, "the same again"
def test_quick_settings_switch_once_and_say_what_came_of_it(p):
    if WIRE: return
    get = setting; app = p.page("/dead")["app"]; t = [x["name"] for x in p.ask("quick")["tiles"]]; turn = next(n for n in t if n.startswith("Auto-rotate"))
    for name, k in (("Airplane mode", "global airplane_mode_on"), (turn, "system accelerometer_rotation"), ("Wi-Fi", None)): # these phones have no Wi-Fi to look at, only its switch
        was = get(k) if k else next(x["on"] for x in p.ask("quick")["tiles"] if x["name"] == name)
        for on in (not was, not was, was): r = p.ask("quick", set=name, on=on); assert r.get("on") is on and (not k or get(k) == on), (name, on, r.get("on"), r.get("why")); assert r["screen"]["app"] == app, r["screen"]["app"]
    assert p.ask("quick", set="Alarm", on=True)["error"] == "no_switch"; assert p.ask("quick", set="Nothing", on=True)["error"] == "no_switch"
def test_opens_apps_and_goes_home(p): r = p.ask("act", kind="open", app="com.android.settings", screen=p.look()["number"]); assert r["screen"]["app"] == "com.android.settings", r; r = p.ask("act", kind="key", key="home", screen=r["screen"]["number"]); assert r["screen"]["app"] != "com.android.settings", r["screen"]["app"]
def test_screenshot_fits_every_model(p): r = p.ask("look", shot=True); b = base64.b64decode(r["shot"]); assert max(r["shot_size"]) <= 1280, r["shot_size"]; assert b[:3] == b"\xff\xd8\xff" and len(b) > 5000
def test_hears_what_the_phone_plays_and_nothing_else(p):
    if WIRE: return # only our own driver can
    def heard(ms):
        r = p.ask("listen", ms=ms); assert "wav" in r, r; b = base64.b64decode(r["wav"]); assert b[:4] == b"RIFF" and len(b) in (44, 44 + ms * 32), len(b); v = struct.unpack(f"<{(len(b) - 44) // 2}h", b[44:]); return r["peak"], v
    quiet = lambda: (p.ask("act", kind="key", key="home", screen=p.look()["number"]), subprocess.run(["docker", "exec", NAME, "/system/bin/sh", "-c", f"kill $(pidof {APP} plan6.practice)"], capture_output=True), time.sleep(1)); quiet(); s = p.page("/tone"); peak, v = heard(500); assert peak < 0.002, f"{peak} without any sound"
    p.ask("act", kind="tap", i=find(s, text="Play tone")["i"], screen=s["number"]); time.sleep(1); t = time.time(); peak, v = heard(2000); assert 1.5 < time.time() - t < 6, time.time() - t
    ups = sum(a < 0 <= b for a, b in zip(v, v[1:])); assert peak > 0.002 and max(v) > 15000 and 830 < ups < 900, (peak, max(v), ups) # 440 a second; Android needs a moment at the start
    quiet(); assert heard(500)[0] < 0.002
def test_films_pictures_and_sound_together(p):
    if WIRE: return
    s = p.page("/tone"); p.ask("act", kind="tap", i=find(s, text="Play tone")["i"], screen=s["number"]); time.sleep(1); t = time.time(); r = p.ask("film", ms=3000, every=1000); took = time.time() - t
    assert len(r["shots"]) == 3 and all(max(x["shot_size"]) <= 800 and base64.b64decode(x["shot"])[:3] == b"\xff\xd8\xff" for x in r["shots"]), r["shots"][0]["shot_size"]; assert 2.5 < took < 7, took
    assert len(base64.b64decode(r["sound"]["wav"])) == 44 + 3000 * 32 and r["sound"]["peak"] > 0.002, r["sound"]["peak"]; subprocess.run(["docker", "exec", NAME, "/system/bin/sh", "-c", f"kill $(pidof {APP})"], capture_output=True)
    for _ in range(40): # until the home screen has taken its place
        if p.look()["app"] != APP: break
        time.sleep(0.2)
    p.ask("wait")

def test_records_the_screen_with_its_sound_at_the_same_moment(p):
    if WIRE or SERIAL: return
    kill = lambda: subprocess.run(["docker", "exec", NAME, "/system/bin/sh", "-c", f"kill $(pidof {APP})"], capture_output=True); kill(); time.sleep(2); speaker = lambda: re.findall(r"STREAM_MUSIC:.*?Current:.*?(\(speaker\): \d+)", subprocess.run([f"{ROOT}/android/runtime/ash", NAME, "dumpsys audio"], capture_output=True, text=True).stdout, re.S); subprocess.run([f"{ROOT}/android/runtime/ash", NAME, "cmd media_session volume --stream 3 --set 4"], capture_output=True); before = speaker(); s = p.page("/beat"); p.ask("wait"); f = "/data/local/tmp/plan6-lent-tape.mp4"; there = lambda: subprocess.run(["docker", "exec", NAME, "/system/bin/sh", "-c", "ls /data/local/tmp | grep tape"], capture_output=True, text=True).stdout.split()
    assert p.ask("tape", stop=True)["error"] == "no_recording"; assert p.ask("tape", ms=9000).get("ok"); p.ask("act", kind="tap", i=find(s, text="Start")["i"], screen=s["number"]); time.sleep(3); h = p.ask("film", ms=3000, every=1000); assert h.get("sound", {}).get("peak", 0) > 0.05, h.get("no_sound") or h["sound"]["peak"]; r = p.ask("tape", stop=True)
    assert r.get("file") == f and "no_sound" not in r and 6000 < r["ms"] < 10000 and r["peak"] > 0.1, r; assert there() == ["plan6-lent-tape.mp4"], there()
    t = os.path.join(tempfile.mkdtemp(), "t.mp4"); open(t, "wb").write(subprocess.run(["docker", "exec", NAME, "/system/bin/cat", f], capture_output=True).stdout); ff = lambda *a: subprocess.run(["ffmpeg", "-v", "error", "-i", t, *a, "-"], capture_output=True, check=True).stdout
    assert before and speaker() == before, "the speaker keeps its own volume"
    red = ff("-vf", "fps=50,crop=200:100:260:420,scale=1:1,format=rgb24", "-f", "rawvideo"); on = [red[k * 3 + 1] < 128 for k in range(len(red) // 3)]; flashes = [k / 50 for k in range(1, len(on)) if on[k] and not on[k - 1]]
    pcm = memoryview(ff("-ac", "1", "-ar", "8000", "-f", "s16le")).cast("h"); loud = [max(map(abs, pcm[k:k + 80])) > 2000 for k in range(0, len(pcm) - 80, 80)]; beeps = [k / 100 for k in range(5, len(loud)) if loud[k] and not any(loud[k - 5:k])]
    off = [min(beeps, key=lambda b: abs(b - a)) - a for a in flashes]; print(f"      sound after picture, s: {[round(x, 2) for x in off]}"); assert len(flashes) >= 4 and abs(sorted(off)[len(off) // 2]) < 0.15, (flashes, beeps)
    kill(); p.ask("tape", ms=5000); assert there(); p.ask("tape", drop=True); assert not there(), there()
def test_a_recording_never_keeps_what_belongs_to_the_owner(p):
    if WIRE or SERIAL: return
    sh = lambda c: subprocess.run([f"{ROOT}/android/runtime/ash", NAME, c], capture_output=True, text=True).stdout; there = lambda: subprocess.run(["docker", "exec", NAME, "/system/bin/sh", "-c", "ls /data/local/tmp | grep tape"], capture_output=True, text=True).stdout.split(); p.page("/tick")
    p.ask("tape", ms=20000); time.sleep(1.5); r = p.ask("tape", stop=True); assert r["covered"] is False, r
    p.ask("tape", ms=20000); sh("cmd statusbar expand-notifications"); time.sleep(1.5); sh("cmd statusbar collapse"); time.sleep(1); r = p.ask("tape", stop=True); assert r["covered"] is True, r
    p.ask("tape", ms=20000); assert there(); p.ask("hand", kind="key", key="Tab"); assert not there(); assert p.ask("tape", stop=True)["error"] == "no_recording", "a takeover ends it"
    p.ask("tape", ms=20000); p.ask("forget"); assert not there()
    s = p.look(); r = p.ask("look", shot=True, most=4096); assert r["shot_size"] == s["size"], r["shot_size"]
def test_only_what_our_own_step_copied_is_ours(p):
    if WIRE: return
    p.page("/copy"); p.ask("wait"); own = lambda n: (lambda r: r.get("text") or r["error"])(p.ask("clip", own=n)); tap = lambda name, **k: p.ask("act", kind="tap", i=find(p.look(), **name)["i"], screen=p.look()["number"], **k)
    def person(): tap(dict(hint="Own")); time.sleep(0.5); [p.ask("hand", kind="key", key=k) for k in ("ctrl_a", "ctrl_c")]; time.sleep(0.5); p.ask("act", kind="hide_keyboard", screen=p.look()["number"])
    person(); r = p.ask("clip"); assert r.get("text") == "PIN 1234", r; theirs = r["number"]; assert own(theirs) == "not_yours"
    r = tap(dict(text="Copy link")); assert "error" not in r and r.get("copied", 0) > theirs, r.get("error") or r.get("copied"); n = r["copied"]; assert own(n) == "https://x.y/9"; assert p.ask("clip", own=n, check=True).get("text") is None
    t = time.time(); r = tap(dict(text="Copy link")); assert r["copied"] > n, "the same text again is another copy"; print(f"      a tap that copies took {time.time() - t:.2f} s"); assert own(n) == "not_yours"; n = r["copied"]
    r = tap(dict(text="Other")); assert "copied" not in r and own(n) == "https://x.y/9"; assert tap(dict(text="Other"), paste=n - 1)["error"] == "not_yours"; assert "error" not in tap(dict(text="Other"), paste=n)
    p.ask("forget"); assert own(n) == "not_yours"; r = tap(dict(text="Copy link")); person(); assert own(r["copied"]) == "not_yours"
def test_what_the_person_copied_stays_hidden_when_a_step_brings_it_up(p):
    if WIRE: return
    p.page("/bring"); p.ask("wait"); p.ask("forget"); at = lambda **k: find(p.look(), **k)["i"]; tap = lambda **k: p.ask("act", kind="tap", i=at(**k), screen=p.look()["number"]); hide = lambda: p.ask("act", kind="hide_keyboard", screen=p.look()["number"])
    tap(hint="Own"); time.sleep(0.5); [p.ask("hand", kind="key", key=k) for k in ("ctrl_a", "ctrl_c")]; time.sleep(0.5); p.ask("hand", kind="key", key="right"); hide(); tap(text="Tone"); time.sleep(0.5); p.ask("wait"); n = p.ask("clip")["number"]
    # Its own box held it before; everything that is new has to go.
    def clean(r, undone=None):
        s = r["screen"]; assert s.get("theirs") is True, r; l = [e for e in s["elements"] if "4711" in json.dumps(e) and e.get("hint") != "Own"]; assert not l, l
        if undone is not None: assert s.get("undone", False) is undone, [e for e in s["elements"] if e.get("edit")]
    before = p.ask("look", shot=True); t = time.time(); r = tap(text="Insert"); print(f"      a tap that pasted took {time.time() - t:.2f} s"); clean(r, True); assert find(r["screen"], hint="Box")["text"].strip() == "Dear", "taken back"; p.ask("forget")
    hide(); r = tap(text="Show"); clean(r, False); shown = [e for e in r["screen"]["elements"] if e.get("text") == "(hidden)"]; assert shown, r; k = shown[-1]
    assert p.ask("text", i=k["i"], screen=r["screen"]["number"])["error"] == "theirs"; a, b = (p.ask("look", shot=True, most=4096, whole=w)["shot"] for w in (False, True)); assert differ(a, b), "grey in the picture for the agent"
    p.ask("forget"); s = p.look(); assert not s.get("theirs") and any("hidden" in e.get("text", "") for e in s["elements"]), "the next goal does not see it either"
    tap(text="Clear"); r = tap(text="Late"); assert not r["screen"].get("theirs"); time.sleep(3); clean({"screen": p.look()})
    assert p.ask("lend", number=n - 1)["error"] == "not_yours"; assert p.ask("lend", number=n).get("ok"); s = p.look(); assert not s.get("theirs") and has(s, "PIN 4711 for Ana"), "after a yes it is shown"
    p.ask("forget"); tap(text="Clear"); r = tap(text="Stuck"); clean(r, True); assert next(e for e in r["screen"]["elements"] if "Long" in (e.get("hint"), e.get("label")))["text"] == "Dear ", "the draft is back"
    p.ask("forget"); tap(text="Clear"); r = tap(text="Mix"); clean(r, False)
    # The menu of a text box, without a look at what its words say.
    p.ask("forget"); tap(text="Clear"); s = p.look(); r = p.ask("act", kind="long", i=find(s, hint="Box")["i"], screen=s["number"]); m = [e for e in r["screen"]["elements"] if e.get("text", e.get("label")) in ("Paste", "PASTE")]
    if m: r = p.ask("act", kind="tap", i=m[0]["i"], screen=r["screen"]["number"]); clean(r)
    else: print("      no menu with Paste came up")
def test_a_draft_is_put_back_as_it_was(p): # needs android/practice/bin/practice.apk on the phone
    if WIRE: return
    draft = "Dear Ana,\nthanks for the beans.\n"; tap = lambda **k: p.ask("act", kind="tap", i=find(p.look(), **k)["i"], screen=p.look()["number"]); note = lambda s: [e for e in s["elements"] if e.get("edit")][-1]
    for cursor, l in ((False, ("Append",)), (True, ("Append", "Amid", "Tidy", "Swap", "Mix", "Hand"))):
        for b in l:
            photogram(p, "event"); p.ask("forget"); end = time.time() + 8
            while not any(e.get("hint") == "Address" for e in p.look()["elements"]) and time.time() < end: time.sleep(0.2)
            press(p, find(p.look(), hint="Address")); time.sleep(0.5); p.ask("hand", kind="text", text="the PIN is 4711"); time.sleep(1.5); [p.ask("hand", kind="key", key=k) for k in ("ctrl_a", "ctrl_c")]; time.sleep(0.5); assert p.ask("clip").get("text") == "the PIN is 4711"
            p.ask("act", kind="hide_keyboard", screen=p.look()["number"]); s = p.look(); p.ask("act", kind="scroll", i=next(e["i"] for e in s["elements"] if e.get("scroll")), dir="down", screen=s["number"]); s = p.look()
            if cursor: p.ask("act", kind="tap", i=note(s)["i"], screen=s["number"]); time.sleep(0.5); p.ask("act", kind="hide_keyboard", screen=p.look()["number"])
            r = tap(text=b); s = r["screen"]; assert s.get("theirs") is True and "4711" not in json.dumps(note(s)), (b, cursor, s); assert s.get("undone", False) is (b not in ("Mix", "Hand")), (b, cursor, note(s))
            if b == "Hand": s = p.look(); assert p.ask("text", i=note(s)["i"], screen=s["number"])["text"] == draft.replace("beans.", "beans!"), note(s)
            elif b != "Mix": assert p.ask("text", i=note(s)["i"], screen=s["number"])["text"] == draft, (b, cursor, note(s))
            else: assert note(s)["text"] == "(hidden)", "it holds words that are not from the step"
def test_the_persons_own_box_is_never_undone(p):
    if WIRE: return
    p.ask("marks", key="0" * 32); p.page("/bring"); p.ask("wait"); p.ask("forget"); tap = lambda **k: p.ask("act", kind="tap", i=find(p.look(), **k)["i"], screen=p.look()["number"]); mine = lambda: next((e for e in p.look()["elements"] if e.get("hint") == "Own" or e.get("label") == "Own"), None)
    def own(): # a phone that has just started can show the page a moment later
        end = time.time() + 8
        while not mine() and time.time() < end: time.sleep(0.2)
        e = mine(); assert e, f"no box in {p.look()['elements']}"; return e
    # They type into their box and copy all of it. A step shows it elsewhere, while the cursor stays there.
    own(); tap(hint="Own"); time.sleep(0.5); p.ask("hand", kind="key", key="ctrl_a"); p.ask("hand", kind="text", text="my own words 4711"); time.sleep(0.5); [p.ask("hand", kind="key", key=k) for k in ("ctrl_a", "ctrl_c")]; time.sleep(0.5); n = p.ask("clip")["number"]; assert own()["text"] == "my own words 4711" and own().get("focused"), own()
    def keep(): # Android's bar with Cut and Copy can lie over the button. An arrow key closes it, and the cursor stays in the box.
        end = time.time() + 10
        while True:
            bar = has(p.look(), "Select all")
            if bar: p.ask("hand", kind="key", key="right"); time.sleep(0.5)
            r = tap(text="Keep"); s = r.get("screen") or p.look(); assert "MY OWN WORDS" not in json.dumps(s), s
            if s.get("theirs") or not (bar or has(s, "Select all")) or time.time() > end: return s
    for _ in range(2): s = keep(); assert s.get("theirs") is True and not s.get("undone"), (s.get("theirs"), s.get("undone"), [(e.get("text"), e.get("hint")) for e in s["elements"]][5:])
    assert p.ask("lend", number=n).get("ok"); assert own()["text"] == "my own words 4711", own()
def test_late_after_another_step_and_after_a_restart_it_is_hidden_too(p):
    if WIRE: return
    p.ask("marks", key="0" * 32); p.page("/bring"); p.ask("wait"); p.ask("forget"); tap = lambda **k: p.ask("act", kind="tap", i=find(p.look(), **k)["i"], screen=p.look()["number"]); copy = lambda: ([p.ask("hand", kind="key", key=k) for k in ("ctrl_a", "ctrl_c")], time.sleep(0.5), p.ask("act", kind="hide_keyboard", screen=p.look()["number"]))
    tap(hint="Own"); time.sleep(0.5); copy(); p.ask("wait"); shown = lambda s: [e for e in s["elements"] if "4711" in json.dumps(e) and e.get("hint") != "Own" and e.get("label") != "Own"]
    time.sleep(CARD(p)); r = tap(text="Late"); assert "error" not in r and not r["screen"].get("theirs"), r; r = p.ask("act", kind="scroll", dir="down", screen=r["screen"]["number"]); assert not r["screen"].get("theirs") and not shown(r["screen"]), "too slow for this test"; time.sleep(3); s = p.look(); assert s.get("theirs") is True and not shown(s), s
    p.ask("forget"); p.page("/tone"); p.ask("wait"); p.page("/bring"); p.ask("wait"); s = p.look(); assert "4711" not in json.dumps(s) and not s.get("theirs"), "it is still in that app, so it stays hidden"
    # A common word on the screen ends nothing.
    p.ask("marks", key="0" * 32); p.ask("forget"); p.page("/tone"); p.ask("wait"); p.page("/bring"); p.ask("wait"); tap(hint="Own"); time.sleep(0.5); p.ask("hand", kind="key", key="ctrl_a"); p.ask("hand", kind="text", text="Jakarta"); time.sleep(0.5); copy(); assert p.ask("clip").get("text") == "Jakarta"; time.sleep(CARD(p))
    def until(seen): # the keyboard can come up a moment after a step, over what is looked for
        end = time.time() + 8
        while not seen(p.look()) and time.time() < end:
            if p.look()["keyboard"]: p.ask("act", kind="hide_keyboard", screen=p.look()["number"])
            time.sleep(0.2)
    for b in ("Show", "Insert", "Late"):
        if b == "Late": until(lambda s: has(s, b))
        r = tap(text=b); assert "error" not in r and not r["screen"].get("theirs"), (b, r)
    many = lambda s: sum("jakarta" in json.dumps(e).lower() for e in s["elements"]) >= 3; time.sleep(3); until(many); s = p.look(); assert not s.get("theirs") and many(s), s
def test_a_short_text_is_hidden_only_on_its_page(p):
    if WIRE: return
    p.ask("marks", key="0" * 32); p.page("/bring"); p.ask("wait"); p.ask("forget"); tap = lambda **k: p.ask("act", kind="tap", i=find(p.look(), **k)["i"], screen=p.look()["number"]); tap(hint="Own"); time.sleep(0.5); p.ask("hand", kind="key", key="ctrl_a"); p.ask("hand", kind="text", text="2026"); time.sleep(0.5); [p.ask("hand", kind="key", key=k) for k in ("ctrl_a", "ctrl_c")]; time.sleep(0.5); p.ask("act", kind="hide_keyboard", screen=p.look()["number"])
    time.sleep(CARD(p)); r = tap(text="Show"); assert r["screen"].get("theirs"), r; p.ask("forget"); s = p.look(); assert "(hidden)" in [e.get("text") for e in s["elements"]] and not [e for e in s["elements"] if e.get("text") == "2026" and not e.get("edit")], s
    p.page("/year"); s = p.ask("wait") and p.look(); assert find(s, text="Printed in 2026") and not s.get("theirs"), s
def test_a_page_that_says_nothing_is_grey_when_it_may_show_what_was_copied(p): # as a browser sometimes leaves it; here the page asks for it
    if WIRE: return
    def shown(): # how many bytes the picture has: writing on a grey place takes none
        r = p.ask("act", kind="link", app=APP, url=WEB + "/mute?" + str(time.time()), screen=p.look()["number"]); assert "error" not in r, r; time.sleep(2.5); r = p.ask("act", kind="tap", x=360, y=600, screen=p.look()["number"]); assert "error" not in r, r
        s = p.look(); assert not [e for e in s["elements"] if "4711" in json.dumps(e)], s; return [len(base64.b64decode(p.ask("look", shot=True, **k)["shot"])) for k in ({}, {"whole": True})]
    p.ask("marks", key="0" * 32); p.ask("forget"); s = p.page("/copy"); assert "copied" in p.ask("act", kind="tap", i=find(s, text="Copy link")["i"], screen=s["number"]); time.sleep(11); p.look() # by then nothing of an older copy can still come up here
    agent, owner = shown(); assert agent > owner * 0.9, ("the agent copied it itself, so it sees the page", agent, owner)
    p.page("/bring"); end = time.time() + 5
    while not any(e.get("hint") == "Own" for e in p.look()["elements"]) and time.time() < end: time.sleep(0.2)
    p.ask("act", kind="tap", i=find(p.look(), hint="Own")["i"], screen=p.look()["number"]); time.sleep(0.5); [p.ask("hand", kind="key", key=k) for k in ("ctrl_a", "ctrl_c")]; time.sleep(0.5); p.ask("act", kind="hide_keyboard", screen=p.look()["number"]); time.sleep(CARD(p))
    agent, owner = shown(); assert agent < owner * 0.6, ("it may be there", agent, owner); p.ask("marks", key="0" * 32)
CARD = lambda p: 8 if p.hello["android"] == 33 or p.hello["android"] >= 37 else 1 # there the card about what a person copied covers buttons for some seconds
def test_marked_words_come_back_that_share_letters_with_the_paste(p): # needs android/practice/bin/practice.apk on the phone
    if WIRE: return
    draft = "Dear Ana,\nthanks for the beans.\n"; note = lambda s: [e for e in s["elements"] if e.get("edit")][-1]; p.ask("marks", key="0" * 32)
    for cursor, how, text in ((False, "Swap", "Aunt 4711"), (True, "Swap", "4711 for Lea"), (False, "Neat", 'Ask "the door" 1234567'), (True, "Neat", "Ask 1234567 for Lea"), (False, "Blend", "Aunt 4711")):
        p.ask("forget"); photogram(p, "event"); subprocess.run([f"{ROOT}/android/runtime/ash", NAME, f"am start -n plan6.practice/.Main --es copy '{text}'"], capture_output=True); time.sleep(CARD(p)); p.ask("wait"); s = p.look()
        for _ in range(4):
            if any(e.get("text") == how for e in s["elements"]) and "beans" in json.dumps(s): break
            s = p.ask("act", kind="scroll", dir="down", screen=s["number"])["screen"]
        if cursor: p.ask("act", kind="tap", i=note(s)["i"], screen=s["number"]); time.sleep(0.5); s = p.ask("act", kind="hide_keyboard", screen=p.look()["number"])["screen"]
        r = p.ask("act", kind="tap", i=find(s, text=how)["i"], screen=s["number"]); s = r["screen"]; assert s.get("theirs") and "4711" not in json.dumps(r) and "1,234" not in json.dumps(r), (how, text, r); assert (s.get("undone", False), s.get("lost", False)) == (how != "Blend", how == "Blend"), (how, text, note(s))
        if how != "Blend": assert p.ask("text", i=note(s)["i"], screen=s["number"])["text"] == draft, (how, text, note(s))
KEY = "00112233445566778899aabbccddeeff"
def test_a_new_driver_goes_on_hiding(p): # needs android/practice/bin/practice.apk on the phone
    if WIRE: return
    def copy(t): subprocess.run([f"{ROOT}/android/runtime/ash", NAME, f"am start -n plan6.practice/.Main --es copy '{t}'"], capture_output=True); time.sleep(CARD(p)); p.ask("wait")
    def first(button, clip="the PIN is 4711"):
        assert p.ask("marks", key=KEY).get("ok"); p.marks = Phone.marks; photogram(p, "event"); copy(clip); s = p.look()
        for _ in range(4):
            if any(e.get("text") == button for e in s["elements"]) and "beans" in json.dumps(s): break
            s = p.ask("act", kind="scroll", dir="down", screen=s["number"])["screen"]
        return p.ask("act", kind="tap", i=find(s, text=button)["i"], screen=s["number"])
    def after(wait=0): # the driver ends, and what plan6 kept goes to the next one
        assert "4711" not in json.dumps(p.marks) and "practice" not in json.dumps(p.marks); marks = p.marks; p.close(); time.sleep(max(wait, 1)); p.__init__(); p.marks = marks; assert p.ask("marks", key=KEY, marks=marks).get("ok")
    def hidden(why): s = p.look(); assert "4711" not in json.dumps(s) and "(hidden)" in json.dumps(s) and not s.get("theirs"), (why, "4711" in json.dumps(s), s.get("theirs"), [e.get("text") for e in s["elements"]])
    r = first("Mix"); assert r["screen"].get("theirs") and "4711" not in json.dumps(r), r; p.ask("forget"); after(); hidden("after a restart"); copy("something else"); hidden("something else was copied"); after(); hidden("after another one")
    e = next(e for e in p.look()["elements"] if e.get("edit") and e.get("text") == "(hidden)"); assert "error" not in p.ask("act", kind="type", i=e["i"], text="my own words", clear=True, screen=p.look()["number"]); assert "my own words" in json.dumps(p.look()) and "(hidden)" not in json.dumps(p.look()), p.look(); p.look(); assert all("late" in e for e in p.marks["list"]), p.marks
    # It comes only after the driver has ended, and by then something else was copied.
    r = first("Later"); assert not r["screen"].get("theirs"), "too slow for this test"; after(5); copy("something else"); hidden("it came late")
    # Nobody asks this driver anything while it comes, and then the next goal begins.
    r = first("Later"); assert not r["screen"].get("theirs"), "too slow for this test"; time.sleep(11); p.ask("forget"); hidden("the next goal"); after(); hidden("and after a restart"); assert p.ask("marks", key="x")["error"] == p.ask("marks", key=KEY, marks={"list": 1})["error"] == "bad_marks"
    # A yes frees the texts that were shown, for the owner's own goals only.
    r = first("Mix"); p.ask("forget"); copy("something else"); after(); hidden("a guess"); q = p.ask("unsure"); assert "4711" in json.dumps(q["texts"]) and len(q["texts"]) == len(q["keys"]) and q["long"] == 0, q
    assert p.ask("settle", ids=q["ids"], yes=True, texts="".join(q["keys"])).get("ok"); seen = lambda: "4711" in json.dumps(p.look()); assert seen(); p.ask("whose", own=False); assert not seen(); p.ask("whose", own=True); assert seen()
    # A text that is too long to show is not in the question, and neither is the name of its box.
    around = len("Dear Ana,\nthanks for the beans.\n" + " and my own words")
    for n in (10000, 10001): # so long is the whole box
        r = first("Mix", "x" * (n - around)); assert "xxx" not in json.dumps(r) and r["screen"].get("theirs"), (n, r); p.ask("forget"); copy("something else"); after(); s = p.look(); q = p.ask("unsure"); assert "(hidden)" in json.dumps(s) and "xxx" not in json.dumps(s), (n, str(s)[:900])
        assert (s.get("unsure") is True, [len(t) for t in q["texts"] if "xxx" in t], q["long"]) == ((True, [n], 0) if n == 10000 else (False, [], 1)), (n, s.get("unsure"), [(len(t), t[:40]) for t in q["texts"]], q["long"])
def differ(a, b): # more than a blinking cursor
    from PIL import Image, ImageChops; import io; a, b = (Image.open(io.BytesIO(base64.b64decode(x))).convert("L") for x in (a, b)); return sum(ImageChops.difference(a, b).histogram()[40:]) > 1500
def test_androids_card_about_a_copied_text_goes_or_is_grey(p):
    if WIRE: return
    s = p.page("/copy"); masked = lambda: differ(p.ask("look", shot=True)["shot"], p.ask("look", shot=True, whole=True)["shot"]); assert "copied" in p.ask("act", kind="tap", i=find(s, text="Copy link")["i"], screen=s["number"])
    if masked(): assert p.hello["android"] == 33, "it covers what the agent needs next, so the driver closes it"; print("      this Android's card can't be closed; it is grey"); time.sleep(7)
    p.ask("act", kind="tap", i=find(p.look(), hint="Own")["i"], screen=p.look()["number"]); p.ask("act", kind="hide_keyboard", screen=p.look()["number"]); assert not masked()
    for k in ("ctrl_a", "ctrl_c"): p.ask("hand", kind="key", key=k)
    time.sleep(0.6); p.ask("act", kind="hide_keyboard", screen=p.look()["number"])
    if not masked(): print("      this Android shows no such card")
def test_the_keyboard_is_neither_touched_nor_shown_to_the_agent(p):
    if WIRE: return
    s = p.page("/copy"); p.ask("act", kind="tap", i=find(s, hint="Own")["i"], screen=s["number"])
    for _ in range(30):
        s = p.look()
        if s["keyboard"]: break
        time.sleep(0.2)
    if not s["keyboard"]: print("      this phone shows no keyboard"); return
    r = p.ask("act", kind="tap", x=s["size"][0] // 2, y=s["size"][1] - 60, screen=s["number"]); assert r.get("error") == "covered", r
    low = lambda r: base64.b64decode(r["shot"]); assert len(low(p.ask("look", shot=True))) < len(low(p.ask("look", shot=True, whole=True))) - 3000, "the keyboard is grey for the agent"

def browser_ended(since):
    """The browser on these images is made for developers and ends itself when Android 17 did not give back a part of the screen. The page below it is shown then. No other browser does that, so such a test says nothing."""
    l = subprocess.run(["docker", "exec", NAME, "logcat", "-d", "-v", "epoch"], capture_output=True, text=True, errors="replace").stdout
    return any("POLICY_DEATH" in x and float(x.split()[0]) >= since for x in l.splitlines() if x[:1] in " 0123456789" and x.split())
POSTS = tempfile.mktemp(suffix=".json"); pid = subprocess.check_output(["docker", "inspect", "-f", "{{.State.Pid}}", NAME], text=True).strip()
web = subprocess.Popen(["nsenter", "-t", pid, "-n", sys.executable, f"{HERE}/pages.py", POSTS]); bad = 0; p = None
try:
    time.sleep(0.5); p = Phone()
    for n, f in [(n, f) for n, f in list(globals().items()) if n.startswith("test_") and any(o in n for o in os.environ.get("ONLY", "").split(","))]:
        for left in (2, 1, 0):
            t = time.time()
            try: f(p); print(f"ok    {n[5:]} ({time.time()-t:.1f}s)", flush=True); break
            except Exception as e:
                if left and isinstance(e, AssertionError) and browser_ended(t): print(f"      {n[5:]}: the browser ended itself (StrictMode), so once more", flush=True); continue
                bad += 1; print(f"FAIL  {n[5:]}: {type(e).__name__} {str(e)[:500]} (line {traceback.extract_tb(e.__traceback__)[1].lineno})", flush=True)
                if isinstance(e, (EOFError, TimeoutError, BrokenPipeError)): p.close(); p = Phone()
                break
finally:
    web.kill(); p and p.close()
print("PASS" if not bad else f"{bad} FAILED"); sys.exit(bool(bad))
