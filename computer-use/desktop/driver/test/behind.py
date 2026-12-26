#!/usr/bin/env python3
"""Windows: an app started while a person is busy in another window opens behind it. The driver has to bring it to the front.
desktop/driver/test/behind.py [folder with plan6-desktop]"""
import ctypes, ctypes.wintypes as w, json, os, subprocess, sys, time
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))); BIN = os.path.join(os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else f"{ROOT}/target/release"), "plan6-desktop.exe"); U = ctypes.windll.user32
BUSY = """import ctypes, tkinter as t
r = t.Tk(); r.title("Busy"); r.geometry("500x300+50+50"); e = t.Entry(r); e.pack(); U = ctypes.windll.user32
def click(): x, y = e.winfo_rootx() + 9, e.winfo_rooty() + 9; U.SetCursorPos(x, y); U.mouse_event(2, 0, 0, 0, 0); U.mouse_event(4, 0, 0, 0, 0); e.focus_force(); r.after(300, key)
def key(): U.keybd_event(65, 0, 0, 0); U.keybd_event(65, 0, 2, 0); r.after(300, key) if len(e.get()) < 3 else print("typed", e.get(), flush=True)
r.lift(); r.after(800, click); r.mainloop()"""
def path(): p = w.DWORD(); U.GetWindowThreadProcessId(U.GetForegroundWindow(), ctypes.byref(p)); h = ctypes.windll.kernel32.OpenProcess(0x1000, False, p); b = ctypes.create_unicode_buffer(600); n = w.DWORD(600); ctypes.windll.kernel32.QueryFullProcessImageNameW(h, 0, b, ctypes.byref(n)); return b.value
def front(): b = ctypes.create_unicode_buffer(300); U.GetWindowTextW(U.GetForegroundWindow(), b, 300); return b.value
def shown():
    l = []
    @ctypes.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    def each(h, _): b = ctypes.create_unicode_buffer(300); U.GetWindowTextW(h, b, 300); l.append(b.value) if U.IsWindowVisible(h) and b.value else None; return True
    U.EnumWindows(each, 0); return l
def main():
    ms = w.DWORD(); U.SystemParametersInfoW(0x2000, 0, ctypes.byref(ms), 0); print("Windows protects the front window for", ms.value, "ms")
    busy = subprocess.Popen([sys.executable, "-c", BUSY], stdout=subprocess.PIPE, text=True); d = None
    try:
        print(busy.stdout.readline().strip(), "| in front:", front()); time.sleep(1.5); d = subprocess.Popen([BIN, "--quiet", "1"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8")
        json.loads(d.stdout.readline())
        def ask(**q): d.stdin.write(json.dumps({"id": 1, **q}) + "\n"); d.stdin.flush(); return json.loads(d.stdout.readline())
        s = ask(cmd="look"); t = time.time(); print(json.dumps(s)[:300]); n = s["screen"]["number"]; r = ask(cmd="act", kind="open", app="notepad", screen=n); print(json.dumps(r)[:300], f"{time.time() - t:.1f} s"); print("in front:", front(), path(), "| windows from the front:", shown())
        assert "notepad" in front().lower(), "Notepad is not in front"
        h = U.GetForegroundWindow(); U.ShowWindow(h, 6); time.sleep(2.5); assert U.IsIconic(h); n = ask(cmd="look")["screen"]["number"]; r = ask(cmd="act", kind="open", app="notepad", screen=n); assert "error" not in r and U.GetForegroundWindow() == h and not U.IsIconic(h), ("minimized", r.get("why"), front(), shown()); assert sum("notepad" in t.lower() for t in shown()) == 1, shown(); print("ok")
    finally: busy.kill(); d and d.kill(); subprocess.run(["taskkill", "/F", "/IM", "notepad.exe"], capture_output=True)
if __name__ == "__main__": main()
