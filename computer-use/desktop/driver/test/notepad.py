#!/usr/bin/env python3
"""The whole agent with a pretend model: write a text in the system's own editor, save it through the save window, find the file.
desktop/driver/test/notepad.py [folder with plan6]    For Windows (Notepad) and Linux (Mousepad). Costs nothing; only the model's judgement is not real.
`plan6 owner` runs next to it, as for a person, and says yes to whatever is asked. Closes that editor at the end, with everything open in it."""
import http.server, json, os, re, shutil, subprocess, sys, tempfile, threading, time
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))); WIN = sys.platform == "win32"; EXE = ".exe" if WIN else ""; APP = "Notepad" if WIN else "mousepad"
BIN = os.path.join(os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else f"{ROOT}/target/release"), "plan6" + EXE); TEXT = "Milk, eggs & “kopi” ☕\nBread"; FILE = os.path.join(os.path.realpath(tempfile.mkdtemp()), "plan6 list.txt"); seen = []; last = [""]
def think(q):
    """What a sensible model would do next, from what is on the screen now."""
    app = re.search(r"On screen now, app (.*?)(?:, window (\".*?\"))? \(\d+ x", q); title = app[2] or ""; lines = [m.groups() for m in re.finditer(r"(?m)^(\d+) (\S+) ?(.*) at \[", q.split("<<<screen\n")[1])]
    step = lambda do, **k: [{"do": do, **k}]; e = lambda want: next(((int(i), k, r) for i, k, r in lines if want(k, r)), None); q0 = json.dumps
    if app[1].lower() != APP.lower(): return step("open", app=APP)
    cancel = e(lambda k, r: k == "Button" and '"Cancel"' in r); name = cancel and e(lambda k, r: "text box" in r and re.search(r'(?i)"(file )?name:?"|saveas|\.txt"|untitled|\(empty\)', r))
    if name:
        if q0(FILE, ensure_ascii=False) not in name[2]: return step("type", target="the file name", element=name[0], text=FILE)
        return step("tap", target="the Save button", element=e(lambda k, r: k == "Button" and re.match(r'"_?Save"|label="Save"', r))[0])
    page = e(lambda k, r: "text box" in r)
    if page and "Milk" not in page[2]: return step("type", target="the page", element=page[0], text=TEXT)
    if os.path.exists(FILE) and "plan6 list" in title and "*" not in title: return step("done", text="The list is saved.")
    return step("keys", keys="ctrl+s")
class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        q = json.loads(self.rfile.read(int(self.headers["content-length"])))["messages"][1]["content"]; assert self.headers["authorization"] == "Bearer pretend"; text = q[0]["text"]; last[0] = text
        try: s = think(text)
        except Exception as x: s = [{"do": "give_up", "text": f"the pretend model is lost: {x!r}"}]
        seen.append(s[0]["do"]); b = json.dumps({"choices": [{"finish_reason": "tool_calls", "message": {"tool_calls": [{"function": {"name": "plan", "arguments": json.dumps({"steps": s})}}]}}], "usage": {"prompt_tokens": 1000, "completion_tokens": 50}}).encode()
        self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def log_message(self, *a): pass
def main():
    web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model); threading.Thread(target=web.serve_forever, daemon=True).start(); d = tempfile.mkdtemp(); env = {**os.environ, "PRETEND_KEY": "pretend", "NO_PROXY": "127.0.0.1", "no_proxy": "127.0.0.1"}
    c = open(f"{ROOT}/plan6.{'windows' if WIN else 'linux'}.example.toml", encoding="utf-8").read(); c = re.sub(r"(?s)\[planner\].*?(?=\[rules\])", f'[planner]\napi = "openai"\nurl = "http://127.0.0.1:{web.server_port}"\nmodel = "pretend"\nkey_env = "PRETEND_KEY"\nprice_in = 1.0\nprice_out = 1.0\n\n', c).replace("quiet = 5", "quiet = 1")
    with open(f"{d}/plan6.toml", "w", encoding="utf-8") as f: f.write(c)
    run = [BIN, "--config", f"{d}/plan6.toml"]; o = subprocess.Popen([*run, "owner"], cwd=d, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT); said = []
    def listen():
        b = b""
        while x := o.stdout.read(1):
            b += x
            if b.endswith((b"no: ", b"agent: ", b"answer: ")): said.append(b.decode("utf-8")); b = b""; o.stdin.write(b"yes\r\n" if WIN else b"yes\n"); o.stdin.flush()
    threading.Thread(target=listen, daemon=True).start(); busy = None
    if WIN: from behind import BUSY; busy = subprocess.Popen([sys.executable, "-c", BUSY], stdout=subprocess.PIPE, text=True); busy.stdout.readline(); time.sleep(1.5) # someone just used another window, such as the one plan6 was started from
    try:
        r = subprocess.run([*run, "run", f"Write a shopping list in {APP} and save it as {FILE}"], cwd=d, env=env, capture_output=True, timeout=150); out = r.stdout.decode("utf-8") + r.stderr.decode("utf-8")
        try: assert r.returncode == 0 and "\nDone: " in out, "the agent did not finish"; got = open(FILE, encoding="utf-8-sig").read(); assert got.strip() == TEXT, repr(got)
        except Exception: print(out[-6000:], "\nLast question to the model:\n", last[0][-5000:], "\nAsked the owner:", *said, sep="\n"); raise
        print(f"ok: {' '.join(seen)}; the owner was asked {len(said)} times"); [print(" ", re.search(r"The agent wants to .*", s)[0]) for s in said if "wants to" in s]
    finally:
        o.kill(); busy and busy.kill(); subprocess.run(["taskkill", "/F", "/IM", "notepad.exe"] if WIN else ["pkill", "-x", APP], capture_output=True); shutil.rmtree(d, ignore_errors=True); shutil.rmtree(os.path.dirname(FILE), ignore_errors=True)
if __name__ == "__main__": main()
