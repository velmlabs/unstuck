#!/usr/bin/env python3
"""Tests the driver on a running phone.   driver/test/run.py <container> [adb-serial]   (root: it enters the phone's network)
With a serial the driver is started over ADB; otherwise through the runtime's control socket.
WIRE=<settings file> tests the connection named there instead, e.g. Appium (cargo build --release --example wire)."""
import base64, json, os, select, socket, struct, subprocess, sys, tempfile, time, traceback
HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(os.path.dirname(os.path.dirname(HERE))); JAR = os.path.join(ROOT, "android/driver/bin/driver.jar")
NAME, SERIAL = sys.argv[1], (sys.argv[2:] or [None])[0]
WIRE = os.environ.get("WIRE")
ON = "/data/local/tmp/plan6-test.jar"; CMD = f"CLASSPATH={ON} exec app_process / plan6.Driver"; APP = "org.chromium.webview_shell"; WEB = "http://127.0.0.1:8099"

class Phone:
    def __init__(self):
        if WIRE: self.p = subprocess.Popen([f"{ROOT}/target/release/examples/wire", WIRE], stdin=subprocess.PIPE, stdout=subprocess.PIPE); self.fd = self.p.stdout.fileno(); self.send = lambda b: (self.p.stdin.write(b), self.p.stdin.flush())
        elif SERIAL:
            subprocess.run(["adb", "-s", SERIAL, "push", JAR, ON], check=True, stdout=subprocess.DEVNULL)
            self.p = subprocess.Popen(["adb", "-s", SERIAL, "shell", "-T", CMD], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL); self.fd = self.p.stdout.fileno(); self.send = lambda b: (self.p.stdin.write(b), self.p.stdin.flush())
        else:
            subprocess.run(["docker", "exec", "-i", NAME, "/system/bin/sh", "-c", f"cat > {ON}"], stdin=open(JAR, "rb"), check=True)
            self.s = socket.socket(socket.AF_UNIX); old = os.getcwd(); os.chdir(f"{ROOT}/android/runtime/run/{NAME}"); self.s.connect("ctl.sock"); os.chdir(old); self.fd = self.s.fileno(); self.send = self.s.sendall; self.send(f"@{CMD}\n".encode())
        self.buf = b""; self.hello = self.line(20)
    def line(self, sec=20):
        end = time.time() + sec
        while b"\n" not in self.buf:
            if not select.select([self.fd], [], [], max(0, end - time.time()))[0]: raise TimeoutError("no reply")
            d = os.read(self.fd, 1 << 16)
            if not d: raise EOFError("driver ended: " + self.buf.decode())
            self.buf += d
        l, self.buf = self.buf.split(b"\n", 1); return json.loads(l)
    def ask(self, cmd, **k): self.send((json.dumps({"id": 7, "cmd": cmd, **k}) + "\n").encode()); r = self.line(); assert r["id"] == 7, r; return r
    def look(self, **k): return self.ask("look", **k)["screen"]
    def page(self, path):
        r = self.ask("act", kind="link", app=APP, url=WEB + path + "?" + str(time.time()), screen=self.look()["number"]); assert "error" not in r, r
        end = time.time() + 8
        while time.time() < end:
            s = self.look()
            if any(e.get("text", "").startswith(("New post", "Sign in", "Long list", "Jump", "Clock", "Dead", "Fingers", "Picky", "Tone", "Test blog")) for e in s["elements"]): return s
            time.sleep(0.1)
        raise AssertionError(f"{path} did not load: {s}")
    def close(self): (self.p.stdin.close(), self.p.wait(20)) if WIRE else self.p.kill() if SERIAL else self.s.close()

def find(s, **k):
    for e in s["elements"]:
        if all(e.get(a) == b for a, b in k.items()): return e
    raise AssertionError(f"no {k} in {[(e['kind'], e.get('text'), e.get('hint')) for e in s['elements']]}")
def has(s, text): return any(e.get("text") == text for e in s["elements"])

def test_hello(p): assert p.hello["ready"] and p.hello["protocol"] == 1, p.hello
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
def test_scrolling_skips_nothing_and_does_not_wait_for_every_move(p):
    s = p.page("/long"); rows = lambda s: [int(e["text"][4:]) for e in s["elements"] if e.get("text", "").startswith("Row ")]; took = []
    for _ in range(4):
        old = rows(s); t = time.time(); r = p.ask("act", kind="scroll", dir="down", screen=s["number"]); took.append(time.time() - t); s = r["screen"]; new = rows(s); assert r["changed"] and old[0] < new[0] <= old[-1] < new[-1], (old, new)
    assert sorted(took)[1] < (4 if WIRE else 2), took # Appium reads the screen more slowly
def test_scrolls(p): s = p.page("/long"); r = p.ask("act", kind="scroll", dir="down", screen=s["number"]); assert not has(r["screen"], "Row 0"), [e.get("text") for e in r["screen"]["elements"]][:5]; r = p.ask("act", kind="scroll", dir="up", screen=r["screen"]["number"]); assert has(r["screen"], "Row 0")
def test_passwords_hidden_and_refused(p):
    s = p.page("/login"); e = next(e for e in s["elements"] if e.get("password")); assert "hunter2" not in json.dumps(s) and "•" not in json.dumps(s), s
    assert p.ask("act", kind="type", i=e["i"], text="x", screen=s["number"])["error"] == "password"; r = p.ask("text", i=e["i"], screen=s["number"]); assert r["error"] == "password" and "hunter2" not in json.dumps(r), r
def hand(p, kind, **k): r = p.ask("hand", kind=kind, **k); assert r.get("ok"), r
def press(p, e): l, t, r, b = e["box"]; at = dict(x=(l + r) // 2, y=(t + b) // 2); hand(p, "down", **at); hand(p, "up", **at); time.sleep(0.6)
def test_hands_tap_type_and_press_keys(p):
    if WIRE: return
    s = p.page("/new"); press(p, find(s, hint="Title")); assert p.look()["keyboard"]
    hand(p, "text", text="Kopi 1"); hand(p, "text", text=" ☕é"); hand(p, "text", text="x"); hand(p, "key", key="backspace"); time.sleep(0.4); assert has(p.look(), "Kopi 1 ☕é"), p.look()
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
    ash("am force-stop plan6.practice; pm grant plan6.practice android.permission.POST_NOTIFICATIONS"); r = p.ask("act", kind="open", app="plan6.practice", screen=p.look()["number"]); time.sleep(1); return p.ask("wait")["screen"], lambda: sh(f"cat {f}/events")
def test_pull_to_refresh_goes_to_the_top_and_loads_once(p): # needs android/practice/bin/practice.apk on the phone
    s, events = photogram(p, "fresh"); old = lambda s: any("Midnight" in e.get("text", "") for e in s["elements"]); assert not old(s)
    for _ in range(3): s = p.ask("act", kind="scroll", dir="down", screen=s["number"])["screen"]
    r = p.ask("act", kind="refresh", screen=s["number"]); assert r["changed"], r; time.sleep(1.5); assert old(p.look()), [e.get("text") for e in p.look()["elements"]]; assert events().count("refreshed") == 1, events()
def notices(p, n): # a busy phone posts them late
    end = time.time() + 10
    while len((r := p.ask("notices", apps=["plan6.practice"])).get("notices", [])) != n and time.time() < end: time.sleep(0.3)
    assert len(r.get("notices", [])) == n, r; return r
def test_notifications_only_of_allowed_apps(p):
    if WIRE: return
    s, events = photogram(p, "notice"); p.ask("act", kind="key", key="home", screen=p.look()["number"]); r = notices(p, 1); n = r["notices"][0]; assert (n["app"], n["title"], n["text"]) == ("plan6.practice", "rudi posted a photo", "See you soon"), n
    o = p.ask("notices", apps=["com.android.settings"]); assert o["notices"] == [] and o["others"] == r["others"] + 1, o; assert p.ask("notices", apps=["com.android.settings"], open=n["key"])["error"] == "no_notice"
    r = p.ask("notices", apps=["plan6.practice"], open=n["key"]); assert r["screen"]["app"] == "plan6.practice" and any("Medan" in e.get("text", "") for e in r["screen"]["elements"]), r; assert events().count('"notification"') == 1, events()
def test_opens_a_notification_that_is_folded_away_in_a_group(p):
    if WIRE: return
    s, events = photogram(p, "notice"); subprocess.run([f"{ROOT}/android/runtime/ash", NAME, "am start -n plan6.practice/.Main --es person many"], capture_output=True); time.sleep(2); p.ask("act", kind="key", key="home", screen=p.look()["number"]); l = notices(p, 7)["notices"]
    assert len(l) == 7 and l[-1]["title"].startswith("rudi"), l; n = next(n for n in l if n["title"].startswith("guest 3")); r = p.ask("notices", apps=["plan6.practice"], open=n["key"]); assert r.get("screen", {}).get("app") == "plan6.practice" and "error" not in r, {k: v for k, v in r.items() if k != "screen"}; assert events().count('"guest') == 1 and '"guest 3"' in events(), events()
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

POSTS = tempfile.mktemp(suffix=".json"); pid = subprocess.check_output(["docker", "inspect", "-f", "{{.State.Pid}}", NAME], text=True).strip()
web = subprocess.Popen(["nsenter", "-t", pid, "-n", sys.executable, f"{HERE}/pages.py", POSTS]); bad = 0; p = None
try:
    time.sleep(0.5); p = Phone()
    for n, f in [(n, f) for n, f in list(globals().items()) if n.startswith("test_") and os.environ.get("ONLY", "") in n]:
        t = time.time()
        try: f(p); print(f"ok    {n[5:]} ({time.time()-t:.1f}s)", flush=True)
        except Exception as e:
            bad += 1; print(f"FAIL  {n[5:]}: {type(e).__name__} {str(e)[:500]} (line {traceback.extract_tb(e.__traceback__)[1].lineno})", flush=True)
            if isinstance(e, (EOFError, TimeoutError, BrokenPipeError)): p.close(); p = Phone()
finally:
    web.kill(); p and p.close()
print("PASS" if not bad else f"{bad} FAILED"); sys.exit(bool(bad))
