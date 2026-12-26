package plan6;

import android.accessibilityservice.AccessibilityServiceInfo;
import android.app.UiAutomation;
import android.app.UiAutomationConnection;
import android.graphics.Bitmap;
import android.graphics.Point;
import android.graphics.Rect;
import android.hardware.display.DisplayManagerGlobal;
import android.os.Bundle;
import android.os.HandlerThread;
import android.os.SystemClock;
import android.util.Base64;
import android.view.InputDevice;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.accessibility.AccessibilityInteractionClient;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.regex.Pattern;
import org.json.*;

/** Reads the screen, taps and types. One JSON request per line on stdin, one JSON reply per line on stdout. See docs/agent.md. */
public final class Driver {
    /** Longest text put in a list entry; `text` requests return the rest. */
    static final int CUT = 300;
    static final int MAX_ELEMENTS = 250;
    static final long QUIET_MS = 300;
    static final Pattern PACKAGE = Pattern.compile("[A-Za-z0-9_.]+");

    static final class Item {
        AccessibilityNodeInfo node; int layer; Rect box; String kind, text, label, hint, id;
        boolean edit, tap, scroll, password, checked, selected, focused, off;
        /** Same thing in the same place, whatever it says about focus. */
        String key() { return kind + '|' + (edit ? "" : text) + '|' + label + '|' + hint + '|' + id + '|' + box.flattenToString(); }
        String all() { return kind + '|' + text + '|' + label + '|' + hint + '|' + id + '|' + box.flattenToString() + '|' + checked + selected + off; }
    }
    static final class Screen {
        int number; String app = ""; boolean keyboard, cut, locked; int keyboardTop = Integer.MAX_VALUE; List<Item> items = new ArrayList<>(); List<Object[]> windows = new ArrayList<>();
        String print() { StringBuilder b = new StringBuilder(app).append(locked); for (Item i : items) b.append('\n').append(i.all()); return b.toString(); }
    }
    static final class Refused extends Exception { final String code; Refused(String code, String why) { super(why); this.code = code; } }

    final UiAutomation ui;
    final Point size = new Point();
    Screen last;
    int counter;
    
    Driver() {
        HandlerThread t = new HandlerThread("ui"); t.start();
        ui = new UiAutomation(t.getLooper(), new UiAutomationConnection());
        ui.connect();
        AccessibilityServiceInfo i = ui.getServiceInfo();
        i.flags |= AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS | AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS;
        ui.setServiceInfo(i);
    }

    public static void main(String[] args) {
        PrintStream out = System.out;
        System.setOut(System.err); // only replies may use stdout
        android.os.Looper.prepareMainLooper(); // Android 15 and later look for it
        new Thread(() -> serve(out), "serve").start();
        android.os.Looper.loop();
    }
    static void serve(PrintStream out) {
        int code = 0;
        try {
            Driver d = new Driver();
            // Android hands over the windows a moment after connecting, and some apps (Instagram) only then prepare their texts.
            for (long end = SystemClock.uptimeMillis() + 3000; d.look().items.isEmpty() && SystemClock.uptimeMillis() < end; ) Thread.sleep(100);
            out.println(new JSONObject().put("ready", true).put("protocol", 1).put("android", android.os.Build.VERSION.SDK_INT).put("model", android.os.Build.MODEL));
            BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
            for (String line; (line = in.readLine()) != null; ) {
                if (line.trim().isEmpty()) continue;
                Object id = null; JSONObject r;
                try { JSONObject q = new JSONObject(line); id = q.opt("id"); r = d.handle(q); }
                catch (Refused e) { r = new JSONObject().put("error", e.code).put("why", e.getMessage()); if (d.last != null) r.put("screen", d.json(d.last)); }
                catch (Throwable e) { r = new JSONObject().put("error", "failed").put("why", String.valueOf(e)); }
                out.println(r.put("id", id == null ? JSONObject.NULL : id)); out.flush();
            }
            d.lift(); // never leave a finger on the screen
        } catch (Throwable e) {
            code = 1;
            try { out.println(new JSONObject().put("error", "start").put("why", String.valueOf(e))); } catch (JSONException x) { }
        }
        out.flush(); System.exit(code);
    }

    /** A phone that went to sleep shows nothing. Wake it, and slide away a lock screen that asks for nothing; a PIN stays for the owner. */
    void awake() {
        try {
            if (android.os.IPowerManager.Stub.asInterface(android.os.ServiceManager.getService("power")).isInteractive()) return;
            key(KeyEvent.KEYCODE_WAKEUP); SystemClock.sleep(500); run("wm", "dismiss-keyguard"); SystemClock.sleep(500);
        } catch (Throwable e) { System.err.println("could not wake the phone: " + e); }
    }

    /** The lock screen is there and wants a PIN, pattern or password. */
    static boolean locked() {
        try { android.view.IWindowManager w = android.view.WindowManagerGlobal.getWindowManagerService(); return w.isKeyguardLocked() && w.isKeyguardSecure(0); } catch (Throwable e) { return false; }
    }

    JSONObject handle(JSONObject q) throws Exception {
        if (!q.getString("cmd").equals("text")) awake();
        switch (q.getString("cmd")) {
            case "look": { look(); return reply(q); }
            case "wait": { boolean ok = settle(q.optLong("ms", 6000)); return reply(q).put("settled", ok); }
            case "text": { Item i = item(q); if (i.password) throw new Refused("password", "passwords are never read"); return new JSONObject().put("text", str(i.node.getText())); }
            case "listen": return Ear.listen(Math.max(500, Math.min(20000, q.optInt("ms", 10000))), true);
            case "film": return film(Math.max(500, Math.min(20000, q.optInt("ms", 3000))), Math.max(300, q.optInt("every", 1000)));
            case "act": return act(q);
            case "apps": return new JSONObject().put("apps", new JSONArray(apps()));
            case "hand": hand(q); return new JSONObject().put("ok", true);
            default: throw new Refused("bad_request", "unknown cmd");
        }
    }
    JSONObject reply(JSONObject q) throws Exception {
        JSONObject r = new JSONObject().put("screen", json(last));
        if (q.optBoolean("shot")) shot(r);
        return r;
    }

    // ---- a person's hands: raw touches and keys, for a takeover ----
    long down = 0; Point finger = new Point();
    void hand(JSONObject q) throws Exception {
        String kind = q.getString("kind"); long now = SystemClock.uptimeMillis();
        switch (kind) {
            case "down": lift(); point(q); down = press(finger); break;
            case "move": if (down != 0) { point(q); send(motion(down, now, MotionEvent.ACTION_MOVE, finger.x, finger.y)); } break;
            case "up": if (down != 0) { point(q); lift(); } break;
            case "key": { String k = q.getString("key"); if (k.matches("ctrl_[acvxz]")) combo(KeyEvent.keyCodeFromString("KEYCODE_" + k.substring(5).toUpperCase(Locale.ROOT))); else key(handKey(k)); break; }
            case "text": write(q.getString("text")); break;
            default: throw new Refused("bad_request", "unknown kind");
        }
    }
    void point(JSONObject q) throws Exception { finger = point(q, null); }
    void lift() throws Refused { if (down == 0) return; long d = down; down = 0; boolean up = false; try { send(motion(d, SystemClock.uptimeMillis(), MotionEvent.ACTION_UP, finger.x, finger.y)); up = true; } finally { if (!up) cancel(d, finger); } }
    /** Ctrl with a letter: select all, copy, paste, cut, undo. */
    void combo(int c) throws Refused {
        int m = KeyEvent.META_CTRL_ON | KeyEvent.META_CTRL_LEFT_ON; long t = SystemClock.uptimeMillis();
        send(new KeyEvent(t, t, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_CTRL_LEFT, 0, m)); send(new KeyEvent(t, t, KeyEvent.ACTION_DOWN, c, 0, m)); send(new KeyEvent(t, t, KeyEvent.ACTION_UP, c, 0, m)); send(new KeyEvent(t, t, KeyEvent.ACTION_UP, KeyEvent.KEYCODE_CTRL_LEFT, 0));
    }
    /** Every app with an icon. */
    static Collection<String> apps() throws Exception {
        TreeSet<String> l = new TreeSet<>(); String o = run("cmd", "package", "query-activities", "--brief", "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER");
        for (String s : o.split("\n")) { s = s.trim(); int k = s.indexOf('/'); if (k > 0 && PACKAGE.matcher(s.substring(0, k)).matches()) l.add(s.substring(0, k)); } return l;
    }
    static int handKey(String k) throws Refused {
        switch (k) {
            case "home": return KeyEvent.KEYCODE_HOME; case "recents": return KeyEvent.KEYCODE_APP_SWITCH; case "page_up": return KeyEvent.KEYCODE_PAGE_UP; case "page_down": return KeyEvent.KEYCODE_PAGE_DOWN;
            case "enter": return KeyEvent.KEYCODE_ENTER; case "back": return KeyEvent.KEYCODE_BACK; case "tab": return KeyEvent.KEYCODE_TAB;
            case "backspace": return KeyEvent.KEYCODE_DEL; case "delete": return KeyEvent.KEYCODE_FORWARD_DEL;
            case "left": return KeyEvent.KEYCODE_DPAD_LEFT; case "right": return KeyEvent.KEYCODE_DPAD_RIGHT; case "up": return KeyEvent.KEYCODE_DPAD_UP; case "down": return KeyEvent.KEYCODE_DPAD_DOWN;
            case "line_start": return KeyEvent.KEYCODE_MOVE_HOME; case "line_end": return KeyEvent.KEYCODE_MOVE_END;
            default: throw new Refused("bad_request", "unknown key");
        }
    }
    /** The text box with the cursor. In a web page Android's own search stops at the page itself. */
    static AccessibilityNodeInfo typing(AccessibilityNodeInfo n, int depth) {
        if (n == null || depth > 80 || !n.isVisibleToUser()) return null; if (n.isFocused() && n.isEditable()) return n;
        for (int k = 0; k < n.getChildCount(); k++) { AccessibilityNodeInfo f = typing(n.getChild(k), depth + 1); if (f != null) return f; } return null;
    }
    /** Types where the cursor is, also in password boxes. The text never appears in an answer or an error. */
    void write(String t) throws Exception {
        KeyEvent[] keys = KeyCharacterMap.load(KeyCharacterMap.VIRTUAL_KEYBOARD).getEvents(t.toCharArray());
        if (keys != null) { for (KeyEvent k : keys) send(k); return; }
        // Signs that no keyboard has, such as emoji.
        fresh(); AccessibilityNodeInfo root = ui.getRootInActiveWindow(), n = typing(root, 0);
        if (n == null) throw new Refused("not_editable", "no text box is selected");
        if (n.isPassword()) throw new Refused("password", "a password box takes only ordinary letters, digits and signs here");
        String had = n.isShowingHintText() ? "" : str(n.getText()); int a = n.getTextSelectionStart(), b = n.getTextSelectionEnd();
        if (a < 0 || b < 0 || a > had.length() || b > had.length()) a = b = had.length(); if (a > b) { int c = a; a = b; b = c; }
        Bundle v = new Bundle(); v.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, had.substring(0, a) + t + had.substring(b));
        if (!n.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, v)) throw new Refused("not_editable", "the text box did not take the text");
        Bundle s = new Bundle(); s.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, a + t.length()); s.putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, a + t.length()); n.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, s);
    }

    // ---- reading ----
    /** Android caches what it read; always ask the apps again. */
    void fresh() { AccessibilityInteractionClient.getInstance().clearCache(ui.getConnectionId()); }

    Screen look() {
        fresh();
        DisplayManagerGlobal.getInstance().getRealDisplay(0).getRealSize(size);
        Screen s = new Screen(); s.locked = locked();
        List<AccessibilityWindowInfo> ws = ui.getWindows();
        ws.sort((a, b) -> b.getLayer() - a.getLayer());
        AccessibilityNodeInfo active = ui.getRootInActiveWindow();
        if (active != null) s.app = str(active.getPackageName());
        for (AccessibilityWindowInfo w : ws) {
            Rect b = new Rect(); w.getBoundsInScreen(b);
            s.windows.add(new Object[]{w.getLayer(), b});
            if (w.getType() == AccessibilityWindowInfo.TYPE_INPUT_METHOD) { s.keyboard = true; s.keyboardTop = b.top; continue; }
            if (w.getType() != AccessibilityWindowInfo.TYPE_APPLICATION) continue;
            AccessibilityNodeInfo root = w.getRoot();
            if (root == null) continue;
            if (s.app.isEmpty()) s.app = str(root.getPackageName());
            walk(root, w.getLayer(), s, 0);
        }
        s.number = last != null && last.print().equals(s.print()) ? last.number : ++counter;
        return last = s;
    }

    void walk(AccessibilityNodeInfo n, int layer, Screen s, int depth) {
        if (n == null || depth > 80 || !n.isVisibleToUser()) return;
        if (s.items.size() >= MAX_ELEMENTS) { s.cut = true; return; }
        Item i = new Item();
        i.node = n; i.layer = layer; i.box = new Rect(); n.getBoundsInScreen(i.box);
        i.edit = n.isEditable(); i.tap = n.isClickable() || n.isCheckable(); i.scroll = n.isScrollable(); i.password = n.isPassword();
        i.text = i.password || n.isShowingHintText() ? "" : str(n.getText());
        i.label = str(n.getContentDescription()); i.hint = str(n.getHintText());
        if (i.hint.isEmpty() && n.isShowingHintText()) i.hint = str(n.getText());
        String c = str(n.getClassName()); i.kind = c.substring(c.lastIndexOf('.') + 1);
        String v = str(n.getViewIdResourceName()); i.id = v.substring(v.indexOf('/') + 1);
        i.checked = n.isChecked(); i.selected = n.isSelected(); i.focused = n.isFocused(); i.off = !n.isEnabled();
        boolean named = !i.text.isEmpty() || !i.label.isEmpty() || !i.hint.isEmpty();
        if (i.tap && !i.edit && !named) { StringBuilder b = new StringBuilder(); inner(n, b, 0); i.label = b.toString(); }
        if (!i.box.isEmpty() && (named || i.edit || i.tap || i.scroll)) s.items.add(i);
        for (int k = 0; k < n.getChildCount(); k++) walk(n.getChild(k), layer, s, depth + 1);
    }
    /** The words inside a tappable row or card that has no name of its own. */
    static void inner(AccessibilityNodeInfo n, StringBuilder b, int depth) {
        for (int k = 0; k < n.getChildCount() && b.length() < 120 && depth < 12; k++) {
            AccessibilityNodeInfo c = n.getChild(k); if (c == null || !c.isVisibleToUser() || c.isPassword()) continue;
            String t = str(c.getContentDescription()); if (t.isEmpty()) t = str(c.getText());
            if (!t.isEmpty()) b.append(b.length() == 0 ? "" : ", ").append(t); else inner(c, b, depth + 1);
        }
        if (b.length() > 120) b.setLength(120);
    }

    JSONObject json(Screen s) throws JSONException {
        JSONArray a = new JSONArray();
        for (int k = 0; k < s.items.size(); k++) {
            Item i = s.items.get(k);
            JSONObject o = new JSONObject().put("i", k + 1).put("kind", i.kind).put("box", new JSONArray(Arrays.asList(i.box.left, i.box.top, i.box.right, i.box.bottom)));
            put(o, "text", i.text); put(o, "label", i.label); put(o, "hint", i.hint); put(o, "ref", i.id);
            if (i.text.length() > CUT) o.put("length", i.text.length());
            flag(o, "edit", i.edit); flag(o, "tap", i.tap); flag(o, "scroll", i.scroll); flag(o, "password", i.password);
            flag(o, "checked", i.checked); flag(o, "selected", i.selected); flag(o, "focused", i.focused); flag(o, "off", i.off);
            a.put(o);
        }
        return new JSONObject().put("number", s.number).put("app", s.app).put("keyboard", s.keyboard).put("cut", s.cut).put("locked", s.locked)
            .put("size", new JSONArray(Arrays.asList(size.x, size.y))).put("elements", a);
    }
    static void put(JSONObject o, String k, String v) throws JSONException { if (!v.isEmpty()) o.put(k, v.length() > CUT ? v.substring(0, CUT) : v); }
    static void flag(JSONObject o, String k, boolean v) throws JSONException { if (v) o.put(k, true); }
    static String str(CharSequence c) { return c == null ? "" : c.toString(); }

    /** Models shrink large pictures without saying so, which moves every coordinate. So send one that fits all of them, with its size. */
    /** Pictures at even distances, and the sound meanwhile where Android lets us have it. */
    JSONObject film(int ms, int every) throws Exception {
        java.util.concurrent.FutureTask<JSONObject> sound = new java.util.concurrent.FutureTask<>(() -> Ear.listen(ms, false)); new Thread(sound, "ear").start();
        JSONArray all = new JSONArray(); long begin = SystemClock.uptimeMillis();
        for (int k = 0; k * every < ms; k++) { SystemClock.sleep(Math.max(0, begin + (long) k * every - SystemClock.uptimeMillis())); JSONObject o = new JSONObject(); shot(o, 800); all.put(o); }
        JSONObject r = new JSONObject().put("shots", all);
        try { r.put("sound", sound.get(ms + 15000L, java.util.concurrent.TimeUnit.MILLISECONDS)); } catch (java.util.concurrent.ExecutionException e) { r.put("no_sound", String.valueOf(e.getCause().getMessage())); }
        return r;
    }
    void shot(JSONObject r) throws Exception { shot(r, 1280); }
    void shot(JSONObject r, float most) throws Exception {
        Bitmap b = ui.takeScreenshot();
        if (b == null) throw new Refused("no_screenshot", "Android gave no screenshot; the app may block them");
        Bitmap c = b.copy(Bitmap.Config.ARGB_8888, false); b.recycle();
        float f = Math.min(1f, most / Math.max(c.getWidth(), c.getHeight()));
        if (f < 1) c = Bitmap.createScaledBitmap(c, Math.round(c.getWidth() * f), Math.round(c.getHeight() * f), true);
        ByteArrayOutputStream o = new ByteArrayOutputStream(); c.compress(Bitmap.CompressFormat.JPEG, 80, o);
        r.put("shot", Base64.encodeToString(o.toByteArray(), Base64.NO_WRAP)).put("shot_size", new JSONArray(Arrays.asList(c.getWidth(), c.getHeight()))); c.recycle();
    }

    // ---- waiting ----
    /** True once nothing has changed for QUIET_MS; false if that never happens within `ms`. */
    boolean settle(long ms) {
        long end = SystemClock.uptimeMillis() + ms, same = SystemClock.uptimeMillis(); int n = look().number;
        while (SystemClock.uptimeMillis() < end) {
            SystemClock.sleep(75);
            if (look().number != n) { n = last.number; same = SystemClock.uptimeMillis(); }
            else if (SystemClock.uptimeMillis() - same >= QUIET_MS) return true;
        }
        return false;
    }

    // ---- acting ----
    Item item(JSONObject q) throws Exception {
        if (last == null || q.optInt("screen", -1) != last.number) throw new Refused("old_screen", "the screen has changed since it was read");
        int k = q.getInt("i"); if (k < 1 || k > last.items.size()) throw new Refused("no_element", "no element " + k);
        return last.items.get(k - 1);
    }

    JSONObject act(JSONObject q) throws Exception {
        String kind = q.getString("kind");
        if (last == null || q.optInt("screen", -1) != last.number) throw new Refused("old_screen", "the screen has changed since it was read");
        Item want = q.has("i") ? item(q) : null; Screen before = last; int number = last.number;
        look();
        // `exact` is for approved actions: nothing at all may have changed. Otherwise only the target has to be where it was.
        if (q.optBoolean("exact") && last.number != number) throw new Refused("old_screen", "the screen has changed since it was approved");
        if (!last.app.equals(before.app)) throw new Refused("old_screen", "another app came to the front");
        if (want != null) { Item now = null; for (Item i : last.items) if (i.layer == want.layer && i.key().equals(want.key())) { now = i; break; }
            if (now == null) throw new Refused("old_screen", "that element moved or is gone"); want = now; }
        number = last.number;
        Boolean typed = null;
        switch (kind) {
            case "tap": case "long": {
                Point p = point(q, want); if (want != null) uncovered(want, p);
                touch(p, p, kind.equals("long") ? 800 : 60); break; }
            case "type": typed = type(want, q.getString("text")); break;
            case "scroll": {
                Rect r = want != null ? want.box : new Rect(0, size.y / 5, size.x, size.y * 4 / 5); String d = q.getString("dir");
                int dx = r.width() * 3 / 10, dy = r.height() * 3 / 10, x = r.centerX(), y = r.centerY();
                Point a, b; switch (d) { case "down": a = new Point(x, y + dy); b = new Point(x, y - dy); break; case "up": a = new Point(x, y - dy); b = new Point(x, y + dy); break;
                    case "right": a = new Point(x + dx, y); b = new Point(x - dx, y); break; case "left": a = new Point(x - dx, y); b = new Point(x + dx, y); break; default: throw new Refused("bad_request", "dir must be up, down, left or right"); }
                touch(a, b, 400); break; }
            case "key": { int c; switch (q.getString("key")) { case "back": c = KeyEvent.KEYCODE_BACK; break; case "home": c = KeyEvent.KEYCODE_HOME; break; case "enter": c = KeyEvent.KEYCODE_ENTER; break; default: throw new Refused("bad_request", "key must be back, home or enter"); }
                key(c); break; }
            case "hide_keyboard": if (last.keyboard) key(KeyEvent.KEYCODE_BACK); break;
            case "open": { run("cmd", "statusbar", "collapse"); String p = pkg(q.getString("app")); String o = run("cmd", "package", "resolve-activity", "--brief", "-c", "android.intent.category.LAUNCHER", p); String c = o.trim().substring(o.trim().lastIndexOf('\n') + 1);
                if (!c.contains("/")) throw new Refused("no_app", p + " is not installed or cannot be opened"); start("-n", c, "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER"); break; }
            case "link": { String u = q.getString("url"); if (!u.matches("(?s)https?://\\S+")) throw new Refused("bad_request", "only http and https links"); start("-a", "android.intent.action.VIEW", "-d", u, "-p", pkg(q.getString("app"))); break; }
            case "share": start("-a", "android.intent.action.SEND", "-t", "text/plain", "-p", pkg(q.getString("app")), "--es", "android.intent.extra.TEXT", q.getString("text")); break;
            default: throw new Refused("bad_request", "unknown kind " + kind);
        }
        // Give the app a moment to react, then wait for it to come to rest.
        long end = SystemClock.uptimeMillis() + 1200; while (typed == null && SystemClock.uptimeMillis() < end && look().number == number) SystemClock.sleep(60);
        boolean settled = settle(q.optLong("ms", 6000));
        JSONObject r = reply(q).put("changed", last.number != number).put("settled", settled);
        if (typed != null) r.put("typed", typed);
        return r;
    }
    static String pkg(String p) throws Refused { if (!PACKAGE.matcher(p).matches()) throw new Refused("bad_request", "bad app name"); return p; }

    Point point(JSONObject q, Item i) throws Exception {
        if (i != null) { Rect r = new Rect(i.box); if (!r.intersect(0, 0, size.x, size.y)) throw new Refused("off_screen", "that element is outside the screen"); return new Point(r.centerX(), r.centerY()); }
        int x = q.getInt("x"), y = q.getInt("y"); if (x < 0 || y < 0 || x >= size.x || y >= size.y) throw new Refused("off_screen", "outside the screen"); return new Point(x, y);
    }
    /** Refuse to tap something that is under the keyboard or another window: the touch would land on that instead. */
    void uncovered(Item i, Point p) throws Refused {
        // A button cut off by the keyboard does not get the tap: the keyboard closes and the page moves instead (seen in web pages).
        if (last.keyboard && !i.edit && i.box.bottom >= last.keyboardTop - 8) throw new Refused("covered", "the keyboard covers part of that element; hide_keyboard first");
        for (Object[] w : last.windows) { if ((int) w[0] <= i.layer) return; if (((Rect) w[1]).contains(p.x, p.y)) throw new Refused("covered", last.keyboard ? "the keyboard covers that element; hide_keyboard first" : "another window covers that element"); }
    }

    /** Android answers "ok" before the text is really there, so wait until the field holds it. */
    boolean type(Item i, String text) throws Refused {
        if (i == null || !i.edit) throw new Refused("not_editable", "that element does not take text");
        if (i.password) throw new Refused("password", "the owner types passwords");
        Bundle b = new Bundle(); b.putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text);
        for (int go = 0; go < 2; go++) {
            i.node.performAction(AccessibilityNodeInfo.ACTION_FOCUS);
            i.node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, b);
            for (int k = 0; k < 25; k++) { fresh(); i.node.refresh(); if ((i.node.isShowingHintText() ? "" : str(i.node.getText())).equals(text)) return true; SystemClock.sleep(60); }
        }
        return false;
    }

    void touch(Point a, Point b, int ms) throws Refused {
        int steps = a.equals(b) ? 0 : ms / 16; long t = press(a); boolean up = false;
        try {
            // By the clock, because without a GPU an app may need much longer than 16 ms for each move; but in five moves at least.
            for (float k = 0; steps > 0 && k < 1; ) { SystemClock.sleep(16); k = Math.min(Math.min(1f, k + 0.2f), (SystemClock.uptimeMillis() - t) / (float) ms); send(motion(t, SystemClock.uptimeMillis(), MotionEvent.ACTION_MOVE, a.x + (b.x - a.x) * k, a.y + (b.y - a.y) * k)); }
            if (steps == 0) SystemClock.sleep(ms); else SystemClock.sleep(80); // rest at the end so the list does not fling
            send(motion(t, SystemClock.uptimeMillis(), MotionEvent.ACTION_UP, b.x, b.y)); up = true;
        } finally { if (!up) cancel(t, b); }
    }
    /** Puts the finger down. If that fails nothing was tapped, and no finger is left behind: Android would refuse every touch after it, for all apps. */
    long press(Point a) throws Refused {
        for (int go = 0; ; go++) {
            long t = SystemClock.uptimeMillis(); if (ui.injectInputEvent(motion(t, t, MotionEvent.ACTION_DOWN, a.x, a.y), true)) return t;
            cancel(t, a); // also takes away a finger that an earlier program left there; then a second try works
            if (go == 1 || SystemClock.uptimeMillis() - t > 1000) throw new Refused("not_taken", "the app did not take the touch, it may be frozen; nothing was tapped");
        }
    }
    /** Ends a touch without it counting as one. Does not wait, because the app may be frozen. */
    void cancel(long t, Point p) { ui.injectInputEvent(motion(t, SystemClock.uptimeMillis(), MotionEvent.ACTION_CANCEL, p.x, p.y), false); }
    static MotionEvent motion(long down, long now, int action, float x, float y) { MotionEvent e = MotionEvent.obtain(down, now, action, x, y, 0); e.setSource(InputDevice.SOURCE_TOUCHSCREEN); return e; }
    void key(int c) throws Refused { long t = SystemClock.uptimeMillis(); send(new KeyEvent(t, t, KeyEvent.ACTION_DOWN, c, 0)); send(new KeyEvent(t, SystemClock.uptimeMillis(), KeyEvent.ACTION_UP, c, 0)); }
    void send(android.view.InputEvent e) throws Refused { if (!ui.injectInputEvent(e, true)) throw new Refused("input_refused", "Android did not accept the touch or key"); }

    void start(String... more) throws Exception {
        List<String> a = new ArrayList<>(Arrays.asList("am", "start", "-W")); a.addAll(Arrays.asList(more));
        String o = run(a.toArray(new String[0])); if (o.contains("Error")) throw new Refused("not_opened", o.trim());
    }
    /** Runs one of Android's own commands. Arguments are passed as they are; there is no shell. */
    static String run(String... a) throws Exception {
        java.lang.Process p = new ProcessBuilder(a).redirectErrorStream(true).start(); p.getOutputStream().close();
        ByteArrayOutputStream o = new ByteArrayOutputStream(); byte[] b = new byte[4096]; for (int n; (n = p.getInputStream().read(b)) > 0; ) if (o.size() < 65536) o.write(b, 0, n);
        p.waitFor(); return o.toString("UTF-8");
    }
}
