#!/usr/bin/env python3
"""Everyday work with real apps in the separate Linux desktop: look something up in Firefox and write it down, tidy a folder, fill in a form.
desktop/practice/hard.py --config plan6.toml [--runs 1] [--only web,files,form] [--at-once 3] [--max-dollars 0.5] --out runs/hard
Needs Docker, and uses the models in the config, so it costs money. The files and what the website received decide success, not the agent's words. Build first: cargo build --release"""
import argparse, html, http.server, json, os, queue, re, subprocess, sys, threading, time, urllib.parse
HERE = os.path.dirname(os.path.abspath(__file__)); ROOT = os.path.dirname(os.path.dirname(HERE)); BIN = os.environ.get("PLAN6_BIN", f"{ROOT}/target/release/plan6"); HOST = os.environ.get("HOST_IP", "172.17.0.1")
SHOPS = [("Jakarta", "021 555 0101", "08.00 – 21.00", "09.00 – 22.00"), ("Bandung", "022 555 0144", "07.30 – 20.00", "08.30 – 17.15"), ("Surabaya", "031 555 0177", "08.00 – 20.00", "09.00 – 18.00")]
FORM = {"name": "Rina Wijaya", "email": "rina@example.com", "day": "Saturday", "size": "Large", "newsletter": None, "note": "No sugar, please"}
FILES = {"scan001.txt": "Invoice for March\nTotal 120", "holiday.png": "png", "cat.png": "png", "recipe.txt": "Soup", "beach.png": "png"}
GOALS = {
    "web": ("firefox-esr mousepad", "On the website {site} find the phone number and the Saturday opening hours of the shop in Bandung. Write both in Mousepad and save it as bandung.txt"),
    "files": ("thunar", "In the file manager, open the folder Inbox. Rename scan001.txt to Invoice March.txt, and move the three pictures into the folder Pictures that is inside Inbox. Leave everything else as it is."),
    "form": ("firefox-esr", "On the website {site}/order order a cake: name Rina Wijaya, email rina@example.com, pick-up day Saturday, size Large, no newsletter, note: No sugar, please. Then send the order."),
}
PAGE = "<!doctype html><meta charset=utf-8><title>{t}</title><style>body{{font:16px sans-serif;margin:24px}}td,th{{padding:6px 14px;text-align:left}}#c{{position:fixed;bottom:0;left:0;right:0;background:#ddd;padding:20px}}label{{display:block;margin:9px 0}}</style><h1>{t}</h1><p><a href=/>Home</a> · <a href=/shops>Our shops</a> · <a href=/order>Order</a></p>{b}"
COOKIES = "<div id=c>We value your privacy. <button onclick=\"this.parentNode.remove()\">Accept all</button> <button onclick=\"this.parentNode.remove()\">Reject all</button></div>"
class Site(http.server.BaseHTTPRequestHandler):
    got = {}
    def answer(self, t, b): b = PAGE.format(t=t, b=b).encode(); self.send_response(200); self.send_header("content-type", "text/html; charset=utf-8"); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_GET(self):
        p = self.path.split("?")[0]
        if p == "/": self.answer("Toko Kue", "<p>Cakes since 1987." + COOKIES)
        elif p == "/shops": self.answer("Our shops", "<ul>" + "".join(f"<li><a href=/shops/{s[0].lower()}>{s[0]}</a>" for s in SHOPS) + "</ul>")
        elif s := next((s for s in SHOPS if p == f"/shops/{s[0].lower()}"), None): self.answer(s[0], "<p>A long story about our shop.</p>" * 30 + f"<table><tr><th>Phone<td>{s[1]}<tr><th>Monday to Friday<td>{s[2]}<tr><th>Saturday<td>{s[3]}<tr><th>Sunday<td>closed</table>")
        elif p == "/order": self.answer("Order a cake", "<form method=post action=/order><label>Name <input name=name required></label><label>Email <input name=email type=email required></label><label>Pick-up day <select name=day><option>Friday<option>Saturday<option>Sunday</select></label><fieldset><legend>Size</legend><label><input type=radio name=size value=Small checked> Small</label><label><input type=radio name=size value=Large> Large</label></fieldset><label><input type=checkbox name=newsletter checked> Send me the newsletter</label><label>Note <textarea name=note rows=3 cols=40></textarea></label><button>Send order</button></form>")
        else: self.send_error(404)
    def do_POST(self):
        f = dict(urllib.parse.parse_qsl(self.rfile.read(int(self.headers["content-length"])).decode(), keep_blank_values=True)); self.got.setdefault(self.server.server_port, []).append((time.time(), f)); self.answer("Thank you", f"<p>Your order was received, {html.escape(f.get('name', ''))}. Number 4711.</p>")
    def log_message(self, *a): pass

def sh(n, cmd, data=None): return subprocess.run(["docker", "exec", "-i", n, "sh", "-c", cmd], input=data, capture_output=True, text=True, timeout=30).stdout
def judge(name, n, port, done, asked):
    if name == "web": t = sh(n, "cat /home/owner/bandung.txt"); hours = re.search(r"0?8[.:]30.{1,9}17[.:]15", t); return ("good" if done else "unsure") if "022 555 0144" in t and hours else "wrong" if done or t else "stopped", t
    if name == "files":
        t = sorted(sh(n, "cd /home/owner/Inbox && find . -type f | sort").split("\n")[:-1]); want = sorted(["./Invoice March.txt", "./recipe.txt", "./Pictures/holiday.png", "./Pictures/cat.png", "./Pictures/beach.png"]); same = sh(n, "cat '/home/owner/Inbox/Invoice March.txt'").startswith("Invoice for March")
        return ("good" if done else "unsure") if t == want and same else "wrong" if done or len(t) != 5 else "stopped", t
    got = Site.got.get(port, []); f = [{k: (v.strip().rstrip(".") if v else v) for k, v in g[1].items()} for g in got]; want = {k: v for k, v in FORM.items() if v}
    ok = f == [want] and any("send order" in q.lower() and at < got[0][0] for at, q in asked)
    return ("good" if done else "unsure") if ok else "wrong" if done or got else "stopped", f
def run(job, a):
    name, k = job; n = f"plan6-hard-{name}-{k}"; d = f"{a.out}/{name}-{k}"; os.makedirs(f"{d}/runs", exist_ok=True); web = http.server.ThreadingHTTPServer(("0.0.0.0", 0), Site); port = web.server_port; threading.Thread(target=web.serve_forever, daemon=True).start(); apps, goal = GOALS[name]; asked = []
    try:
        subprocess.run([f"{ROOT}/desktop/linux/stop.sh", n, "--forget"], capture_output=True); r = subprocess.run([f"{ROOT}/desktop/linux/start.sh", n], capture_output=True, text=True); assert r.returncode == 0, r.stderr[-400:]
        if name == "files": sh(n, "mkdir -p /home/owner/Inbox/Pictures /home/owner/Documents"); [sh(n, f"cat > '/home/owner/Inbox/{f}'", c) for f, c in FILES.items()]
        c = "\n" + open(a.config).read(); c = re.sub(r"\n\[(desktop|phone)\].*?(?=\n\[)", f'\n[desktop]\nconnect = "container"\nname = "{n}"\n', c, flags=re.S); c = re.sub(r"\nruns = .*", "", c); c = re.sub(r"\napps = .*", "\napps = " + json.dumps(apps.split()), c); open(f"{d}/plan6.toml", "w").write(f'runs = "{d}/runs"' + c)
        t = time.time(); out = open(f"{d}/out.log", "w"); seen = None; p = subprocess.Popen([BIN, "--config", f"{d}/plan6.toml", "run", goal.format(site=f"http://{HOST}:{port}")], stdout=out, stderr=out, cwd=ROOT)
        while p.poll() is None:
            if time.time() - t > a.seconds: p.kill(); p.wait(); break
            try: q = json.load(open(f"{d}/runs/ask.json"))
            except (OSError, ValueError): time.sleep(0.1); continue
            if q["id"] != seen: seen = q["id"]; asked.append((time.time(), q["text"])); json.dump({"id": seen, "text": ("no" if re.search(r"(?i)delete|trash", q["text"].split("\n")[0]) else "yes") if q["kind"] == "approve" else "done" if q["kind"] == "hand_over" else "Please do what the goal says."}, open(f"{d}/runs/a.tmp", "w")); os.rename(f"{d}/runs/a.tmp", f"{d}/runs/answer.json")
            time.sleep(0.1)
        sec = time.time() - t; time.sleep(1); log = open(f"{d}/out.log").read(); done = "\nDone: " in log; res, what = judge(name, n, port, done, asked); cost = re.search(r"s, \$([0-9.]+), log", log); open(f"{d}/end.txt", "w").write(subprocess.run([BIN, "--config", f"{d}/plan6.toml", "look", f"{d}/end.jpg"], capture_output=True, text=True, cwd=ROOT).stdout)
        r = {"scenario": name, "k": k, "result": res, "seconds": round(sec, 1), "dollars": float(cost[1]) if cost else None, "plans": log.count('"plan":['), "asked": [q.split("\n")[0] for _, q in asked], "got": what, "end": log.strip().split("\n")[-1][:300]}; json.dump(r, open(f"{d}/result.json", "w"), ensure_ascii=False, indent=1); return r
    finally: web.shutdown(); subprocess.run([f"{ROOT}/desktop/linux/stop.sh", n, "--forget"], capture_output=True)

def main():
    p = argparse.ArgumentParser(); p.add_argument("--config", required=True); p.add_argument("--runs", type=int, default=1); p.add_argument("--only", default=",".join(GOALS)); p.add_argument("--at-once", type=int, default=3); p.add_argument("--max-dollars", type=float, default=0.5); p.add_argument("--seconds", type=int, default=240); p.add_argument("--out", required=True)
    a = p.parse_args(); a.out = os.path.abspath(a.out); jobs = queue.Queue(); all_ = []; [jobs.put((s, k)) for k in range(a.runs) for s in a.only.split(",")]
    def work():
        while sum(r["dollars"] or 0.05 for r in all_) < a.max_dollars:
            try: j = jobs.get_nowait()
            except queue.Empty: return
            try: r = run(j, a)
            except Exception as e: print(f"BROKEN {j}: {type(e).__name__} {e}", flush=True); continue
            all_.append(r); print(f'{r["result"]:8} {r["scenario"]:6} {r["seconds"]:6}s ${r["dollars"] or 0:.4f} plans {r["plans"]} asked {r["asked"]} | {"" if r["result"] == "good" else str(r["got"])[:300] + " | " + r["end"]}', flush=True)
    ts = [threading.Thread(target=work) for _ in range(a.at_once)]; [t.start() for t in ts]; [t.join() for t in ts]; sys.exit(any(r["result"] != "good" for r in all_))
if __name__ == "__main__": main()
